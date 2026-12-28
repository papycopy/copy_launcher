// ============================================================================
// wemod/session.rs — partage et migration de la session de compte WeMod
//   (`~/.config/copy_launcher/wemod_login`) entre tous les préfixes de jeux
//   et toutes les racines de données (installée ou portable).
// ============================================================================

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};

use super::download::copy_dir;
use super::wemod_root;
use crate::config::{self, AppRoot};

/// Profils système Wine à exclure lors de la création des liens `AppData/Roaming/WeMod`.
const WINE_SYSTEM_USERS: [&str; 5] = ["Public", "Default", "Default User", "All Users", "root"];

/// Dossier de connexion WeMod partagé hors racine de données :
/// `$XDG_CONFIG_HOME/copy_launcher/wemod_login` (défaut `~/.config/copy_launcher/wemod_login`).
pub(super) fn login_dir() -> Option<PathBuf> {
    config::config_dir().map(|d| d.join("wemod_login"))
}

fn login_root(root: &AppRoot) -> PathBuf {
    login_dir().unwrap_or_else(|| wemod_root(root).join("login"))
}

/// Vrai si `dir` contient déjà un état de session WeMod persisté.
fn login_has_state(dir: &Path) -> bool {
    dir.join("Local Storage/leveldb").is_dir() || dir.join("App/init.json").is_file()
}

/// Date de dernière modification des fichiers d'état d'un dossier de session WeMod.
fn login_freshness(dir: &Path) -> Option<SystemTime> {
    let mut best: Option<SystemTime> = None;
    let mut bump = |t: SystemTime| {
        if best.is_none_or(|b| t > b) {
            best = Some(t);
        }
    };
    for rel in ["Local Storage/leveldb", "App/init.json"] {
        let p = dir.join(rel);
        let Ok(md) = std::fs::metadata(&p) else {
            continue;
        };
        if md.is_file() {
            if let Ok(t) = md.modified() {
                bump(t);
            }
        } else if let Ok(rd) = std::fs::read_dir(&p) {
            for e in rd.flatten() {
                if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                    bump(t);
                }
            }
        }
    }
    best
}

/// Prépare le dossier de session partagé. S'il est vide, l'amorce avec la
/// session la plus récente détectée parmi les emplacements connus (sans jamais
/// parcourir tout `$HOME/*/*` au démarrage ni écraser une session existante).
pub fn ensure_login_dir(root: &AppRoot) -> Result<PathBuf> {
    let central = login_root(root);
    if login_has_state(&central) {
        return Ok(central);
    }

    let mut seen = HashSet::new();
    let mut cands = Vec::new();
    let mut add = |p: PathBuf| {
        if p != central && seen.insert(p.clone()) && login_has_state(&p) {
            cands.push(p);
        }
    };

    add(wemod_root(root).join("login"));
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        add(home.join(".copy_launcher/wemod/login"));
        add(home.join(".local/share/copy_launcher/wemod/login"));
        add(home.join("wemod-launcher/wemod_data/wemod_login"));

        // Recherche ciblée des éditions portables dans les dossiers usuels uniquement
        const PORTABLE_PARENTS: [&str; 7] = [
            "",
            "Téléchargements",
            "Downloads",
            "Bureau",
            "Desktop",
            "Jeux",
            "Games",
        ];
        for rel in PORTABLE_PARENTS {
            let base = if rel.is_empty() {
                home.clone()
            } else {
                home.join(rel)
            };
            let Ok(rd) = std::fs::read_dir(&base) else {
                continue;
            };
            for entry in rd.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("copy_launcher")
                {
                    add(entry.path().join("wemod/login"));
                }
            }
        }
    }

    match cands.into_iter().max_by_key(|p| login_freshness(p)) {
        Some(best) => {
            if let Some(parent) = central.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let tmp = central.with_file_name(format!(".wemod_login_tmp_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            copy_dir(&best, &tmp)
                .with_context(|| format!("copie de la session WeMod {}", best.display()))?;
            if central.exists() {
                let _ = std::fs::remove_dir_all(&central);
            }
            std::fs::rename(&tmp, &central)
                .with_context(|| format!("installation de {}", central.display()))?;
        }
        None => {
            std::fs::create_dir_all(&central)?;
        }
    }
    Ok(central)
}

fn is_wine_system_user(name: &str) -> bool {
    WINE_SYSTEM_USERS
        .iter()
        .any(|sys| name.eq_ignore_ascii_case(sys))
}

/// Relie `pfx/drive_c/users/<user>/AppData/Roaming/WeMod` au dossier de session partagé.
pub(super) fn ensure_login_link(root: &AppRoot, prefix_dir: &Path) -> Result<()> {
    let users = prefix_dir.join("compatdata/pfx/drive_c/users");
    let central = ensure_login_dir(root).unwrap_or_else(|_| login_root(root));
    std::fs::create_dir_all(&central)?;
    let Ok(rd) = std::fs::read_dir(&users) else {
        return Ok(());
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_wine_system_user(&name) {
            continue;
        }
        let roaming = e.path().join("AppData/Roaming");
        if !roaming.is_dir() {
            continue;
        }
        let link = roaming.join("WeMod");
        let is_link = std::fs::symlink_metadata(&link)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if is_link {
            if std::fs::read_link(&link).is_ok_and(|t| t == central) {
                continue;
            }
            let _ = std::fs::remove_file(&link);
        } else if link.exists() {
            continue;
        }
        let _ = std::os::unix::fs::symlink(&central, &link);
    }
    Ok(())
}

/// Supprime les liens symboliques `AppData/Roaming/WeMod` d'un préfixe de jeu.
pub(super) fn remove_prefix_login_links(prefix_dir: &Path) {
    let users = prefix_dir.join("compatdata/pfx/drive_c/users");
    let Ok(rd) = std::fs::read_dir(users) else {
        return;
    };
    for u in rd.flatten() {
        let link = u.path().join("AppData/Roaming/WeMod");
        if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = std::fs::remove_file(&link);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_wine_system_user;

    #[test]
    fn filters_all_wine_system_user_profiles() {
        assert!(is_wine_system_user("Public"));
        assert!(is_wine_system_user("default"));
        assert!(is_wine_system_user("All Users"));
        assert!(!is_wine_system_user("steamuser"));
        assert!(!is_wine_system_user("axel"));
    }
}
