// ============================================================================
// library.rs — détection des jeux installés via d'autres launchers :
//   Steam (bibliothèques + appmanifest + disques secondaires atomiques),
//   Heroic Games Launcher (système + Flatpak .hgl, Epic/GOG/Amazon/Sideload),
//   Faugus Launcher (système + Flatpak), Lutris (système + Flatpak) et
//   Bottles (système + Flatpak).
//   Compatible avec les distributions atomiques/immuables (Bazzite, SteamOS,
//   Fedora Silverblue/Kinoite, MicroOS : /var/home, /run/host, /var/mnt, /run/media).
// ============================================================================

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Un jeu trouvé dans un launcher externe.
#[derive(Debug, Clone)]
pub struct FoundGame {
    /// « Steam », « Heroic », « Lutris », « Bottles » ou « Faugus »
    pub source: &'static str,
    pub name: String,
    pub exe: PathBuf,
}

/// Compare deux chemins d'exécutables en tenant compte des alias `/home` ↔ `/var/home`
/// et des liens symboliques (`~/.steam/steam` ↔ `~/.steam/debian-installation`).
pub fn same_exe_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Scanne tous les launchers supportés, déduplique par chemin canonique d'exe
/// (tout en conservant le chemin logique d'origine) et trie par source puis nom.
pub fn scan_all() -> Vec<FoundGame> {
    let mut v = Vec::new();
    v.extend(scan_steam());
    v.extend(scan_heroic());
    v.extend(scan_heroic_folders());
    v.extend(scan_lutris());
    v.extend(scan_bottles());
    v.extend(scan_faugus());
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    v.retain(|g| {
        let key = g.exe.canonicalize().unwrap_or_else(|_| g.exe.clone());
        if seen_canon.contains(&key) {
            false
        } else {
            seen_canon.push(key);
            true
        }
    });
    let order = |s: &str| match s {
        "Steam" => 0,
        "Heroic" => 1,
        "Lutris" => 2,
        "Bottles" => 3,
        _ => 4,
    };
    v.sort_by(|a, b| {
        order(a.source)
            .cmp(&order(b.source))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    v
}

// ------------------------------------------------------------------ Steam --

/// Valeur d'une clé VDF sur une seule ligne : `"clé"\t\t"valeur"`.
fn vdf_value(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let idx = line.find(&pat)? + pat.len();
    let rest = &line[idx..];
    let start = rest.find('"')? + 1;
    let rest2 = &rest[start..];
    let end = rest2.find('"')?;
    Some(rest2[..end].to_string())
}

/// Noms d'applications Steam qui ne sont pas des jeux.
fn is_steam_junk(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("steamworks")
        || n.starts_with("proton")
        || n.contains("steam linux runtime")
        || n.contains("steam client")
}

/// Jeu Steam installé en version Linux native (sans exécutable Windows `.exe`),
/// affiché à titre informatif dans la recherche afin d'expliquer pourquoi il
/// faut activer Proton dans Steam si l'on souhaite utiliser la version Windows.
#[derive(Debug, Clone)]
pub struct NativeLinuxSteamGame {
    pub name: String,
    pub dir: PathBuf,
}

fn scan_steam() -> Vec<FoundGame> {
    let mut out = Vec::new();
    for lib in crate::prefix::steam_libraries() {
        let steamapps = lib.join("steamapps");
        let Ok(rd) = std::fs::read_dir(&steamapps) else {
            continue;
        };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                continue;
            }
            let Ok(txt) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let name = txt
                .lines()
                .filter_map(|l| vdf_value(l, "name"))
                .next()
                .unwrap_or_default()
                .trim()
                .to_string();
            let installdir = txt
                .lines()
                .filter_map(|l| vdf_value(l, "installdir"))
                .next()
                .unwrap_or_default();
            if name.is_empty() || installdir.is_empty() || is_steam_junk(&name) {
                continue;
            }
            let gdir = steamapps.join("common").join(&installdir);
            if let Some(exe) = best_exe(&gdir, &name) {
                out.push(FoundGame {
                    source: "Steam",
                    name,
                    exe,
                });
            }
        }
    }
    out
}

/// Détecte les jeux Steam présents dans `steamapps/` qui ont été téléchargés
/// sous forme de dépôt Linux natif (ELF, sans aucun `.exe` Windows).
pub fn scan_steam_linux_native() -> Vec<NativeLinuxSteamGame> {
    let mut out = Vec::new();
    let mut seen_dirs: Vec<PathBuf> = Vec::new();
    for lib in crate::prefix::steam_libraries() {
        let steamapps = lib.join("steamapps");
        let Ok(rd) = std::fs::read_dir(&steamapps) else {
            continue;
        };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                continue;
            }
            let Ok(txt) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let name = txt
                .lines()
                .filter_map(|l| vdf_value(l, "name"))
                .next()
                .unwrap_or_default()
                .trim()
                .to_string();
            let installdir = txt
                .lines()
                .filter_map(|l| vdf_value(l, "installdir"))
                .next()
                .unwrap_or_default();
            if name.is_empty() || installdir.is_empty() || is_steam_junk(&name) {
                continue;
            }
            let gdir = steamapps.join("common").join(&installdir);
            if !gdir.is_dir() || best_exe(&gdir, &name).is_some() {
                continue;
            }
            // Vérifie que le dossier contient bien des fichiers installés (pas un dossier vide)
            let has_files = std::fs::read_dir(&gdir)
                .map(|mut d| d.next().is_some())
                .unwrap_or(false);
            if has_files && !seen_dirs.contains(&gdir) {
                seen_dirs.push(gdir.clone());
                out.push(NativeLinuxSteamGame { name, dir: gdir });
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

// ------------------------------------------------------------------ Heroic --

fn scan_heroic() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    for h in crate::prefix::user_homes() {
        for rel in [
            ".config/heroic",
            // Identifiant Flathub officiel de Heroic Games Launcher : com.heroicgameslauncher.hgl
            ".var/app/com.heroicgameslauncher.hgl/config/heroic",
            // Ancien fallback conservé par compatibilité
            ".var/app/com.heroicgameslauncher.hfg/config/heroic",
        ] {
            let p = h.join(rel);
            if p.is_dir() {
                let c = p.canonicalize().unwrap_or_else(|_| p.clone());
                if !seen_canon.contains(&c) {
                    seen_canon.push(c);
                    roots.push(p);
                }
            }
        }
    }
    for root in roots {
        for sub in [
            "legendaryConfig",
            "gog_store",
            "nile_config",
            "sideload_apps",
        ] {
            let dir = root.join(sub);
            if !dir.is_dir() {
                continue;
            }
            let mut files = Vec::new();
            json_files(&dir, 4, &mut files);
            for f in files {
                let Ok(txt) = std::fs::read_to_string(&f) else {
                    continue;
                };
                let Ok(v) = serde_json::from_str::<Value>(&txt) else {
                    continue;
                };
                out.extend(heroic_games_from_json(&v, &f));
            }
        }
    }
    out
}

/// Collecte les fichiers *.json sous un dossier (récursif, profondeur bornée).
fn json_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            json_files(&p, depth - 1, out);
        } else if p.extension().map(|x| x == "json").unwrap_or(false) {
            out.push(p);
        }
    }
}

/// Un fichier JSON Heroic peut décrire UN jeu ou une LISTE de jeux
/// (ex. gog_store/installed.json = {"installed": [...]}).
fn heroic_games_from_json(v: &Value, file: &Path) -> Vec<FoundGame> {
    let mut out = Vec::new();
    match v {
        Value::Array(items) => {
            for it in items {
                if let Some(fg) = heroic_game_from_json(it, file) {
                    out.push(fg);
                }
            }
        }
        Value::Object(m) => {
            if let Some(items) = m.get("installed").and_then(|x| x.as_array()) {
                for it in items {
                    if let Some(fg) = heroic_game_from_json(it, file) {
                        out.push(fg);
                    }
                }
            } else if let Some(fg) = heroic_game_from_json(v, file) {
                out.push(fg);
            }
        }
        _ => {}
    }
    out
}

/// Le schéma des JSON Heroic variant selon les versions : on collecte les
/// paires (clé, valeur texte), on prend un nom connu et un chemin existant.
fn heroic_game_from_json(v: &Value, file: &Path) -> Option<FoundGame> {
    let mut name: Option<String> = None;
    let mut paths: Vec<String> = Vec::new();
    collect_strings(v, &mut |k, s| {
        let kl = k.to_lowercase();
        if name.is_none()
            && (kl == "appname"
                || kl == "title"
                || kl == "name"
                || kl == "game_name"
                || kl == "displayname")
            && !s.trim().is_empty()
        {
            name = Some(s.trim().to_string());
        }
        if s.starts_with('/') {
            paths.push(s.to_string());
        }
    });
    let name = name.or_else(|| file.file_stem().map(|f| f.to_string_lossy().into_owned()))?;
    for p in &paths {
        let pb = crate::prefix::resolve_host_path(Path::new(p));
        if pb.is_dir() {
            if let Some(exe) = best_exe(&pb, &name) {
                return Some(FoundGame {
                    source: "Heroic",
                    name,
                    exe,
                });
            }
        } else if pb.is_file()
            && pb
                .extension()
                .map(|x| x.to_string_lossy().eq_ignore_ascii_case("exe"))
                .unwrap_or(false)
        {
            return Some(FoundGame {
                source: "Heroic",
                name,
                exe: pb,
            });
        }
    }
    None
}

fn collect_strings(v: &Value, f: &mut dyn FnMut(&str, &str)) {
    match v {
        Value::Object(m) => {
            for (k, val) in m {
                match val {
                    Value::String(s) => f(k, s),
                    other => collect_strings(other, f),
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                collect_strings(x, f);
            }
        }
        _ => {}
    }
}

/// Jeux Heroic installés sur le disque mais absents de l'index JSON :
/// couvre `~/Games/Heroic`, le dossier sandboxé Flatpak
/// `~/.var/app/com.heroicgameslauncher.hgl/Games/Heroic`, ainsi que les disques
/// secondaires montés sur distros atomiques (`/var/mnt/*`, `/run/media/*`…).
fn scan_heroic_folders() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    let mut push_root = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let c = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !seen_canon.contains(&c) {
            seen_canon.push(c);
            roots.push(p);
        }
    };
    for h in crate::prefix::user_homes() {
        push_root(h.join("Games/Heroic"));
        push_root(h.join(".var/app/com.heroicgameslauncher.hgl/Games/Heroic"));
    }
    for vol in crate::prefix::mounted_game_volumes() {
        push_root(vol.join("Games/Heroic"));
        push_root(vol.join("Heroic"));
    }

    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let n = name.to_lowercase();
            if n == "prefixes" || n == "downloads" || n == "shortcuts" || n.starts_with('.') {
                continue;
            }
            if let Some(exe) = best_exe(&p, &name) {
                out.push(FoundGame {
                    source: "Heroic",
                    name,
                    exe,
                });
            }
        }
    }
    out
}

// ------------------------------------------------------------------ Lutris --

/// Scanne les fichiers de configuration YAML de Lutris (installation native et
/// Flatpak `net.lutris.Lutris`, fréquent sur Bazzite/Silverblue/SteamOS).
fn scan_lutris() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    for h in crate::prefix::user_homes() {
        for rel in [
            ".config/lutris/games",
            ".local/share/lutris/games",
            ".var/app/net.lutris.Lutris/config/lutris/games",
            ".var/app/net.lutris.Lutris/data/lutris/games",
        ] {
            let d = h.join(rel);
            if d.is_dir() {
                let c = d.canonicalize().unwrap_or_else(|_| d.clone());
                if !seen_canon.contains(&c) {
                    seen_canon.push(c);
                    dirs.push(d);
                }
            }
        }
    }
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let is_yml = p
                .extension()
                .map(|x| {
                    let s = x.to_string_lossy();
                    s.eq_ignore_ascii_case("yml") || s.eq_ignore_ascii_case("yaml")
                })
                .unwrap_or(false);
            if !is_yml {
                continue;
            }
            let Ok(txt) = std::fs::read_to_string(&p) else {
                continue;
            };
            if let Some(fg) = parse_lutris_yaml(&txt, &p) {
                out.push(fg);
            }
        }
    }
    out
}

fn parse_lutris_yaml(txt: &str, file: &Path) -> Option<FoundGame> {
    let mut exe_raw: Option<String> = None;
    let mut name: Option<String> = None;
    for line in txt.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if let Some(v) = trimmed.strip_prefix("exe:") {
            let val = unquote_yaml_scalar(v);
            if !val.is_empty() {
                exe_raw = Some(val);
            }
        } else if name.is_none()
            && !line.starts_with(' ')
            && !line.starts_with('\t')
            && let Some(v) = trimmed.strip_prefix("name:")
        {
            let val = unquote_yaml_scalar(v);
            if !val.is_empty() {
                name = Some(val);
            }
        }
    }
    let exe_str = exe_raw?;
    let resolved = crate::prefix::resolve_host_path(Path::new(&exe_str));
    if !is_exe_file(&resolved) {
        return None;
    }
    let title = name.unwrap_or_else(|| {
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        // Retire le suffixe timestamp Lutris (`mon-jeu-1712345678` → `Mon Jeu`)
        let clean = match stem.rsplit_once('-') {
            Some((prefix, ts)) if ts.len() >= 8 && ts.bytes().all(|b| b.is_ascii_digit()) => prefix,
            _ => &stem,
        };
        clean
            .split('-')
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut c = w.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    });
    if title.is_empty() {
        return None;
    }
    Some(FoundGame {
        source: "Lutris",
        name: title,
        exe: resolved,
    })
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let t = raw.trim();
    if ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
        && t.len() >= 2
    {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

// ----------------------------------------------------------------- Bottles --

/// Scanne les bouteilles Bottles (installation native et Flatpak `com.usebottles.bottles`,
/// très répandu sur Fedora Silverblue / Kinoite / Bazzite).
fn scan_bottles() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    for h in crate::prefix::user_homes() {
        for rel in [
            ".local/share/bottles/bottles",
            ".var/app/com.usebottles.bottles/data/bottles/bottles",
        ] {
            let d = h.join(rel);
            if d.is_dir() {
                let c = d.canonicalize().unwrap_or_else(|_| d.clone());
                if !seen_canon.contains(&c) {
                    seen_canon.push(c);
                    roots.push(d);
                }
            }
        }
    }
    for bottles_dir in roots {
        let Ok(rd) = std::fs::read_dir(&bottles_dir) else {
            continue;
        };
        for b in rd.flatten() {
            let bottle_path = b.path();
            let yml = bottle_path.join("bottle.yml");
            let Ok(txt) = std::fs::read_to_string(&yml) else {
                continue;
            };
            out.extend(parse_bottle_yaml(&txt, &bottle_path));
        }
    }
    out
}

fn parse_bottle_yaml(txt: &str, bottle_dir: &Path) -> Vec<FoundGame> {
    let mut out = Vec::new();
    let mut in_ext = false;
    let mut cur_name: Option<String> = None;
    let mut cur_path: Option<String> = None;

    let flush = |name: Option<String>, path: Option<String>, out: &mut Vec<FoundGame>| {
        let (Some(nm), Some(raw_p)) = (name, path) else {
            return;
        };
        let resolved =
            if raw_p.starts_with("C:\\") || raw_p.starts_with("c:\\") || raw_p.starts_with("C:/") {
                let rel = raw_p[3..].replace('\\', "/");
                bottle_dir.join("drive_c").join(rel)
            } else {
                crate::prefix::resolve_host_path(Path::new(&raw_p))
            };
        if is_exe_file(&resolved) && !is_junk_exe(&resolved) {
            out.push(FoundGame {
                source: "Bottles",
                name: nm,
                exe: resolved,
            });
        }
    };

    for line in txt.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') {
            if in_ext {
                flush(cur_name.take(), cur_path.take(), &mut out);
            }
            in_ext = line.trim_start().starts_with("External_Programs:");
            continue;
        }
        if !in_ext {
            continue;
        }
        let indent = line.bytes().take_while(|&b| b == b' ').count();
        let trimmed = line.trim();
        if indent == 2 && trimmed.ends_with(':') {
            flush(cur_name.take(), cur_path.take(), &mut out);
        } else if let Some(v) = trimmed.strip_prefix("name:") {
            let s = unquote_yaml_scalar(v);
            if !s.is_empty() {
                cur_name = Some(s);
            }
        } else if let Some(v) = trimmed.strip_prefix("path:") {
            let s = unquote_yaml_scalar(v);
            if !s.is_empty() {
                cur_path = Some(s);
            }
        }
    }
    if in_ext {
        flush(cur_name, cur_path, &mut out);
    }
    out
}

// ------------------------------------------------------------------ Faugus --

fn scan_faugus() -> Vec<FoundGame> {
    let mut out = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut seen_canon: Vec<PathBuf> = Vec::new();
    for h in crate::prefix::user_homes() {
        for rel in [
            ".config/faugus-launcher/games.json",
            ".local/share/faugus-launcher/games.json",
            ".var/app/io.github.Faugus.faugus-launcher/data/faugus-launcher/games.json",
            ".var/app/io.github.Faugus.faugus-launcher/config/faugus-launcher/games.json",
        ] {
            let f = h.join(rel);
            if f.is_file() {
                let c = f.canonicalize().unwrap_or_else(|_| f.clone());
                if !seen_canon.contains(&c) {
                    seen_canon.push(c);
                    files.push(f);
                }
            }
        }
    }
    for f in files {
        let Ok(txt) = std::fs::read_to_string(&f) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&txt) else {
            continue;
        };
        let items: Vec<Value> = match &v {
            Value::Array(a) => a.clone(),
            Value::Object(m) => m
                .get("games")
                .and_then(|g| g.as_array())
                .cloned()
                .unwrap_or_default(),
            _ => continue,
        };
        for it in items {
            let title = it
                .get("title")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .trim();
            let path = it.get("path").and_then(|p| p.as_str()).unwrap_or("");
            let hidden = it.get("hidden").and_then(|x| x.as_bool()).unwrap_or(false);
            if title.is_empty() || path.is_empty() || hidden {
                continue;
            }
            let pb = crate::prefix::resolve_host_path(Path::new(path));
            let exe = if pb.is_dir() {
                best_exe(&pb, title)
            } else if pb.is_file() {
                Some(pb)
            } else {
                None
            };
            if let Some(exe) = exe {
                out.push(FoundGame {
                    source: "Faugus",
                    name: title.to_string(),
                    exe,
                });
            }
        }
    }
    out
}

// ------------------------------------------------------------------- commun --

/// Noms d'exécutables auxiliaires (anti-triche, crash handlers, redistribuables)
/// qui ne sont jamais le jeu lui-même.
fn is_junk_exe(p: &Path) -> bool {
    let n = p
        .file_name()
        .map(|f| f.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    [
        "unins",
        "vcredist",
        "dxsetup",
        "crash",
        "redist",
        "dotnet",
        "windowsdesktop",
        "workshop",
        "easyanticheat",
        "eac_launcher",
        "battleye",
        "beservice",
        "beclient",
        "unrealcefsubprocess",
        "cephtmlengine",
        "zfgamebrowser",
        "bugsplat",
        "crs-handler",
    ]
    .iter()
    .any(|x| n.contains(x))
}

fn is_protected_stub_exe(p: &Path) -> bool {
    p.file_stem()
        .map(|s| {
            s.to_string_lossy()
                .to_ascii_lowercase()
                .ends_with("_protected")
        })
        .unwrap_or(false)
}

fn is_exe_file(p: &Path) -> bool {
    p.is_file()
        && p.extension()
            .map(|x| x.to_string_lossy().eq_ignore_ascii_case("exe"))
            .unwrap_or(false)
}

/// Collecte les .exe sous un dossier jusqu'à la profondeur donnée
/// (0 = dossier lui-même). Les exés profonds (bin/x64/…) sont trouvés ainsi ;
/// le tri garde la préférence pour les exés de premier niveau.
fn collect_exes_depth(dir: &Path, depth: u32, max: u32, out: &mut Vec<(bool, u64, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < max {
                collect_exes_depth(&p, depth + 1, max, out);
            }
        } else if is_exe_file(&p) && !is_junk_exe(&p) {
            out.push((depth == 0, size_of(&p), p));
        }
    }
}

fn size_of(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// Normalise un nom pour comparaison : minuscules, sans caractères non
/// alphanumériques (« Cyberpunk 2077 » → « cyberpunk2077 »).
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Meilleur .exe d'un dossier de jeu (profondeur 2 maximum) :
/// 1. un exe dont le nom correspond au jeu (ex. Cyberpunk 2077 →
///    bin/x64/Cyberpunk2077.exe plutôt que REDprelauncher.exe),
/// 2. sinon le plus gros : le vrai binaire, pas le stub de lancement.
fn best_exe(dir: &Path, game: &str) -> Option<PathBuf> {
    let gnorm = norm(game);
    let mut candidates: Vec<(bool, u64, PathBuf)> = Vec::new(); // (top-level, taille, chemin)
    collect_exes_depth(dir, 0, 3, &mut candidates);
    if candidates.is_empty() {
        return None;
    }
    // correspondance nom du jeu ↔ nom de l'exe (limite de 4 caractères sur
    // l'exe pour éviter les faux positifs « Mode » ↔ « X-Mode »)
    let mut matched: Vec<(bool, u64, PathBuf)> = candidates
        .iter()
        .filter(|(_, _, p)| {
            let stem = norm(&p.file_stem().unwrap_or_default().to_string_lossy());
            stem.len() >= 3 && (stem == gnorm || gnorm.contains(&stem) || stem.contains(&gnorm))
        })
        .cloned()
        .collect();
    if !matched.is_empty() {
        // top-level d'abord, puis non-_protected avant *_protected.exe, puis le plus gros
        matched.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| is_protected_stub_exe(&a.2).cmp(&is_protected_stub_exe(&b.2)))
                .then_with(|| b.1.cmp(&a.1))
        });
        return Some(matched.remove(0).2);
    }
    let mut all = candidates;
    all.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| is_protected_stub_exe(&a.2).cmp(&is_protected_stub_exe(&b.2)))
            .then_with(|| b.1.cmp(&a.1))
    });
    all.into_iter().next().map(|(_, _, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lutris_and_bottles_yaml_parsers_and_flatpak_host_paths() {
        let dir = std::env::temp_dir().join(format!("cl_lib_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bottle = dir.join("MyBottle");
        let win_exe = bottle.join("drive_c/Games/CoolRPG/CoolRPG.exe");
        std::fs::create_dir_all(win_exe.parent().unwrap()).unwrap();
        std::fs::write(&win_exe, b"MZfake").unwrap();

        // 1. Lutris YAML avec chemin `/run/host/...` issu d'un sandbox Flatpak sur distro atomique
        let flatpak_path = format!("/run/host{}", win_exe.display());
        let lutris_yml = format!("game:\n  exe: '{}'\n  prefix: /some/pfx\n", flatpak_path);
        let fg = parse_lutris_yaml(&lutris_yml, Path::new("cool-rpg-1712345678.yml")).unwrap();
        assert_eq!(fg.source, "Lutris");
        assert_eq!(fg.name, "Cool Rpg");
        assert_eq!(fg.exe, win_exe);

        // 2. Bottles bottle.yml avec chemin Windows interne C:\...
        let bottle_yml = "\
Name: Gaming
External_Programs:
  1234abcd:
    executable: CoolRPG.exe
    name: Cool RPG Bottle
    path: C:\\Games\\CoolRPG\\CoolRPG.exe
";
        let b_games = parse_bottle_yaml(bottle_yml, &bottle);
        assert_eq!(b_games.len(), 1);
        assert_eq!(b_games[0].source, "Bottles");
        assert_eq!(b_games[0].name, "Cool RPG Bottle");
        assert_eq!(b_games[0].exe, win_exe);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn best_exe_prefers_real_binary_over_anticheat_and_protected_stub() {
        let dir = std::env::temp_dir().join(format!("cl_best_exe_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let win64 = dir.join("KakuAncientSeal/Binaries/Win64");
        std::fs::create_dir_all(&win64).unwrap();
        std::fs::write(dir.join("EasyAntiCheat_EOS_Setup.exe"), vec![0u8; 4096]).unwrap();
        std::fs::write(dir.join("UnityCrashHandler64.exe"), vec![0u8; 4096]).unwrap();
        std::fs::write(win64.join("KakuAncientSeal_protected.exe"), vec![0u8; 9000]).unwrap();
        std::fs::write(
            win64.join("KakuAncientSeal-Win64-Shipping.exe"),
            vec![0u8; 8000],
        )
        .unwrap();

        let chosen = best_exe(&dir, "Kaku Ancient Seal").unwrap();
        assert_eq!(
            chosen.file_name().unwrap().to_str(),
            Some("KakuAncientSeal-Win64-Shipping.exe")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
