// ============================================================================
// impulse/install.rs — installation asynchrone (progression + annulation) et
//   désinstallation propre d'Impulse.
// ============================================================================

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use anyhow::{Context, Result};

use super::download::{download_latest, emit_progress};
use super::prefix::remove_prefix_links;
use super::{impulse_exe, impulse_root, is_installed};
use crate::config::AppRoot;

/// Événement envoyé par `install_with_progress` vers l'interface GTK4.
#[derive(Debug, Clone)]
pub enum ImpulseInstallEvent {
    Progress {
        stage: String,
        fraction: Option<f64>,
        detail: String,
    },
    Finished(std::result::Result<std::path::PathBuf, String>),
}

/// Installe Impulse dans `<programme>/impulse/Impulse.exe` en émettant la
/// progression sur `tx` et en honorant toute demande d'annulation via `cancel`.
pub fn install_with_progress(
    root: &AppRoot,
    tx: Sender<ImpulseInstallEvent>,
    cancel: Arc<AtomicBool>,
) {
    let res = install_inner(root, &tx, &cancel).map_err(|e| format!("{e:#}"));
    let _ = tx.send(ImpulseInstallEvent::Finished(res));
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

fn install_inner(
    root: &AppRoot,
    tx: &Sender<ImpulseInstallEvent>,
    cancel: &AtomicBool,
) -> Result<std::path::PathBuf> {
    let dir = impulse_root(root);
    std::fs::create_dir_all(&dir).context("création du dossier impulse/")?;
    super::ensure_shared_dirs(root)?;

    if is_installed(root) {
        emit_progress(tx, "Impulse est déjà installé ✓", Some(1.0), "");
        return Ok(impulse_exe(root));
    }
    if is_cancelled(cancel) {
        anyhow::bail!("Installation annulée.");
    }

    download_latest(&dir, tx, cancel)?;
    if is_cancelled(cancel) {
        let _ = std::fs::remove_file(impulse_exe(root));
        anyhow::bail!("Installation annulée.");
    }
    emit_progress(tx, "Installation terminée ✓", Some(1.0), "");
    Ok(impulse_exe(root))
}

/// Met à jour Impulse vers la dernière release GitHub : retélécharge
/// `Impulse.zip`, vérifie son SHA-256 et remplace `Impulse.exe` atomiquement.
/// Si Impulse n'est pas installé, installe simplement la dernière version.
/// Les données partagées (`impulse_data/`) sont conservées.
pub fn update_with_progress(
    root: &AppRoot,
    tx: Sender<ImpulseInstallEvent>,
    cancel: Arc<AtomicBool>,
) {
    let res = update_inner(root, &tx, &cancel).map_err(|e| format!("{e:#}"));
    let _ = tx.send(ImpulseInstallEvent::Finished(res));
}

fn update_inner(
    root: &AppRoot,
    tx: &Sender<ImpulseInstallEvent>,
    cancel: &AtomicBool,
) -> Result<std::path::PathBuf> {
    let dir = impulse_root(root);
    std::fs::create_dir_all(&dir).context("création du dossier impulse/")?;
    super::ensure_shared_dirs(root)?;

    if is_cancelled(cancel) {
        anyhow::bail!("Mise à jour annulée.");
    }
    download_latest(&dir, tx, cancel)?;
    if is_cancelled(cancel) {
        anyhow::bail!("Mise à jour annulée.");
    }
    emit_progress(tx, "Mise à jour terminée ✓", Some(1.0), "");
    Ok(impulse_exe(root))
}

/// Désinstalle Impulse : arrête les processus Impulse des préfixes, retire les
/// liens AppData partagés, supprime `impulse/Impulse.exe` et les fichiers
/// temporaires. Les données partagées (`impulse_data/`) sont conservées.
pub fn uninstall(root: &AppRoot) -> Result<()> {
    let prefixes = root.0.join("prefixes");
    if let Ok(rd) = std::fs::read_dir(&prefixes) {
        for entry in rd.flatten() {
            let pfx_root = entry.path();
            crate::prefix::stop_in_prefix(&pfx_root, Some("impulse"));
            remove_prefix_links(&pfx_root);
        }
    }

    let dir = impulse_root(root);
    let exe = impulse_exe(root);
    if exe.exists() {
        std::fs::remove_file(&exe).with_context(|| format!("suppression de {}", exe.display()))?;
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let fnm = e.file_name();
            let fnm = fnm.to_string_lossy();
            if fnm.starts_with(".Impulse.exe.tmp") || fnm.ends_with(".tmp") || fnm == "Impulse.zip"
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(())
}
