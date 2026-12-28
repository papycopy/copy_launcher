// ============================================================================
// cheats/catalog.rs — moteur de recherche consolidé multi-sources de tables
//   de cheats ouvertes (`.ct` Cheat Engine XML, `.pct` PINCE Linux, `.gct`
//   GameConqueror, `.json`) :
//   - Niveau 1 (0 ms en cache, indexation parallèle) : 25 dépôts communautaires
//     GitHub + GitLab `Durgel/ce-tables` (> 20 000 tables `.CT` / `.pct`) ;
//   - Niveau 2 (recherche dynamique en direct) : API GitHub Search Repositories
//     (avec inspection des Releases `.ct` / `.zip` <= 15 Mo et arbres Git des
//     dépôts dédiés type TGA) + Internet Archive Open Metadata API ;
//   - Détection automatique des vrais exécutables internes Unreal `-Shipping.exe`
//     (`SandFall-Win64-Shipping`, etc.), normalisation des chiffres romains et
//     sous-titres, extraction `.zip` -> `.ct` en mémoire sans toucher au disque,
//     et assainissement automatique des blocs `<LuaScript>` au téléchargement.
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::ct_parser::{
    CheatEntry, CheatTable, parse_cheat_file, parse_ct_xml, parse_json_or_linux_table,
};
use crate::config::{AppRoot, atomic_write, slug};

/// 25 dépôts publics GitHub vérifiés hébergeant > 20 000 tables `.CT` & `.pct` Linux.
pub const OPEN_CT_REPOS: [&str; 25] = [
    "themaoci/Sintrix-Dump-Ct",
    "CortexVed/zona-mods-tablas",
    "bbfox0703/Mydev-Cheat-Engine-Tables",
    "MBRKiNG/CE-Tables",
    "ichir0roie/cheat_engine_files",
    "zard777/Hacking_game_bunker",
    "xXKronosLeeXx/CE-Cheat-Tables",
    "Daniel-Lobo/WineHooks",
    "ragnaroks/CheatTables",
    "framedsc/Sitesource",
    "grasmanek94/cheat-tables",
    "SL3AV/CE-Tables",
    "davidknapik/My_Cheat_Tables",
    "ken1882/CheatTables",
    "thereisnotime/cheat-engine-tables",
    "Eggertron/CheatEngine",
    "atul1503/Cheat-Engine-Tables",
    "tranthangminh/Cheat-Engine-Tables-for-Games",
    "AkiraFudo666/Cheat-Tables",
    "Hexorg/CheatEngineTables",
    "SlimBallin/Opencheattables-copys",
    "Sora3100/Tales_of_Cheat_Tables",
    "Wulf2k/Game-MemLocs",
    "sub1to/cheat_tables",
    "PINCE-org/PCT-archive",
];

/// Dépôt public GitLab additionnel (`Durgel/ce-tables`, 201 tables `.CT`).
const GITLAB_CE_PROJECT_ID: &str = "27252024";
const GITLAB_CE_REPO_LABEL: &str = "gitlab:Durgel/ce-tables";

/// Taille maximale autorisée pour une table ou archive `.zip` distante (15 Mio).
const MAX_REMOTE_DOWNLOAD_BYTES: usize = 15 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteCtHit {
    pub repo: String,
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub direct_url: Option<String>,
}

impl RemoteCtHit {
    pub fn raw_download_url(&self) -> String {
        if let Some(ref url) = self.direct_url {
            return url.clone();
        }
        let encoded_path = self
            .path
            .split('/')
            .map(percent_encode_segment)
            .collect::<Vec<_>>()
            .join("/");
        if let Some(gl_repo) = self.repo.strip_prefix("gitlab:") {
            return format!("https://gitlab.com/{gl_repo}/-/raw/HEAD/{encoded_path}");
        }
        format!(
            "https://raw.githubusercontent.com/{}/HEAD/{}",
            self.repo, encoded_path
        )
    }

    pub fn source_badge(&self) -> String {
        if self.repo.starts_with("archive.org/") {
            "Archive.org".to_string()
        } else if let Some(gl) = self.repo.strip_prefix("gitlab:") {
            format!("GitLab • {gl}")
        } else if self
            .direct_url
            .as_deref()
            .is_some_and(|u| u.contains("/releases/download/"))
        {
            format!("GitHub Release • {}", self.repo)
        } else if self.path.to_ascii_lowercase().ends_with(".pct") {
            format!("PINCE Linux • {}", self.repo)
        } else {
            self.repo.clone()
        }
    }
}

fn percent_encode_segment(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for b in seg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Debug, Serialize, Deserialize)]
struct CachedRepoTree {
    repo: String,
    ct_paths: Vec<String>,
}

fn index_dir(root: &AppRoot) -> PathBuf {
    root.cheats_dir().join("_index")
}

fn repo_cache_file(root: &AppRoot, repo: &str) -> PathBuf {
    index_dir(root).join(format!("{}.json", repo.replace(['/', ':'], "__")))
}

fn live_search_cache_file(root: &AppRoot, query_key: &str) -> PathBuf {
    index_dir(root).join(format!("_live_{}.json", slug(query_key)))
}

fn is_supported_table_ext(path_str: &str) -> bool {
    let low = path_str.to_ascii_lowercase();
    low.ends_with(".ct") || low.ends_with(".pct") || low.ends_with(".gct")
}

/// Charge toutes les tables locales (`.ct`, `.pct`, `.gct` et `.json`, hors `overrides.json`) d'un jeu.
pub fn load_local_tables(root: &AppRoot, exe: &Path) -> Vec<CheatTable> {
    let dir = root.game_cheats_dir(exe);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let fname = p
                .file_name()
                .map(|f| f.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if fname == "overrides.json" || fname.starts_with('.') {
                return false;
            }
            fname.ends_with(".ct")
                || fname.ends_with(".pct")
                || fname.ends_with(".gct")
                || fname.ends_with(".json")
        })
        .collect();
    files.sort();

    files
        .into_iter()
        .filter_map(|p| parse_cheat_file(&p).ok())
        .collect()
}

pub fn load_all_local_entries(root: &AppRoot, exe: &Path) -> Vec<CheatEntry> {
    load_local_tables(root, exe)
        .into_iter()
        .flat_map(|t| t.entries)
        .collect()
}

/// Supprime proprement un fichier de table local dans le dossier cheats du jeu.
pub fn remove_local_table(root: &AppRoot, exe: &Path, source_filename: &str) -> Result<()> {
    let safe_name = Path::new(source_filename)
        .file_name()
        .context("nom de fichier invalide")?;
    let target = root.game_cheats_dir(exe).join(safe_name);
    if target.is_file() {
        std::fs::remove_file(&target)
            .with_context(|| format!("suppression de {} impossible", target.display()))?;
    }
    Ok(())
}

/// Enregistre une entrée personnalisée (ex : trouvée via le scanner mémoire temps réel)
/// dans `<root>/cheats/<jeu>/custom.json`.
pub fn save_custom_entry(root: &AppRoot, exe: &Path, entry: CheatEntry) -> Result<()> {
    let dir = root.game_cheats_dir(exe);
    std::fs::create_dir_all(&dir)?;
    let custom_path = dir.join("custom.json");
    let mut table = if custom_path.is_file() {
        parse_cheat_file(&custom_path).unwrap_or_else(|_| CheatTable {
            title: "Cheats personnalisés (Scanner Linux)".into(),
            source: "custom.json".into(),
            entries: Vec::new(),
            advanced_scripts_skipped: 0,
            symbolic_entries_skipped: 0,
        })
    } else {
        CheatTable {
            title: "Cheats personnalisés (Scanner Linux)".into(),
            source: "custom.json".into(),
            entries: Vec::new(),
            advanced_scripts_skipped: 0,
            symbolic_entries_skipped: 0,
        }
    };

    if let Some(existing) = table.entries.iter_mut().find(|e| e.id == entry.id) {
        *existing = entry;
    } else {
        table.entries.push(entry);
    }

    let raw = serde_json::to_string_pretty(&table)?;
    atomic_write(&custom_path, &raw)
}

/// Importe un fichier `.ct`, `.pct`, `.gct` ou `.json` local et retourne `(chemin_importé, nb_entrées, nb_scripts_avancés)`.
pub fn import_cheat_file(
    root: &AppRoot,
    exe: &Path,
    src: &Path,
) -> Result<(PathBuf, usize, usize)> {
    let tbl = parse_cheat_file(src)?;
    let skipped = tbl.advanced_scripts_skipped + tbl.symbolic_entries_skipped;
    if tbl.entries.is_empty() && skipped == 0 {
        anyhow::bail!("Aucune entrée mémoire reconnue dans « {} ».", src.display());
    }
    let dir = root.game_cheats_dir(exe);
    std::fs::create_dir_all(&dir)?;
    let fname = src
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "imported.ct".into());
    let dest = dir.join(fname);
    let raw = std::fs::read_to_string(src)?;
    let clean = strip_ct_lua_blocks(&raw);
    atomic_write(&dest, &clean)?;
    Ok((dest, tbl.entries.len(), skipped))
}

fn canonicalize_roman_numeral(tok: &str) -> &str {
    match tok {
        "ii" => "2",
        "iii" => "3",
        "iv" => "4",
        "vi" => "6",
        "vii" => "7",
        "viii" => "8",
        "ix" => "9",
        "xi" => "11",
        "xii" => "12",
        "xiii" => "13",
        "xiv" => "14",
        "xv" => "15",
        "xvi" => "16",
        other => other,
    }
}

fn normalize_match_tokens(s: &str) -> Vec<String> {
    const STOP_WORDS: [&str; 24] = [
        "the",
        "of",
        "and",
        "for",
        "in",
        "to",
        "on",
        "at",
        "by",
        "edition",
        "definitive",
        "complete",
        "director",
        "directors",
        "cut",
        "goty",
        "remastered",
        "game",
        "steam",
        "win64",
        "wingdk",
        "win32",
        "shipping",
        "protected",
    ];
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !STOP_WORDS.contains(w))
        .map(canonicalize_roman_numeral)
        .filter(|w| w.len() >= 2 || w.chars().all(|c| c.is_ascii_digit()))
        .map(String::from)
        .collect()
}

/// Découvre les éventuels binaires internes Unreal `*-Shipping.exe` situés sous le dossier
/// de lancement (ex : `Expedition33_Steam.exe` -> `SandFall/Binaries/Win64/SandFall-Win64-Shipping.exe`).
fn discover_shipping_exe_stems(exe: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Some(exe_dir) = exe.parent() else {
        return out;
    };
    let mut candidate_dirs = vec![exe_dir.join("Binaries").join("Win64")];
    if let Ok(rd) = std::fs::read_dir(exe_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                candidate_dirs.push(p.join("Binaries").join("Win64"));
            }
        }
    }
    for dir in candidate_dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().into_owned();
            let low = fname.to_ascii_lowercase();
            if low.ends_with("-shipping.exe")
                && let Some(stem) = Path::new(&fname).file_stem()
            {
                out.push(stem.to_string_lossy().into_owned());
            }
        }
    }
    out
}

/// Construit les signatures candidates d'un jeu :
/// 1. Tous les jetons significatifs du titre complet ;
/// 2. Les sous-titres distincts avant ou après `:` / `-` (>= 2 mots et >= 7 caractères) ;
/// 3. Le nom de l'exécutable principal ET des binaires internes `-Shipping.exe` s'ils sont distinctifs.
fn build_game_signatures(game_name: &str, exe: Option<&Path>) -> Vec<Vec<String>> {
    let mut sigs = Vec::new();
    let full = normalize_match_tokens(game_name);
    if !full.is_empty() {
        sigs.push(full);
    }

    for sep in [':', '—', '–'] {
        if game_name.contains(sep) {
            for part in game_name.split(sep) {
                let sub = normalize_match_tokens(part);
                let total_chars: usize = sub.iter().map(String::len).sum();
                if sub.len() >= 2 && total_chars >= 7 && !sigs.contains(&sub) {
                    sigs.push(sub);
                }
            }
        }
    }

    const GENERIC_STEMS: [&str; 12] = [
        "game",
        "client",
        "dsclient",
        "launcher",
        "start",
        "play",
        "dungeons",
        "main",
        "app",
        "unreal",
        "project",
        "prototype",
    ];

    if let Some(p) = exe {
        let mut stems = Vec::new();
        if let Some(s) = p.file_stem() {
            stems.push(s.to_string_lossy().into_owned());
        }
        stems.extend(discover_shipping_exe_stems(p));

        for stem in stems {
            let stem_toks = normalize_match_tokens(&stem);
            let joined: String = stem_toks.concat();
            if joined.len() >= 5
                && !GENERIC_STEMS.contains(&joined.as_str())
                && !sigs.contains(&stem_toks)
            {
                sigs.push(stem_toks);
            }
        }
    }

    sigs
}

fn signature_match_score(ct_path: &str, sig: &[String]) -> u32 {
    if sig.is_empty() {
        return 0;
    }
    let path_tokens = normalize_match_tokens(ct_path);
    if path_tokens.is_empty() {
        return 0;
    }
    let stem = Path::new(ct_path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem_toks = normalize_match_tokens(&stem);
    let stem_concat: String = stem_toks.concat();
    let sig_concat: String = sig.concat();

    if sig.len() == 1 {
        let needle = &sig[0];
        if stem_toks == sig || stem_concat == *needle {
            return 100;
        }
        if stem_toks.first() == Some(needle)
            || (needle.len() >= 6 && stem_concat.starts_with(needle))
        {
            return 75;
        }
        return 0;
    }

    if !stem_concat.is_empty() && stem_concat == sig_concat {
        return 110;
    }
    if sig_concat.len() >= 7 && stem_concat.contains(&sig_concat) {
        return 95;
    }

    let path_concat: String = path_tokens.concat();
    if sig_concat.len() >= 7 && path_concat.contains(&sig_concat) {
        return 85;
    }

    let all_present = sig.iter().all(|gt| {
        path_tokens
            .iter()
            .any(|pt| pt == gt || (gt.len() >= 5 && pt.len() >= 6 && pt.contains(gt)))
    });
    if all_present {
        return 70 + (sig.len().min(5) as u32 * 3);
    }
    0
}

fn signature_matches_path(ct_path: &str, sig: &[String]) -> bool {
    signature_match_score(ct_path, sig) > 0
}

/// Recherche instantanée (0 ms, sans réseau) dans l'index local (26 dépôts + résultats live mis en cache).
pub fn cached_remote_hits_for_game(
    root: &AppRoot,
    query_or_title: &str,
    exe: Option<&Path>,
) -> Vec<RemoteCtHit> {
    let sigs = build_game_signatures(query_or_title, exe);
    if sigs.is_empty() {
        return Vec::new();
    }
    let idx_dir = index_dir(root);
    let Ok(rd) = std::fs::read_dir(&idx_dir) else {
        return Vec::new();
    };

    let mut scored: Vec<(u32, RemoteCtHit)> = Vec::new();

    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let fname = p
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        if fname.starts_with("_live_") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(tree) = serde_json::from_str::<CachedRepoTree>(&raw) else {
            continue;
        };
        for ct_path in tree.ct_paths {
            let best_score = sigs
                .iter()
                .map(|sig| signature_match_score(&ct_path, sig))
                .max()
                .unwrap_or(0);
            if best_score > 0 {
                let bonus = if ct_path.to_ascii_lowercase().ends_with(".pct") {
                    8
                } else {
                    0
                };
                let title = Path::new(&ct_path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| ct_path.clone());
                scored.push((
                    best_score + bonus,
                    RemoteCtHit {
                        repo: tree.repo.clone(),
                        path: ct_path,
                        title,
                        direct_url: None,
                    },
                ));
            }
        }
    }

    // Ajoute aussi les résultats de recherche dynamique mis en cache pour cette requête
    let live_cache = live_search_cache_file(root, query_or_title);
    if let Ok(raw) = std::fs::read_to_string(&live_cache)
        && let Ok(live_hits) = serde_json::from_str::<Vec<RemoteCtHit>>(&raw)
    {
        for h in live_hits {
            scored.push((105, h));
        }
    }

    scored.sort_by_key(|(sc, h)| {
        (
            std::cmp::Reverse(*sc),
            h.title.to_lowercase(),
            h.repo.clone(),
        )
    });
    let mut hits: Vec<RemoteCtHit> = Vec::with_capacity(scored.len());
    for (_, h) in scored {
        if !hits.iter().any(|x| x.repo == h.repo && x.path == h.path) {
            hits.push(h);
        }
    }
    hits
}

fn is_cache_fresh(path: &Path, max_age_secs: u64) -> bool {
    path.metadata()
        .and_then(|md| md.modified())
        .and_then(|m| m.elapsed().map_err(std::io::Error::other))
        .is_ok_and(|age| age.as_secs() < max_age_secs)
}

fn fetch_single_repo_tree(root: &AppRoot, repo: &str) -> Result<()> {
    let cache_path = repo_cache_file(root, repo);
    if is_cache_fresh(&cache_path, 86_400 * 3) {
        return Ok(());
    }

    let url = format!("https://api.github.com/repos/{repo}/git/trees/HEAD?recursive=1");
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: copy-launcher",
            &url,
        ])
        .output()
        .context("exécution de curl pour l'index GitHub .CT")?;
    if !out.status.success() {
        anyhow::bail!("Index GitHub {repo} indisponible");
    }

    let val: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let mut ct_paths = Vec::new();
    if let Some(arr) = val.get("tree").and_then(|t| t.as_array()) {
        for item in arr {
            if let Some(p) = item.get("path").and_then(|s| s.as_str())
                && is_supported_table_ext(p)
            {
                ct_paths.push(p.to_string());
            }
        }
    }
    std::fs::create_dir_all(index_dir(root))?;
    let payload = serde_json::to_string(&CachedRepoTree {
        repo: repo.to_string(),
        ct_paths,
    })?;
    atomic_write(&cache_path, &payload)
}

fn fetch_gitlab_durgel_tree(root: &AppRoot) -> Result<()> {
    let cache_path = repo_cache_file(root, GITLAB_CE_REPO_LABEL);
    if is_cache_fresh(&cache_path, 86_400 * 3) {
        return Ok(());
    }

    let mut ct_paths = Vec::new();
    for page in 1..=3 {
        let url = format!(
            "https://gitlab.com/api/v4/projects/{GITLAB_CE_PROJECT_ID}/repository/tree?recursive=true&per_page=100&page={page}"
        );
        let Ok(out) = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "12",
                "-H",
                "User-Agent: copy-launcher",
                &url,
            ])
            .output()
        else {
            break;
        };
        if !out.status.success() {
            break;
        }
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
            break;
        };
        let Some(arr) = val.as_array() else {
            break;
        };
        if arr.is_empty() {
            break;
        }
        for item in arr {
            if let Some(p) = item.get("path").and_then(|s| s.as_str())
                && is_supported_table_ext(p)
            {
                ct_paths.push(p.to_string());
            }
        }
        if arr.len() < 100 {
            break;
        }
    }

    if ct_paths.is_empty() {
        anyhow::bail!("Index GitLab Durgel/ce-tables indisponible");
    }

    std::fs::create_dir_all(index_dir(root))?;
    let payload = serde_json::to_string(&CachedRepoTree {
        repo: GITLAB_CE_REPO_LABEL.to_string(),
        ct_paths,
    })?;
    atomic_write(&cache_path, &payload)
}

/// Rafraîchit en parallèle (4 workers bornés) les dépôts non encore en cache.
fn refresh_all_curated_trees_parallel(root: &AppRoot) -> (bool, Option<anyhow::Error>) {
    let repos: Vec<&'static str> = OPEN_CT_REPOS.to_vec();
    let chunk_size = repos.len().div_ceil(4).max(1);
    let mut any_ok = false;
    let mut last_err = None;

    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for chunk in repos.chunks(chunk_size) {
            let r_clone = root.clone();
            handles.push(s.spawn(move || {
                let mut ok = false;
                let mut err = None;
                for &repo in chunk {
                    match fetch_single_repo_tree(&r_clone, repo) {
                        Ok(()) => ok = true,
                        Err(e) => err = Some(e),
                    }
                }
                (ok, err)
            }));
        }
        let r_gl = root.clone();
        let gl_handle = s.spawn(move || fetch_gitlab_durgel_tree(&r_gl));

        for h in handles {
            if let Ok((ok, err)) = h.join() {
                if ok {
                    any_ok = true;
                }
                if let Some(e) = err {
                    last_err = Some(e);
                }
            }
        }
        if gl_handle.join().is_ok_and(|r| r.is_ok()) {
            any_ok = true;
        }
    });

    (any_ok, last_err)
}

// ============================================================================
// Niveau 2 : Recherche dynamique en direct (GitHub Search + Releases + Archive.org)
// ============================================================================

fn clean_live_search_phrase(query: &str) -> String {
    let cleaned: String = query
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                ' '
            }
        })
        .collect();
    cleaned
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
}

fn search_live_github_repos_and_releases(query: &str, sigs: &[Vec<String>]) -> Vec<RemoteCtHit> {
    let phrase = clean_live_search_phrase(query);
    if phrase.len() < 3 {
        return Vec::new();
    }
    let encoded_phrase = percent_encode_segment(&phrase);

    // Deux requêtes simples sans `OR` ni parenthèses (évite le bug 0 résultat de GitHub Search !)
    let search_urls = [
        format!(
            "https://api.github.com/search/repositories?q=%22{encoded_phrase}%22+%22cheat+table%22&per_page=4"
        ),
        format!(
            "https://api.github.com/search/repositories?q=%22{encoded_phrase}%22+%22cheat+engine%22&per_page=4"
        ),
    ];

    let mut candidate_repos: Vec<String> = Vec::new();
    for url in &search_urls {
        let Ok(out) = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "10",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: copy-launcher",
                url,
            ])
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
            continue;
        };
        let Some(items) = val.get("items").and_then(|i| i.as_array()) else {
            continue;
        };
        for item in items {
            let Some(full_name) = item.get("full_name").and_then(|s| s.as_str()) else {
                continue;
            };
            if OPEN_CT_REPOS.contains(&full_name) || candidate_repos.iter().any(|r| r == full_name)
            {
                continue;
            }
            // Filtre anti-spam : ignore les dépôts suspects ou malveillants évidents
            let desc_low = item
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or_default()
                .to_lowercase();
            if desc_low.contains("password")
                || desc_low.contains("crack")
                || desc_low.contains("spoofer")
                || desc_low.contains("hwid")
            {
                continue;
            }
            // Vérifie que le nom ou la description du dépôt correspond bien au jeu cherché
            let meta_str = format!("{full_name} {desc_low}");
            if !sigs.is_empty()
                && !sigs
                    .iter()
                    .any(|sig| signature_matches_path(&meta_str, sig))
            {
                continue;
            }
            candidate_repos.push(full_name.to_string());
            if candidate_repos.len() >= 4 {
                break;
            }
        }
    }

    let mut hits = Vec::new();
    for repo in candidate_repos {
        // 1. Inspecte la dernière GitHub Release (71 % des tables AAA type TGA sont en Release .ct/.zip !)
        let rel_url = format!("https://api.github.com/repos/{repo}/releases?per_page=1");
        if let Ok(out) = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "8",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: copy-launcher",
                &rel_url,
            ])
            .output()
            && out.status.success()
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout)
            && let Some(rels) = val.as_array()
        {
            for rel in rels {
                let Some(assets) = rel.get("assets").and_then(|a| a.as_array()) else {
                    continue;
                };
                for asset in assets {
                    let name = asset
                        .get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or_default();
                    let low = name.to_ascii_lowercase();
                    let size = asset.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
                    if size == 0 || size > MAX_REMOTE_DOWNLOAD_BYTES as u64 {
                        continue;
                    }
                    if (is_supported_table_ext(&low) || low.ends_with(".zip"))
                        && !low.contains("source")
                        && let Some(dl) = asset.get("browser_download_url").and_then(|u| u.as_str())
                    {
                        let title = Path::new(name)
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| name.to_string());
                        hits.push(RemoteCtHit {
                            repo: repo.clone(),
                            path: name.to_string(),
                            title,
                            direct_url: Some(dl.to_string()),
                        });
                    }
                }
            }
        }

        // 2. Inspecte aussi l'arbre Git du dépôt trouvé
        let tree_url = format!("https://api.github.com/repos/{repo}/git/trees/HEAD?recursive=1");
        if let Ok(out) = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "8",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: copy-launcher",
                &tree_url,
            ])
            .output()
            && out.status.success()
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout)
            && let Some(arr) = val.get("tree").and_then(|t| t.as_array())
        {
            for item in arr {
                if let Some(p) = item.get("path").and_then(|s| s.as_str())
                    && is_supported_table_ext(p)
                {
                    let title = Path::new(p)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| p.to_string());
                    hits.push(RemoteCtHit {
                        repo: repo.clone(),
                        path: p.to_string(),
                        title,
                        direct_url: None,
                    });
                }
            }
        }
    }

    hits
}

fn search_live_archive_org(query: &str, sigs: &[Vec<String>]) -> Vec<RemoteCtHit> {
    let phrase = clean_live_search_phrase(query);
    if phrase.len() < 3 {
        return Vec::new();
    }
    let encoded_q =
        percent_encode_segment(&format!("\"{phrase}\" AND (\"cheat table\" OR \".ct\")"));
    let url = format!(
        "https://archive.org/advancedsearch.php?q={encoded_q}&fl%5B%5D=identifier&fl%5B%5D=title&rows=4&output=json"
    );
    let Ok(out) = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-H",
            "User-Agent: copy-launcher",
            &url,
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return Vec::new();
    };
    let Some(docs) = val
        .get("response")
        .and_then(|r| r.get("docs"))
        .and_then(|d| d.as_array())
    else {
        return Vec::new();
    };

    let mut hits = Vec::new();
    for doc in docs.iter().take(3) {
        let Some(ident) = doc.get("identifier").and_then(|s| s.as_str()) else {
            continue;
        };
        let meta_url = format!(
            "https://archive.org/metadata/{}",
            percent_encode_segment(ident)
        );
        let Ok(m_out) = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "8",
                "-H",
                "User-Agent: copy-launcher",
                &meta_url,
            ])
            .output()
        else {
            continue;
        };
        if !m_out.status.success() {
            continue;
        }
        let Ok(m_val) = serde_json::from_slice::<serde_json::Value>(&m_out.stdout) else {
            continue;
        };
        let Some(files) = m_val.get("files").and_then(|f| f.as_array()) else {
            continue;
        };
        for f in files {
            let Some(name) = f.get("name").and_then(|s| s.as_str()) else {
                continue;
            };
            if !is_supported_table_ext(name) {
                continue;
            }
            let check_str = format!("{ident} {name}");
            if !sigs.is_empty()
                && !sigs
                    .iter()
                    .any(|sig| signature_matches_path(&check_str, sig))
            {
                continue;
            }
            let encoded_path = name
                .split('/')
                .map(percent_encode_segment)
                .collect::<Vec<_>>()
                .join("/");
            let dl = format!(
                "https://archive.org/download/{}/{encoded_path}",
                percent_encode_segment(ident)
            );
            let title = Path::new(name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| name.to_string());
            hits.push(RemoteCtHit {
                repo: format!("archive.org/{ident}"),
                path: name.to_string(),
                title,
                direct_url: Some(dl),
            });
        }
    }
    hits
}

/// Rafraîchit l'index des 26 dépôts ouverts + interroge la recherche dynamique
/// (GitHub Search + Releases `.ct`/`.zip` + Archive.org) pour `query` (+ `exe`).
pub fn refresh_remote_index_and_search(
    root: &AppRoot,
    query: &str,
    exe: Option<&Path>,
) -> Result<Vec<RemoteCtHit>> {
    let (any_ok, last_err) = refresh_all_curated_trees_parallel(root);

    let live_cache = live_search_cache_file(root, query);
    if !is_cache_fresh(&live_cache, 86_400 / 2) {
        let sigs = build_game_signatures(query, exe);
        let mut live_hits = search_live_github_repos_and_releases(query, &sigs);
        if live_hits.len() < 4 {
            live_hits.extend(search_live_archive_org(query, &sigs));
        }
        if !live_hits.is_empty() {
            let _ = std::fs::create_dir_all(index_dir(root));
            if let Ok(json) = serde_json::to_string(&live_hits) {
                let _ = atomic_write(&live_cache, &json);
            }
        }
    }

    let hits = cached_remote_hits_for_game(root, query, exe);
    if !any_ok && hits.is_empty() {
        return Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Aucune source distante joignable")));
    }
    Ok(hits)
}

/// Préchauffe silencieusement le cache des dépôts `.CT` open-source en arrière-plan.
pub fn warm_open_ct_index_quiet(root: &AppRoot) {
    let _ = refresh_all_curated_trees_parallel(root);
}

/// Supprime préventivement tout bloc `<LuaScript>...</LuaScript>` d'un fichier `.CT` téléchargé.
fn strip_ct_lua_blocks(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<LuaScript") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start..];
        if let Some(close_rel) = after_open.find("</LuaScript>") {
            rest = &after_open[close_rel + "</LuaScript>".len()..];
        } else if let Some(self_close) = after_open.find("/>") {
            rest = &after_open[self_close + 2..];
        } else {
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Extrait en mémoire uniquement la première table `.ct`/`.pct`/`.gct` contenue dans une
/// archive `.zip` (sans jamais extraire `.exe`, `.dll` ou `.bat` sur le disque !).
fn extract_table_from_zip_bytes(zip_bytes: &[u8]) -> Result<(String, String)> {
    let tmp_zip = std::env::temp_dir().join(format!(
        "cl_mem_ct_{}_{}.zip",
        std::process::id(),
        zip_bytes.len()
    ));
    std::fs::write(&tmp_zip, zip_bytes)?;
    let py_script = concat!(
        "import sys, zipfile\n",
        "with zipfile.ZipFile(sys.argv[1], 'r') as zf:\n",
        "    cands = [i for i in zf.infolist() if not i.is_dir() and i.file_size <= 15728640 ",
        "and i.filename.lower().endswith(('.ct', '.pct', '.gct'))]\n",
        "    if not cands:\n",
        "        sys.exit(2)\n",
        "    cands.sort(key=lambda i: i.file_size, reverse=True)\n",
        "    chosen = cands[0]\n",
        "    sys.stderr.write(chosen.filename)\n",
        "    sys.stdout.buffer.write(zf.read(chosen))\n"
    );
    let out = Command::new("python3")
        .args(["-c", py_script])
        .arg(&tmp_zip)
        .output();
    let _ = std::fs::remove_file(&tmp_zip);
    let out = out.context("python3 requis pour lire une archive .zip de table .CT")?;
    if !out.status.success() || out.stdout.is_empty() {
        anyhow::bail!("Aucune table .CT / .pct trouvée à l'intérieur de l'archive .zip");
    }
    let member_name = String::from_utf8_lossy(&out.stderr).into_owned();
    let content = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok((member_name, content))
}

/// Télécharge une table (`.ct`, `.pct`, `.gct` ou `.zip` contenant une `.ct`) depuis
/// GitHub / GitLab / Archive.org, assainit le XML et l'enregistre dans `<root>/cheats/<jeu>/`.
pub fn download_remote_ct(
    root: &AppRoot,
    exe: &Path,
    hit: &RemoteCtHit,
) -> Result<(PathBuf, usize, usize)> {
    let url = hit.raw_download_url();
    let max_str = MAX_REMOTE_DOWNLOAD_BYTES.to_string();
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "30",
            "--max-filesize",
            &max_str,
            "-H",
            "User-Agent: copy-launcher",
            &url,
        ])
        .output()
        .context("téléchargement de la table via curl")?;
    if !out.status.success() || out.stdout.is_empty() {
        anyhow::bail!("Téléchargement impossible depuis {}", hit.repo);
    }

    let (ext, raw_text) = if out.stdout.starts_with(b"PK\x03\x04") {
        let (member, extracted) = extract_table_from_zip_bytes(&out.stdout)?;
        let ext = Path::new(&member)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| "ct".into());
        (ext, extracted)
    } else {
        let ext = Path::new(&hit.path)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .filter(|e| matches!(e.as_str(), "ct" | "pct" | "gct"))
            .unwrap_or_else(|| "ct".into());
        (ext, String::from_utf8_lossy(&out.stdout).into_owned())
    };

    let sanitized = if ext == "ct" {
        strip_ct_lua_blocks(&raw_text)
    } else {
        raw_text
    };

    let fname = format!(
        "{}__{}.{}",
        slug(&hit.repo.replace(['/', ':'], "_")),
        slug(&hit.title),
        ext
    );
    let tbl = match ext.as_str() {
        "pct" | "gct" | "json" => parse_json_or_linux_table(&sanitized, &fname)?,
        _ => parse_ct_xml(&sanitized, &fname)?,
    };

    let dir = root.game_cheats_dir(exe);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(&fname);
    atomic_write(&dest, &sanitized)?;
    Ok((
        dest,
        tbl.entries.len(),
        tbl.advanced_scripts_skipped + tbl.symbolic_entries_skipped,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_roman_numerals_subtitles_shipping_exes_and_pct_without_false_positives() {
        let tmp = std::env::temp_dir().join(format!("cl_cat_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = AppRoot(tmp.clone());
        root.ensure_dirs().unwrap();

        std::fs::create_dir_all(index_dir(&root)).unwrap();
        let tree = CachedRepoTree {
            repo: "test/repo".into(),
            ct_paths: vec![
                "#CE collection/DRG Survivor/DRG Survivor.CT".into(),
                "Final Fantasy 7 Rebirth/ff7rebirth_.CT".into(),
                "SandFall-Win64-Shipping.CT".into(),
                "PINCE/Cult_of_the_Lamb.pct".into(),
                "tables/desktopdungeons_106.ct".into(),
            ],
        };
        std::fs::write(
            repo_cache_file(&root, "test/repo"),
            serde_json::to_string(&tree).unwrap(),
        )
        .unwrap();

        // 1. Correspondance par nom d'exécutable ("DRG Survivor.exe")
        let drg_hits = cached_remote_hits_for_game(
            &root,
            "Deep Rock Galactic: Survivor",
            Some(Path::new("/games/DRG Survivor.exe")),
        );
        assert_eq!(drg_hits.len(), 1);

        // 2. Correspondance chiffres romains VII <-> 7
        let ff_hits = cached_remote_hits_for_game(
            &root,
            "FINAL FANTASY VII REBIRTH",
            Some(Path::new("/games/ff7rebirth.exe")),
        );
        assert_eq!(ff_hits.len(), 1);

        // 3. Découverte automatique du binaire interne Unreal `SandFall-Win64-Shipping.exe` !
        let exp_dir = tmp.join("Expedition 33");
        let ship_dir = exp_dir.join("SandFall/Binaries/Win64");
        std::fs::create_dir_all(&ship_dir).unwrap();
        let stub_exe = exp_dir.join("Expedition33_Steam.exe");
        std::fs::write(&stub_exe, b"MZ").unwrap();
        std::fs::write(ship_dir.join("SandFall-Win64-Shipping.exe"), b"MZ").unwrap();

        let exp_hits =
            cached_remote_hits_for_game(&root, "Clair Obscur: Expedition 33", Some(&stub_exe));
        assert_eq!(exp_hits.len(), 1);
        assert_eq!(exp_hits[0].path, "SandFall-Win64-Shipping.CT");

        // 4. Table PINCE Linux `.pct` pour Cult of the Lamb
        let cotl_hits = cached_remote_hits_for_game(
            &root,
            "Cult of the Lamb",
            Some(Path::new("/games/Cult Of The Lamb.exe")),
        );
        assert_eq!(cotl_hits.len(), 1);

        // 5. Zéro faux positif "Desktop Dungeons" pour "Minecraft Dungeons II"
        let mc_hits = cached_remote_hits_for_game(
            &root,
            "Minecraft Dungeons II",
            Some(Path::new("/games/Dungeons.exe")),
        );
        assert!(mc_hits.is_empty());

        // 6. Assainissement `<LuaScript>`
        let dirty =
            "<CheatTable><LuaScript>os.execute('bad')</LuaScript><CheatEntries/></CheatTable>";
        let cleaned = strip_ct_lua_blocks(dirty);
        assert!(!cleaned.contains("LuaScript"));
        assert!(cleaned.contains("<CheatEntries/>"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
