// ============================================================================
// prefix/discovery.rs — découverte multi-racines de Steam, Proton, UMU et Wine
//   Compatible avec Debian/Ubuntu, Flatpak, Snap et distros atomiques (Bazzite,
//   SteamOS, Silverblue : /var/home, /run/host, /var/mnt, /run/media).
// ============================================================================

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Traduit un chemin potentiellement enregistré depuis un conteneur Flatpak ou
/// une distribution atomique/immuable (`ostree`) vers un chemin hôte accessible :
/// - `/run/host/<chemin>` → `/<chemin>` (montage hôte vu depuis un sandbox Flatpak) ;
/// - `/var/home/<user>/...` ↔ `/home/<user>/...` (équivalence ostree).
///
/// Conserve le chemin logique tel quel dès qu'il existe déjà.
pub fn resolve_host_path(raw: &Path) -> PathBuf {
    if raw.exists() {
        return raw.to_path_buf();
    }
    if let Ok(rel) = raw.strip_prefix("/run/host") {
        let host_p = Path::new("/").join(rel);
        if host_p.exists() {
            return host_p;
        }
        if let Ok(vh) = host_p.strip_prefix("/var/home") {
            let alt = Path::new("/home").join(vh);
            if alt.exists() {
                return alt;
            }
        }
    }
    if let Ok(rel) = raw.strip_prefix("/var/home") {
        let alt = Path::new("/home").join(rel);
        if alt.exists() {
            return alt;
        }
    } else if let Ok(rel) = raw.strip_prefix("/home") {
        let alt = Path::new("/var/home").join(rel);
        if alt.exists() {
            return alt;
        }
    }
    raw.to_path_buf()
}

pub fn user_homes() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            homes.push(p);
        }
    };
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let h = PathBuf::from(&home);
        push(h.clone());
        if let Ok(rel) = h.strip_prefix("/home") {
            push(Path::new("/var/home").join(rel));
        } else if let Ok(rel) = h.strip_prefix("/var/home") {
            push(Path::new("/home").join(rel));
        }
    }
    if let Ok(user) = std::env::var("USER").or_else(|_| std::env::var("LOGNAME"))
        && !user.trim().is_empty()
    {
        push(PathBuf::from("/home").join(&user));
        push(PathBuf::from("/var/home").join(&user));
    }
    homes
}

pub fn mounted_game_volumes() -> Vec<PathBuf> {
    let mut vols: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push_vol = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            vols.push(p);
        }
    };

    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty());

    let mut roots: Vec<PathBuf> = vec![
        PathBuf::from("/var/mnt"),
        PathBuf::from("/mnt"),
        PathBuf::from("/run/media/system"),
    ];
    if let Some(ref u) = user {
        roots.push(PathBuf::from("/run/media").join(u));
        roots.push(PathBuf::from("/media").join(u));
    }
    roots.push(PathBuf::from("/run/media"));
    roots.push(PathBuf::from("/media"));

    for r in roots {
        let Ok(rd) = std::fs::read_dir(&r) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            if (r == Path::new("/run/media") || r == Path::new("/media"))
                && !p.join("steamapps").is_dir()
                && !p.join("SteamLibrary").is_dir()
                && !p.join("Games").is_dir()
                && let Ok(sub) = std::fs::read_dir(&p)
            {
                for se in sub.flatten() {
                    push_vol(se.path());
                }
            }
            push_vol(p);
        }
    }
    vols
}

/// Racines d'installation Steam possibles sur Linux :
/// - standard (`~/.local/share/Steam`, `~/.steam/steam`, `~/.steam/root`),
/// - Debian/Ubuntu/Mint/Zorin (`~/.steam/debian-installation`),
/// - Flatpak (`~/.var/app/com.valvesoftware.Steam/...`),
/// - Snap (`~/snap/steam/common/...`),
/// - distros atomiques (`/var/home/<user>/...`).
///
/// Dédupliquées par chemin canonique tout en conservant le chemin logique d'origine.
pub fn steam_roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            out.push(p);
        }
    };
    for h in user_homes() {
        for rel in [
            ".local/share/Steam",
            ".steam/steam",
            ".steam/debian-installation",
            ".steam/root",
            ".var/app/com.valvesoftware.Steam/data/Steam",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
            ".var/app/com.valvesoftware.Steam/.steam/steam",
            "snap/steam/common/.local/share/Steam",
            "snap/steam/common/.steam/steam",
        ] {
            push(h.join(rel));
        }
    }
    out
}

pub fn steam_libraries() -> Vec<PathBuf> {
    let mut libs: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push_lib = |raw: PathBuf| {
        let p = resolve_host_path(&raw);
        if !p.join("steamapps").is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            libs.push(p);
        }
    };

    let roots = steam_roots();
    for root in &roots {
        push_lib(root.clone());
        for vdf_rel in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
            if let Ok(txt) = std::fs::read_to_string(root.join(vdf_rel)) {
                for line in txt.lines() {
                    if let Some(p) = extract_vdf_path(line) {
                        push_lib(PathBuf::from(p));
                    }
                }
            }
        }
    }

    for vol in mounted_game_volumes() {
        push_lib(vol.clone());
        push_lib(vol.join("SteamLibrary"));
        push_lib(vol.join("Steam"));
    }
    libs
}

fn extract_vdf_path(line: &str) -> Option<String> {
    let pat = "\"path\"";
    let idx = line.find(pat)? + pat.len();
    let rest = &line[idx..];
    let start = rest.find('"')? + 1;
    let rest2 = &rest[start..];
    let end = rest2.find('"')?;
    Some(rest2[..end].replace("\\\\", "\\"))
}

pub fn steam_install_path() -> PathBuf {
    if let Some(root) = steam_roots().into_iter().next() {
        return root;
    }
    let sys = PathBuf::from("/usr/share/steam");
    if sys.join("steamapps").is_dir() || sys.exists() {
        return sys;
    }
    if let Ok(home) = std::env::var("HOME") {
        let fp = PathBuf::from(&home).join(".var/lib/flatpak/exports");
        if fp.exists() {
            return fp;
        }
    }
    PathBuf::from("/tmp")
}

/// Vrai si le fichier est un vrai lanceur Proton/Wine (et non l'outil Python Triton).
pub fn looks_like_proton(p: &Path) -> bool {
    let Ok(meta) = p.metadata() else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    let mut buf = vec![0u8; 65536];
    let Ok(mut f) = std::fs::File::open(p) else {
        return false;
    };
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    if buf.starts_with(b"\x7fELF") {
        return true;
    }
    let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
    head.contains("steam_compat_data_path") || head.contains("wine")
}

pub(super) fn compat_tools_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&canon) {
            seen_canon.push(canon);
            dirs.push(p);
        }
    };

    if let Ok(extra_env) = std::env::var("STEAM_EXTRA_COMPAT_TOOLS_PATHS") {
        for part in extra_env.split(':').filter(|s| !s.trim().is_empty()) {
            push(resolve_host_path(Path::new(part)));
        }
    }
    for root in steam_roots() {
        push(root.join("compatibilitytools.d"));
    }
    for h in user_homes() {
        push(h.join(".local/share/Steam/compatibilitytools.d"));
        push(h.join(".var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d"));
    }
    for sys in [
        "/usr/share/steam/compatibilitytools.d",
        "/usr/local/share/steam/compatibilitytools.d",
        "/run/current-system/sw/share/steam/compatibilitytools.d",
    ] {
        push(PathBuf::from(sys));
    }
    dirs
}

pub(super) fn proton_from_existing_prefix(prefix_dir: &Path) -> Option<PathBuf> {
    let info = std::fs::read_to_string(prefix_dir.join("compatdata/config_info")).ok()?;
    let fonts_line = info.lines().nth(1)?.trim();
    if fonts_line.is_empty() {
        return None;
    }
    for anc in Path::new(fonts_line).ancestors().skip(1).take(4) {
        let cand = anc.join("proton");
        if looks_like_proton(&cand) {
            return Some(cand);
        }
    }
    None
}

fn steam_common_protons() -> Vec<PathBuf> {
    let mut found: Vec<(i32, String, PathBuf)> = Vec::new();
    for lib in steam_libraries() {
        let common = lib.join("steamapps/common");
        let Ok(rd) = std::fs::read_dir(&common) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let low = name.to_lowercase();
            if !low.starts_with("proton") {
                continue;
            }
            let p = e.path().join("proton");
            if looks_like_proton(&p) {
                let prio = if low.contains("experimental") {
                    0
                } else if low.contains("hotfix") {
                    1
                } else {
                    2
                };
                found.push((prio, low, p));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut out = Vec::new();
    for (_, _, p) in found {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

pub fn find_proton() -> Option<PathBuf> {
    let mut cachyos_candidates: Vec<(u8, String, PathBuf)> = Vec::new();
    let mut other_ct_candidates: Vec<(u8, String, PathBuf)> = Vec::new();

    for ctdir in compat_tools_dirs() {
        if let Ok(tools) = std::fs::read_dir(&ctdir) {
            for t in tools.flatten() {
                let orig = t.file_name().to_string_lossy().to_string();
                let lower = orig.to_lowercase();
                let p = ctdir.join(&orig).join("proton");
                if !looks_like_proton(&p) {
                    continue;
                }
                if lower.contains("cachyos") {
                    let rank = if lower.contains("slr") {
                        0
                    } else if lower.contains("latest") || lower.contains("new") {
                        1
                    } else {
                        2
                    };
                    cachyos_candidates.push((rank, lower, p));
                } else {
                    let rank = if lower.contains("ge-proton")
                        || lower.contains("proton-ge")
                        || lower.contains("umu")
                    {
                        0
                    } else {
                        1
                    };
                    other_ct_candidates.push((rank, lower, p));
                }
            }
        }
    }
    cachyos_candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if let Some((_, _, p)) = cachyos_candidates.into_iter().next() {
        return Some(p);
    }
    other_ct_candidates.sort_by(|a, b| b.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    if let Some((_, _, p)) = other_ct_candidates.into_iter().next() {
        return Some(p);
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':').filter(|d| !d.is_empty()) {
            let p = Path::new(dir).join("proton");
            if looks_like_proton(&p) {
                return Some(p);
            }
        }
    }
    let usr_proton = PathBuf::from("/usr/bin/proton");
    if looks_like_proton(&usr_proton) {
        return Some(usr_proton);
    }
    if let Some(p) = steam_common_protons().into_iter().next() {
        return Some(p);
    }

    let fp = PathBuf::from("/usr/bin/flatpak");
    if fp.exists()
        && Command::new(&fp)
            .args(["run", "--command=proton", "com.valvesoftware.Steam"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    {
        return Some(fp);
    }
    None
}

pub fn list_proton() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if looks_like_proton(&p) {
            let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
            if !out
                .iter()
                .any(|x| x.canonicalize().unwrap_or_else(|_| x.clone()) == canon)
            {
                out.push(p);
            }
        }
    };
    for ctdir in compat_tools_dirs() {
        if let Ok(tools) = std::fs::read_dir(&ctdir) {
            let mut names: Vec<String> = tools
                .flatten()
                .map(|t| t.file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            for n in names {
                add(ctdir.join(n).join("proton"));
            }
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':').filter(|d| !d.is_empty()) {
            add(Path::new(dir).join("proton"));
        }
    }
    add(PathBuf::from("/usr/bin/proton"));
    for p in steam_common_protons() {
        add(p);
    }
    out
}

/// Trouve `umu-run` (UMU-Launcher — exécution Proton dans le Steam Linux Runtime).
pub fn find_umu_run() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':').filter(|d| !d.is_empty()) {
            let cand = Path::new(dir).join("umu-run");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let usr = PathBuf::from("/usr/bin/umu-run");
    usr.is_file().then_some(usr)
}

pub(super) fn find_wine_flatpak_app() -> Option<&'static str> {
    const FLATPAKS: [&str; 2] = ["org.winehq.Wine", "com.github.Matias_winehq"];
    if !Path::new("/usr/bin/flatpak").exists() {
        return None;
    }
    let out = Command::new("/usr/bin/flatpak")
        .args(["list", "--app", "--columns=application"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let apps = String::from_utf8_lossy(&out.stdout).to_lowercase();
    FLATPAKS.into_iter().find(|app| {
        let needle = app.to_lowercase();
        apps.lines().any(|l| l.trim() == needle) || apps.contains(&needle)
    })
}

pub fn find_wine() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':').filter(|d| !d.is_empty()) {
            let cand = Path::new(dir).join("wine");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let usr_wine = PathBuf::from("/usr/bin/wine");
    if usr_wine.is_file() {
        return Some(usr_wine);
    }
    if find_wine_flatpak_app().is_some() {
        return Some(PathBuf::from("/usr/bin/flatpak"));
    }
    None
}

pub(super) fn steam_game_context(exe: &Path) -> Option<(String, Option<PathBuf>, Option<PathBuf>)> {
    let manifest_ctx = || -> Option<(String, PathBuf, PathBuf)> {
        let steamapps = exe
            .ancestors()
            .find(|a| a.file_name().is_some_and(|f| f == "steamapps"))?
            .to_path_buf();
        let rd = std::fs::read_dir(&steamapps).ok()?;
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().into_owned();
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                continue;
            }
            let Ok(txt) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let (Some(installdir), Some(appid)) =
                (vdf_kv(&txt, "installdir"), vdf_kv(&txt, "appid"))
            else {
                continue;
            };
            let gdir = steamapps.join("common").join(&installdir);
            if !appid.is_empty() && exe.starts_with(&gdir) {
                return Some((appid, gdir, steamapps));
            }
        }
        None
    };

    if let Some((appid, gdir, steamapps)) = manifest_ctx() {
        return Some((appid, Some(gdir), Some(steamapps)));
    }
    for anc in exe.ancestors().skip(1).take(3) {
        if let Ok(txt) = std::fs::read_to_string(anc.join("steam_appid.txt")) {
            let id = txt.trim();
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                return Some((id.to_string(), Some(anc.to_path_buf()), None));
            }
        }
    }
    None
}

fn vdf_kv(txt: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    txt.lines().find_map(|line| {
        let rest = &line[line.find(&pat)? + pat.len()..];
        let rest2 = &rest[rest.find('"')? + 1..];
        Some(rest2[..rest2.find('"')?].to_string())
    })
}

pub fn is_steam_game(exe: &Path) -> bool {
    steam_game_context(exe).is_some() || exe.to_string_lossy().contains("/steamapps/")
}

pub fn steam_appid(exe: &Path) -> Option<String> {
    steam_game_context(exe).map(|(id, _, _)| id)
}

pub fn start_steam_background() -> bool {
    Command::new("steam")
        .arg("-silent")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|mut child| {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        })
        .unwrap_or(false)
}

pub fn steam_client_running() -> bool {
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in rd.flatten() {
        let pid = entry.file_name();
        let pid = pid.to_string_lossy();
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
            let comm = comm.trim();
            if comm == "steam" || comm == "steamwebhelper" {
                return true;
            }
        }
    }
    false
}
