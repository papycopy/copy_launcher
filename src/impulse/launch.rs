// ============================================================================
// impulse/launch.rs — lancement d'Impulse en mode hôte
//   (`Impulse.exe --game <jeu.exe> [args]`) dans le préfixe Proton du jeu.
//   Impulse démarre lui-même le jeu, partage la session Wine, attache le
//   trainer et se ferme avec le jeu.
// ============================================================================

use std::path::Path;

use anyhow::{Context, Result};

use super::prefix::{ensure_prefix_deps, resolve_proton};
use super::{impulse_exe, is_installed};
use crate::config::{AppRoot, Game};
use crate::prefix::{LaunchExtras, SyncLaunchPolicy};

/// Convertit un chemin Unix absolu en chemin Windows `Z:\...` (format attendu
/// par l'option `--game` d'Impulse).
pub(super) fn winpath(p: &Path) -> String {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix('/') {
        format!("Z:\\{}", rest.replace('/', "\\"))
    } else {
        s.into_owned()
    }
}

/// Arguments passés à Impulse : le jeu à démarrer (chemin Windows canonique)
/// suivi de ses éventuels arguments de lancement.
fn build_impulse_args(game: &Game) -> Vec<String> {
    let canon = std::fs::canonicalize(&game.exe).unwrap_or_else(|_| game.exe.clone());
    let mut args = vec!["--game".to_string(), winpath(&canon)];
    args.extend(game.launch_args());
    args
}

/// Environnement d'Impulse : bibliothèques Steam (pour retrouver les jeux et
/// leurs trainers) et dossier de l'outil Proton. Pas de MangoHud ni GameMode.
fn build_impulse_extras(prefix_dir: &Path, proton_choice: Option<&Path>) -> LaunchExtras {
    let mut env = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    for lib in crate::prefix::steam_libraries() {
        let s = lib.to_string_lossy();
        paths.push(format!("{}/steamapps", s.trim_end_matches('/')));
    }
    if !paths.is_empty() {
        env.push(("STEAM_COMPAT_LIBRARY_PATHS".to_string(), paths.join(":")));
    }
    if let Some(proton) = resolve_proton(prefix_dir, proton_choice)
        && let Some(dir) = proton.parent()
    {
        env.push((
            "STEAM_COMPAT_TOOL_PATHS".to_string(),
            dir.to_string_lossy().into_owned(),
        ));
    }
    LaunchExtras {
        use_mangohud: false,
        use_gamemode: false,
        use_umu: false,
        custom_env: env,
    }
}

/// Lance Impulse dans le préfixe du jeu ; Impulse démarre le jeu et se ferme avec
/// lui. Retourne le PID du processus Impulse (wrapper de session).
pub fn launch_with_game_and_policy(
    root: &AppRoot,
    game: &Game,
    proton_choice: Option<&Path>,
    policy: SyncLaunchPolicy,
) -> Result<u32> {
    if !is_installed(root) {
        anyhow::bail!(
            "Impulse n'est pas installé — utilise la bannière « Installer Impulse » ou la fenêtre « Dépendances » pour l'installer"
        );
    }

    let prefix_dir = root.game_prefix(&game.exe);
    if crate::prefix::game_process_running(&prefix_dir, &game.exe) {
        anyhow::bail!(
            "« {} » est déjà lancé — ferme-le (ou bouton « Arrêter ») avant de relancer Impulse.",
            game.name
        );
    }

    std::fs::create_dir_all(&prefix_dir).context("création du dossier du préfixe")?;
    crate::prefix::append_log(
        &prefix_dir,
        &format!(
            "\n=== Impulse + {} : préparation du préfixe et lancement ===\n",
            game.name
        ),
    );
    ensure_prefix_deps(root, &prefix_dir, proton_choice)?;
    crate::prefix::append_log(&prefix_dir, "=== Préfixe prêt — lancement d'Impulse ===\n");

    // Synchronisation sécurisée des sauvegardes avant le démarrage du jeu
    crate::prefix::prepare_saves_for_launch(root, game, &prefix_dir, policy)?;

    let exe = impulse_exe(root);
    let args = build_impulse_args(game);
    let extras = build_impulse_extras(&prefix_dir, proton_choice);
    let pid =
        crate::prefix::run_prefixed_with_extras(&prefix_dir, &exe, proton_choice, &args, &extras)
            .context("lancement d'Impulse")?;

    crate::prefix::spawn_detached_session_watcher(root, &game.exe, pid);
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::{build_impulse_args, winpath};
    use crate::config::Game;
    use std::path::{Path, PathBuf};

    #[test]
    fn winpath_converts_unix_paths_to_z_drive() {
        assert_eq!(
            winpath(Path::new("/tmp/Test Game/Game.exe")),
            r"Z:\tmp\Test Game\Game.exe"
        );
        assert_eq!(
            winpath(Path::new(r"D:\Games\Game.exe")),
            r"D:\Games\Game.exe"
        );
    }

    #[test]
    fn impulse_args_pass_hosted_game_and_launch_options() {
        let mut game = Game::with_name("Hades", PathBuf::from("/tmp/Hades/Hades.exe"));
        game.launch_options = "-windowed -skipintro".into();
        let args = build_impulse_args(&game);
        assert_eq!(args[0], "--game");
        assert!(args[1].starts_with("Z:\\"));
        assert!(args[1].ends_with("Hades.exe"));
        assert_eq!(&args[2..], ["-windowed", "-skipintro"]);
    }
}
