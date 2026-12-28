// ============================================================================
// prefix/mod.rs — gestion des préfixes Proton/Wine par jeu, lancement isolé
//   et processus de veille détaché (`--watch-session`) survivant à la fermeture UI.
// ============================================================================

mod discovery;
mod env;
mod proc;

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use discovery::{
    find_proton, find_umu_run, find_wine, is_steam_game, list_proton, mounted_game_volumes,
    resolve_host_path, start_steam_background, steam_appid, steam_client_running, steam_libraries,
    steam_roots, user_homes,
};
pub use proc::{
    LaunchExtras, find_game_pid, game_process_running, run_prefixed_with_extras, stop, stop_prefix,
};

use crate::config::{AppRoot, Game, GameList};

/// Mode de synchronisation demandé au lancement lorsque `game.sync_steam` est actif.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncLaunchPolicy {
    /// Tire les sauvegardes depuis Steam uniquement si Steam est plus récent ou égal ;
    /// échoue avec une erreur explicite si les sauvegardes locales sont plus récentes.
    SafeAuto,
    /// Écrase les sauvegardes locales par celles de Steam (après snapshot de secours).
    ForcePullFromSteam,
    /// Conserve les sauvegardes locales plus récentes et les pousse immédiatement vers Steam.
    KeepLocalAndPush,
}

/// Crée le préfixe d'un jeu (Proton ou Wine) sous `<root>/prefixes/<jeu>/`.
pub fn create_prefix(prefix_dir: &Path, _exe: &Path) -> Result<()> {
    std::fs::create_dir_all(prefix_dir)?;
    if find_proton().is_some() {
        let compat = prefix_dir.join("compatdata");
        if !compat.join("pfx").exists() {
            std::fs::create_dir_all(&compat)?;
        }
    } else {
        let wine_prefix = prefix_dir.join("wine_prefix");
        if !wine_prefix.exists() {
            std::fs::create_dir_all(&wine_prefix)?;
        }
    }
    Ok(())
}

/// Vérifie si `game.sync_steam` présente un conflit où les sauvegardes locales du
/// préfixe Copy Launcher sont plus récentes que celles du préfixe Steam.
/// Tant que le préfixe local n'a jamais été initialisé avec Steam (`.steam_sync_initialized`),
/// les éventuels fichiers vierges d'un lancement antérieur hors-synchro ne déclenchent
/// pas de faux conflit qui risquerait d'écraser la vraie sauvegarde Steam.
pub fn has_newer_local_saves_conflict(root: &AppRoot, game: &Game) -> bool {
    if !game.sync_steam {
        return false;
    }
    let prefix_dir = root.game_prefix(&game.exe);
    if !crate::sync::is_prefix_steam_synced(&prefix_dir) {
        return false;
    }
    let Some(steam_pfx) = crate::sync::resolve_steam_prefix(&game.exe) else {
        return false;
    };
    let launcher_pfx = crate::sync::effective_pfx(&prefix_dir);
    let folders =
        crate::sync::effective_save_folders(&game.save_paths, &launcher_pfx, Some(&steam_pfx));
    if folders.is_empty() {
        return false;
    }
    matches!(
        crate::sync::inspect_sync_freshness(&steam_pfx, &launcher_pfx, &folders),
        crate::sync::SyncFreshness::LauncherNewer { .. }
    )
}

/// Lance un jeu avec son préfixe dédié (`SafeAuto` par défaut).
pub fn launch(root: &AppRoot, game: &Game) -> Result<u32> {
    launch_with_policy(root, game, SyncLaunchPolicy::SafeAuto)
}

/// Lance un jeu avec son préfixe dédié en appliquant la politique de synchro choisie,
/// puis démarre un observateur détaché (`--watch-session`) qui survivra même si
/// la fenêtre Copy Launcher est fermée en cours de partie.
pub fn launch_with_policy(root: &AppRoot, game: &Game, policy: SyncLaunchPolicy) -> Result<u32> {
    let prefix_dir = root.game_prefix(&game.exe);
    if game_process_running(&prefix_dir, &game.exe) {
        anyhow::bail!(
            "« {} » est déjà lancé — ferme-le (ou bouton « Arrêter ») avant de le relancer.",
            game.name
        );
    }
    create_prefix(&prefix_dir, &game.exe)?;

    let launcher_pfx = crate::sync::effective_pfx(&prefix_dir);
    if game.sync_steam
        && let Some(steam_pfx) = crate::sync::resolve_steam_prefix(&game.exe)
    {
        let folders =
            crate::sync::effective_save_folders(&game.save_paths, &launcher_pfx, Some(&steam_pfx));
        if !folders.is_empty() {
            let key = root.resolve_game_key(&game.exe);
            if !crate::sync::is_prefix_steam_synced(&prefix_dir) {
                // Première synchronisation de ce préfixe avec Steam :
                // si Steam contient déjà des sauvegardes/paramètres, on archive d'éventuels
                // fichiers vierges locaux dans `pre_first_sync/`, on nettoie la cible et on
                // importe proprement toute la progression et les réglages depuis Steam.
                if crate::sync::latest_saves_mtime(&steam_pfx, &folders).is_some() {
                    let bkp = root.backups_dir().join(&key).join("pre_first_sync");
                    crate::sync::snapshot_saves_before_overwrite(&bkp, &launcher_pfx, &folders);
                    crate::sync::clean_uninitialized_save_folders(&launcher_pfx, &folders);
                    crate::sync::sync_pull(&steam_pfx, &launcher_pfx, &folders);
                }
                crate::sync::mark_prefix_steam_synced(&prefix_dir);
            } else {
                let bkp = root.backups_dir().join(&key).join("pre_sync");
                match policy {
                    SyncLaunchPolicy::SafeAuto => {
                        match crate::sync::inspect_sync_freshness(
                            &steam_pfx,
                            &launcher_pfx,
                            &folders,
                        ) {
                            crate::sync::SyncFreshness::LauncherNewer { .. } => {
                                anyhow::bail!(
                                    "Les sauvegardes locales de « {} » sont plus récentes que celles de Steam — synchronisation suspendue pour éviter toute perte.",
                                    game.name
                                );
                            }
                            _ => {
                                crate::sync::snapshot_saves_before_overwrite(
                                    &bkp,
                                    &launcher_pfx,
                                    &folders,
                                );
                                crate::sync::sync_pull(&steam_pfx, &launcher_pfx, &folders);
                            }
                        }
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
        } else {
            crate::sync::mark_prefix_steam_synced(&prefix_dir);
        }
    }

    let mut extras = LaunchExtras::from_game(game);
    // Prépare éventuellement le débloqueur open-source du moteur (UE4SS / BepInEx / Snowdrop)
    if let Ok(hook_envs) = crate::cheats::prepare_prelaunch_hooks(root, game) {
        for (k, v) in hook_envs {
            extras.custom_env.push((k, v));
        }
    }

    let mut final_args = game.launch_args();
    for extra_arg in crate::cheats::extra_launch_args_for_builtins(game) {
        if !final_args
            .iter()
            .any(|a| a.eq_ignore_ascii_case(&extra_arg))
        {
            final_args.push(extra_arg);
        }
    }

    let pid = run_prefixed_with_extras(
        &prefix_dir,
        &game.exe,
        game.proton.as_deref().map(Path::new),
        &final_args,
        &extras,
    )?;

    // Si des cheats mémoire (.CT / .json) sont pré-activés, démarre leur worker temps réel
    crate::cheats::sync_live_session_for_game(root, game);

    spawn_detached_session_watcher(root, &game.exe, pid);
    Ok(pid)
}

fn next_prefix_generation_token(prefix_dir: &Path) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let token = format!("{}_{}", std::process::id(), nanos);
    let _ = std::fs::create_dir_all(prefix_dir);
    let _ = std::fs::write(prefix_dir.join(".session_gen"), &token);
    token
}

fn is_current_prefix_generation(prefix_dir: &Path, token: &str) -> bool {
    std::fs::read_to_string(prefix_dir.join(".session_gen"))
        .map(|s| s.trim() == token)
        .unwrap_or(true)
}

/// Démarre un sous-processus détaché `copy_launcher --watch-session <exe> <pid> <token>`
/// afin que l'enregistrement du temps de jeu et le `sync_push` des sauvegardes vers Steam
/// s'exécutent même si l'interface GTK4 est fermée.
pub fn spawn_detached_session_watcher(root: &AppRoot, game_exe: &Path, wrapper_pid: u32) {
    let prefix_dir = root.game_prefix(game_exe);
    let token = next_prefix_generation_token(&prefix_dir);

    if let Ok(self_exe) = crate::update::resolve_current_exe()
        && self_exe.is_file()
    {
        let mut cmd = Command::new(self_exe);
        cmd.arg("--watch-session")
            .arg(game_exe)
            .arg(wrapper_pid.to_string())
            .arg(&token)
            .env("COPY_LAUNCHER_HOME", &root.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(mut child) = cmd.spawn() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return;
        }
    }

    let r_clone = root.clone();
    let exe_clone = game_exe.to_path_buf();
    std::thread::spawn(move || {
        run_session_watcher_blocking(&r_clone, &exe_clone, wrapper_pid, &token);
    });
}

/// Point d'entrée exécuté par `copy_launcher --watch-session` : attend la fin réelle
/// du jeu, met à jour `playtime_secs` + `last_played` et synchronise les sauvegardes
/// vers Steam.
pub fn run_session_watcher_blocking(
    root: &AppRoot,
    game_exe: &Path,
    wrapper_pid: u32,
    token: &str,
) {
    let started = Instant::now();
    let prefix_dir = root.game_prefix(game_exe);

    let mut appeared = false;
    for _ in 0..60 {
        if !is_current_prefix_generation(&prefix_dir, token) {
            return;
        }
        if game_process_running(&prefix_dir, game_exe) {
            appeared = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1200));
    }

    if appeared {
        while game_process_running(&prefix_dir, game_exe) {
            if !is_current_prefix_generation(&prefix_dir, token) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1500));
        }
    } else if wrapper_pid > 0 {
        let proc_path = PathBuf::from(format!("/proc/{wrapper_pid}"));
        while proc_path.exists() {
            if !is_current_prefix_generation(&prefix_dir, token) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1500));
        }
    }

    if !is_current_prefix_generation(&prefix_dir, token) {
        return;
    }

    let elapsed_secs = started.elapsed().as_secs();

    if let Ok(mut gl) = GameList::load(root) {
        let game_opt = gl
            .games
            .iter()
            .find(|g| crate::library::same_exe_path(&g.exe, game_exe))
            .cloned();

        if elapsed_secs >= 5 {
            gl.record_session(game_exe, elapsed_secs, root);
        }

        if let Some(game) = game_opt
            && game.sync_steam
            && crate::sync::is_prefix_steam_synced(&prefix_dir)
            && let Some(steam_pfx) = crate::sync::resolve_steam_prefix(&game.exe)
        {
            let launcher_pfx = crate::sync::effective_pfx(&prefix_dir);
            let folders = crate::sync::effective_save_folders(
                &game.save_paths,
                &launcher_pfx,
                Some(&steam_pfx),
            );
            if !folders.is_empty() {
                let bkp = root
                    .backups_dir()
                    .join(root.resolve_game_key(&game.exe))
                    .join("pre_push_steam");
                crate::sync::snapshot_saves_before_overwrite(&bkp, &steam_pfx, &folders);
                crate::sync::sync_push(&steam_pfx, &launcher_pfx, &folders);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn looks_like_proton_rejects_triton_homonym_and_accepts_valve_proton_or_elf() {
        let dir = std::env::temp_dir().join(format!("cl_proton_probe_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Faux binaire `proton` installé par pip (`triton` profiler)
        let triton = dir.join("triton_proton");
        std::fs::write(
            &triton,
            b"#!/usr/bin/env python3\nimport triton.profiler\nmain()\n",
        )
        .unwrap();
        std::fs::set_permissions(&triton, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!discovery::looks_like_proton(&triton));

        // 2. Script Proton Valve valide mais non exécutable (0644) -> rejeté
        let non_exec = dir.join("proton_noexec");
        std::fs::write(
            &non_exec,
            b"#!/usr/bin/env python3\n# STEAM_COMPAT_DATA_PATH\n",
        )
        .unwrap();
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!discovery::looks_like_proton(&non_exec));

        // 3. Vrai script Proton (0755 + STEAM_COMPAT_DATA_PATH) -> accepté
        let valve = dir.join("proton_valve");
        std::fs::write(
            &valve,
            b"#!/usr/bin/env python3\nos.environ['STEAM_COMPAT_DATA_PATH']\n",
        )
        .unwrap();
        std::fs::set_permissions(&valve, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(discovery::looks_like_proton(&valve));

        // 4. Binaire ELF compilé (0755 + \x7fELF) -> accepté
        let elf = dir.join("proton_elf");
        std::fs::write(&elf, b"\x7fELF\x02\x01\x01\x00").unwrap();
        std::fs::set_permissions(&elf, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(discovery::looks_like_proton(&elf));

        // 5. Récupération depuis `compatdata/config_info` d'un préfixe existant
        let tool_dir = dir.join("GE-Proton10-1");
        std::fs::create_dir_all(tool_dir.join("files/share/fonts")).unwrap();
        let ge_proton = tool_dir.join("proton");
        std::fs::write(&ge_proton, b"#!/bin/sh\n# wine wrapper\n").unwrap();
        std::fs::set_permissions(&ge_proton, std::fs::Permissions::from_mode(0o755)).unwrap();

        let pfx = dir.join("game_pfx");
        std::fs::create_dir_all(pfx.join("compatdata")).unwrap();
        std::fs::write(
            pfx.join("compatdata/config_info"),
            format!("10.0-1\n{}\n", tool_dir.join("files/share/fonts").display()),
        )
        .unwrap();
        assert_eq!(
            discovery::proton_from_existing_prefix(&pfx),
            Some(ge_proton)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_host_path_translates_flatpak_run_host() {
        let dir = std::env::temp_dir().join(format!("cl_host_path_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real_exe = dir.join("Game.exe");
        std::fs::write(&real_exe, b"MZ").unwrap();

        let flatpak_view = PathBuf::from(format!("/run/host{}", real_exe.display()));
        assert_eq!(resolve_host_path(&flatpak_view), real_exe);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exe_needs_wine_mono_detects_fna_and_old_clr_2_0() {
        let dir = std::env::temp_dir().join(format!("cl_mono_probe_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        // 1. Jeu FNA embarquant FNA.dll + mscorlib.dll
        let fna_dir = dir.join("fna_game");
        std::fs::create_dir_all(&fna_dir).unwrap();
        let fna_exe = fna_dir.join("Chasm.exe");
        std::fs::write(&fna_exe, b"MZ_native_stub").unwrap();
        std::fs::write(fna_dir.join("FNA.dll"), b"MZ").unwrap();
        std::fs::write(fna_dir.join("mscorlib.dll"), b"MZ").unwrap();
        assert!(env::exe_needs_wine_mono(&fna_exe));

        // 2. Bootstrapper ciblant .NET CLR v2.0.50727
        let clr2_dir = dir.join("clr2_game");
        std::fs::create_dir_all(&clr2_dir).unwrap();
        let clr2_exe = clr2_dir.join("Launcher.exe");
        std::fs::write(&clr2_exe, b"MZ\x00\x00BSJB\x01\x00v2.0.50727\x00").unwrap();
        assert!(env::exe_needs_wine_mono(&clr2_exe));

        // 3. Exécutable C++ / DirectX12 standard -> false
        let cpp_dir = dir.join("cpp_game");
        std::fs::create_dir_all(&cpp_dir).unwrap();
        let cpp_exe = cpp_dir.join("GameDX12.exe");
        std::fs::write(&cpp_exe, b"MZ\x90\x00PE\x00\x00d3d12.dll").unwrap();
        assert!(!env::exe_needs_wine_mono(&cpp_exe));

        assert_eq!(
            env::compose_dll_overrides(true, true).as_deref(),
            Some("*mscoree=b")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefix_generation_token_supersedes_previous_watcher_and_detects_sync_conflict() {
        let base = std::env::temp_dir().join(format!("cl_pfx_gen_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pfx = base.join("pfx");
        let t1 = next_prefix_generation_token(&pfx);
        assert!(is_current_prefix_generation(&pfx, &t1));
        let t2 = next_prefix_generation_token(&pfx);
        assert!(!is_current_prefix_generation(&pfx, &t1));
        assert!(is_current_prefix_generation(&pfx, &t2));

        // Test complet de détection de conflit sync_steam sur un arbre Steam simulé
        let steamapps = base.join("Steam/steamapps");
        let game_dir = steamapps.join("common/TestRPG");
        let steam_pfx = steamapps.join("compatdata/777777/pfx");
        let save_rel = "drive_c/users/steamuser/Saved Games/TestRPG";
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(steam_pfx.join(save_rel)).unwrap();
        std::fs::write(
            steamapps.join("appmanifest_777777.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\"777777\"\n\t\"installdir\"\t\"TestRPG\"\n}\n",
        )
        .unwrap();
        let exe = game_dir.join("TestRPG.exe");
        std::fs::write(&exe, b"MZ").unwrap();

        let steam_save = steam_pfx.join(save_rel).join("save.dat");
        std::fs::write(&steam_save, b"old").unwrap();
        let old_ts = SystemTime::now() - Duration::from_secs(120);
        std::fs::File::options()
            .write(true)
            .open(&steam_save)
            .unwrap()
            .set_modified(old_ts)
            .unwrap();

        let root = AppRoot(base.join("cl_root"));
        let local_save_dir = root.game_prefix(&exe).join("compatdata/pfx").join(save_rel);
        std::fs::create_dir_all(&local_save_dir).unwrap();
        std::fs::write(local_save_dir.join("save.dat"), b"newer_local").unwrap();

        let mut game = Game::with_name("Test RPG", &exe);
        game.sync_steam = true;
        // Tant que le préfixe n'a jamais été initialisé depuis Steam, aucun faux conflit ne bloque le pull initial
        assert!(!has_newer_local_saves_conflict(&root, &game));
        crate::sync::mark_prefix_steam_synced(&root.game_prefix(&exe));
        assert!(has_newer_local_saves_conflict(&root, &game));

        let _ = std::fs::remove_dir_all(&base);
    }
}
