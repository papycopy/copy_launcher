// ============================================================================
// impulse/install.rs — installation asynchrone (progression + annulation) et
//   désinstallation propre d'Impulse.
// ============================================================================

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use anyhow::{Context, Result};

use super::download::{download_latest, emit_progress, fetch_latest_release};
use super::prefix::remove_prefix_links;
use super::{impulse_exe, impulse_root, installed_version, is_installed};
use crate::config::AppRoot;

/// Événement envoyé par `install_with_progress` vers l'interface GTK4.
#[derive(Debug, Clone)]
pub enum ImpulseInstallEvent {
    Progress {
        stage: String,
        fraction: Option<f64>,
        detail: String,
    },
    /// La version installée est déjà la dernière : aucun téléchargement fait.
    UpToDate(String),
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

/// Normalise un tag de version GitHub pour comparaison : minuscules, préfixe
/// `v`/`V` retiré (ex. `V0.16.0` et `v0.16.0` et `0.16.0` équivaut).
fn normalize_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches(['v', 'V'])
        .trim()
        .to_ascii_lowercase()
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

    // Vérification avant téléchargement : si la version installée (marqueur
    // `.version`) est déjà la dernière release GitHub, on s'arrête là.
    if let Some(local) = installed_version(root) {
        emit_progress(
            tx,
            "Vérification de la dernière version…",
            Some(0.02),
            "Connexion à l'API GitHub (tweak-for-me/impulse)…",
        );
        match fetch_latest_release() {
            Ok(asset) => {
                if !asset.tag.is_empty() && normalize_tag(&asset.tag) == normalize_tag(&local) {
                    emit_progress(
                        tx,
                        format!("Impulse est déjà à la dernière version ✓ ({})", local),
                        Some(1.0),
                        "Aucun téléchargement nécessaire.",
                    );
                    let _ = tx.send(ImpulseInstallEvent::UpToDate(local));
                    return Ok(impulse_exe(root));
                }
                emit_progress(
                    tx,
                    format!("Nouvelle version disponible : {} → {}", local, asset.tag),
                    Some(0.03),
                    "Téléchargement de la mise à jour…",
                );
            }
            Err(e) => {
                // API injoignable : on ne peut pas vérifier, on télécharge quand
                // même la dernière version (comportement sûr par défaut).
                emit_progress(
                    tx,
                    "Vérification impossible — téléchargement de la dernière version…",
                    Some(0.03),
                    format!("{e:#}"),
                );
            }
        }
    }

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
/// liens AppData partagés, supprime `impulse/Impulse.exe`, le marqueur
/// `.version` et les fichiers temporaires. Les données partagées
/// (`impulse_data/`) sont conservées, sauf si `purge_shared` est vrai — auquel
/// cas `impulse_data/` (connexion, cache WebView2, tables) et l'ancien login
/// WeMod (`wemod_login/`) sont supprimés aussi.
pub fn uninstall(root: &AppRoot, purge_shared: bool) -> Result<()> {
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
            if fnm.starts_with(".Impulse.exe.tmp")
                || fnm.ends_with(".tmp")
                || fnm == "Impulse.zip"
                || fnm == crate::impulse::VERSION_MARKER
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    if purge_shared {
        // Suppression complète : données partagées (`impulse_data/`, hors
        // racine) et ancien login WeMod (`wemod_login/`), pour qu'une
        // réinstallation reparte de zéro (connexion, cache, tables inclus).
        super::remove_shared_data()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::normalize_tag;
    use crate::config::AppRoot;

    #[test]
    fn normalizes_github_tags_for_comparison() {
        assert_eq!(normalize_tag("v0.16.0"), normalize_tag("0.16.0"));
        assert_eq!(normalize_tag("V0.16.0"), normalize_tag("v0.16.0"));
        assert_eq!(normalize_tag(" v1.2.3 "), "1.2.3");
        assert_ne!(normalize_tag("v0.16.0"), normalize_tag("v0.17.0"));
    }

    #[test]
    fn uninstall_purge_shared_removes_exe_and_shared_data() {
        let base = std::env::temp_dir().join(format!("cl_uninst_{}", std::process::id()));
        let cfg = base.join("xdg");
        let root_dir = base.join("root");
        std::fs::create_dir_all(cfg.join("copy_launcher/impulse_data/Roaming/wemod")).unwrap();
        std::fs::create_dir_all(cfg.join("copy_launcher/wemod_login")).unwrap();
        std::fs::create_dir_all(root_dir.join("impulse")).unwrap();
        std::fs::write(root_dir.join("impulse/Impulse.exe"), b"x").unwrap();
        std::fs::write(root_dir.join("impulse/.version"), b"v0.16.0").unwrap();
        let prev = std::env::var("XDG_CONFIG_HOME").ok();
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &cfg) };
        let root = AppRoot(root_dir.clone());
        let res = super::uninstall(&root, true);
        match prev {
            Some(v) => unsafe { std::env::set_var("XDG_CONFIG_HOME", v) },
            None => unsafe { std::env::remove_var("XDG_CONFIG_HOME") },
        }
        res.unwrap();
        assert!(!root_dir.join("impulse/Impulse.exe").exists());
        assert!(!root_dir.join("impulse/.version").exists());
        assert!(!cfg.join("copy_launcher/impulse_data").exists());
        assert!(!cfg.join("copy_launcher/wemod_login").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
