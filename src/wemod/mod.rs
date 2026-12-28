// ============================================================================
// wemod/mod.rs — point d'entrée modulaire de l'intégration WeMod / Wand
//
// Organisation pensée pour rester lisible (<= 250 lignes par fichier) :
//   - mod.rs      : chemins de base, détection d'installation et ré-exports publics
//   - install.rs  : installation avec progression/annulation et désinstallation propre
//   - download.rs : téléchargement HTTP (curl), parsing RELEASES, unzip et DWriteCore.dll
//   - session.rs  : partage et migration de la session utilisateur (wemod_login)
//   - dotnet.rs   : préparation idempotente du préfixe Proton (.NET 4.8, polices, mscoree)
//   - launch.rs   : lancement coordonné WeMod + jeu et surveillance de fin de partie
// ============================================================================

mod dotnet;
mod download;
mod install;
mod launch;
mod session;

use std::path::PathBuf;

use crate::config::AppRoot;

pub use dotnet::needs_first_setup;
pub use install::{WemodInstallEvent, install_with_progress, uninstall};
pub use launch::launch_with_game_and_policy;
pub use session::ensure_login_dir;

/// Racine des données WeMod : `<programme>/wemod/`.
pub fn wemod_root(root: &AppRoot) -> PathBuf {
    root.0.join("wemod")
}

/// Dossier contenant les binaires extraits de WeMod/Wand : `<programme>/wemod/wemod_bin/`.
pub fn wemod_bin(root: &AppRoot) -> PathBuf {
    wemod_root(root).join("wemod_bin")
}

/// Chemin de l'exécutable historique `WeMod.exe`.
pub fn wemod_exe(root: &AppRoot) -> PathBuf {
    wemod_bin(root).join("WeMod.exe")
}

/// Exécutable réel à lancer : `Wand.exe` (versions 12.x+) s'il existe, sinon `WeMod.exe`.
pub fn pick_exe(root: &AppRoot) -> PathBuf {
    let wand = wemod_bin(root).join("Wand.exe");
    if wand.is_file() {
        wand
    } else {
        wemod_exe(root)
    }
}

/// Indique si WeMod (ou Wand) est installé dans la racine de données courante.
pub fn is_installed(root: &AppRoot) -> bool {
    let bin = wemod_bin(root);
    bin.join("WeMod.exe").is_file() || bin.join("Wand.exe").is_file()
}
