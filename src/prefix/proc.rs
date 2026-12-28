// ============================================================================
// prefix/proc.rs — exécution isolée Proton / UMU-Launcher / Wine (+ GameMode /
//   MangoHud / env personnalisées) et suivi / arrêt fiable via `/proc`.
// ============================================================================

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use super::discovery::{
    find_proton, find_umu_run, find_wine, find_wine_flatpak_app, looks_like_proton,
    proton_from_existing_prefix, steam_install_path,
};
use super::env::{
    append_log, apply_steam_app_env, compose_dll_overrides, exe_needs_wine_mono,
    inherit_display_env, log_header, redirect_to_log, write_prefix_dxvk_conf,
};
use crate::config::Game;

/// Options runtime supplémentaires appliquées au lancement de l'exécutable du jeu.
#[derive(Debug, Clone, Default)]
pub struct LaunchExtras {
    pub use_mangohud: bool,
    pub use_gamemode: bool,
    pub use_umu: bool,
    pub custom_env: Vec<(String, String)>,
}

impl LaunchExtras {
    pub fn from_game(game: &Game) -> Self {
        Self {
            use_mangohud: game.use_mangohud,
            use_gamemode: game.use_gamemode,
            use_umu: game.use_umu,
            custom_env: game.parsed_env_vars(),
        }
    }
}

fn spawn_and_reap(mut cmd: Command, ctx: &'static str) -> Result<u32> {
    let mut child = cmd.spawn().context(ctx)?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

/// Lance un exécutable dans `prefix_dir` avec support optionnel de `umu-run`,
/// `gamemoderun`, `MangoHud` et variables d'environnement personnalisées.
pub fn run_prefixed_with_extras(
    prefix_dir: &Path,
    exe: &Path,
    proton_choice: Option<&Path>,
    args: &[String],
    extras: &LaunchExtras,
) -> Result<u32> {
    let dxvk_conf = write_prefix_dxvk_conf(prefix_dir);
    let needs_mono = exe_needs_wine_mono(exe);
    let use_gm = extras.use_gamemode && crate::deps::have("gamemoderun");

    let proton = proton_choice
        .filter(|p| looks_like_proton(p))
        .map(Path::to_path_buf)
        .or_else(|| proton_from_existing_prefix(prefix_dir))
        .or_else(find_proton);

    if let Some(proton) = proton {
        let umu_bin = if extras.use_umu && proton.to_str() != Some("/usr/bin/flatpak") {
            find_umu_run()
        } else {
            None
        };

        let mut cmd = if use_gm {
            let mut c = Command::new("gamemoderun");
            if let Some(ref umu) = umu_bin {
                c.arg(umu);
            } else {
                c.arg(&proton);
            }
            c
        } else if let Some(ref umu) = umu_bin {
            Command::new(umu)
        } else {
            Command::new(&proton)
        };

        if umu_bin.is_some() {
            cmd.arg(exe);
            if let Some(proton_dir) = proton.parent() {
                cmd.env("PROTONPATH", proton_dir);
            }
        } else {
            if proton.to_str() == Some("/usr/bin/flatpak") {
                cmd.args(["run", "--command=proton", "com.valvesoftware.Steam"]);
            }
            cmd.arg("run").arg(exe);
        }
        cmd.args(args);

        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        let compat = prefix_dir.join("compatdata");
        cmd.env("STEAM_COMPAT_DATA_PATH", &compat);
        cmd.env("WINEPREFIX", compat.join("pfx"));
        cmd.env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam_install_path());

        let appid_opt = apply_steam_app_env(&mut cmd, exe, true);
        if umu_bin.is_some() {
            let gameid = appid_opt
                .map(|id| format!("umu-{id}"))
                .unwrap_or_else(|| "0".to_string());
            cmd.env("GAMEID", gameid);
        }

        cmd.env("MANGOHUD", if extras.use_mangohud { "1" } else { "0" });

        if let Some(ref c) = dxvk_conf {
            cmd.env("DXVK_CONFIG_FILE", c);
        }
        if needs_mono {
            cmd.env("PROTON_USE_XALIA", "0");
        }
        if let Some(ov) = compose_dll_overrides(true, needs_mono) {
            cmd.env("WINEDLLOVERRIDES", ov);
        }
        for (k, v) in &extras.custom_env {
            cmd.env(k, v);
        }
        inherit_display_env(&mut cmd);

        let mut hdr = log_header(exe, prefix_dir, Some(&proton), None, args);
        if umu_bin.is_some() || use_gm || extras.use_mangohud || !extras.custom_env.is_empty() {
            hdr.push_str(&format!(
                "Extras runtime  : umu={} gamemode={} mangohud={} env={:?}\n",
                umu_bin.is_some(),
                use_gm,
                extras.use_mangohud,
                extras.custom_env
            ));
        }
        append_log(prefix_dir, &hdr);
        redirect_to_log(&mut cmd, prefix_dir);

        #[cfg(unix)]
        cmd.process_group(0);
        return spawn_and_reap(cmd, "spawn proton/umu run");
    }

    if let Some(wine) = find_wine() {
        let mut cmd = if use_gm {
            let mut c = Command::new("gamemoderun");
            c.arg(&wine);
            c
        } else {
            Command::new(&wine)
        };
        if wine.to_str() == Some("/usr/bin/flatpak") {
            let app_id = find_wine_flatpak_app().unwrap_or("org.winehq.Wine");
            cmd.arg("run").arg(app_id).arg(exe);
        } else {
            cmd.arg(exe);
        }
        cmd.args(args);
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        let wineprefix = if prefix_dir.join("compatdata").exists() {
            prefix_dir.join("compatdata").join("pfx")
        } else {
            prefix_dir.join("wine_prefix")
        };
        cmd.env("WINEPREFIX", &wineprefix);
        apply_steam_app_env(&mut cmd, exe, false);
        cmd.env("MANGOHUD", if extras.use_mangohud { "1" } else { "0" });
        if let Some(ref c) = dxvk_conf {
            cmd.env("DXVK_CONFIG_FILE", c);
        }
        if let Some(ov) = compose_dll_overrides(false, needs_mono) {
            cmd.env("WINEDLLOVERRIDES", ov);
        }
        for (k, v) in &extras.custom_env {
            cmd.env(k, v);
        }
        inherit_display_env(&mut cmd);
        append_log(
            prefix_dir,
            &log_header(exe, prefix_dir, None, Some(&wine), args),
        );
        redirect_to_log(&mut cmd, prefix_dir);
        #[cfg(unix)]
        cmd.process_group(0);
        return spawn_and_reap(cmd, "spawn wine");
    }

    anyhow::bail!("Ni Proton ni Wine trouvés — installez les dépendances (bouton « Dépendances »).")
}

pub fn stop(pid: u32) {
    let grp = format!("-{pid}");
    let _ = Command::new("kill").arg("-TERM").arg(&grp).status();
    std::thread::sleep(std::time::Duration::from_millis(400));
    let _ = Command::new("kill").arg("-KILL").arg(&grp).status();
    let _ = Command::new("kill")
        .arg("-KILL")
        .arg(pid.to_string())
        .status();
}

fn proc_matches_prefix(pid: u32, prefix_dir: &Path) -> bool {
    let Ok(env) = std::fs::read(format!("/proc/{pid}/environ")) else {
        return false;
    };
    let compat_n = prefix_dir
        .join("compatdata")
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string();
    let pfx1 = prefix_dir
        .join("compatdata/pfx")
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string();
    let pfx2 = prefix_dir
        .join("wine_prefix")
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string();
    for kv in env.split(|&b| b == 0) {
        let s = String::from_utf8_lossy(kv);
        if let Some(v) = s.strip_prefix("STEAM_COMPAT_DATA_PATH=")
            && v.trim_end_matches('/') == compat_n
        {
            return true;
        }
        if let Some(v) = s.strip_prefix("WINEPREFIX=") {
            let t = v.trim_end_matches('/');
            if t == pfx1 || t == pfx2 {
                return true;
            }
        }
    }
    false
}

fn proc_cmdline(pid: u32) -> String {
    let b = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let mut s = String::from_utf8_lossy(&b).replace('\0', " ");
    s.make_ascii_lowercase();
    s
}

fn pid_maps_dir(pid: u32, dir: &str) -> bool {
    let Ok(b) = std::fs::read(format!("/proc/{pid}/maps")) else {
        return false;
    };
    let s = String::from_utf8_lossy(&b).to_lowercase();
    s.lines().any(|l| {
        l.split_whitespace()
            .last()
            .is_some_and(|path| path.starts_with(dir) && path.ends_with(".exe"))
    })
}

fn pid_maps_exe(pid: u32, exe_name: &str) -> bool {
    let Ok(b) = std::fs::read(format!("/proc/{pid}/maps")) else {
        return false;
    };
    let s = String::from_utf8_lossy(&b).to_lowercase();
    s.lines().any(|l| {
        l.split_whitespace()
            .last()
            .is_some_and(|path| path.ends_with(exe_name))
    })
}

/// Retourne le PID Linux réel du processus Wine/Proton exécutant `exe` dans `prefix_dir`
/// (privilégie le processus qui mappe directement le `.exe` cible plutôt qu'un wrapper).
pub fn find_game_pid(prefix_dir: &Path, exe: &Path) -> Option<u32> {
    let exe_name = exe
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if exe_name.is_empty() {
        return None;
    }
    let dir_unix = exe
        .parent()
        .map(|d| format!("{}/", d.to_string_lossy().trim_end_matches('/')).to_lowercase());
    let exe_dir_key = exe.parent().map(|d| {
        let unix = d.to_string_lossy().replace('/', "\\");
        format!("z:{}\\", unix.trim_end_matches('\\')).to_lowercase()
    });
    let me = std::process::id();
    let rd = std::fs::read_dir("/proc").ok()?;
    let mut fallback: Option<u32> = None;

    for e in rd.flatten() {
        let pid_s = e.file_name().to_string_lossy().into_owned();
        if !pid_s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = pid_s.parse::<u32>() else {
            continue;
        };
        if pid == me || !proc_matches_prefix(pid, prefix_dir) {
            continue;
        }
        let comm = std::fs::read_to_string(e.path().join("comm"))
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        if pid_maps_exe(pid, &exe_name) {
            return Some(pid);
        }
        let comm_match = !comm.is_empty()
            && (comm == exe_name || (comm.len() >= 15 && exe_name.starts_with(&comm)));
        if comm_match {
            return Some(pid);
        }
        let c = proc_cmdline(pid);
        let is_wrapper = comm == "python3" || comm == "steam.exe" || comm.starts_with("pressure-");
        let cmd_match = !c.is_empty() && c.contains(&exe_name);
        let dir_match = exe_dir_key
            .as_ref()
            .is_some_and(|k| !c.is_empty() && c.contains(k.as_str()));
        if (cmd_match || dir_match) && !is_wrapper {
            fallback = Some(pid);
            continue;
        }
        if let Some(ref dir) = dir_unix
            && pid_maps_dir(pid, dir)
        {
            return Some(pid);
        }
        if (cmd_match || dir_match) && fallback.is_none() {
            fallback = Some(pid);
        }
    }
    fallback
}

pub fn game_process_running(prefix_dir: &Path, exe: &Path) -> bool {
    find_game_pid(prefix_dir, exe).is_some()
}

pub fn stop_in_prefix(prefix_dir: &Path, needle: Option<&str>) {
    let needle = needle.map(str::to_lowercase);
    let me = std::process::id();
    let mut pids: Vec<u32> = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let pid_s = e.file_name().to_string_lossy().into_owned();
            if !pid_s.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(pid) = pid_s.parse::<u32>() else {
                continue;
            };
            if pid == me || !proc_matches_prefix(pid, prefix_dir) {
                continue;
            }
            if let Some(ref n) = needle
                && !proc_cmdline(pid).contains(n)
            {
                continue;
            }
            pids.push(pid);
        }
    }
    for pid in &pids {
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status();
    }
    if !pids.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    for pid in &pids {
        let _ = Command::new("kill")
            .arg("-KILL")
            .arg(pid.to_string())
            .status();
    }
}

fn wineserver_for(proton_choice: Option<&Path>) -> Option<PathBuf> {
    let proton = proton_choice
        .filter(|p| looks_like_proton(p))
        .map(Path::to_path_buf)
        .or_else(find_proton)?;
    let ws = proton.parent()?.join("files/bin/wineserver");
    ws.is_file().then_some(ws)
}

pub fn stop_prefix(prefix_dir: &Path, proton_choice: Option<&Path>) {
    if let Some(ws) = wineserver_for(proton_choice) {
        let pfx = if prefix_dir.join("compatdata/pfx").exists() {
            prefix_dir.join("compatdata/pfx")
        } else {
            prefix_dir.join("wine_prefix")
        };
        let _ = Command::new(ws).arg("-k").env("WINEPREFIX", &pfx).status();
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    stop_in_prefix(prefix_dir, None);
}
