// ============================================================================
// sync.rs — synchronisation sécurisée des sauvegardes Steam ↔ Copy Launcher
//   - Détection en 3 niveaux (auto UE4/UE5 & Saved Games, PCGamingWiki, manuel)
//   - Protection anti-écrasement par comparaison d'horodatages (`mtime`)
//   - Sauvegarde préventive tournante dans `<root>/backups/<key>/pre_sync/`
// ============================================================================

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// État comparatif d'horodatage entre les sauvegardes Steam et celles du lanceur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFreshness {
    /// Aucune sauvegarde existante ni d'un côté ni de l'autre.
    Empty,
    /// Le préfixe Steam possède les sauvegardes les plus récentes (ou le préfixe local est vide).
    SteamNewerOrEqual,
    /// Le préfixe Copy Launcher possède des sauvegardes PLUS RÉCENTES que Steam
    /// (ex. fermeture du lanceur ou coupure avant le `sync_push` précédent).
    LauncherNewer {
        launcher_ts: SystemTime,
        steam_ts: Option<SystemTime>,
    },
}

fn vdf_line_value(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let idx = line.find(&pat)? + pat.len();
    let rest = &line[idx..];
    let start = rest.find('"')? + 1;
    let rest2 = &rest[start..];
    let end = rest2.find('"')?;
    Some(rest2[..end].to_string())
}

fn vdf_field(txt: &str, key: &str) -> Option<String> {
    txt.lines().find_map(|l| vdf_line_value(l, key))
}

/// Préfixe Steam (`compatdata/<appid>/pfx`) correspondant au jeu d'un exe.
pub fn resolve_steam_prefix(exe: &Path) -> Option<PathBuf> {
    let steamapps = exe
        .ancestors()
        .find(|a| a.file_name().is_some_and(|f| f == "steamapps"))?
        .to_path_buf();
    let rd = std::fs::read_dir(&steamapps).ok()?;
    for e in rd.flatten() {
        let fname = e.file_name().to_string_lossy().to_string();
        if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
            continue;
        }
        let Ok(txt) = std::fs::read_to_string(e.path()) else {
            continue;
        };
        let (Some(installdir), Some(appid)) =
            (vdf_field(&txt, "installdir"), vdf_field(&txt, "appid"))
        else {
            continue;
        };
        let gdir = steamapps.join("common").join(&installdir);
        if exe.starts_with(&gdir) {
            let pfx = steamapps.join("compatdata").join(&appid).join("pfx");
            if pfx.exists() {
                return Some(pfx);
            }
        }
    }
    None
}

/// Préfixe effectif d'un jeu Copy Launcher : `compatdata/pfx` (Proton) sinon `wine_prefix`.
pub fn effective_pfx(prefix_dir: &Path) -> PathBuf {
    let p = prefix_dir.join("compatdata").join("pfx");
    if p.exists() {
        p
    } else {
        prefix_dir.join("wine_prefix")
    }
}

fn push_unique(v: &mut Vec<String>, s: String) {
    if !s.is_empty() && !v.contains(&s) {
        v.push(s);
    }
}

/// Dossiers de sauvegarde détectés automatiquement dans un préfixe (motifs haute confiance).
pub fn detect_save_folders(pfx: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let users = pfx.join("drive_c").join("users");
    let Ok(rd) = std::fs::read_dir(&users) else {
        return out;
    };
    for u in rd.flatten() {
        let udir = u.path();
        let local = udir.join("AppData").join("Local");
        if let Ok(rd_loc) = std::fs::read_dir(&local) {
            for proj in rd_loc.flatten() {
                let sg = proj.path().join("Saved").join("SaveGames");
                if sg.is_dir()
                    && let Ok(rel) = sg.strip_prefix(pfx)
                {
                    push_unique(&mut out, rel.to_string_lossy().into_owned());
                }
            }
        }
        let saved = udir.join("Saved Games");
        if let Ok(rd_sav) = std::fs::read_dir(&saved) {
            for e in rd_sav.flatten() {
                if e.path().is_dir()
                    && let Ok(rel) = e.path().strip_prefix(pfx)
                {
                    push_unique(&mut out, rel.to_string_lossy().into_owned());
                }
            }
        }
    }
    out
}

/// Résout la liste effective des dossiers de sauvegarde (configurés, sinon auto-détectés
/// dans le préfixe du lanceur ou dans le préfixe Steam).
pub fn effective_save_folders(
    configured: &[String],
    launcher_pfx: &Path,
    steam_pfx: Option<&Path>,
) -> Vec<String> {
    if !configured.is_empty() {
        return configured.to_vec();
    }
    let mut folders = detect_save_folders(launcher_pfx);
    if let Some(sp) = steam_pfx {
        for f in detect_save_folders(sp) {
            push_unique(&mut folders, f);
        }
    }
    folders
}

/// Convertit un chemin Windows (`%LOCALAPPDATA%\…`) en chemin relatif à un préfixe Proton.
pub fn convert_windows_path(s: &str) -> Option<String> {
    let s = s.trim().replace('\\', "/");
    let user = "drive_c/users/steamuser";
    const PREFIXES: [(&str, &str); 3] = [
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
        format!("{}/{}", user, rest)
    } else {
        format!("{}/{}/{}", user, base, rest)
    })
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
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
    let mut out: Vec<String> = Vec::new();
    let markers = ["%localappdata%", "%appdata%", "%userprofile%"];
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
                let rest = &text[pos..];
                let end = rest
                    .find(|c: char| c.is_whitespace() || matches!(c, '|' | '<' | '{' | '}'))
                    .unwrap_or(rest.len());
                let path = rest[..end]
                    .trim_end_matches(['\'', '"', ',', ';'])
                    .to_string();
                if !path.is_empty() && !out.contains(&path) {
                    out.push(path);
                }
                pos += mlen;
            } else {
                pos += 1;
            }
        }
    }
    out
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

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let ft = e.file_type()?;
        let target = dst.join(e.file_name());
        if ft.is_dir() {
            copy_dir_all(&e.path(), &target)?;
        } else if ft.is_file() {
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
    if let Some(after_users) = rel.strip_prefix("drive_c/users/")
        && let Some((_orig_user, tail)) = after_users.split_once('/')
    {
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
                    if host_user
                        .as_deref()
                        .is_some_and(|hu| name.eq_ignore_ascii_case(hu))
                    {
                        0
                    } else if name.eq_ignore_ascii_case("steamuser") {
                        1
                    } else {
                        2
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
        let p = entry.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let cand = if md.file_type().is_dir() {
            newest_mtime_in_dir(&p)
        } else if md.file_type().is_file() {
            md.modified().ok()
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

/// Date de modification la plus récente parmi tous les fichiers des dossiers `folders` dans `pfx`.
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

/// Compare la fraîcheur des sauvegardes entre le préfixe Steam et le préfixe Copy Launcher
/// (tolérance de 2 s pour absorber la granularité des systèmes de fichiers).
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
            let _ = copy_dir_all(&src, &dst);
        }
    }
}

/// Pull : préfixe Steam → préfixe lanceur (avant lancement).
pub fn sync_pull(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = resolve_save_path_in_pfx(steam_pfx, f);
        if src.is_dir() {
            let dst = resolve_save_path_in_pfx(launcher_pfx, f);
            let _ = copy_dir_all(&src, &dst);
        }
    }
}

/// Push : préfixe lanceur → préfixe Steam (après fermeture du jeu).
pub fn sync_push(steam_pfx: &Path, launcher_pfx: &Path, folders: &[String]) {
    for f in folders {
        let src = resolve_save_path_in_pfx(launcher_pfx, f);
        if src.is_dir() {
            let dst = resolve_save_path_in_pfx(steam_pfx, f);
            let _ = copy_dir_all(&src, &dst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_windows_paths_handles_unicode_expansion_without_panic() {
        let wiki = "İstanbul İİİ note | %LOCALAPPDATA%\\Remedy\\Control\\Saves | fin";
        let paths = extract_windows_paths(wiki);
        assert_eq!(paths, vec!["%LOCALAPPDATA%\\Remedy\\Control\\Saves"]);
        assert_eq!(
            convert_windows_path(&paths[0]).as_deref(),
            Some("drive_c/users/steamuser/AppData/Local/Remedy/Control/Saves")
        );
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
        // Recule artificiellement la date de la save Steam de 60 s via set_modified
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
