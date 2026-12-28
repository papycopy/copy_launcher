// ============================================================================
// wemod/install.rs — installation asynchrone (avec progression et annulation)
//   et désinstallation complète en une seule passe.
// ============================================================================

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use anyhow::{Context, Result};

use super::download::{copy_dir, download_latest, emit_progress, ensure_dwritecore};
use super::session::{ensure_login_dir, login_dir, remove_prefix_login_links};
use super::{pick_exe, wemod_bin, wemod_root};
use crate::config::AppRoot;

/// Événement envoyé par `install_with_progress` vers l'interface GTK4.
#[derive(Debug, Clone)]
pub enum WemodInstallEvent {
    Progress {
        stage: String,
        fraction: Option<f64>,
        detail: String,
    },
    Finished(std::result::Result<PathBuf, String>),
}

/// Installe WeMod dans `<programme>/wemod/wemod_bin` en émettant la progression
/// sur `tx` et en honorant toute demande d'annulation via `cancel` :
/// 1) copie d'une installation locale existante (`~/wemod-launcher/wemod_data/wemod_bin`) ;
/// 2) sinon télécharge la dernière release officielle (`RELEASES` wemod.com).
pub fn install_with_progress(
    root: &AppRoot,
    tx: Sender<WemodInstallEvent>,
    cancel: Arc<AtomicBool>,
) {
    let res = install_inner(root, &tx, &cancel).map_err(|e| format!("{e:#}"));
    let _ = tx.send(WemodInstallEvent::Finished(res));
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

fn install_inner(
    root: &AppRoot,
    tx: &Sender<WemodInstallEvent>,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let dir = wemod_root(root);
    let bin = wemod_bin(root);
    std::fs::create_dir_all(&dir).context("création du dossier wemod/")?;

    if is_cancelled(cancel) {
        anyhow::bail!("Installation annulée.");
    }

    // 1) Réutilisation d'une installation locale existante (WeMod 11.x) si présente
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let src = home.join("wemod-launcher/wemod_data/wemod_bin");
        if src.join("WeMod.exe").is_file() {
            emit_progress(
                tx,
                "Copie de l'installation WeMod locale détectée…",
                Some(0.35),
                format!("Source : {}", src.display()),
            );
            if !bin.join("WeMod.exe").is_file() {
                copy_dir(&src, &bin).context("copie de WeMod depuis ~/wemod-launcher")?;
            }
            let _ = ensure_login_dir(root);
            if !is_cancelled(cancel) {
                ensure_dwritecore(&bin, Some(tx), Some(cancel));
            }
            emit_progress(tx, "Installation terminée ✓", Some(1.0), "");
            return Ok(pick_exe(root));
        }
    }

    // 2) Téléchargement officiel (Wand / WeMod)
    download_latest(&dir, tx, cancel)?;
    let _ = ensure_login_dir(root);
    ensure_dwritecore(&bin, Some(tx), Some(cancel));
    if is_cancelled(cancel) {
        let _ = std::fs::remove_dir_all(&bin);
        anyhow::bail!("Installation annulée.");
    }
    emit_progress(tx, "Installation terminée ✓", Some(1.0), "");
    Ok(pick_exe(root))
}

/// Désinstalle WeMod en une seule passe : arrête d'éventuels processus WeMod,
/// retire les liens de session des préfixes, supprime `wemod_bin/`, `login/` et
/// les fichiers temporaires (conserve `ndp48*.exe` en cache pour réinstaller vite).
pub fn uninstall(root: &AppRoot) -> Result<()> {
    let prefixes = root.0.join("prefixes");
    if let Ok(rd) = std::fs::read_dir(&prefixes) {
        for entry in rd.flatten() {
            let pfx_root = entry.path();
            crate::prefix::stop_in_prefix(&pfx_root, Some("wemod_bin"));
            remove_prefix_login_links(&pfx_root);
        }
    }

    let dir = wemod_root(root);
    let bin = dir.join("wemod_bin");
    if bin.exists() {
        std::fs::remove_dir_all(&bin)
            .with_context(|| format!("suppression de {}", bin.display()))?;
    }

    let mut logins = vec![dir.join("login")];
    if let Some(central) = login_dir()
        && !logins.contains(&central)
    {
        logins.push(central);
    }
    for login in logins {
        if login.exists() {
            std::fs::remove_dir_all(&login)
                .with_context(|| format!("suppression de {}", login.display()))?;
        }
    }

    for name in ["WeMod.nupkg", "wemod.bat"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let _ = std::fs::remove_dir_all(dir.join(".extract"));
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let fnm = e.file_name();
            let fnm = fnm.to_string_lossy();
            if fnm.starts_with(".dwritecore_") || fnm.ends_with(".tmp") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(())
}
