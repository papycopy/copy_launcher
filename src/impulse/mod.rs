// ============================================================================
// impulse/mod.rs — point d'entrée modulaire de l'intégration Impulse
//   (https://github.com/tweak-for-me/impulse) : lanceur de trainers Wand/WeMod
//   et de tables Cheat Engine.
//
// Organisation (<= 250 lignes par fichier) :
//   - mod.rs      : chemins de base, détection d'installation, données partagées
//   - download.rs : API GitHub Releases, vérification SHA-256, extraction Impulse.exe
//   - install.rs  : installation avec progression/annulation et désinstallation
//   - prefix.rs   : préparation idempotente du préfixe Proton (liens AppData, registre)
//   - launch.rs   : lancement hôte `Impulse.exe --game <jeu.exe>` dans le préfixe
// ============================================================================

mod download;
mod install;
mod launch;
mod prefix;

use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::config::AppRoot;

pub use install::{
    ImpulseInstallEvent, install_with_progress, uninstall, update_with_progress,
};
pub use launch::launch_with_game_and_policy;
pub use prefix::needs_first_setup;

/// Racine des données Impulse : `<programme>/impulse/`.
pub fn impulse_root(root: &AppRoot) -> PathBuf {
    root.0.join("impulse")
}

/// Fichier marqueur `<programme>/impulse/.version` contenant le tag GitHub de
/// la dernière version installée (ex. `v0.16.0`), écrit à chaque installation
/// ou mise à jour réussie.
pub const VERSION_MARKER: &str = ".version";

/// Version (tag GitHub) d'Impulse installée, lue depuis le marqueur `.version` ;
/// `None` si absent (installation ancienne ou-manuelle) ou vide.
pub fn installed_version(root: &AppRoot) -> Option<String> {
    let txt = std::fs::read_to_string(impulse_root(root).join(VERSION_MARKER)).ok()?;
    let tag = txt.trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

/// Exécutable Impulse installé : `<programme>/impulse/Impulse.exe`.
pub fn impulse_exe(root: &AppRoot) -> PathBuf {
    impulse_root(root).join("Impulse.exe")
}

/// Indique si Impulse est installé dans la racine de données courante.
pub fn is_installed(root: &AppRoot) -> bool {
    impulse_exe(root).is_file()
}

/// Dossiers AppData partagés entre tous les préfixes et toutes les racines de
/// données : `$XDG_CONFIG_HOME/copy_launcher/impulse_data` (défaut
/// `~/.config/copy_launcher/impulse_data`).
pub fn shared_data_dir() -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join("impulse_data"))
}

pub(super) fn shared_root_or_local(root: &AppRoot) -> PathBuf {
    shared_data_dir().unwrap_or_else(|| impulse_root(root).join("data"))
}

/// Sous-dossiers partagés reliés dans chaque préfixe (`AppData/Roaming/wemod`,
/// `AppData/Local/Wand`, `AppData/Local/Impulse`).
pub(super) const SHARED_LINKS: [(&str, &str); 3] = [
    ("AppData/Roaming/wemod", "Roaming/wemod"),
    ("AppData/Local/Wand", "Local/Wand"),
    ("AppData/Local/Impulse", "Local/Impulse"),
];

/// Supprime les données partagées d'Impulse **hors racine** : `impulse_data/`
/// (connexion, cache WebView2, tables Cheat Engine) et l'ancien login WeMod
/// `wemod_login/`. Retourne les noms des entrées supprimées. Utilisé par la
/// désinstallation « tout supprimer » et par la purge complète des données.
pub fn remove_shared_data() -> Result<Vec<String>> {
    let mut removed = Vec::new();
    if let Some(base) = shared_data_dir()
        && base.symlink_metadata().is_ok()
    {
        crate::config::remove_tree(&base)
            .with_context(|| format!("suppression de {}", base.display()))?;
        removed.push("impulse_data".to_string());
    }
    if let Some(cfg) = crate::config::config_dir() {
        let legacy = cfg.join("wemod_login");
        if legacy.symlink_metadata().is_ok() {
            crate::config::remove_tree(&legacy)
                .with_context(|| format!("suppression de {}", legacy.display()))?;
            removed.push("wemod_login".to_string());
        }
    }
    Ok(removed)
}

/// Crée (au besoin) les dossiers partagés d'Impulse et amorce `Roaming/wemod`
/// depuis l'ancienne session WeMod de Copy Launcher si elle existe.
pub fn ensure_shared_dirs(root: &AppRoot) -> Result<PathBuf> {
    let base = shared_root_or_local(root);
    for (_, rel) in SHARED_LINKS {
        std::fs::create_dir_all(base.join(rel))
            .with_context(|| format!("création de {}", base.join(rel).display()))?;
    }
    seed_legacy_wemod_login(&base);
    Ok(base)
}

/// Migration unique : copie l'ancienne session WeMod (`wemod_login`) dans
/// `Roaming/wemod` si ce dernier est vide. Ne remplace jamais un état existant.
fn seed_legacy_wemod_login(base: &std::path::Path) {
    let target = base.join("Roaming/wemod");
    let has_entries = std::fs::read_dir(&target)
        .map(|mut rd| rd.next().is_some())
        .unwrap_or(false);
    if has_entries {
        return;
    }
    let Some(legacy) = crate::config::config_dir().map(|d| d.join("wemod_login")) else {
        return;
    };
    if !legacy.is_dir() {
        return;
    }
    let tmp = target.with_file_name(format!(".wemod_seed_tmp_{}", std::process::id()));
    if download::copy_dir(&legacy, &tmp).is_ok() {
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::rename(&tmp, &target);
    } else {
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
