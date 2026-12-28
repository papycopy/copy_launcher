// ============================================================================
// update/archive.rs — répertoire temporaire sécurisé (0700), extraction .deb
//   (format Unix `ar`) en pur Rust, validation ELF et remplacement atomique.
// ============================================================================

use anyhow::{Context, Result};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Garde RAII d'un dossier temporaire utilisateur (permissions `0700`) nettoyé
/// automatiquement en fin de portée. Supporte les environnements isolés où
/// `XDG_RUNTIME_DIR` est absent et `$HOME` est en lecture seule (`sbuild`, CI, Nix).
pub struct TempUpdateDir {
    pub path: PathBuf,
}

impl TempUpdateDir {
    pub fn create() -> Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let leaf = format!("copy_launcher_upd_{}_{}_{}", std::process::id(), nanos, seq);

        let mut bases: Vec<PathBuf> = Vec::new();
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
        {
            bases.push(rt);
        }
        if let Some(cfg) = crate::config::config_dir() {
            bases.push(cfg.join("tmp"));
        }
        bases.push(std::env::temp_dir());

        let mut last_err: Option<anyhow::Error> = None;
        for base in bases {
            if !base.is_dir() && std::fs::create_dir_all(&base).is_err() {
                continue;
            }
            let dir = base.join(&leaf);
            let res = create_dir_0700(&dir);
            match res {
                Ok(()) => return Ok(TempUpdateDir { path: dir }),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            anyhow::anyhow!("aucun répertoire temporaire accessible en écriture")
        }))
    }
}

fn create_dir_0700(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("création atomique 0700 de {}", dir.display()))
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir(dir)
            .with_context(|| format!("création du dossier temporaire {}", dir.display()))
    }
}

impl Drop for TempUpdateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Extrait le membre `data.tar.*` d'une archive Debian `.deb` (format Unix `ar`)
/// en pur Rust, sans dépendre de `dpkg-deb` ni de `binutils`.
pub fn extract_data_tar_from_deb(deb_path: &Path, out_dir: &Path) -> Result<PathBuf> {
    let mut f = std::fs::File::open(deb_path)
        .with_context(|| format!("ouverture de {}", deb_path.display()))?;
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic)
        .context("archive .deb trop courte")?;
    if &magic != b"!<arch>\n" {
        anyhow::bail!("en-tête d'archive .deb (ar) invalide");
    }

    loop {
        let mut hdr = [0u8; 60];
        match f.read_exact(&mut hdr) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e).context("lecture d'en-tête ar"),
        }
        if &hdr[58..60] != b"`\n" {
            anyhow::bail!("archive .deb corrompue (marqueur d'entrée ar invalide)");
        }
        let raw_name = std::str::from_utf8(&hdr[0..16])
            .unwrap_or("")
            .trim()
            .trim_end_matches('/');
        let size_str = std::str::from_utf8(&hdr[48..58])
            .context("taille de membre ar non UTF-8")?
            .trim();
        let size: u64 = size_str
            .parse()
            .with_context(|| format!("taille de membre ar invalide : {size_str}"))?;

        if raw_name.starts_with("data.tar") {
            let safe_name = Path::new(raw_name)
                .file_name()
                .context("nom de membre data.tar invalide")?;
            let out_tar = out_dir.join(safe_name);
            let mut out = std::fs::File::create(&out_tar)
                .with_context(|| format!("création de {}", out_tar.display()))?;
            let mut limited = (&mut f).take(size);
            std::io::copy(&mut limited, &mut out)
                .context("extraction de data.tar depuis le paquet .deb")?;
            return Ok(out_tar);
        }

        let skip = size + (size % 2);
        f.seek(SeekFrom::Current(skip as i64))
            .context("déplacement dans l'archive .deb")?;
    }

    anyhow::bail!("aucun membre data.tar* trouvé dans le paquet .deb")
}

fn unpack_tar_archive(tar_path: &Path, dest_dir: &Path) -> Result<()> {
    for tool in ["tar", "bsdtar"] {
        if !crate::deps::have(tool) {
            continue;
        }
        let out = Command::new(tool)
            .arg("-xf")
            .arg(tar_path)
            .arg("-C")
            .arg(dest_dir)
            .output()
            .with_context(|| format!("exécution de {tool}"))?;
        if out.status.success() {
            return Ok(());
        }
    }
    anyhow::bail!(
        "impossible de décompresser {} (tar / xz requis)",
        tar_path.display()
    )
}

/// Extrait le binaire `copy_launcher` depuis un paquet `.deb`, une archive `.tar.*`
/// ou un exécutable ELF autonome (`copy_launcher-<version>-x86_64`).
pub fn extract_binary_payload(pkg_path: &Path, extract_dir: &Path) -> Result<PathBuf> {
    if verify_elf_binary(pkg_path).is_ok() {
        return Ok(pkg_path.to_path_buf());
    }
    let name_low = pkg_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();

    if name_low.ends_with(".deb") {
        let mut unpacked = false;
        if crate::deps::have("dpkg-deb")
            && let Ok(st) = Command::new("dpkg-deb")
                .arg("-x")
                .arg(pkg_path)
                .arg(extract_dir)
                .status()
        {
            unpacked = st.success();
        }
        if !unpacked {
            let data_tar = extract_data_tar_from_deb(pkg_path, extract_dir)?;
            unpack_tar_archive(&data_tar, extract_dir)?;
        }
    } else {
        unpack_tar_archive(pkg_path, extract_dir)?;
    }

    for rel in [
        "usr/bin/copy_launcher",
        "bin/copy_launcher",
        "copy_launcher",
    ] {
        let cand = extract_dir.join(rel);
        if cand.is_file() {
            return Ok(cand);
        }
    }
    if let Ok(rd) = std::fs::read_dir(extract_dir) {
        for entry in rd.flatten() {
            let sub = entry.path().join("bin/copy_launcher");
            if sub.is_file() {
                return Ok(sub);
            }
        }
    }
    anyhow::bail!("binaire copy_launcher introuvable dans l'archive téléchargée")
}

/// Vérifie que le fichier extrait commence bien par l'en-tête exécutable `\x7fELF`.
pub fn verify_elf_binary(path: &Path) -> Result<()> {
    let mut f = std::fs::File::open(path)
        .with_context(|| format!("ouverture du binaire extrait {}", path.display()))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len < 1024 {
        anyhow::bail!("le binaire extrait est anormalement petit ({len} octets)");
    }
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic)
        .context("lecture de l'en-tête ELF")?;
    if &magic != b"\x7fELF" {
        anyhow::bail!("le fichier extrait n'est pas un exécutable Linux ELF valide");
    }
    Ok(())
}

/// Remplace atomiquement `target_exe` par `extracted_bin` (`chmod 0755` sur un
/// fichier voisin `.new.<pid>` puis `rename`, sans erreur `ETXTBSY` sous Linux).
pub fn atomic_replace_binary(extracted_bin: &Path, target_exe: &Path) -> Result<()> {
    verify_elf_binary(extracted_bin)?;

    let fname = target_exe
        .file_name()
        .context("chemin d'exécutable cible invalide")?
        .to_string_lossy();
    let staged = target_exe.with_file_name(format!(".{}.new.{}", fname, std::process::id()));

    std::fs::copy(extracted_bin, &staged).with_context(|| {
        format!(
            "écriture de {} impossible (permissions insuffisantes sur le dossier ?)",
            staged.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)) {
            let _ = std::fs::remove_file(&staged);
            return Err(e).context("application des permissions 0755 sur le nouveau binaire");
        }
    }

    if let Ok(f) = std::fs::File::open(&staged) {
        let _ = f.sync_all();
    }

    if let Err(e) = std::fs::rename(&staged, target_exe) {
        let _ = std::fs::remove_file(&staged);
        return Err(e).with_context(|| {
            format!(
                "remplacement atomique de {} impossible",
                target_exe.display()
            )
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ar_data_tar_extraction_and_atomic_replace() {
        let tmp = TempUpdateDir::create().expect("temp dir");
        fn ar_member(name: &str, payload: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(format!("{:<16}", format!("{name}/")).as_bytes());
            out.extend_from_slice(format!("{:<12}", "1798329600").as_bytes());
            out.extend_from_slice(b"0     0     100644  ");
            out.extend_from_slice(format!("{:<10}", payload.len()).as_bytes());
            out.extend_from_slice(b"`\n");
            out.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                out.push(b'\n');
            }
            out
        }

        let mut deb_bytes = b"!<arch>\n".to_vec();
        deb_bytes.extend_from_slice(&ar_member("debian-binary", b"2.0\n"));
        deb_bytes.extend_from_slice(&ar_member("control.tar.xz", b"ctrl-odd!"));
        let fake_tar_payload = b"TAR_DATA_PAYLOAD_OK";
        deb_bytes.extend_from_slice(&ar_member("data.tar.xz", fake_tar_payload));

        let deb_file = tmp.path.join("test.deb");
        std::fs::write(&deb_file, &deb_bytes).unwrap();

        let extracted_tar = extract_data_tar_from_deb(&deb_file, &tmp.path).unwrap();
        assert_eq!(
            extracted_tar.file_name().unwrap().to_str(),
            Some("data.tar.xz")
        );
        assert_eq!(std::fs::read(&extracted_tar).unwrap(), fake_tar_payload);

        let mut fake_elf = b"\x7fELF".to_vec();
        fake_elf.resize(2048, 0x90);
        let src_bin = tmp.path.join("src_bin");
        let dst_bin = tmp.path.join("copy_launcher");
        std::fs::write(&src_bin, &fake_elf).unwrap();
        std::fs::write(&dst_bin, b"old-binary").unwrap();

        atomic_replace_binary(&src_bin, &dst_bin).unwrap();
        assert_eq!(std::fs::read(&dst_bin).unwrap(), fake_elf);

        // Permissions strictes 0700 sur le dossier temporaire
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&tmp.path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        // Rejet des faux binaires (HTML / trop courts)
        let bad_html = tmp.path.join("html_err");
        std::fs::write(&bad_html, vec![b'<'; 2048]).unwrap();
        assert!(verify_elf_binary(&bad_html).is_err());

        let too_short = tmp.path.join("short_elf");
        std::fs::write(&too_short, b"\x7fELF").unwrap();
        assert!(verify_elf_binary(&too_short).is_err());

        // Extraction complète d'un vrai paquet .deb contenant ./usr/bin/copy_launcher
        if crate::deps::have("tar") {
            let pkg_stage = tmp.path.join("pkg_stage");
            std::fs::create_dir_all(pkg_stage.join("usr/bin")).unwrap();
            std::fs::write(pkg_stage.join("usr/bin/copy_launcher"), &fake_elf).unwrap();
            let real_tar = tmp.path.join("real_data.tar");
            let st = Command::new("tar")
                .arg("-cf")
                .arg(&real_tar)
                .arg("-C")
                .arg(&pkg_stage)
                .arg("./usr/bin/copy_launcher")
                .status()
                .unwrap();
            assert!(st.success());
            let tar_bytes = std::fs::read(&real_tar).unwrap();

            let mut full_deb = b"!<arch>\n".to_vec();
            full_deb.extend_from_slice(&ar_member("debian-binary", b"2.0\n"));
            full_deb.extend_from_slice(&ar_member("data.tar", &tar_bytes));
            let full_deb_path = tmp.path.join("full_pkg.deb");
            std::fs::write(&full_deb_path, &full_deb).unwrap();

            let unpack_dir = tmp.path.join("unpacked_deb");
            std::fs::create_dir_all(&unpack_dir).unwrap();
            let bin = extract_binary_payload(&full_deb_path, &unpack_dir).unwrap();
            verify_elf_binary(&bin).unwrap();
            assert_eq!(std::fs::read(&bin).unwrap(), fake_elf);
        }
    }
}
