// ============================================================================
// update/installer.rs — téléchargement suivi, vérification cryptographique
//   SHA-256 obligatoire, installation Polkit sans shell et relance propre.
// ============================================================================

use anyhow::{Context, Result};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::{
    InstallMode, ReleaseAsset, TempUpdateDir, Update, UpdateEvent, atomic_replace_binary,
    extract_binary_payload, resolve_current_exe, select_asset,
};
use crate::crypto::sha256_file;

fn format_progress_sizes(done: u64, total: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if total > 0 {
        let pct = ((done as f64 / total as f64).clamp(0.0, 1.0) * 100.0).round() as u64;
        if total >= 100 * 1024 {
            format!(
                "{:.1} Mo / {:.1} Mo ({} %)",
                done as f64 / MIB,
                total as f64 / MIB,
                pct
            )
        } else {
            format!(
                "{:.1} Ko / {:.1} Ko ({} %)",
                done as f64 / KIB,
                total as f64 / KIB,
                pct
            )
        }
    } else if done >= 100 * 1024 {
        format!("{:.1} Mo téléchargés…", done as f64 / MIB)
    } else {
        format!("{:.0} Ko téléchargés…", done as f64 / KIB)
    }
}

fn download_asset(asset: &ReleaseAsset, dest: &Path, tx: &Sender<UpdateEvent>) -> Result<()> {
    let dest_str = dest.to_str().context("chemin temporaire non UTF-8")?;

    let _ = tx.send(UpdateEvent::Progress {
        stage: format!("Téléchargement de {}…", asset.name),
        fraction: if asset.size > 0 { Some(0.0) } else { None },
        detail: format_progress_sizes(0, asset.size),
    });

    let mut child = Command::new("curl")
        .args([
            "-fL",
            "-sS",
            "--connect-timeout",
            "15",
            "-A",
            "copy_launcher",
            "-o",
            dest_str,
            &asset.browser_download_url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("impossible de lancer curl pour le téléchargement")?;

    loop {
        match child.try_wait().context("attente de curl")? {
            None => {
                let done = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
                let fraction = if asset.size > 0 {
                    Some((done as f64 / asset.size as f64).clamp(0.0, 1.0))
                } else {
                    None
                };
                let _ = tx.send(UpdateEvent::Progress {
                    stage: format!("Téléchargement de {}…", asset.name),
                    fraction,
                    detail: format_progress_sizes(done, asset.size),
                });
                std::thread::sleep(Duration::from_millis(100));
            }
            Some(status) => {
                if !status.success() {
                    let mut err_buf = String::new();
                    if let Some(mut se) = child.stderr.take() {
                        let _ = se.read_to_string(&mut err_buf);
                    }
                    let detail = err_buf.trim();
                    if detail.is_empty() {
                        anyhow::bail!(
                            "le téléchargement a échoué (curl code {})",
                            status.code().unwrap_or(-1)
                        );
                    } else {
                        anyhow::bail!(
                            "le téléchargement a échoué (code {}) : {}",
                            status.code().unwrap_or(-1),
                            detail
                        );
                    }
                }
                break;
            }
        }
    }

    let final_size = std::fs::metadata(dest)
        .context("fichier téléchargé introuvable")?
        .len();
    if final_size == 0 {
        anyhow::bail!("le fichier téléchargé est vide");
    }
    let total = if asset.size > 0 {
        asset.size.max(final_size)
    } else {
        final_size
    };
    let _ = tx.send(UpdateEvent::Progress {
        stage: "Téléchargement terminé".to_string(),
        fraction: Some(1.0),
        detail: format_progress_sizes(total, total),
    });
    Ok(())
}

/// Extrait l'empreinte SHA-256 attendue pour `asset_name` depuis le contenu d'un
/// fichier `SHA256SUMS` standard (`<64-hex>  <nom>` ou `<64-hex> *<nom>`).
pub fn parse_sha256sums_for(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut parts = l.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let rest = l[hash.len()..].trim().trim_start_matches('*').trim();
        let fname = Path::new(rest)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(rest);
        if fname == asset_name {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn resolve_expected_sha256(update: &Update, asset: &ReleaseAsset) -> Result<Option<String>> {
    if let Some(d) = asset.digest.as_deref()
        && let Some(hex) = d.trim().strip_prefix("sha256:")
    {
        let hex = hex.trim();
        if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(Some(hex.to_ascii_lowercase()));
        }
    }
    let sums_asset = update.assets.iter().find(|a| {
        let low = a.name.to_ascii_lowercase();
        low == "sha256sums"
            || low == "sha256sums.txt"
            || a.name
                .eq_ignore_ascii_case(&format!("{}.sha256", asset.name))
    });
    let Some(sums) = sums_asset else {
        return Ok(None);
    };
    let out = Command::new("curl")
        .args([
            "-fL",
            "-sS",
            "--max-time",
            "15",
            "-A",
            "copy_launcher",
            &sums.browser_download_url,
        ])
        .output()
        .context("téléchargement de SHA256SUMS")?;
    if !out.status.success() {
        anyhow::bail!(
            "impossible de récupérer {} pour vérifier l'intégrité du paquet",
            sums.name
        );
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let trimmed = txt.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Some(trimmed.to_ascii_lowercase()));
    }
    match parse_sha256sums_for(&txt, &asset.name) {
        Some(h) => Ok(Some(h)),
        None => anyhow::bail!(
            "aucune entrée pour « {} » trouvée dans {}",
            asset.name,
            sums.name
        ),
    }
}

/// Vérifie les magic bytes du format de paquet ET exige une empreinte SHA-256
/// valide (via `asset.digest` GitHub Releases ou `SHA256SUMS`) avant toute
/// installation système ou remplacement d'exécutable.
pub fn verify_package_integrity(
    update: &Update,
    asset: &ReleaseAsset,
    pkg_path: &Path,
    tx: &Sender<UpdateEvent>,
) -> Result<()> {
    let mut head = [0u8; 8];
    let n = std::fs::File::open(pkg_path)
        .and_then(|mut f| f.read(&mut head))
        .context("lecture de l'en-tête du paquet téléchargé")?;
    let low = asset.name.to_ascii_lowercase();
    let magic_ok = if low.ends_with(".deb") {
        n >= 8 && &head == b"!<arch>\n"
    } else if low.ends_with(".rpm") {
        n >= 4 && head[..4] == [0xed, 0xab, 0xee, 0xdb]
    } else if low.ends_with(".eopkg") || low.ends_with(".zip") {
        n >= 4 && &head[..4] == b"PK\x03\x04"
    } else if low.ends_with(".tar.gz") || low.ends_with(".tgz") {
        n >= 2 && head[..2] == [0x1f, 0x8b]
    } else if low.ends_with(".tar.xz") {
        n >= 6 && &head[..6] == b"\xfd7zXZ\x00"
    } else if low.ends_with(".tar.zst") {
        n >= 4 && head[..4] == [0x28, 0xb5, 0x2f, 0xfd]
    } else {
        n >= 4 && &head[..4] == b"\x7fELF"
    };
    if !magic_ok {
        anyhow::bail!(
            "le fichier téléchargé ({}) ne correspond pas au format binaire attendu",
            asset.name
        );
    }

    let expected = resolve_expected_sha256(update, asset)?.ok_or_else(|| {
        anyhow::anyhow!(
            "installation refusée : aucune empreinte cryptographique SHA-256 publiée pour « {} »",
            asset.name
        )
    })?;

    let _ = tx.send(UpdateEvent::Progress {
        stage: "Vérification de l'intégrité SHA-256…".to_string(),
        fraction: Some(1.0),
        detail: format!("Contrôle SHA-256 de {}…", asset.name),
    });
    let actual = sha256_file(pkg_path)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        anyhow::bail!(
            "échec du contrôle d'intégrité SHA-256 pour {} (attendu : {}, obtenu : {}) — installation annulée",
            asset.name,
            expected,
            actual
        );
    }
    Ok(())
}

fn run_privileged_install(prog: &str, args: &[&str]) -> Result<()> {
    if !crate::deps::have("pkexec") {
        anyhow::bail!(
            "pkexec (Polkit) est introuvable — utilisez les commandes manuelles ci-dessous dans un terminal."
        );
    }

    let out = Command::new("pkexec")
        .arg(prog)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("lancement de pkexec {prog}"))?;

    if out.status.success() {
        return Ok(());
    }

    let code = out.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();

    if code == 126
        || code == 127
        || stderr.contains("dismissed")
        || stderr.contains("Not authorized")
    {
        anyhow::bail!("authentification Polkit annulée — aucune modification n'a été appliquée.");
    }

    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!("code de sortie {code}")
    };
    let last_lines: Vec<&str> = detail.lines().rev().take(4).collect();
    let summary = last_lines.into_iter().rev().collect::<Vec<_>>().join(" — ");
    anyhow::bail!("échec de l'installation via {prog} (code {code}) : {summary}")
}

fn perform_update_inner(
    update: &Update,
    mode: &InstallMode,
    tx: &Sender<UpdateEvent>,
) -> Result<String> {
    let tmp = TempUpdateDir::create()?;
    let asset = select_asset(update, mode);
    let safe_asset_name = Path::new(&asset.name)
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "package.bin".into());
    let pkg_path = tmp.path.join(safe_asset_name);

    download_asset(&asset, &pkg_path, tx)?;
    verify_package_integrity(update, &asset, &pkg_path, tx)?;

    let pkg_str = pkg_path
        .to_str()
        .context("chemin du paquet téléchargé non UTF-8")?;

    match mode {
        InstallMode::SystemDeb => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Installation du paquet .deb (authentification Polkit)…".to_string(),
                fraction: None,
                detail: "En attente de validation…".to_string(),
            });
            if crate::deps::have("apt-get") {
                run_privileged_install(
                    "apt-get",
                    &[
                        "install",
                        "-y",
                        "--reinstall",
                        "--allow-downgrades",
                        "-o",
                        "APT::Sandbox::User=root",
                        pkg_str,
                    ],
                )?;
            } else {
                run_privileged_install("dpkg", &["-i", pkg_str])?;
            }
            Ok(format!(
                "Copy Launcher v{} installé avec succès (.deb).",
                update.latest
            ))
        }
        InstallMode::SystemRpm => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Installation du paquet .rpm (authentification Polkit)…".to_string(),
                fraction: None,
                detail: "En attente de validation…".to_string(),
            });
            if crate::deps::have("dnf") {
                run_privileged_install("dnf", &["install", "-y", pkg_str])?;
            } else if crate::deps::have("zypper") {
                run_privileged_install(
                    "zypper",
                    &[
                        "--non-interactive",
                        "install",
                        "--oldpackage",
                        "--allow-unsigned-rpm",
                        pkg_str,
                    ],
                )?;
            } else {
                run_privileged_install("rpm", &["-Uvh", "--oldpackage", "--replacepkgs", pkg_str])?;
            }
            Ok(format!(
                "Copy Launcher v{} installé avec succès (.rpm).",
                update.latest
            ))
        }
        InstallMode::SystemEopkg => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Installation du paquet .eopkg (authentification Polkit)…".to_string(),
                fraction: None,
                detail: "En attente de validation…".to_string(),
            });
            run_privileged_install("eopkg", &["-y", "install", pkg_str])?;
            Ok(format!(
                "Copy Launcher v{} installé avec succès (.eopkg).",
                update.latest
            ))
        }
        InstallMode::SystemPacman => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Installation du paquet Arch/CachyOS (authentification Polkit)…".to_string(),
                fraction: None,
                detail: "En attente de validation…".to_string(),
            });
            run_privileged_install("pacman", &["-U", "--noconfirm", pkg_str])?;
            Ok(format!(
                "Copy Launcher v{} installé avec succès (pacman).",
                update.latest
            ))
        }
        InstallMode::LocalBinary(exe_path) => {
            let _ = tx.send(UpdateEvent::Progress {
                stage: "Extraction et remplacement du binaire local…".to_string(),
                fraction: None,
                detail: "Extraction de copy_launcher…".to_string(),
            });
            let extract_dir = tmp.path.join("extracted");
            std::fs::create_dir_all(&extract_dir).context("création du dossier d'extraction")?;
            let bin = extract_binary_payload(&pkg_path, &extract_dir)?;

            let _ = tx.send(UpdateEvent::Progress {
                stage: "Remplacement atomique de l'exécutable…".to_string(),
                fraction: None,
                detail: exe_path.display().to_string(),
            });
            atomic_replace_binary(&bin, exe_path)?;
            Ok(format!(
                "Binaire mis à jour vers Copy Launcher v{} ({}).",
                update.latest,
                exe_path.display()
            ))
        }
    }
}

/// Télécharge et installe `update` selon `mode`, en émettant la progression et
/// le résultat final sur `tx`. Conçu pour s'exécuter dans un thread dédié.
pub fn perform_update(update: &Update, mode: &InstallMode, tx: Sender<UpdateEvent>) {
    let outcome = perform_update_inner(update, mode, &tx).map_err(|e| format!("{e:#}"));
    let _ = tx.send(UpdateEvent::Finished(outcome));
}

/// Prépare la relance automatique du programme mis à jour : un sous-processus
/// attend la terminaison complète du PID courant puis exécute le nouveau binaire.
pub fn spawn_relaunch() -> std::result::Result<(), String> {
    let exe = resolve_current_exe().map_err(|e| format!("binaire introuvable : {e:#}"))?;
    let pid = std::process::id();
    let quoted = format!("'{}'", exe.to_string_lossy().replace('\'', "'\\''"));
    let script = format!("while kill -0 {pid} 2>/dev/null; do sleep 0.1; done; exec {quoted}");
    Command::new("sh")
        .arg("-c")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("relance automatique impossible : {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::sha256_bytes;
    use std::path::PathBuf;

    #[test]
    fn test_perform_update_end_to_end_over_local_http() {
        use std::io::Write;
        use std::net::TcpListener;

        let tmp = TempUpdateDir::create().unwrap();
        let target_bin = tmp.path.join("copy_launcher_local");
        std::fs::write(&target_bin, b"old-v1").unwrap();

        let mut new_elf = b"\x7fELF".to_vec();
        new_elf.resize(4096, 0xCC);
        let payload = new_elf.clone();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(&payload);
                let _ = stream.flush();
            }
        });

        let asset_url = format!("http://127.0.0.1:{port}/copy_launcher-9.9.9-x86_64");
        let upd = Update {
            current: "1.2.0".to_string(),
            latest: "9.9.9".to_string(),
            url: "https://example.invalid/release".to_string(),
            notes: "Test E2E".to_string(),
            published_at: None,
            prerelease: false,
            assets: vec![ReleaseAsset {
                name: "copy_launcher-9.9.9-x86_64".to_string(),
                browser_download_url: asset_url,
                size: new_elf.len() as u64,
                digest: Some(format!("sha256:{}", sha256_bytes(&new_elf))),
            }],
        };
        let (tx, rx) = std::sync::mpsc::channel();
        perform_update(&upd, &InstallMode::LocalBinary(target_bin.clone()), tx);
        let _ = srv.join();

        let events: Vec<UpdateEvent> = rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, UpdateEvent::Finished(Ok(_))))
        );
        assert_eq!(std::fs::read(&target_bin).unwrap(), new_elf);
    }

    #[test]
    fn test_sha256_mismatch_and_missing_digest_rejection() {
        let sums = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  other.rpm\n\
                    ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad *copy_launcher_1.2.0-1_amd64.deb\n";
        assert_eq!(
            parse_sha256sums_for(sums, "copy_launcher_1.2.0-1_amd64.deb").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );

        let tmp = TempUpdateDir::create().unwrap();
        let pkg = tmp.path.join("copy_launcher-9.9.9-x86_64");
        let mut elf = b"\x7fELF".to_vec();
        elf.resize(2048, 0xAA);
        std::fs::write(&pkg, &elf).unwrap();

        let bad_asset = ReleaseAsset {
            name: "copy_launcher-9.9.9-x86_64".into(),
            browser_download_url: "https://example.invalid/bin".into(),
            size: elf.len() as u64,
            digest: Some(
                "sha256:0000000000000000000000000000000000000000000000000000000000000000".into(),
            ),
        };
        let upd = Update {
            current: "1.2.0".into(),
            latest: "9.9.9".into(),
            url: String::new(),
            notes: String::new(),
            published_at: None,
            prerelease: false,
            assets: vec![bad_asset.clone()],
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let err = verify_package_integrity(&upd, &bad_asset, &pkg, &tx).unwrap_err();
        assert!(err.to_string().contains("SHA-256"));

        let unsigned_asset = ReleaseAsset {
            digest: None,
            ..bad_asset
        };
        let upd_no_hash = Update {
            assets: vec![unsigned_asset.clone()],
            ..upd
        };
        let err_missing =
            verify_package_integrity(&upd_no_hash, &unsigned_asset, &pkg, &tx).unwrap_err();
        assert!(err_missing.to_string().contains("SHA-256"));
        let _ = PathBuf::new();
    }
}
