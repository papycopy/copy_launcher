// ============================================================================
// wemod/download.rs — transferts HTTP (curl), extraction Squirrel (.nupkg),
//   correctif DirectWrite (DWriteCore.dll) et copie récursive.
// ============================================================================

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::install::WemodInstallEvent;

const RELEASES_URL: &str = "https://api.wemod.com/client/channels/stable/RELEASES";
const DWRITECORE_URL: &str = "https://api.nuget.org/v3-flatcontainer/microsoft.windowsappsdk.dwrite/2.1.0/microsoft.windowsappsdk.dwrite.2.1.0.nupkg";
const DWRITECORE_MEMBER: &str = "runtimes-framework/win-x64/native/DWriteCore.dll";

pub(super) fn emit_progress(
    tx: &Sender<WemodInstallEvent>,
    stage: impl Into<String>,
    fraction: Option<f64>,
    detail: impl Into<String>,
) {
    let _ = tx.send(WemodInstallEvent::Progress {
        stage: stage.into(),
        fraction,
        detail: detail.into(),
    });
}

/// Attend la fin d'un processus enfant par paliers de `100 ms`, invoque `on_tick`
/// à chaque itération et tue proprement le processus si `cancel` passe à `true`.
fn wait_child_cancellable(
    child: &mut Child,
    cancel: Option<&AtomicBool>,
    mut on_tick: impl FnMut(f64),
) -> Result<Option<ExitStatus>> {
    let t0 = Instant::now();
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        on_tick(t0.elapsed().as_secs_f64());
        match child
            .try_wait()
            .context("erreur de suivi du sous-processus")?
        {
            Some(status) => return Ok(Some(status)),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

pub(super) fn curl_text(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args([
            "-sL",
            "--fail",
            "--connect-timeout",
            "15",
            "--max-time",
            "60",
            url,
        ])
        .output()
        .context("curl (métadonnées WeMod)")?;
    if !out.status.success() {
        anyhow::bail!("curl a échoué sur {}", url);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(super) fn curl_to(url: &str, dest: &Path) -> Result<()> {
    let out = Command::new("curl")
        .args([
            "-sL",
            "--fail",
            "--connect-timeout",
            "15",
            "--max-time",
            "900",
            "-o",
        ])
        .arg(dest)
        .arg(url)
        .output()
        .context("curl (téléchargement)")?;
    if !out.status.success() {
        anyhow::bail!(
            "curl a échoué sur {} : {}",
            url,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Extrait `(url, taille_en_octets, sha1_attendu)` depuis le manifeste Squirrel
/// `RELEASES` (`<sha1> <url> <taille>`). Privilégie un paquet `-full.nupkg`.
pub(super) fn parse_releases_entry(rel: &str) -> Option<(String, Option<u64>, Option<String>)> {
    let mut fallback: Option<(String, Option<u64>, Option<String>)> = None;
    for raw_line in rel.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(url_idx) = tokens.iter().position(|t| t.starts_with("http")) else {
            continue;
        };
        let sha1 = (url_idx > 0).then(|| tokens[url_idx - 1]).and_then(|h| {
            (h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| h.to_ascii_lowercase())
        });
        let url = tokens[url_idx].to_string();
        let size = tokens
            .iter()
            .skip(url_idx + 1)
            .find_map(|t| t.parse::<u64>().ok());
        if url.contains("-full.nupkg") {
            return Some((url, size, sha1));
        }
        if fallback.is_none() {
            fallback = Some((url, size, sha1));
        }
    }
    fallback
}

fn curl_to_with_progress(
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    tx: &Sender<WemodInstallEvent>,
    cancel: &AtomicBool,
) -> Result<()> {
    let _ = std::fs::remove_file(dest);
    let mut child = Command::new("curl")
        .args([
            "-fL",
            "-sS",
            "--connect-timeout",
            "15",
            "--max-time",
            "900",
            "-o",
        ])
        .arg(dest)
        .arg(url)
        .stderr(Stdio::piped())
        .spawn()
        .context("impossible de lancer curl pour télécharger WeMod")?;

    let status_opt = wait_child_cancellable(&mut child, Some(cancel), |_| {
        let downloaded = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        match expected_size.filter(|&tot| tot > 0) {
            Some(total) => {
                let raw = (downloaded as f64 / total as f64).clamp(0.0, 1.0);
                emit_progress(
                    tx,
                    "Téléchargement de l'archive WeMod…",
                    Some(0.02 + raw * 0.80),
                    format!(
                        "{:.1} Mo / {:.1} Mo",
                        downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0
                    ),
                );
            }
            None => emit_progress(
                tx,
                "Téléchargement de l'archive WeMod…",
                None,
                format!("{:.1} Mo téléchargés", downloaded as f64 / 1_048_576.0),
            ),
        }
    })?;

    let Some(status) = status_opt else {
        let _ = std::fs::remove_file(dest);
        anyhow::bail!("Installation annulée.");
    };
    if !status.success() {
        let mut err = String::new();
        if let Some(mut se) = child.stderr.take() {
            let _ = se.read_to_string(&mut err);
        }
        let _ = std::fs::remove_file(dest);
        let detail = err.trim();
        if detail.is_empty() {
            anyhow::bail!("curl a échoué sur {} ({})", url, status);
        }
        anyhow::bail!("curl a échoué sur {} : {}", url, detail);
    }
    Ok(())
}

/// Télécharge la dernière release officielle et extrait `lib/netXX/*` vers `wemod_bin/`.
pub(super) fn download_latest(
    dir: &Path,
    tx: &Sender<WemodInstallEvent>,
    cancel: &AtomicBool,
) -> Result<()> {
    emit_progress(
        tx,
        "Récupération des informations de version WeMod…",
        Some(0.02),
        "Connexion à api.wemod.com…",
    );
    let rel = curl_text(RELEASES_URL)?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!("Installation annulée.");
    }
    let (url, expected_size, expected_sha1) =
        parse_releases_entry(&rel).context("URL de téléchargement WeMod introuvable (RELEASES)")?;
    let nupkg = dir.join("WeMod.nupkg");
    curl_to_with_progress(&url, &nupkg, expected_size, tx, cancel)?;

    if let Some(exp_hash) = expected_sha1 {
        emit_progress(
            tx,
            "Vérification de l'intégrité cryptographique SHA-1…",
            Some(0.82),
            "Contrôle de l'archive WeMod téléchargée…",
        );
        let actual_hash = crate::crypto::sha1_file(&nupkg)?;
        if !actual_hash.eq_ignore_ascii_case(&exp_hash) {
            let _ = std::fs::remove_file(&nupkg);
            anyhow::bail!(
                "échec du contrôle SHA-1 de WeMod (attendu : {}, obtenu : {})",
                exp_hash,
                actual_hash
            );
        }
    }

    let tmp = dir.join(".extract");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;

    let mut unzip_child = Command::new("unzip")
        .args(["-q", "-o"])
        .arg(&nupkg)
        .arg("lib/*")
        .arg("-d")
        .arg(&tmp)
        .spawn()
        .context("unzip (WeMod)")?;

    let st_opt = wait_child_cancellable(&mut unzip_child, Some(cancel), |elapsed| {
        let frac = 0.83 + (1.0 - (-elapsed / 3.5).exp()) * 0.10;
        emit_progress(
            tx,
            "Extraction des fichiers de WeMod…",
            Some(frac),
            format!("Décompression de l'archive en cours ({elapsed:.1} s)…"),
        );
    })?;

    match st_opt {
        None => {
            let _ = std::fs::remove_dir_all(&tmp);
            let _ = std::fs::remove_file(&nupkg);
            anyhow::bail!("Installation annulée.");
        }
        Some(st) if !st.success() => {
            let _ = std::fs::remove_dir_all(&tmp);
            let _ = std::fs::remove_file(&nupkg);
            anyhow::bail!("unzip a échoué sur {}", nupkg.display());
        }
        Some(_) => {}
    }

    let sub = std::fs::read_dir(tmp.join("lib"))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_dir())
        .context("structure inattendue du paquet WeMod (lib/)")?;
    let bin = dir.join("wemod_bin");
    let _ = std::fs::remove_dir_all(&bin);
    std::fs::rename(&sub, &bin).context("déplacement de wemod_bin")?;
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::remove_file(&nupkg);
    Ok(())
}

/// Place `DWriteCore.dll` à côté de `WeMod.exe` pour éviter le crash DirectWrite de Wine.
pub(super) fn ensure_dwritecore(
    bin: &Path,
    tx: Option<&Sender<WemodInstallEvent>>,
    cancel: Option<&AtomicBool>,
) {
    let target = bin.join("DWriteCore.dll");
    if target.is_file() {
        return;
    }
    let _ = std::fs::create_dir_all(bin);
    let tmp = bin.join(format!(".dwritecore_{}.nupkg.tmp", std::process::id()));
    let Ok(mut child) = Command::new("curl")
        .args([
            "-sL",
            "--fail",
            "--connect-timeout",
            "8",
            "--max-time",
            "30",
            "-o",
        ])
        .arg(&tmp)
        .arg(DWRITECORE_URL)
        .spawn()
    else {
        let _ = std::fs::remove_file(&tmp);
        return;
    };

    let ok = wait_child_cancellable(&mut child, cancel, |elapsed| {
        if let Some(t) = tx {
            let frac = 0.94 + (1.0 - (-elapsed / 2.0).exp()) * 0.05;
            emit_progress(
                t,
                "Installation du composant graphique DWriteCore.dll…",
                Some(frac),
                "Correctif de rendu DirectWrite pour Wine / Proton",
            );
        }
    })
    .ok()
    .flatten()
    .is_some_and(|st| st.success());

    if ok
        && let Ok(out) = Command::new("unzip")
            .arg("-p")
            .arg(&tmp)
            .arg(DWRITECORE_MEMBER)
            .output()
        && out.status.success()
        && !out.stdout.is_empty()
    {
        let _ = std::fs::write(&target, &out.stdout);
    }
    let _ = std::fs::remove_file(&tmp);
}

/// Copie récursive tolérante aux fichiers verrouillés/illisibles.
pub(super) fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)
        .with_context(|| format!("lecture de {}", src.display()))?
        .flatten()
    {
        let from = e.path();
        let to = dst.join(e.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            let _ = std::fs::copy(&from, &to);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_releases_entry;

    #[test]
    fn parses_releases_with_bom_sha1_and_prefers_full_nupkg() {
        let sample = "\u{feff}0123456789abcdef0123456789abcdef01234567 https://storage-cdn.wemod.com/app/releases/stable/Wand-12.81.0-delta.nupkg 14200000\n\
                      F7084FAABBCCDDEEFF00112233445566778899AA https://storage-cdn.wemod.com/app/releases/stable/Wand-12.82.0-full.nupkg 273225028\n";
        let (url, size, sha1) = parse_releases_entry(sample).expect("entry");
        assert_eq!(
            url,
            "https://storage-cdn.wemod.com/app/releases/stable/Wand-12.82.0-full.nupkg"
        );
        assert_eq!(size, Some(273_225_028));
        assert_eq!(
            sha1.as_deref(),
            Some("f7084faabbccddeeff00112233445566778899aa")
        );
    }
}
