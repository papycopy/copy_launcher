// ============================================================================
// metadata.rs — métadonnées et jaquettes françaises (sans clé API) :
//   1. Cache local Steam (`appcache/librarycache/<appid>/`) : instantané & hors-ligne
//   2. Steam Store API (français) : synopsis, studio, genres, Metacritic, jaquettes HD
//   3. Fallback GOG Catalog API (fr-FR) : `coverHorizontal` ET `coverVertical` (2:3)
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{AppRoot, Game};

const STEAM_HEADER_BASE: &str =
    "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GameMetadata {
    pub source: String,
    pub steam_appid: Option<String>,
    pub short_description: String,
    pub developers: Vec<String>,
    pub publishers: Vec<String>,
    pub genres: Vec<String>,
    pub release_date: String,
    pub metacritic: Option<u32>,
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster_url: Option<String>,
    pub fetched_at: u64,
}

pub fn metadata_dir(root: &AppRoot) -> PathBuf {
    root.0.join("metadata")
}

pub fn metadata_path(root: &AppRoot, exe: &Path) -> PathBuf {
    metadata_dir(root).join(format!("{}.json", root.resolve_game_key(exe)))
}

pub fn cover_path(root: &AppRoot, exe: &Path) -> PathBuf {
    metadata_dir(root).join(format!("{}.jpg", root.resolve_game_key(exe)))
}

/// Affiche verticale haute résolution (`600x900` format 2:3) pour le mode Grille.
pub fn poster_path(root: &AppRoot, exe: &Path) -> PathBuf {
    metadata_dir(root).join(format!("{}_poster.jpg", root.resolve_game_key(exe)))
}

/// Bannière panoramique `library_hero.jpg` (extraite du cache local Steam si disponible).
pub fn hero_path(root: &AppRoot, exe: &Path) -> PathBuf {
    metadata_dir(root).join(format!("{}_hero.jpg", root.resolve_game_key(exe)))
}

pub fn load_cached(root: &AppRoot, exe: &Path) -> Option<GameMetadata> {
    let raw = std::fs::read_to_string(metadata_path(root, exe)).ok()?;
    serde_json::from_str::<GameMetadata>(&raw).ok()
}

pub fn save_cached(root: &AppRoot, exe: &Path, meta: &GameMetadata) -> Result<()> {
    let raw = serde_json::to_string_pretty(meta).context("sérialisation des métadonnées")?;
    atomic_write_bytes(&metadata_path(root, exe), raw.as_bytes())
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("création de {}", parent.display()))?;
    }
    let fname = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{fname}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, bytes).with_context(|| format!("écriture de {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| {
        let _ = std::fs::remove_file(&tmp);
        format!("remplacement atomique de {}", path.display())
    })
}

fn is_valid_image_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 64
        && (bytes.starts_with(&[0xFF, 0xD8])
            || bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47])
            || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP"))
}

/// Cherche un fichier image dans `<steam_root>/appcache/librarycache/<appid>/`
/// (à la racine directe de `<appid>/` ainsi que dans les sous-dossiers hashés Steam 2025+).
fn find_in_steam_librarycache(
    steam_roots: &[PathBuf],
    appid: &str,
    candidates: &[&str],
) -> Option<PathBuf> {
    for sroot in steam_roots {
        let app_dir = sroot.join("appcache/librarycache").join(appid);
        if !app_dir.is_dir() {
            continue;
        }
        for name in candidates {
            let direct = app_dir.join(name);
            if direct.is_file() {
                return Some(direct);
            }
        }
        let Ok(rd) = std::fs::read_dir(&app_dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let sub = entry.path();
            if !sub.is_dir() {
                continue;
            }
            for name in candidates {
                let nested = sub.join(name);
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }
    }
    None
}

/// Copie instantanément (0 ms, 100 % hors-ligne) les jaquettes déjà présentes dans le
/// cache local du client Steam (`appcache/librarycache/<appid>/`).
/// Retourne `(cover_ok, poster_ok)`.
pub fn seed_covers_from_local_steam_cache(root: &AppRoot, exe: &Path) -> (bool, bool) {
    seed_covers_from_steam_roots(root, exe, &crate::prefix::steam_roots())
}

fn seed_covers_from_steam_roots(
    root: &AppRoot,
    exe: &Path,
    steam_roots: &[PathBuf],
) -> (bool, bool) {
    let cover_dst = cover_path(root, exe);
    let poster_dst = poster_path(root, exe);
    let hero_dst = hero_path(root, exe);
    let mut cover_ok = cover_dst.is_file();
    let mut poster_ok = poster_dst.is_file();

    if cover_ok && poster_ok && hero_dst.is_file() {
        return (true, true);
    }
    let Some(appid) = local_steam_appid(exe) else {
        return (cover_ok, poster_ok);
    };

    let copy_validated = |src: &Path, dst: &Path| -> bool {
        let Ok(bytes) = std::fs::read(src) else {
            return false;
        };
        is_valid_image_bytes(&bytes) && atomic_write_bytes(dst, &bytes).is_ok()
    };

    if !poster_ok
        && let Some(src) = find_in_steam_librarycache(
            steam_roots,
            &appid,
            &[
                "library_600x900_french.jpg",
                "library_capsule_french.jpg",
                "library_600x900.jpg",
                "library_capsule.jpg",
            ],
        )
    {
        poster_ok = copy_validated(&src, &poster_dst);
    }

    if !cover_ok
        && let Some(src) = find_in_steam_librarycache(
            steam_roots,
            &appid,
            &[
                "header_french.jpg",
                "library_header_french.jpg",
                "header.jpg",
                "library_header.jpg",
            ],
        )
    {
        cover_ok = copy_validated(&src, &cover_dst);
    }

    if !hero_dst.is_file()
        && let Some(src) = find_in_steam_librarycache(steam_roots, &appid, &["library_hero.jpg"])
    {
        let _ = copy_validated(&src, &hero_dst);
    }

    (cover_ok, poster_ok)
}

/// Récupère les métadonnées (en français) et les jaquettes (`460x215` + `600x900`) d'un jeu.
pub fn fetch_for_game(root: &AppRoot, game: &Game) -> Result<GameMetadata> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cover_dst = cover_path(root, &game.exe);
    let poster_dst = poster_path(root, &game.exe);

    // 1. Amorçage local immédiat depuis Steam appcache/librarycache si disponible
    let (mut has_cover, mut has_poster) = seed_covers_from_local_steam_cache(root, &game.exe);

    // 2. Steam Store API (français)
    if let Some(appid) = resolve_steam_appid(&game.exe, &game.name)
        && let Some(meta) = fetch_steam_metadata(&appid, ts)
    {
        if !has_cover {
            let fallback = format!("{STEAM_HEADER_BASE}/{appid}/header.jpg");
            let primary = meta.cover_url.as_deref().unwrap_or(&fallback);
            has_cover = download_image(primary, &cover_dst);
            if !has_cover && primary != fallback {
                let _ = download_image(&fallback, &cover_dst);
            }
        }
        if !has_poster {
            let hd_poster = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900_2x.jpg");
            let sd_poster = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900.jpg");
            has_poster = download_image(&hd_poster, &poster_dst);
            if !has_poster {
                let _ = download_image(&sd_poster, &poster_dst);
            }
        }
        save_cached(root, &game.exe, &meta)?;
        return Ok(meta);
    }

    // 3. Fallback GOG Catalog API (fr-FR) : télécharge à la fois la bannière ET l'affiche 2:3 !
    if let Some(meta) = fetch_gog_metadata(&game.name, ts) {
        if !has_cover && let Some(url) = meta.cover_url.as_deref() {
            let _ = download_image(url, &cover_dst);
        }
        if !has_poster && let Some(purl) = meta.poster_url.as_deref() {
            let _ = download_image(purl, &poster_dst);
        }
        save_cached(root, &game.exe, &meta)?;
        return Ok(meta);
    }

    if has_cover || has_poster {
        let offline_meta = GameMetadata {
            source: "Cache local Steam".to_string(),
            steam_appid: local_steam_appid(&game.exe),
            fetched_at: ts,
            ..Default::default()
        };
        save_cached(root, &game.exe, &offline_meta)?;
        return Ok(offline_meta);
    }

    anyhow::bail!(
        "Aucune métadonnée trouvée sur Steam ou GOG pour « {} »",
        game.name
    )
}

/// Télécharge ou copie depuis le cache local l'affiche verticale `600x900` si elle manque.
pub fn fetch_poster_if_missing(root: &AppRoot, game: &Game) -> bool {
    let dst = poster_path(root, &game.exe);
    if dst.is_file() {
        return true;
    }
    let (_, seeded_poster) = seed_covers_from_local_steam_cache(root, &game.exe);
    if seeded_poster {
        return true;
    }
    let cached = load_cached(root, &game.exe);
    if let Some(purl) = cached.as_ref().and_then(|m| m.poster_url.as_deref())
        && download_image(purl, &dst)
    {
        return true;
    }
    let appid = cached
        .and_then(|m| m.steam_appid)
        .or_else(|| resolve_steam_appid(&game.exe, &game.name));
    let Some(appid) = appid else {
        return false;
    };
    let hd_url = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900_2x.jpg");
    if download_image(&hd_url, &dst) {
        return true;
    }
    let sd_url = format!("{STEAM_HEADER_BASE}/{appid}/library_600x900.jpg");
    download_image(&sd_url, &dst)
}

/// Détecte l'AppID Steam uniquement à partir des fichiers locaux (sans appel réseau).
pub fn local_steam_appid(exe: &Path) -> Option<String> {
    if let Some(id) =
        crate::prefix::steam_appid(exe).filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Some(id);
    }
    for anc in exe.ancestors().skip(2).take(2) {
        if let Ok(txt) = std::fs::read_to_string(anc.join("steam_appid.txt")) {
            let id = txt.trim();
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                return Some(id.to_string());
            }
        }
    }
    steam_appid_from_manifests(exe)
}

/// Détecte l'AppID Steam exact via fichiers locaux ou recherche Steam Store par titre.
pub fn resolve_steam_appid(exe: &Path, title: &str) -> Option<String> {
    local_steam_appid(exe).or_else(|| search_steam_store_appid(title))
}

fn steam_appid_from_manifests(exe: &Path) -> Option<String> {
    let steamapps = exe
        .ancestors()
        .find(|a| a.file_name().is_some_and(|f| f == "steamapps"))?;
    for entry in std::fs::read_dir(steamapps).ok()?.flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
            continue;
        }
        let Ok(txt) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let (Some(dir), Some(id)) = (vdf_field(&txt, "installdir"), vdf_field(&txt, "appid"))
        else {
            continue;
        };
        if !id.is_empty() && exe.starts_with(steamapps.join("common").join(&dir)) {
            return Some(id);
        }
    }
    None
}

fn vdf_field(txt: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    txt.lines().find_map(|line| {
        let rest = &line[line.find(&pat)? + pat.len()..];
        let rest2 = &rest[rest.find('"')? + 1..];
        Some(rest2[..rest2.find('"')?].to_string())
    })
}

fn search_steam_store_appid(title: &str) -> Option<String> {
    let q = title.trim();
    let target = norm(q);
    if target.is_empty() {
        return None;
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=french&cc=fr",
        url_encode(q)
    );
    let v: Value = serde_json::from_str(&curl_text(&url)?).ok()?;
    let items = v.get("items")?.as_array()?;
    if items.is_empty() {
        return None;
    }
    let id_of = |it: &Value| {
        it.get("id").and_then(|x| {
            x.as_u64()
                .map(|n| n.to_string())
                .or_else(|| x.as_str().map(str::to_string))
        })
    };
    items
        .iter()
        .find(|it| {
            it.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| norm(n) == target)
        })
        .and_then(id_of)
        .or_else(|| {
            items
                .iter()
                .find(|it| {
                    let c = it
                        .get("name")
                        .and_then(Value::as_str)
                        .map(norm)
                        .unwrap_or_default();
                    !c.is_empty() && (c.contains(&target) || target.contains(&c))
                })
                .and_then(id_of)
        })
        .or_else(|| id_of(&items[0]))
}

fn fetch_steam_metadata(appid: &str, fetched_at: u64) -> Option<GameMetadata> {
    let url = format!(
        "https://store.steampowered.com/api/appdetails?appids={}&l=french",
        url_encode(appid)
    );
    parse_steam_appdetails(&curl_text(&url)?, appid, fetched_at)
}

pub fn parse_steam_appdetails(json: &str, appid: &str, fetched_at: u64) -> Option<GameMetadata> {
    let v: Value = serde_json::from_str(json).ok()?;
    let entry = v.get(appid)?;
    if entry.get("success").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let data = entry.get("data")?;
    let short_description = data
        .get("short_description")
        .and_then(Value::as_str)
        .map(clean_html)
        .unwrap_or_default();
    let release_date = data
        .get("release_date")
        .and_then(|r| r.get("date"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let metacritic = data
        .get("metacritic")
        .and_then(|m| m.get("score"))
        .and_then(Value::as_u64)
        .map(|s| s as u32);
    let cover_url = data
        .get("header_image")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| Some(format!("{STEAM_HEADER_BASE}/{appid}/header.jpg")));

    Some(GameMetadata {
        source: "Steam".to_string(),
        steam_appid: Some(appid.to_string()),
        short_description,
        developers: string_list(data.get("developers"), "name"),
        publishers: string_list(data.get("publishers"), "name"),
        genres: string_list(data.get("genres"), "description"),
        release_date,
        metacritic,
        cover_url,
        poster_url: Some(format!(
            "{STEAM_HEADER_BASE}/{appid}/library_600x900_2x.jpg"
        )),
        fetched_at,
    })
}

fn fetch_gog_metadata(title: &str, fetched_at: u64) -> Option<GameMetadata> {
    let q = title.trim();
    if q.is_empty() {
        return None;
    }
    let url = format!(
        "https://catalog.gog.com/v1/catalog?limit=5&query={}&locale=fr-FR&countryCode=FR&currencyCode=EUR",
        url_encode(q)
    );
    let raw = curl_text(&url)?;
    let mut meta = parse_gog_catalog(&raw, q, fetched_at)?;
    if meta.short_description.is_empty()
        && let Some(prod_id) = extract_gog_product_id(&raw, q)
        && let Some(desc) = fetch_gog_product_description(&prod_id)
    {
        meta.short_description = desc;
    }
    Some(meta)
}

fn extract_gog_product_id(json: &str, query: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let products = v.get("products")?.as_array()?;
    let target = norm(query);
    let prod = products
        .iter()
        .find(|p| {
            p.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| norm(t) == target)
        })
        .or_else(|| products.first())?;
    prod.get("id").and_then(|id| {
        id.as_str()
            .map(str::to_string)
            .or_else(|| id.as_u64().map(|n| n.to_string()))
    })
}

fn fetch_gog_product_description(prod_id: &str) -> Option<String> {
    let url = format!(
        "https://api.gog.com/products/{}?expand=description&locale=fr-FR",
        url_encode(prod_id)
    );
    let v: Value = serde_json::from_str(&curl_text(&url)?).ok()?;
    let desc = v.get("description")?;
    let raw = desc
        .get("lead")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| desc.get("full").and_then(Value::as_str))?;
    let cleaned = clean_html(raw);
    (!cleaned.is_empty()).then_some(cleaned)
}

pub fn parse_gog_catalog(json: &str, query: &str, fetched_at: u64) -> Option<GameMetadata> {
    let v: Value = serde_json::from_str(json).ok()?;
    let products = v.get("products")?.as_array()?;
    if products.is_empty() {
        return None;
    }
    let target = norm(query);
    let prod = products
        .iter()
        .find(|p| {
            p.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| norm(t) == target)
        })
        .unwrap_or(&products[0]);
    let short_description = prod
        .get("shortDescription")
        .or_else(|| prod.get("description"))
        .and_then(Value::as_str)
        .map(clean_html)
        .unwrap_or_default();
    let raw_date = prod
        .get("releaseDate")
        .or_else(|| prod.get("globalReleaseDate"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let horiz = prod
        .get("coverHorizontal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let vert = prod
        .get("coverVertical")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Some(GameMetadata {
        source: "GOG".to_string(),
        steam_appid: None,
        short_description,
        developers: string_list(prod.get("developers"), "name"),
        publishers: string_list(prod.get("publishers"), "name"),
        genres: string_list(prod.get("genres"), "name"),
        release_date: raw_date.split('T').next().unwrap_or(raw_date).to_string(),
        metacritic: None,
        cover_url: horiz.or_else(|| vert.clone()),
        poster_url: vert,
        fetched_at,
    })
}

fn curl_bytes(url: &str, accept: &str) -> Option<Vec<u8>> {
    let out = Command::new("curl")
        .args([
            "-sfL",
            "--max-time",
            "15",
            "-H",
            accept,
            "-A",
            "copy_launcher",
            url,
        ])
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

fn curl_text(url: &str) -> Option<String> {
    String::from_utf8(curl_bytes(url, "Accept: application/json")?).ok()
}

fn download_image(url: &str, dst: &Path) -> bool {
    let Some(bytes) = curl_bytes(url, "Accept: image/jpeg,image/png,image/webp,*/*;q=0.5") else {
        return false;
    };
    is_valid_image_bytes(&bytes) && atomic_write_bytes(dst, &bytes).is_ok()
}

fn string_list(val: Option<&Value>, obj_field: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in val.and_then(Value::as_array).into_iter().flatten() {
        let s = item
            .as_str()
            .or_else(|| item.get(obj_field).and_then(Value::as_str))
            .map(clean_html)
            .unwrap_or_default();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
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

/// Supprime les balises HTML (`<br>`, `<p>`, etc.) et décode les entités HTML courantes.
pub fn clean_html(raw: &str) -> String {
    let (mut no_tags, mut in_tag, mut tag_buf) =
        (String::with_capacity(raw.len()), false, String::new());
    for ch in raw.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let t = tag_buf.trim().to_ascii_lowercase();
            if t == "br" || t.starts_with("br/") || t.starts_with("br ") || t == "/p" || t == "p" {
                no_tags.push(' ');
            }
        } else if in_tag {
            tag_buf.push(ch);
        } else {
            no_tags.push(ch);
        }
    }
    const ENTITIES: &[(&str, &str)] = &[
        ("&quot;", "\""),
        ("&#34;", "\""),
        ("&#39;", "'"),
        ("&#039;", "'"),
        ("&apos;", "'"),
        ("&rsquo;", "’"),
        ("&nbsp;", " "),
        ("&#160;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&ndash;", "–"),
        ("&mdash;", "—"),
        ("&hellip;", "…"),
        ("&amp;", "&"),
    ];
    let mut s = no_tags;
    for (from, to) in ENTITIES {
        if s.contains(from) {
            s = s.replace(from, to);
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_html_strips_tags_and_decodes_entities() {
        let raw =
            "<p>Explorez &quot;Core&nbsp;Keeper&quot;<br/>avec l&#39;équipe &amp; vos amis !</p>";
        assert_eq!(
            clean_html(raw),
            "Explorez \"Core Keeper\" avec l'équipe & vos amis !"
        );
    }

    #[test]
    fn parses_steam_appdetails_and_gog_catalog_with_vertical_poster() {
        let sample_steam = r#"{"1621690":{"success":true,"data":{
            "short_description":"Explorez une caverne infinie&nbsp;!<br>Mine &amp; survie.",
            "header_image":"https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1621690/header.jpg",
            "developers":["Pugstorm"],"publishers":["Fireshine Games"],"metacritic":{"score":85},
            "genres":[{"id":"25","description":"Aventure"},{"id":"3","description":"RPG"}],
            "release_date":{"coming_soon":false,"date":"27 août 2024"}
        }}}"#;
        let ms = parse_steam_appdetails(sample_steam, "1621690", 1_700_000_000).unwrap();
        assert_eq!((ms.source.as_str(), ms.metacritic), ("Steam", Some(85)));
        assert!(
            ms.poster_url
                .as_deref()
                .unwrap()
                .contains("library_600x900_2x.jpg")
        );

        let sample_gog = r#"{"products":[{"title":"Cyberpunk 2077","developers":["CD PROJEKT RED"],
            "publishers":["CD PROJEKT RED"],"genres":[{"name":"Jeu de rôle"},{"name":"Action"}],
            "releaseDate":"2020.12.10",
            "coverHorizontal":"https://images.gog-statics.com/cover_h.jpg",
            "coverVertical":"https://images.gog-statics.com/cover_v_2x3.jpg"}]}"#;
        let mg = parse_gog_catalog(sample_gog, "Cyberpunk 2077", 1_700_000_123).unwrap();
        assert_eq!(
            mg.cover_url.as_deref(),
            Some("https://images.gog-statics.com/cover_h.jpg")
        );
        assert_eq!(
            mg.poster_url.as_deref(),
            Some("https://images.gog-statics.com/cover_v_2x3.jpg")
        );
    }

    #[test]
    fn seeds_covers_from_local_steam_librarycache_hashed_subdirs() {
        let base = std::env::temp_dir().join(format!("cl_meta_lcache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sroot = base.join("Steam");
        let steamapps = sroot.join("steamapps");
        let gdir = steamapps.join("common/MyCoolGame");
        std::fs::create_dir_all(&gdir).unwrap();
        let exe = gdir.join("MyCoolGame.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        std::fs::write(
            steamapps.join("appmanifest_424242.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\"424242\"\n\t\"installdir\"\t\"MyCoolGame\"\n}\n",
        )
        .unwrap();

        let hash_dir = sroot.join("appcache/librarycache/424242/abcdef123456");
        std::fs::create_dir_all(&hash_dir).unwrap();
        let mut fake_jpg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        fake_jpg.resize(128, 0xAB);
        std::fs::write(hash_dir.join("library_capsule.jpg"), &fake_jpg).unwrap();
        std::fs::write(hash_dir.join("library_header.jpg"), &fake_jpg).unwrap();

        let app_root = AppRoot(base.join("app_data"));
        let (has_cover, has_poster) =
            seed_covers_from_steam_roots(&app_root, &exe, std::slice::from_ref(&sroot));
        assert!(has_cover && has_poster);
        assert!(cover_path(&app_root, &exe).is_file());
        assert!(poster_path(&app_root, &exe).is_file());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn disk_cache_roundtrip() {
        let dir = std::env::temp_dir().join(format!("cl_meta_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, exe) = (
            AppRoot(dir.clone()),
            Path::new("/games/CoreKeeper/CoreKeeper.exe"),
        );
        let meta = GameMetadata {
            source: "Steam".into(),
            steam_appid: Some("1621690".into()),
            fetched_at: 42,
            ..Default::default()
        };
        save_cached(&root, exe, &meta).unwrap();
        assert_eq!(load_cached(&root, exe).as_ref(), Some(&meta));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
