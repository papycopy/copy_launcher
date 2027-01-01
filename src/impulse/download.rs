// ============================================================================
// impulse/download.rs — API GitHub Releases de tweak-for-me/impulse, téléchargement
//   de Impulse.zip avec progression/annulation, vérification SHA-256 obligatoire
//   et extraction atomique de Impulse.exe.
// ============================================================================

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::install::ImpulseInstallEvent;

pub(super) const RELEASE_API_URL: &str =
    "https://api.github.com/repos/tweak-for-me/impulse/releases/latest";
pub(super) const ASSET_NAME: &str = "Impulse.zip";
pub(super) const EXE_NAME: &str = "Impulse.exe";
const MIN_EXE_BYTES: u64 = 10 * 1024 * 1024;

/// Informations extraites de la dernière release GitHub d'Impulse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReleaseAsset {
    pub tag: String,
    pub url: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

pub(super) fn emit_progress(
    tx: &Sender<ImpulseInstallEvent>,
    stage: impl Into<String>,
    fraction: Option<f64>,
    detail: impl Into<String>,
) {
    let _ = tx.send(ImpulseInstallEvent::Progress {
        stage: stage.into(),
        fraction,
        detail: detail.into(),
    });
}

/// Télécharge une URL texte (API GitHub, RELEASES…) avec `curl`.
pub(super) fn curl_text(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args([
            "-sL",
            "--fail",
            "--connect-timeout",
            "15",
            "--max-time",
            "60",
            "-H",
            "Accept: application/vnd.github+json",
            url,
        ])
        .output()
        .context("curl (métadonnées Impulse)")?;
    if !out.status.success() {
        anyhow::bail!("curl a échoué sur {}", url);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Extrait l'URL, la taille et l'empreinte SHA-256 de l'asset `Impulse.zip`
/// depuis la réponse JSON de l'API GitHub Releases.
pub(super) fn parse_release_json(json: &str) -> Result<ReleaseAsset> {
    let v: serde_json::Value =
        serde_json::from_str(json).context("réponse JSON de l'API GitHub invalide")?;
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .unwrap_or_default()
        .to_string();
    let assets = v
        .get("assets")
        .and_then(|a| a.as_array())
        .context("champ assets absent de la release Impulse")?;
    let asset = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(ASSET_NAME))
        .with_context(|| format!("asset {ASSET_NAME} introuvable dans la release Impulse"))?;
    let url = asset
        .get("browser_download_url")
        .and_then(|u| u.as_str())
        .context("URL de téléchargement Impulse introuvable")?
        .to_string();
    let size = asset.get("size").and_then(|s| s.as_u64());
    let sha256 = asset
        .get("digest")
        .and_then(|d| d.as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|h| h.to_ascii_lowercase());
    Ok(ReleaseAsset {
        tag,
        url,
        size,
        sha256,
    })
}

/// Attend la fin d'un processus enfant par paliers de 100 ms, invoque `on_tick`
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

fn curl_to_with_progress(
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    tx: &Sender<ImpulseInstallEvent>,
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
        .context("impossible de lancer curl pour télécharger Impulse")?;

    let status_opt = wait_child_cancellable(&mut child, Some(cancel), |_| {
        let downloaded = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        match expected_size.filter(|&tot| tot > 0) {
            Some(total) => {
                let raw = (downloaded as f64 / total as f64).clamp(0.0, 1.0);
                emit_progress(
                    tx,
                    "Téléchargement de l'archive Impulse…",
                    Some(0.05 + raw * 0.75),
                    format!(
                        "{:.1} Mo / {:.1} Mo",
                        downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0
                    ),
                );
            }
            None => emit_progress(
                tx,
                "Téléchargement de l'archive Impulse…",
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

fn is_valid_impulse_pe(path: &Path) -> bool {
    let Ok(md) = std::fs::metadata(path) else {
        return false;
    };
    if !md.is_file() || md.len() < MIN_EXE_BYTES {
        return false;
    }
    let mut head = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"MZ"
}

/// Interroge la dernière release GitHub d'Impulse (tag + asset `Impulse.zip`)
/// sans rien télécharger.
pub(super) fn fetch_latest_release() -> Result<ReleaseAsset> {
    let json = curl_text(RELEASE_API_URL)?;
    parse_release_json(&json)
}

/// Interroge la dernière release, télécharge `Impulse.zip`, vérifie son empreinte
/// SHA-256, puis extrait `Impulse.exe` atomiquement dans `dir/` et écrit le
/// marqueur `.version` (tag GitHub) à côté.
pub(super) fn download_latest(
    dir: &Path,
    tx: &Sender<ImpulseInstallEvent>,
    cancel: &AtomicBool,
) -> Result<()> {
    emit_progress(
        tx,
        "Récupération des informations de version Impulse…",
        Some(0.02),
        "Connexion à l'API GitHub (tweak-for-me/impulse)…",
    );
    let json = curl_text(RELEASE_API_URL)?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!("Installation annulée.");
    }
    let asset = parse_release_json(&json)?;
    let label = if asset.tag.is_empty() {
        "dernière version".to_string()
    } else {
        format!("version {}", asset.tag.trim_start_matches('v'))
    };
    emit_progress(
        tx,
        format!("Téléchargement d'Impulse ({label})…"),
        Some(0.04),
        format!("Source : {}", asset.url),
    );

    let zip = dir.join(ASSET_NAME);
    curl_to_with_progress(&asset.url, &zip, asset.size, tx, cancel)?;

    let expected_sha = asset.sha256.as_deref().context(
        "empreinte SHA-256 absente de l'API GitHub pour Impulse.zip — installation refusée",
    )?;
    emit_progress(
        tx,
        "Vérification de l'intégrité cryptographique SHA-256…",
        Some(0.82),
        "Contrôle de l'archive Impulse téléchargée…",
    );
    let actual_sha = crate::crypto::sha256_file(&zip)?;
    if !actual_sha.eq_ignore_ascii_case(expected_sha) {
        let _ = std::fs::remove_file(&zip);
        anyhow::bail!(
            "échec du contrôle SHA-256 d'Impulse (attendu : {}, obtenu : {})",
            expected_sha,
            actual_sha
        );
    }

    emit_progress(
        tx,
        "Extraction de Impulse.exe…",
        Some(0.88),
        "Décompression de l'archive…",
    );
    let tmp_exe = dir.join(format!(".{EXE_NAME}.tmp.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp_exe);
    let out_file = std::fs::File::create(&tmp_exe).context("création du fichier Impulse.exe")?;
    let mut child = Command::new("unzip")
        .args(["-p"])
        .arg(&zip)
        .arg(EXE_NAME)
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::null())
        .spawn()
        .context("unzip (Impulse) — installe le paquet « unzip »")?;
    let st_opt = wait_child_cancellable(&mut child, Some(cancel), |elapsed| {
        let frac = 0.88 + (1.0 - (-elapsed / 2.5).exp()) * 0.10;
        emit_progress(
            tx,
            "Extraction de Impulse.exe…",
            Some(frac),
            format!("Décompression en cours ({elapsed:.1} s)…"),
        );
    })?;
    match st_opt {
        None => {
            let _ = std::fs::remove_file(&tmp_exe);
            let _ = std::fs::remove_file(&zip);
            anyhow::bail!("Installation annulée.");
        }
        Some(st) if !st.success() => {
            let _ = std::fs::remove_file(&tmp_exe);
            let _ = std::fs::remove_file(&zip);
            anyhow::bail!("unzip a échoué sur {}", zip.display());
        }
        Some(_) => {}
    }
    if !is_valid_impulse_pe(&tmp_exe) {
        let _ = std::fs::remove_file(&tmp_exe);
        let _ = std::fs::remove_file(&zip);
        anyhow::bail!("Impulse.exe extrait invalide ou tronqué");
    }
    let exe = dir.join(EXE_NAME);
    std::fs::rename(&tmp_exe, &exe).context("enregistrement atomique de Impulse.exe")?;
    let _ = std::fs::remove_file(&zip);
    if !asset.tag.is_empty() {
        let _ = std::fs::write(
            dir.join(crate::impulse::VERSION_MARKER),
            format!("{}\n", asset.tag),
        );
    }
    Ok(())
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
    use super::parse_release_json;

    #[test]
    fn parses_latest_release_asset_with_sha256_digest() {
        let sample = r#"{
            "tag_name": "v0.16.0",
            "assets": [
                {"name": "other.zip", "browser_download_url": "https://example.test/other.zip", "size": 1},
                {"name": "Impulse.zip", "browser_download_url": "https://github.com/tweak-for-me/impulse/releases/download/v0.16.0/Impulse.zip", "size": 25204579, "digest": "sha256:06AD1C8DD2B151A1FFCFCF3A11217D3E582E46F35B79FA4E6A4607BD89861EFB"}
            ]
        }"#;
        let asset = parse_release_json(sample).expect("asset Impulse.zip");
        assert_eq!(asset.tag, "v0.16.0");
        assert_eq!(
            asset.url,
            "https://github.com/tweak-for-me/impulse/releases/download/v0.16.0/Impulse.zip"
        );
        assert_eq!(asset.size, Some(25_204_579));
        assert_eq!(
            asset.sha256.as_deref(),
            Some("06ad1c8dd2b151a1ffcfcf3a11217d3e582e46f35b79fa4e6a4607bd89861efb")
        );
    }

    #[test]
    fn rejects_release_without_impulse_asset() {
        assert!(parse_release_json(r#"{"tag_name":"v1","assets":[]}"#).is_err());
        assert!(parse_release_json("not json").is_err());
    }
}
