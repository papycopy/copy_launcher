// ============================================================================
// impulse/prefix.rs — préparation idempotente du préfixe Proton pour Impulse :
//   initialisation Proton, polices, liens AppData partagés
//   (`Roaming/wemod`, `Local/Wand`, `Local/Impulse`) et clé X11 Decorated=N.
// ============================================================================

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};

use super::SHARED_LINKS;
use crate::config::{AppRoot, Game};

const MARKER: &str = ".copy_launcher_impulse_deps";

/// Profils système Wine à exclure lors de la création des liens AppData.
const WINE_SYSTEM_USERS: [&str; 5] = ["Public", "Default", "Default User", "All Users", "root"];

fn is_wine_system_user(name: &str) -> bool {
    WINE_SYSTEM_USERS
        .iter()
        .any(|sys| name.eq_ignore_ascii_case(sys))
}

/// Vrai si le lancement Impulse de ce jeu nécessitera une préparation du préfixe.
pub fn needs_first_setup(root: &AppRoot, game: &Game) -> bool {
    let pfx = root.game_prefix(&game.exe).join("compatdata/pfx");
    !prefix_ready(&pfx)
}

fn prefix_ready(pfx: &Path) -> bool {
    pfx.join("creation_sync_guard").is_file() && pfx.join(MARKER).is_file() && users_have_links(pfx)
}

fn users_have_links(pfx: &Path) -> bool {
    let users = pfx.join("drive_c/users");
    let Ok(rd) = std::fs::read_dir(users) else {
        return false;
    };
    rd.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        !is_wine_system_user(&name)
            && SHARED_LINKS.iter().all(|(link_rel, _)| {
                std::fs::symlink_metadata(e.path().join(link_rel))
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
            })
    })
}

/// Résout le Proton à utiliser : choix explicite valide, sinon Proton du préfixe
/// existant, sinon détection automatique.
pub(super) fn resolve_proton(prefix_dir: &Path, proton_choice: Option<&Path>) -> Option<PathBuf> {
    proton_choice
        .filter(|p| crate::prefix::looks_like_proton(p))
        .map(Path::to_path_buf)
        .or_else(|| crate::prefix::proton_from_existing_prefix(prefix_dir))
        .or_else(crate::prefix::find_proton)
}

/// Prépare le préfixe Proton du jeu : initialisation si vierge, polices,
/// liens AppData partagés et registre Wine (fenêtre Impulse non décorée).
pub(super) fn ensure_prefix_deps(
    root: &AppRoot,
    prefix_dir: &Path,
    proton_choice: Option<&Path>,
) -> Result<()> {
    let pfx = prefix_dir.join("compatdata/pfx");
    std::fs::create_dir_all(&pfx).context("création du dossier du préfixe")?;
    let proton = resolve_proton(prefix_dir, proton_choice)
        .context("aucun Proton trouvé pour Impulse (installez Proton via Steam)")?;
    let bindir = proton
        .parent()
        .map(|d| d.join("files/bin"))
        .context("chemin Proton inattendu")?;
    let wine = bindir.join("wine");
    let shared = super::ensure_shared_dirs(root)?;

    if !pfx.join("creation_sync_guard").is_file() {
        init_fresh_prefix(&proton, &pfx, prefix_dir);
    }
    ensure_font_links(&proton, &pfx);
    ensure_shared_links(&pfx, &shared)?;
    ensure_prefix_registry(&wine, &pfx);
    let _ = std::fs::write(pfx.join(MARKER), "impulse\n");
    Ok(())
}

/// Initialise un préfixe Proton vierge en lançant `proton run attrib.exe`, qui
/// crée `creation_sync_guard`, les polices et le profil utilisateur Wine.
fn init_fresh_prefix(proton: &Path, pfx: &Path, prefix_dir: &Path) {
    let flush = || {
        if let Some(bindir) = proton.parent().map(|d| d.join("files/bin")) {
            let ws = bindir.join("wineserver");
            if ws.is_file() {
                let _ = Command::new(&ws)
                    .arg("-k")
                    .env("WINEPREFIX", pfx)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                std::thread::sleep(Duration::from_millis(1200));
            }
        }
    };
    flush();
    if let Some(compat) = pfx.parent() {
        let dummy = pfx.join("drive_c/windows/system32/attrib.exe");
        let mut c = Command::new(proton);
        c.arg("run")
            .arg(&dummy)
            .env("STEAM_COMPAT_DATA_PATH", compat)
            .env("WINEPREFIX", pfx)
            .env(
                "STEAM_COMPAT_CLIENT_INSTALL_PATH",
                crate::prefix::steam_install_path(),
            )
            .env("MANGOHUD", "0");
        crate::prefix::redirect_to_log(&mut c, prefix_dir);
        let _ = c.status();
    }
    flush();
}

fn ensure_font_links(proton: &Path, pfx: &Path) {
    let Some(files) = proton.parent().map(|tool| tool.join("files")) else {
        return;
    };
    let fonts = pfx.join("drive_c/windows/Fonts");
    if std::fs::create_dir_all(&fonts).is_err() {
        return;
    }
    for dir in [files.join("share/fonts"), files.join("share/wine/fonts")] {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let is_font = p
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("ttf") || s.eq_ignore_ascii_case("ttc"));
            if !is_font {
                continue;
            }
            let link = fonts.join(e.file_name());
            if std::fs::symlink_metadata(&link).is_err() {
                let _ = std::os::unix::fs::symlink(&p, &link);
            }
        }
    }
}

/// Relie `AppData/Roaming/wemod`, `AppData/Local/Wand` et `AppData/Local/Impulse`
/// de chaque profil utilisateur Wine aux dossiers partagés.
fn ensure_shared_links(pfx: &Path, shared: &Path) -> Result<()> {
    let users_dir = pfx.join("drive_c/users");
    if !users_dir.is_dir() {
        let fallback = users_dir.join("steamuser");
        std::fs::create_dir_all(fallback.join("AppData/Roaming"))?;
        std::fs::create_dir_all(fallback.join("AppData/Local"))?;
    }
    let rd = std::fs::read_dir(&users_dir)
        .with_context(|| format!("lecture de {}", users_dir.display()))?;
    let mut linked = 0usize;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_wine_system_user(&name) || !e.path().is_dir() {
            continue;
        }
        for (link_rel, shared_rel) in SHARED_LINKS {
            let link = e.path().join(link_rel);
            let target = shared.join(shared_rel);
            if let Some(parent) = link.parent()
                && std::fs::create_dir_all(parent).is_err()
            {
                continue;
            }
            let is_link = std::fs::symlink_metadata(&link)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if is_link {
                if std::fs::read_link(&link).is_ok_and(|t| t == target) {
                    linked += 1;
                    continue;
                }
                let _ = std::fs::remove_file(&link);
            } else if link.exists() {
                // Dossier réel existant : on n'y touche pas.
                continue;
            }
            if std::os::unix::fs::symlink(&target, &link).is_ok() {
                linked += 1;
            }
        }
    }
    if linked == 0 {
        anyhow::bail!("impossible de créer les liens AppData partagés dans le préfixe");
    }
    Ok(())
}

/// Supprime les liens AppData partagés d'un préfixe de jeu.
pub(super) fn remove_prefix_links(prefix_dir: &Path) {
    let users = prefix_dir.join("compatdata/pfx/drive_c/users");
    let Ok(rd) = std::fs::read_dir(users) else {
        return;
    };
    for u in rd.flatten() {
        for (link_rel, _) in SHARED_LINKS {
            let link = u.path().join(link_rel);
            if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
                let _ = std::fs::remove_file(&link);
            }
        }
    }
}

/// Impulse dessine sa propre fenêtre : demande à Wine de ne pas l'encadrer.
fn ensure_prefix_registry(wine: &Path, pfx: &Path) {
    if !wine.is_file() {
        return;
    }
    let _ = Command::new(wine)
        .args([
            "reg",
            "add",
            r"HKCU\Software\Wine\AppDefaults\Impulse.exe\X11 Driver",
            "/v",
            "Decorated",
            "/t",
            "REG_SZ",
            "/d",
            "N",
            "/f",
        ])
        .env("WINEPREFIX", pfx)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
        assert!(!is_wine_system_user("julien"));
    }

    #[test]
    fn creates_shared_appdata_links_for_wine_users_and_skips_system_profiles() {
        use super::{SHARED_LINKS, ensure_shared_links};
        let base = std::env::temp_dir().join(format!("cl_imp_links_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pfx = base.join("pfx");
        for user in ["steamuser", "Public"] {
            std::fs::create_dir_all(pfx.join("drive_c/users").join(user).join("AppData/Roaming"))
                .unwrap();
            std::fs::create_dir_all(pfx.join("drive_c/users").join(user).join("AppData/Local"))
                .unwrap();
        }
        let shared = base.join("shared");
        for (_, rel) in SHARED_LINKS {
            std::fs::create_dir_all(shared.join(rel)).unwrap();
        }
        ensure_shared_links(&pfx, &shared).unwrap();
        for (link_rel, shared_rel) in SHARED_LINKS {
            let link = pfx.join("drive_c/users/steamuser").join(link_rel);
            assert!(
                std::fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(std::fs::read_link(&link).unwrap(), shared.join(shared_rel));
            let public_link = pfx.join("drive_c/users/Public").join(link_rel);
            assert!(std::fs::symlink_metadata(&public_link).is_err());
        }
        // Idempotent : un second appel conserve les liens existants.
        ensure_shared_links(&pfx, &shared).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }
}
