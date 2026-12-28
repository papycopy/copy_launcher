// ============================================================================
// sync.rs — synchronisation sécurisée des sauvegardes & paramètres Steam ↔ Launcher
//   - Détection multi-niveaux : marqueurs Steam Auto-Cloud (`steam_autocloud.vdf`),
//     `userdata/<uid>/<appid>/remotecache.vdf`, Unity (`AppData/LocalLow` + `user.reg`),
//     Unreal Engine 4/5 (`Saved/SaveGames*` + `Saved/Config`), `Documents/My Games`,
//     `Documents/Saved Games`, `Saved Games`, PCGamingWiki (`{{p|locallow}}`, etc.).
//   - Protection absolue de 1re synchronisation (`.steam_sync_initialized`) évitant
//     qu'un premier lancement à vide n'écrase la vraie sauvegarde Steam.
// ============================================================================

use std::path::{Path, PathBuf};
use std::time::SystemTime;

const SYNC_INIT_MARKER: &str = ".steam_sync_initialized";

/// État comparatif d'horodatage entre les sauvegardes Steam et celles du lanceur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFreshness {
    /// Aucune sauvegarde existante ni d'un côté ni de l'autre.
    Empty,
    /// Le préfixe Steam possède les sauvegardes les plus récentes (ou le préfixe local est vide).
    SteamNewerOrEqual,
    /// Le préfixe Copy Launcher possède des sauvegardes PLUS RÉCENTES que Steam.
    LauncherNewer {
        launcher_ts: SystemTime,
        steam_ts: Option<SystemTime>,
    },
}

pub fn is_prefix_steam_synced(prefix_dir: &Path) -> bool {
    prefix_dir.join(SYNC_INIT_MARKER).is_file()
}

pub fn mark_prefix_steam_synced(prefix_dir: &Path) {
    let _ = std::fs::create_dir_all(prefix_dir);
    let _ = std::fs::write(prefix_dir.join(SYNC_INIT_MARKER), b"1\n");
}

/// Préfixe Steam (`compatdata/<appid>/pfx`) correspondant au jeu d'un `.exe`,
/// y compris lorsque `compatdata` réside dans une autre bibliothèque Steam.
pub fn resolve_steam_prefix(exe: &Path) -> Option<PathBuf> {
    let appid = crate::prefix::steam_appid(exe)?;
    if let Some(sa) = exe
        .ancestors()
        .find(|a| a.file_name().is_some_and(|f| f == "steamapps"))
    {
        let pfx = sa.join("compatdata").join(&appid).join("pfx");
        if pfx.is_dir() {
            return Some(pfx);
        }
    }
    for sa in crate::prefix::steam_libraries() {
        let pfx = sa.join("compatdata").join(&appid).join("pfx");
        if pfx.is_dir() {
            return Some(pfx);
        }
    }
    None
}

/// Préfixe effectif d'un jeu Copy Launcher : pointe TOUJOURS vers `compatdata/pfx`
/// dès lors que Proton est utilisé (même avant le tout premier lancement où `pfx/`
/// n'a pas encore été peuplé par `proton run`).
pub fn effective_pfx(prefix_dir: &Path) -> PathBuf {
    let compat = prefix_dir.join("compatdata");
    let pfx = compat.join("pfx");
    let wine = prefix_dir.join("wine_prefix");
    if pfx.exists() || compat.exists() || (!wine.exists() && crate::prefix::find_proton().is_some())
    {
        pfx
    } else {
        wine
    }
}

fn push_unique(v: &mut Vec<String>, s: String) {
    let norm = s.trim_matches('/').replace('\\', "/");
    if !norm.is_empty() && !v.contains(&norm) {
        v.push(norm);
    }
}

fn is_ignored_runtime_dir(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.ends_with(" backup")
        || matches!(
            low.as_str(),
            "unity"
                | "crashes"
                | "crashreports"
                | "crashreportclient"
                | "logs"
                | "log"
                | "temp"
                | "tmp"
                | "cache"
                | "caches"
                | "shadercache"
                | "d3dscache"
                | "pipelinecaches"
                | "gpucache"
                | "code cache"
                | "imgui"
                | "ebwebview"
        )
}

fn is_ignored_runtime_file(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low == "steam_autocloud.vdf"
        || low.ends_with(".log")
        || low.ends_with(".dmp")
        || low.ends_with(".tmp")
        || matches!(
            low.as_str(),
            "player.log" | "player-prev.log" | "output_log.txt" | "mmlog.log"
        )
}

fn is_real_dir_no_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|md| md.file_type().is_dir() && !md.file_type().is_symlink())
        .unwrap_or(false)
}

fn dir_has_meaningful_files(dir: &Path, depth: usize) -> bool {
    if depth > 5 || !is_real_dir_no_symlink(dir) {
        return false;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    for e in rd.flatten() {
        let fname = e.file_name().to_string_lossy().into_owned();
        let p = e.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if md.file_type().is_symlink() {
            continue;
        }
        if md.file_type().is_file() {
            if !is_ignored_runtime_file(&fname) {
                return true;
            }
        } else if md.file_type().is_dir()
            && !is_ignored_runtime_dir(&fname)
            && dir_has_meaningful_files(&p, depth + 1)
        {
            return true;
        }
    }
    false
}

fn collect_autocloud_dirs(pfx: &Path, cur: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 6 || !is_real_dir_no_symlink(cur) {
        return;
    }
    if cur.join("steam_autocloud.vdf").is_file()
        && let Ok(rel) = cur.strip_prefix(pfx)
    {
        push_unique(out, rel.to_string_lossy().into_owned());
    }
    let Ok(rd) = std::fs::read_dir(cur) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_ignored_runtime_dir(&name) {
            continue;
        }
        let p = e.path();
        if is_real_dir_no_symlink(&p) {
            collect_autocloud_dirs(pfx, &p, depth + 1, out);
        }
    }
}

fn detect_remotecache_folders_for_appid(appid: &str, out: &mut Vec<String>) {
    for sr in crate::prefix::steam_roots() {
        let userdata = sr.join("userdata");
        let Ok(users) = std::fs::read_dir(&userdata) else {
            continue;
        };
        for u in users.flatten() {
            let rc = u.path().join(appid).join("remotecache.vdf");
            let Ok(raw) = std::fs::read_to_string(&rc) else {
                continue;
            };
            parse_remotecache_vdf(&raw, out);
        }
    }
}

fn parse_remotecache_vdf(raw: &str, out: &mut Vec<String>) {
    let mut cur_file: Option<String> = None;
    let mut cur_root: Option<String> = None;

    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with('"') && !t.contains('\t') && t.ends_with('"') && t.len() > 2 {
            let key = t.trim_matches('"');
            if key != "remotecache" && !key.chars().all(|c| c.is_ascii_digit()) {
                cur_file = Some(key.replace('\\', "/"));
                cur_root = None;
            }
        } else if let Some(val) = vdf_kv(t, "root") {
            cur_root = Some(val);
        } else if t == "}"
            && let (Some(f), Some(r)) = (cur_file.take(), cur_root.take())
        {
            let base = match r.as_str() {
                "2" | "6" => Some("drive_c/users/steamuser/Documents"),
                "3" => Some("drive_c/users/steamuser/AppData/Local"),
                "4" | "9" => Some("drive_c/users/steamuser/AppData/Roaming"),
                "11" => Some("drive_c/users/steamuser/Saved Games"),
                "12" => Some("drive_c/users/steamuser/AppData/LocalLow"),
                _ => None,
            };
            if let Some(b) = base {
                let parent = Path::new(&f)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !parent.is_empty() {
                    push_unique(out, format!("{b}/{parent}"));
                }
            }
        }
    }
}

fn vdf_kv(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let rest = line.strip_prefix(&pat)?.trim();
    if rest.starts_with('"') && rest.ends_with('"') && rest.len() >= 2 {
        Some(rest[1..rest.len() - 1].to_string())
    } else {
        None
    }
}

/// Dossiers de sauvegarde & paramètres détectés automatiquement dans un préfixe :
/// 1. Marqueurs officiels `steam_autocloud.vdf` et `userdata/<uid>/<appid>/remotecache.vdf` ;
/// 2. Unity `AppData/LocalLow/<Vendor>/<Game>` (couvre saves + `settings.json`) ;
/// 3. Unreal Engine `AppData/Local/<Proj>/Saved/SaveGames*` + `Saved/Config` ;
/// 4. `Saved Games/<Game>`, `Documents/Saved Games/<Game>`, `Documents/My Games/<Game>`, `Documents/<Game>`.
pub fn detect_save_folders(pfx: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();

    // Si `pfx` est `.../compatdata/<appid>/pfx`, inspecte aussi `remotecache.vdf`
    if pfx.file_name().is_some_and(|n| n == "pfx")
        && let Some(appid) = pfx
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
        && appid.chars().all(|c| c.is_ascii_digit())
    {
        detect_remotecache_folders_for_appid(&appid, &mut out);
    }

    let users = pfx.join("drive_c").join("users");
    let Ok(rd) = std::fs::read_dir(&users) else {
        return dedup_parent_folders(out);
    };

    for u in rd.flatten() {
        let uname = u.file_name().to_string_lossy().into_owned();
        if is_wine_system_profile(&uname) {
            continue;
        }
        let udir = u.path();
        if !is_real_dir_no_symlink(&udir) {
            continue;
        }

        // Niveau A : marqueurs Steam Auto-Cloud (`steam_autocloud.vdf`)
        for root_sub in [
            udir.join("AppData/LocalLow"),
            udir.join("AppData/Local"),
            udir.join("AppData/Roaming"),
            udir.join("Documents"),
            udir.join("Saved Games"),
        ] {
            collect_autocloud_dirs(pfx, &root_sub, 0, &mut out);
        }

        // Niveau B1 : Unity (`AppData/LocalLow/<Vendor>/<Game>`)
        const VENDOR_SKIP: [&str; 9] = [
            "microsoft",
            "unity",
            "temp",
            "mozilla",
            "intel",
            "amd",
            "nvidia",
            "nvidia corporation",
            "sun",
        ];
        let locallow = udir.join("AppData/LocalLow");
        if is_real_dir_no_symlink(&locallow)
            && let Ok(vendors) = std::fs::read_dir(&locallow)
        {
            for v in vendors.flatten() {
                let vname = v.file_name().to_string_lossy().to_ascii_lowercase();
                if VENDOR_SKIP.contains(&vname.as_str()) || !is_real_dir_no_symlink(&v.path()) {
                    continue;
                }
                if let Ok(games) = std::fs::read_dir(v.path()) {
                    for g in games.flatten() {
                        let gp = g.path();
                        if dir_has_meaningful_files(&gp, 0)
                            && let Ok(rel) = gp.strip_prefix(pfx)
                        {
                            push_unique(&mut out, rel.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }

        // Niveau B2 : Unreal Engine 4/5 (`AppData/Local/<Proj>/Saved/{SaveGames*, Config}`)
        let local = udir.join("AppData/Local");
        if is_real_dir_no_symlink(&local)
            && let Ok(rd_loc) = std::fs::read_dir(&local)
        {
            for proj in rd_loc.flatten() {
                let saved_dir = proj.path().join("Saved");
                if !is_real_dir_no_symlink(&saved_dir) {
                    continue;
                }
                if let Ok(s_entries) = std::fs::read_dir(&saved_dir) {
                    for se in s_entries.flatten() {
                        let sname = se.file_name().to_string_lossy().to_ascii_lowercase();
                        let sp = se.path();
                        if (sname.starts_with("savegames") || sname == "config")
                            && dir_has_meaningful_files(&sp, 0)
                            && let Ok(rel) = sp.strip_prefix(pfx)
                        {
                            push_unique(&mut out, rel.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }

        // Niveau B3 : `Saved Games/<Game>`, `Documents/Saved Games/<Game>`, `Documents/My Games/<Game>`
        for sg_parent in [
            udir.join("Saved Games"),
            udir.join("Documents/Saved Games"),
            udir.join("Documents/My Games"),
        ] {
            if is_real_dir_no_symlink(&sg_parent)
                && let Ok(rd_sav) = std::fs::read_dir(&sg_parent)
            {
                for e in rd_sav.flatten() {
                    let ep = e.path();
                    if is_real_dir_no_symlink(&ep)
                        && dir_has_meaningful_files(&ep, 0)
                        && let Ok(rel) = ep.strip_prefix(pfx)
                    {
                        push_unique(&mut out, rel.to_string_lossy().into_owned());
                    }
                }
            }
        }

        // Niveau B4 : `Documents/<Game>` direct (ex : Spider-Man Miles Morales)
        const DOCS_SKIP: [&str; 12] = [
            "my games",
            "saved games",
            "downloads",
            "music",
            "pictures",
            "videos",
            "templates",
            "my music",
            "my pictures",
            "my videos",
            "desktop",
            "favorites",
        ];
        let docs = udir.join("Documents");
        if is_real_dir_no_symlink(&docs)
            && let Ok(rd_docs) = std::fs::read_dir(&docs)
        {
            for e in rd_docs.flatten() {
                let dname = e.file_name().to_string_lossy().to_ascii_lowercase();
                if DOCS_SKIP.contains(&dname.as_str()) || dname.ends_with(" backup") {
                    continue;
                }
                let ep = e.path();
                if dir_has_meaningful_files(&ep, 0)
                    && let Ok(rel) = ep.strip_prefix(pfx)
                {
                    push_unique(&mut out, rel.to_string_lossy().into_owned());
                }
            }
        }
    }

    dedup_parent_folders(out)
}

/// Élimine les sous-dossiers déjà englobés par un dossier parent détecté
/// (ex : garde `AppData/LocalLow/Massive Monster/Cult Of The Lamb` qui couvre `saves/` + `settings.json`).
fn dedup_parent_folders(mut folders: Vec<String>) -> Vec<String> {
    folders.sort_by_key(|s| s.len());
    let mut kept: Vec<String> = Vec::new();
    for f in folders {
        let covered = kept
            .iter()
            .any(|p| f == *p || (f.starts_with(p) && f.as_bytes().get(p.len()) == Some(&b'/')));
        if !covered {
            kept.push(f);
        }
    }
    kept
}

/// Résout la liste effective des dossiers de sauvegarde (configurés, sinon auto-détectés).
pub fn effective_save_folders(
    configured: &[String],
    launcher_pfx: &Path,
    steam_pfx: Option<&Path>,
) -> Vec<String> {
    if !configured.is_empty() {
        return configured.to_vec();
    }
    let mut folders = Vec::new();
    if let Some(sp) = steam_pfx {
        for f in detect_save_folders(sp) {
            push_unique(&mut folders, f);
        }
    }
    for f in detect_save_folders(launcher_pfx) {
        push_unique(&mut folders, f);
    }
    dedup_parent_folders(folders)
}

/// Convertit un chemin Windows ou template PCGamingWiki en chemin relatif à un préfixe Proton.
pub fn convert_windows_path(s: &str) -> Option<String> {
    let s = s.trim().replace('\\', "/");
    let user = "drive_c/users/steamuser";
    const PREFIXES: [(&str, &str); 12] = [
        ("{{p|locallow}}", "AppData/LocalLow"),
        ("{{p|localappdata}}", "AppData/Local"),
        ("{{p|appdata}}", "AppData/Roaming"),
        ("{{p|userprofile/documents}}", "Documents"),
        ("{{p|documents}}", "Documents"),
        ("{{p|userprofile/savedgames}}", "Saved Games"),
        ("{{p|savedgames}}", "Saved Games"),
        ("{{p|userprofile}}", ""),
        ("%locallow%", "AppData/LocalLow"),
        ("%localappdata%", "AppData/Local"),
        ("%appdata%", "AppData/Roaming"),
        ("%userprofile%", ""),
    ];
    let (plen, base) = PREFIXES.iter().find_map(|&(pfx, mapped)| {
        s.get(..pfx.len())
            .filter(|head| head.eq_ignore_ascii_case(pfx))
            .map(|_| (pfx.len(), mapped))
    })?;
    let rest = s[plen..].trim_start_matches('/');
    if rest.is_empty() {
        return None;
    }
    Some(if base.is_empty() {
        format!("{user}/{rest}")
    } else {
        format!("{user}/{base}/{rest}")
    })
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn extract_section(wikitext: &str, needle: &str) -> String {
    let mut in_sec = false;
    let mut out = String::new();
    let needle = needle.to_lowercase();
    for line in wikitext.lines() {
        let t = line.trim();
        let eq = t.chars().take_while(|&c| c == '=').count();
        if eq >= 2 && t.ends_with("==") {
            let title = t.trim_matches('=').trim().to_lowercase();
            if eq == 2 {
                if title.contains(&needle) {
                    in_sec = true;
                    continue;
                }
                if in_sec {
                    break;
                }
            }
        }
        if in_sec {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn extract_windows_paths(text: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = Vec::new();
    let markers = [
        "{{p|locallow}}",
        "{{p|localappdata}}",
        "{{p|appdata}}",
        "{{p|userprofile/documents}}",
        "{{p|documents}}",
        "{{p|userprofile/savedgames}}",
        "{{p|savedgames}}",
        "{{p|userprofile}}",
        "%locallow%",
        "%localappdata%",
        "%appdata%",
        "%userprofile%",
    ];
    let bytes = text.as_bytes();
    for m in markers {
        let mlen = m.len();
        if bytes.len() < mlen {
            continue;
        }
        let mut pos = 0;
        while pos + mlen <= bytes.len() {
            if bytes[pos..pos + mlen].eq_ignore_ascii_case(m.as_bytes())
                && text.is_char_boundary(pos)
            {
                let after_marker = &text[pos + mlen..];
                let end_rel = after_marker
                    .find(['\n', '\r', '|', '<', '{', '}'])
                    .unwrap_or(after_marker.len());
                let raw_tail = after_marker[..end_rel]
                    .trim_end()
                    .trim_end_matches(['\'', '"', ',', ';']);
                let path = format!("{}{}", &text[pos..pos + mlen], raw_tail);
                if !raw_tail.trim().is_empty() && !found.iter().any(|(_, p)| p == &path) {
                    found.push((pos, path));
                }
                pos += mlen;
            } else {
                pos += 1;
            }
        }
    }
    found.sort_by_key(|(pos, _)| *pos);
    found.into_iter().map(|(_, p)| p).collect()
}

pub fn fetch_wiki_save_paths(game_name: &str) -> Vec<String> {
    let title = game_name.replace(' ', "_");
    let url = format!(
        "https://pcgamingwiki.com/api.php?action=parse&page={}&prop=wikitext&format=json",
        url_encode(&title)
    );
    let stdout = match std::process::Command::new("curl")
        .args(["-sL", "--max-time", "15", "-A", "copy_launcher", &url])
        .output()
    {
        Ok(o) if o.status.success() => o.stdout,
        _ => return Vec::new(),
    };
    let txt = String::from_utf8_lossy(&stdout).into_owned();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
        return Vec::new();
    };
    let Some(wikitext) = v["parse"]["wikitext"]["*"].as_str() else {
        return Vec::new();
    };
    let section = extract_section(wikitext, "save game data location");
    let mut paths: Vec<String> = Vec::new();
    for p in extract_windows_paths(&section) {
        if let Some(rel) = convert_windows_path(&p) {
            push_unique(&mut paths, rel);
        }
    }
    paths
}

fn copy_dir_filtered(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let fname = e.file_name().to_string_lossy().into_owned();
        let md = std::fs::symlink_metadata(e.path())?;
        if md.file_type().is_symlink() {
            continue;
        }
        let target = dst.join(e.file_name());
        if md.file_type().is_dir() {
            if is_ignored_runtime_dir(&fname) {
                continue;
            }
            copy_dir_filtered(&e.path(), &target)?;
        } else if md.file_type().is_file() {
            if is_ignored_runtime_file(&fname) {
                continue;
            }
            std::fs::copy(e.path(), &target)?;
        }
    }
    Ok(())
}

fn is_wine_system_profile(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "public" | "default" | "default user" | "all users" | "root"
    )
}

fn resolve_save_path_in_pfx(pfx: &Path, rel: &str) -> PathBuf {
    let direct = pfx.join(rel);
    if direct.exists() {
        return direct;
    }
    let is_proton_pfx = pfx.file_name().is_some_and(|n| n == "pfx")
        && pfx
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == "compatdata");

    if let Some(after_users) = rel.strip_prefix("drive_c/users/")
        && let Some((orig_user, tail)) = after_users.split_once('/')
    {
        if (is_proton_pfx && orig_user.eq_ignore_ascii_case("steamuser"))
            || pfx.join("drive_c/users").join(orig_user).is_dir()
        {
            return direct;
        }

        let users_dir = pfx.join("drive_c/users");
        if let Ok(rd) = std::fs::read_dir(&users_dir) {
            let mut real_users: Vec<(String, PathBuf)> = rd
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    let md = std::fs::symlink_metadata(&p).ok()?;
                    if !md.file_type().is_dir() {
                        return None;
                    }
                    let name = p.file_name()?.to_string_lossy().into_owned();
                    if is_wine_system_profile(&name) {
                        return None;
                    }
                    Some((name, p))
                })
                .collect();

            let host_user = std::env::var("USER")
                .or_else(|_| std::env::var("LOGNAME"))
                .ok()
                .filter(|u| !u.trim().is_empty());

            real_users.sort_by(|(a, _), (b, _)| {
                let rank = |name: &str| -> u8 {
                    if is_proton_pfx && name.eq_ignore_ascii_case("steamuser") {
                        0
                    } else if host_user
                        .as_deref()
                        .is_some_and(|hu| name.eq_ignore_ascii_case(hu))
                    {
                        1
                    } else if name.eq_ignore_ascii_case("steamuser") {
                        2
                    } else {
                        3
                    }
                };
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()))
            });

            if let Some((_, u)) = real_users.into_iter().next() {
                return u.join(tail);
            }
        }
    }
    direct
}

fn newest_mtime_in_dir(dir: &Path) -> Option<SystemTime> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut best: Option<SystemTime> = None;
    for entry in rd.flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        let p = entry.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if md.file_type().is_symlink() {
            continue;
        }
        let cand = if md.file_type().is_dir() {
            if is_ignored_runtime_dir(&fname) {
                None
            } else {
                newest_mtime_in_dir(&p)
            }
        } else if md.file_type().is_file() {
            if is_ignored_runtime_file(&fname) {
                None
            } else {
                md.modified().ok()
            }
        } else {
            None
        };
        if let Some(t) = cand
            && best.is_none_or(|b| t > b)
        {
            best = Some(t);
        }
    }
    best
}

/// Date de modification la plus récente parmi les vraies sauvegardes des dossiers `folders`.
pub fn latest_saves_mtime(pfx: &Path, folders: &[String]) -> Option<SystemTime> {
    let mut best: Option<SystemTime> = None;
    for f in folders {
        let resolved = resolve_save_path_in_pfx(pfx, f);
        if resolved.is_dir()
            && let Some(t) = newest_mtime_in_dir(&resolved)
            && best.is_none_or(|b| t > b)
        {
            best = Some(t);
        }
    }
    best
}

/// Compare la fraîcheur des sauvegardes entre le préfixe Steam et le préfixe Copy Launcher.
pub fn inspect_sync_freshness(
    steam_pfx: &Path,
    launcher_pfx: &Path,
    folders: &[String],
) -> SyncFreshness {
    let steam_ts = latest_saves_mtime(steam_pfx, folders);
    let launcher_ts = latest_saves_mtime(launcher_pfx, folders);
    match (launcher_ts, steam_ts) {
        (None, None) => SyncFreshness::Empty,
        (None, Some(_)) => SyncFreshness::SteamNewerOrEqual,
        (Some(l_ts), None) => SyncFreshness::LauncherNewer {
            launcher_ts: l_ts,
            steam_ts: None,
        },
        (Some(l_ts), Some(s_ts)) => {
            let margin = std::time::Duration::from_secs(2);
            if l_ts > s_ts + margin {
                SyncFreshness::LauncherNewer {
                    launcher_ts: l_ts,
                    steam_ts: Some(s_ts),
                }
            } else {
                SyncFreshness::SteamNewerOrEqual
            }
        }
    }
}

/// Crée une copie de sécurité tournante des sauvegardes de `target_pfx` avant écrasement.
pub fn snapshot_saves_before_overwrite(backup_root: &Path, target_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = resolve_save_path_in_pfx(target_pfx, f);
        if src.is_dir() {
            let dst = backup_root.join(f);
            let _ = copy_dir_filtered(&src, &dst);
        }
    }
}

/// Nettoie les dossiers de sauvegarde cibles non initialisés (après backup) afin qu'un
/// fichier vierge créé avant la première synchro ne subsiste pas à côté des vraies saves Steam.
pub fn clean_uninitialized_save_folders(target_pfx: &Path, folders: &[String]) {
    for f in folders {
        let dst = resolve_save_path_in_pfx(target_pfx, f);
        if is_real_dir_no_symlink(&dst) {
            let _ = std::fs::remove_dir_all(&dst);
        }
    }
}

/// Synchronise les clés `PlayerPrefs` Unity éventuelles (`[Software\\<Vendor>\\<Game>]`)
/// entre deux fichiers `user.reg` Wine/Proton sans toucher aux clés système Wine/Microsoft.
fn sync_unity_registry_prefs(src_pfx: &Path, dst_pfx: &Path) {
    let src_reg = src_pfx.join("user.reg");
    let dst_reg = dst_pfx.join("user.reg");
    if !src_reg.is_file() || !dst_reg.is_file() {
        return;
    }
    let (Ok(src_raw), Ok(dst_raw)) = (
        std::fs::read_to_string(&src_reg),
        std::fs::read_to_string(&dst_reg),
    ) else {
        return;
    };

    const SYS_PREFIXES: [&str; 9] = [
        "[software\\\\wine",
        "[software\\\\microsoft",
        "[software\\\\valve",
        "[software\\\\classes",
        "[software\\\\borland",
        "[software\\\\policies",
        "[software\\\\registeredapplications",
        "[software\\\\wow6432node",
        "[software\\\\opengl",
    ];

    let mut game_blocks: Vec<(String, String)> = Vec::new();
    let mut cur_hdr: Option<String> = None;
    let mut cur_body = String::new();

    let flush_block =
        |hdr_opt: &mut Option<String>, body: &mut String, out: &mut Vec<(String, String)>| {
            if let Some(hdr) = hdr_opt.take() {
                let key_prefix = hdr.split(']').next().unwrap_or(&hdr).to_ascii_lowercase();
                if key_prefix.starts_with("[software\\\\")
                    && !SYS_PREFIXES.iter().any(|p| key_prefix.starts_with(p))
                    && body.contains("=")
                {
                    out.push((format!("{key_prefix}]"), format!("{hdr}\n{body}")));
                }
            }
            body.clear();
        };

    for line in src_raw.lines() {
        if line.starts_with('[') {
            flush_block(&mut cur_hdr, &mut cur_body, &mut game_blocks);
            cur_hdr = Some(line.to_string());
        } else if cur_hdr.is_some() {
            cur_body.push_str(line);
            cur_body.push('\n');
        }
    }
    flush_block(&mut cur_hdr, &mut cur_body, &mut game_blocks);

    if game_blocks.is_empty() {
        return;
    }

    let mut out_dst = dst_raw.clone();
    let dst_low = dst_raw.to_ascii_lowercase();
    let mut appended = false;
    for (key_low, full_block) in game_blocks {
        if !dst_low.contains(&key_low) {
            if !out_dst.ends_with('\n') {
                out_dst.push('\n');
            }
            out_dst.push('\n');
            out_dst.push_str(&full_block);
            appended = true;
        }
    }
    if appended {
        let _ = crate::config::atomic_write(&dst_reg, &out_dst);
    }
}

/// Pull : préfixe Steam → préfixe lanceur (avant lancement).
pub fn sync_pull(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = resolve_save_path_in_pfx(steam_pfx, f);
        if src.is_dir() {
            let dst = resolve_save_path_in_pfx(launcher_pfx, f);
            let _ = copy_dir_filtered(&src, &dst);
        }
    }
    sync_unity_registry_prefs(steam_pfx, launcher_pfx);
}

/// Push : préfixe lanceur → préfixe Steam (après fermeture du jeu).
pub fn sync_push(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = resolve_save_path_in_pfx(launcher_pfx, f);
        if src.is_dir() {
            let dst = resolve_save_path_in_pfx(steam_pfx, f);
            let _ = copy_dir_filtered(&src, &dst);
        }
    }
    sync_unity_registry_prefs(launcher_pfx, steam_pfx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_windows_paths_supports_env_vars_and_pcgamingwiki_locallow_templates() {
        let wiki = "İstanbul İİİ note | %LOCALAPPDATA%\\Remedy\\Control\\Saves | {{p|locallow}}\\Massive Monster\\Cult Of The Lamb\\saves | fin";
        let paths = extract_windows_paths(wiki);
        assert_eq!(
            convert_windows_path(&paths[0]).as_deref(),
            Some("drive_c/users/steamuser/AppData/Local/Remedy/Control/Saves")
        );
        assert_eq!(
            convert_windows_path(&paths[1]).as_deref(),
            Some("drive_c/users/steamuser/AppData/LocalLow/Massive Monster/Cult Of The Lamb/saves")
        );
    }

    #[test]
    fn effective_pfx_never_falls_back_to_wine_prefix_when_compatdata_exists() {
        let tmp = std::env::temp_dir().join(format!("cl_eff_pfx_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("compatdata")).unwrap();
        assert_eq!(effective_pfx(&tmp), tmp.join("compatdata/pfx"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn detects_unity_locallow_hades_docs_and_ignores_runtime_logs() {
        let pfx = std::env::temp_dir().join(format!("cl_unity_det_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pfx);
        let cotl =
            pfx.join("drive_c/users/steamuser/AppData/LocalLow/Massive Monster/Cult Of The Lamb");
        std::fs::create_dir_all(cotl.join("saves")).unwrap();
        std::fs::write(cotl.join("saves/slot_0.mp"), b"REAL_SAVE").unwrap();
        std::fs::write(cotl.join("saves/settings.json"), b"REAL_SETTINGS").unwrap();
        std::fs::write(cotl.join("Player.log"), b"NOISE").unwrap();

        let hades = pfx.join("drive_c/users/steamuser/Documents/Saved Games/Hades");
        std::fs::create_dir_all(&hades).unwrap();
        std::fs::write(hades.join("Profile1.sav"), b"HADES_SAVE").unwrap();

        let folders = detect_save_folders(&pfx);
        assert!(
            folders.contains(
                &"drive_c/users/steamuser/AppData/LocalLow/Massive Monster/Cult Of The Lamb"
                    .to_string()
            ),
            "got {folders:?}"
        );
        assert!(
            folders.contains(&"drive_c/users/steamuser/Documents/Saved Games/Hades".to_string()),
            "got {folders:?}"
        );
        let _ = std::fs::remove_dir_all(&pfx);
    }

    #[test]
    fn resolve_save_path_maps_steamuser_to_wine_user() {
        let pfx = std::env::temp_dir().join(format!("cl_sync_pfx_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pfx);
        for sys in ["Public", "Default", "Default User", "All Users", "root"] {
            std::fs::create_dir_all(pfx.join("drive_c/users").join(sys)).unwrap();
        }
        std::fs::create_dir_all(pfx.join("drive_c/users/zoe/AppData/Local")).unwrap();

        let mapped =
            resolve_save_path_in_pfx(&pfx, "drive_c/users/steamuser/AppData/Local/MyGame/Saved");
        assert_eq!(
            mapped,
            pfx.join("drive_c/users/zoe/AppData/Local/MyGame/Saved")
        );
        let _ = std::fs::remove_dir_all(&pfx);
    }

    #[test]
    fn inspect_sync_freshness_detects_newer_local_saves_and_snapshots() {
        let base = std::env::temp_dir().join(format!("cl_sync_fresh_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let steam_pfx = base.join("steam_pfx");
        let launcher_pfx = base.join("launcher_pfx");
        let rel = "drive_c/users/steamuser/Saved Games/MyRPG".to_string();

        std::fs::create_dir_all(steam_pfx.join(&rel)).unwrap();
        std::fs::create_dir_all(launcher_pfx.join(&rel)).unwrap();

        let steam_save = steam_pfx.join(&rel).join("slot1.sav");
        std::fs::write(&steam_save, b"old-steam-save").unwrap();
        let old_time = SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&steam_save)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        let local_save = launcher_pfx.join(&rel).join("slot1.sav");
        std::fs::write(&local_save, b"newer-local-progress").unwrap();

        let folders = vec![rel.clone()];
        let state = inspect_sync_freshness(&steam_pfx, &launcher_pfx, &folders);
        assert!(
            matches!(state, SyncFreshness::LauncherNewer { .. }),
            "attendu LauncherNewer, obtenu {state:?}"
        );

        let bkp = base.join("backup");
        snapshot_saves_before_overwrite(&bkp, &launcher_pfx, &folders);
        assert_eq!(
            std::fs::read(bkp.join(&rel).join("slot1.sav")).unwrap(),
            b"newer-local-progress"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
