// ============================================================================
// wemod/launch.rs — lancement coordonné de WeMod / Wand puis du jeu dans le
//   même préfixe Proton, avec activation du mode hôte Linux de Wand 12.x et
//   contournement du débordement de pile `windows.ui.dll` sous Wine 10/11.
// ============================================================================

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};

use super::dotnet::ensure_prefix_deps;
use super::session::{ensure_login_dir, ensure_login_link};
use super::{is_installed, pick_exe};
use crate::config::{AppRoot, Game};
use crate::prefix::{LaunchExtras, SyncLaunchPolicy};

/// Construit les variables d'environnement et arguments CLI spécifiques à `Wand.exe` (12.x+) :
/// - `WINEDLLOVERRIDES=windows.ui=` évite la récursion infinie `uisettings2_get_TextScaleFactor`
///   de Wine 10/11 qui faisait planter la fenêtre Chromium/Electron après ~0,3 s ;
/// - `WAND_LINUX_*` active le mode Linux/Proton natif embarqué dans Wand 12.82+ afin de
///   détecter la bibliothèque Steam Linux, cibler automatiquement l'exécutable du jeu
///   lancé et partager le profil utilisateur.
fn build_wand_launch_config(
    root: &AppRoot,
    game: &Game,
    wexe: &Path,
) -> (Vec<String>, LaunchExtras) {
    let is_wand = wexe
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Wand.exe"));

    let mut env = vec![
        // Désactive uniquement pour WeMod/Wand le stub WinRT `windows.ui.dll` de Wine 10/11
        ("WINEDLLOVERRIDES".to_string(), "windows.ui=".to_string()),
    ];
    let mut args = Vec::new();

    if is_wand {
        args.push("--allow-login-without-turnstile".to_string());

        let steam_root = crate::prefix::steam_install_path();
        let steam_root_s = steam_root.to_string_lossy().into_owned();
        if steam_root_s.starts_with('/') && !steam_root_s.starts_with("//") {
            env.push(("WAND_LINUX_STEAM_ROOT".to_string(), steam_root_s));
            env.push(("WAND_LINUX_ROOT_PATH".to_string(), r"Z:\".to_string()));

            if let Some(appid) = crate::prefix::steam_appid(&game.exe) {
                env.push(("STEAM_COMPAT_APP_ID".to_string(), appid.clone()));
                env.push(("SteamAppId".to_string(), appid.clone()));
                env.push(("SteamGameId".to_string(), appid.clone()));
                env.push(("WAND_LINUX_SESSION_STEAM_APP_ID".to_string(), appid));

                let canon_exe =
                    std::fs::canonicalize(&game.exe).unwrap_or_else(|_| game.exe.clone());
                let exe_s = canon_exe.to_string_lossy().into_owned();
                if exe_s.starts_with('/')
                    && !exe_s
                        .chars()
                        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
                {
                    env.push(("WAND_LINUX_SESSION_EXECUTABLE".to_string(), exe_s));
                }

                if let Ok(login_path) = ensure_login_dir(root) {
                    let login_s = login_path.to_string_lossy().into_owned();
                    if login_s.starts_with('/')
                        && !login_s
                            .chars()
                            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
                    {
                        env.push(("WAND_LINUX_USER_DATA_DIRECTORY".to_string(), login_s));
                    }
                }
            }
        }
    }

    (
        args,
        LaunchExtras {
            use_mangohud: false,
            use_gamemode: false,
            use_umu: false,
            custom_env: env,
        },
    )
}

/// Lance WeMod / Wand puis le jeu (3 s plus tard) dans le préfixe Proton du jeu.
/// Retourne `(pid_du_jeu, pid_de_wemod)`.
pub fn launch_with_game_and_policy(
    root: &AppRoot,
    game: &Game,
    proton_choice: Option<&Path>,
    policy: SyncLaunchPolicy,
) -> Result<(u32, u32)> {
    if !is_installed(root) {
        anyhow::bail!(
            "WeMod n'est pas installé — utilise la bannière « Installer WeMod » ou la fenêtre « Dépendances » pour l'installer"
        );
    }

    let prefix_dir = root.game_prefix(&game.exe);
    if crate::prefix::game_process_running(&prefix_dir, &game.exe) {
        anyhow::bail!(
            "« {} » est déjà lancé — ferme-le (ou bouton « Arrêter ») avant de relancer WeMod.",
            game.name
        );
    }

    std::fs::create_dir_all(&prefix_dir).context("création du dossier du préfixe")?;
    crate::prefix::append_log(
        &prefix_dir,
        &format!(
            "\n=== WeMod + {} : préparation du préfixe et lancement ===\n",
            game.name
        ),
    );
    ensure_prefix_deps(root, game, &prefix_dir, proton_choice)?;
    crate::prefix::append_log(&prefix_dir, "=== Préfixe prêt — lancement de WeMod ===\n");
    let _ = ensure_login_link(root, &prefix_dir);

    // Synchronisation sécurisée des sauvegardes avant le démarrage du jeu
    if game.sync_steam
        && let Some(steam_pfx) = crate::sync::resolve_steam_prefix(&game.exe)
    {
        let launcher_pfx = crate::sync::effective_pfx(&prefix_dir);
        let folders =
            crate::sync::effective_save_folders(&game.save_paths, &launcher_pfx, Some(&steam_pfx));
        if !folders.is_empty() {
            let bkp = root
                .backups_dir()
                .join(root.resolve_game_key(&game.exe))
                .join("pre_sync");
            match policy {
                SyncLaunchPolicy::SafeAuto => {
                    if matches!(
                        crate::sync::inspect_sync_freshness(&steam_pfx, &launcher_pfx, &folders),
                        crate::sync::SyncFreshness::LauncherNewer { .. }
                    ) {
                        anyhow::bail!(
                            "Les sauvegardes locales de « {} » sont plus récentes que celles de Steam.",
                            game.name
                        );
                    }
                    crate::sync::snapshot_saves_before_overwrite(&bkp, &launcher_pfx, &folders);
                    crate::sync::sync_pull(&steam_pfx, &launcher_pfx, &folders);
                }
                SyncLaunchPolicy::ForcePullFromSteam => {
                    crate::sync::snapshot_saves_before_overwrite(&bkp, &launcher_pfx, &folders);
                    crate::sync::sync_pull(&steam_pfx, &launcher_pfx, &folders);
                }
                SyncLaunchPolicy::KeepLocalAndPush => {
                    crate::sync::snapshot_saves_before_overwrite(&bkp, &steam_pfx, &folders);
                    crate::sync::sync_push(&steam_pfx, &launcher_pfx, &folders);
                }
            }
        }
    }

    let wexe = pick_exe(root);
    let (wand_args, wand_extras) = build_wand_launch_config(root, game, &wexe);
    let wpid = crate::prefix::run_prefixed_with_extras(
        &prefix_dir,
        &wexe,
        proton_choice,
        &wand_args,
        &wand_extras,
    )
    .context("lancement de WeMod")?;

    std::thread::sleep(Duration::from_secs(3));

    let extras = LaunchExtras::from_game(game);
    let gpid = crate::prefix::run_prefixed_with_extras(
        &prefix_dir,
        &game.exe,
        proton_choice,
        &game.launch_args(),
        &extras,
    )
    .with_context(|| format!("lancement de « {} »", game.name))?;

    crate::prefix::spawn_detached_session_watcher(root, &game.exe, gpid, Some(wpid));
    Ok((gpid, wpid))
}

#[cfg(test)]
mod tests {
    use super::build_wand_launch_config;
    use crate::config::{AppRoot, Game};
    use std::path::PathBuf;

    #[test]
    fn wand_launch_config_disables_windows_ui_stub_and_enables_turnstile_bypass() {
        let root = AppRoot(std::env::temp_dir().join("cl_wand_cfg_test"));
        let game = Game::with_name("Hades", PathBuf::from("/tmp/Hades.exe"));
        let (args, extras) =
            build_wand_launch_config(&root, &game, &PathBuf::from("/opt/wemod_bin/Wand.exe"));
        assert!(args.iter().any(|a| a == "--allow-login-without-turnstile"));
        assert!(
            extras
                .custom_env
                .iter()
                .any(|(k, v)| k == "WINEDLLOVERRIDES" && v == "windows.ui=")
        );
    }
}
