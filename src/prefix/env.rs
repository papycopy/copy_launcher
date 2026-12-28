// ============================================================================
// prefix/env.rs — propagation de l'environnement X11/Wayland, variables Steam
//   (sans pollution du dossier d'installation), détection Mono/FNA et journaux.
// ============================================================================

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::discovery::steam_game_context;

pub fn log_path_for_prefix(prefix_dir: &Path) -> Option<PathBuf> {
    let root = prefix_dir.parent()?.parent()?;
    let name = prefix_dir.file_name()?;
    Some(
        root.join("logs")
            .join(format!("{}.log", name.to_string_lossy())),
    )
}

pub fn append_log(prefix_dir: &Path, text: &str) {
    let Some(log) = log_path_for_prefix(prefix_dir) else {
        return;
    };
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
    {
        let _ = f.write_all(text.as_bytes());
        let _ = f.flush();
    }
}

pub fn redirect_to_log(cmd: &mut Command, prefix_dir: &Path) -> bool {
    let Some(log) = log_path_for_prefix(prefix_dir) else {
        return false;
    };
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
    else {
        return false;
    };
    let Ok(f2) = f.try_clone() else {
        return false;
    };
    cmd.stdout(Stdio::from(f));
    cmd.stderr(Stdio::from(f2));
    true
}

pub fn distro_info() -> String {
    let raw = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let get = |key: &str| -> Option<String> {
        raw.lines().find_map(|l| {
            l.strip_prefix(&format!("{key}="))
                .map(|v| v.trim().trim_matches('"').to_string())
        })
    };
    let pretty = get("PRETTY_NAME");
    let id = get("ID");
    let ver = get("VERSION_ID").or_else(|| get("VERSION"));
    let mut parts: Vec<String> = Vec::new();
    if let Some(p) = pretty {
        parts.push(p);
    } else if let Some(i) = &id {
        parts.push(i.clone());
    }
    if let Some(v) = ver
        && !parts.iter().any(|p| p.contains(&v))
    {
        parts.push(format!("version {v}"));
    }
    if let Some(i) = id
        && !parts
            .iter()
            .any(|p| p.to_lowercase().contains(&i.to_lowercase()))
    {
        parts.push(format!("id {i}"));
    }
    if let Ok(k) = std::fs::read_to_string("/proc/sys/kernel/osrelease") {
        let k = k.trim();
        if !k.is_empty() {
            parts.push(format!("noyau {k}"));
        }
    }
    if parts.is_empty() {
        "distribution inconnue".to_string()
    } else {
        parts.join(" — ")
    }
}

fn proton_version(proton: &Path) -> String {
    if proton.to_str() == Some("/usr/bin/flatpak") {
        return "Proton via flatpak (com.valvesoftware.Steam)".to_string();
    }
    if let Some(dir) = proton.parent() {
        if let Ok(txt) = std::fs::read_to_string(dir.join("version"))
            && let Some(line) = txt.lines().map(str::trim).find(|l| !l.is_empty())
        {
            return line.to_string();
        }
        if let Some(name) = dir.file_name() {
            return name.to_string_lossy().into_owned();
        }
    }
    proton.display().to_string()
}

pub fn log_header(
    exe: &Path,
    prefix_dir: &Path,
    proton: Option<&Path>,
    wine: Option<&Path>,
    args: &[String],
) -> String {
    let now = Command::new("date")
        .arg("+%Y-%m-%d %H:%M:%S %Z")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let mut s = String::new();
    s.push_str("\n============================================================\n");
    s.push_str(&format!("Lancement       : {now}\n"));
    s.push_str(&format!(
        "Copy Launcher   : version {}\n",
        crate::config::VERSION
    ));
    s.push_str(&format!("Distribution    : {}\n", distro_info()));
    s.push_str(&format!("Jeu             : {}\n", exe.display()));
    s.push_str(&format!("Préfixe         : {}\n", prefix_dir.display()));
    if let Some(p) = proton {
        s.push_str(&format!(
            "Proton          : {} ({})\n",
            proton_version(p),
            p.display()
        ));
    } else if let Some(w) = wine {
        s.push_str(&format!(
            "Wine            : {} (aucun Proton trouvé)\n",
            w.display()
        ));
    } else {
        s.push_str("Moteur          : aucun Proton ni Wine trouvé\n");
    }
    if !args.is_empty() {
        s.push_str(&format!("Options lancement: {}\n", args.join(" ")));
    }
    s.push_str("============================================================\n");
    s
}

pub(super) fn inherit_display_env(cmd: &mut Command) {
    let have_display = std::env::var("DISPLAY").is_ok();
    let have_wayland = std::env::var("WAYLAND_DISPLAY").is_ok();
    if !have_display && !have_wayland {
        if xorg_listening_on(0) {
            cmd.env("DISPLAY", ":0");
        } else if let Some(uid) = user_uid() {
            let runtime_dir = PathBuf::from(format!("/run/user/{uid}"));
            if runtime_dir.is_dir() {
                cmd.env("XDG_RUNTIME_DIR", &runtime_dir);
            }
        }
    }

    if std::env::var("XAUTHORITY").is_err() {
        let mut found: Option<PathBuf> = None;
        if let Ok(home) = std::env::var("HOME") {
            for name in [".Xauthority", ".Xauthority-c"] {
                let p = PathBuf::from(&home).join(name);
                if p.exists() {
                    found = Some(p);
                    break;
                }
            }
        }
        if found.is_none()
            && let Some(uid) = user_uid()
        {
            let cand = PathBuf::from(format!("/home/user{uid}/.Xauthority"));
            if cand.exists() {
                found = Some(cand);
            }
        }
        if let Some(p) = found {
            cmd.env("XAUTHORITY", &p);
        }
    }

    if std::env::var("XDG_RUNTIME_DIR").is_err()
        && let Some(uid) = user_uid()
    {
        let p = PathBuf::from(format!("/run/user/{uid}"));
        if p.exists() {
            cmd.env("XDG_RUNTIME_DIR", &p);
        }
    }

    if std::env::var("XDG_SESSION_TYPE").is_err() {
        let kind = if have_wayland && !have_display {
            "wayland"
        } else {
            "x11"
        };
        cmd.env("XDG_SESSION_TYPE", kind);
    }

    if std::env::var("WAYLAND_DISPLAY").is_err()
        && let Some(wd) = find_wayland_display()
    {
        cmd.env("WAYLAND_DISPLAY", &wd);
    }
}

fn xorg_listening_on(display: u32) -> bool {
    Path::new(&format!("/tmp/.X{display}-lock")).is_file()
}

fn find_wayland_display() -> Option<String> {
    let uid = user_uid()?;
    for name in ["wayland-0", "wayland-1"] {
        let p = PathBuf::from(format!("/run/user/{uid}/{name}"));
        if p.exists() {
            return Some(name.to_string());
        }
    }
    None
}

fn user_uid() -> Option<u32> {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:")
                && let Some(first) = rest.split_whitespace().next()
                && let Ok(uid) = first.parse::<u32>()
            {
                return Some(uid);
            }
        }
    }
    Command::new("id").arg("-u").output().ok().and_then(|o| {
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse::<u32>()
            .ok()
    })
}

pub(super) fn compose_dll_overrides(for_proton: bool, old_clr: bool) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let inherited = std::env::var("WINEDLLOVERRIDES")
        .ok()
        .map(|s| s.trim().trim_end_matches(';').to_string())
        .filter(|s| !s.is_empty());
    if let Some(inh) = inherited {
        parts.push(inh);
        if for_proton {
            parts.push("d3d11=n;d3d9=n;d3d10core=n;dxgi=n".to_string());
        }
    }
    if old_clr {
        parts.push("*mscoree=b".to_string());
    }
    (!parts.is_empty()).then(|| parts.join(";"))
}

/// Injecte l'environnement Steam (`SteamAppId`, `SteamGameId`, `STEAM_COMPAT_APP_ID`,
/// chemins de bibliothèque) sans jamais écrire de fichier permanent `steam_appid.txt`
/// dans le dossier d'installation `steamapps/common/` de l'utilisateur.
pub(super) fn apply_steam_app_env(
    cmd: &mut Command,
    exe: &Path,
    for_proton: bool,
) -> Option<String> {
    let (appid, install_dir, steamapps_dir) = steam_game_context(exe)?;
    cmd.env("SteamAppId", &appid);
    cmd.env("SteamGameId", &appid);
    cmd.env("STEAM_COMPAT_APP_ID", &appid);
    if for_proton {
        if let Some(ref gdir) = install_dir {
            cmd.env("STEAM_COMPAT_INSTALL_PATH", gdir);
        }
        if let Some(ref sapps) = steamapps_dir {
            cmd.env("STEAM_COMPAT_LIBRARY_PATHS", sapps);
        }
    }
    Some(appid)
}

pub(super) fn exe_needs_wine_mono(exe: &Path) -> bool {
    if let Some(dir) = exe.parent() {
        let has_mono_runtime = dir.join("monoconfig").is_file()
            || dir.join("monomachineconfig").is_file()
            || dir.join("Mono.Posix.dll").is_file()
            || (dir.join("FNA.dll").is_file() && dir.join("mscorlib.dll").is_file());
        if has_mono_runtime {
            return true;
        }
    }
    exe_targets_old_clr(exe)
}

fn exe_targets_old_clr(exe: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(exe) else {
        return false;
    };
    let mut buf = vec![0u8; 2 * 1024 * 1024];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    let data = &buf[..n];
    [&b"v2.0.50727"[..], &b"v1.1.4322"[..], &b"v1.0.3705"[..]]
        .iter()
        .any(|tag| data.windows(tag.len()).any(|w| w == *tag))
}

pub(super) fn write_prefix_dxvk_conf(prefix_dir: &Path) -> Option<PathBuf> {
    let path = prefix_dir.join("dxvk.conf");
    if path.exists() {
        return Some(path);
    }
    let inherited = std::env::var("DXVK_CONFIG_FILE").ok()?;
    let content = std::fs::read_to_string(&inherited).ok()?;
    std::fs::write(&path, &content).ok()?;
    Some(path)
}
