// ============================================================================
// cheats/catalog.rs — catalogue local (`.ct` / `.json`) par jeu & recherche
//   élargie dans 9 dépôts communautaires GitHub de tables Cheat Engine (~6 500+
//   tables `.CT`), avec normalisation des chiffres romains, sous-titres et noms
//   d'exécutables, plus recherche libre par mots-clés.
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::ct_parser::{CheatEntry, CheatTable, parse_cheat_file, parse_ct_xml};
use crate::config::{AppRoot, atomic_write, slug};

/// Dépôts GitHub publics et ouverts hébergeant des collections de tables `.CT`.
pub const OPEN_CT_REPOS: [&str; 9] = [
    "bbfox0703/Mydev-Cheat-Engine-Tables",
    "MBRKiNG/CE-Tables",
    "ichir0roie/cheat_engine_files",
    "zard777/Hacking_game_bunker",
    "framedsc/Sitesource",
    "grasmanek94/cheat-tables",
    "AkiraFudo666/Cheat-Tables",
    "Hexorg/CheatEngineTables",
    "sub1to/cheat_tables",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteCtHit {
    pub repo: String,
    pub path: String,
    pub title: String,
}

impl RemoteCtHit {
    pub fn raw_download_url(&self) -> String {
        let encoded_path = self
            .path
            .split('/')
            .map(percent_encode_segment)
            .collect::<Vec<_>>()
            .join("/");
        format!(
            "https://raw.githubusercontent.com/{}/HEAD/{}",
            self.repo, encoded_path
        )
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
    index_dir(root).join(format!("{}.json", repo.replace('/', "__")))
}

/// Charge toutes les tables locales (`.ct` et `.json`, hors `overrides.json`) d'un jeu.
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
            fname.ends_with(".ct") || fname.ends_with(".json")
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
        })
    } else {
        CheatTable {
            title: "Cheats personnalisés (Scanner Linux)".into(),
            source: "custom.json".into(),
            entries: Vec::new(),
            advanced_scripts_skipped: 0,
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

/// Importe un fichier `.ct` ou `.json` local et retourne `(chemin_importé, nb_entrées, nb_scripts_avancés)`.
pub fn import_cheat_file(
    root: &AppRoot,
    exe: &Path,
    src: &Path,
) -> Result<(PathBuf, usize, usize)> {
    let tbl = parse_cheat_file(src)?;
    if tbl.entries.is_empty() && tbl.advanced_scripts_skipped == 0 {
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
    atomic_write(&dest, &raw)?;
    Ok((dest, tbl.entries.len(), tbl.advanced_scripts_skipped))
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
    const STOP_WORDS: [&str; 22] = [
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

/// Construit les signatures candidates d'un jeu :
/// 1. Tous les jetons significatifs du titre complet ;
/// 2. Le sous-titre distinct avant ou après `:` s'il comporte >= 2 mots (ex : `Expedition 33`) ;
/// 3. Le nom de l'exécutable s'il est distinctif (>= 5 caractères non génériques, ex : `DRG Survivor`, `ff7rebirth`).
fn build_game_signatures(game_name: &str, exe: Option<&Path>) -> Vec<Vec<String>> {
    let mut sigs = Vec::new();
    let full = normalize_match_tokens(game_name);
    if !full.is_empty() {
        sigs.push(full);
    }

    if game_name.contains(':') {
        for part in game_name.split(':') {
            let sub = normalize_match_tokens(part);
            let total_chars: usize = sub.iter().map(String::len).sum();
            if sub.len() >= 2 && total_chars >= 7 && !sigs.contains(&sub) {
                sigs.push(sub);
            }
        }
    }

    if let Some(p) = exe
        && let Some(stem) = p.file_stem().map(|s| s.to_string_lossy())
    {
        const GENERIC_STEMS: [&str; 9] = [
            "game", "client", "dsclient", "launcher", "start", "play", "dungeons", "main", "app",
        ];
        let stem_toks = normalize_match_tokens(&stem);
        let joined: String = stem_toks.concat();
        if joined.len() >= 5
            && !GENERIC_STEMS.contains(&joined.as_str())
            && !sigs.contains(&stem_toks)
        {
            sigs.push(stem_toks);
        }
    }

    sigs
}

fn signature_matches_path(ct_path: &str, sig: &[String]) -> bool {
    if sig.is_empty() {
        return false;
    }
    let path_tokens = normalize_match_tokens(ct_path);
    if path_tokens.is_empty() {
        return false;
    }

    // Si la signature n'a qu'un seul mot (ex : "Hades", "Savara", "ff7rebirth"),
    // on exige une égalité stricte avec le nom de fichier .CT (ou son dossier parent)
    // pour éviter tout faux positif partiel.
    if sig.len() == 1 {
        let needle = &sig[0];
        let stem = Path::new(ct_path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem_toks = normalize_match_tokens(&stem);
        let stem_concat: String = stem_toks.concat();
        return stem_toks.first() == Some(needle)
            || (needle.len() >= 6 && stem_concat.starts_with(needle));
    }

    let path_concat: String = path_tokens.concat();
    let sig_concat: String = sig.concat();
    if sig_concat.len() >= 7 && path_concat.contains(&sig_concat) {
        return true;
    }

    sig.iter().all(|gt| {
        path_tokens
            .iter()
            .any(|pt| pt == gt || (gt.len() >= 5 && pt.len() >= 6 && pt.contains(gt)))
    })
}

/// Recherche instantanée (0 ms, sans réseau) dans l'index GitHub local.
pub fn cached_remote_hits_for_game(
    root: &AppRoot,
    query_or_title: &str,
    exe: Option<&Path>,
) -> Vec<RemoteCtHit> {
    let sigs = build_game_signatures(query_or_title, exe);
    if sigs.is_empty() {
        return Vec::new();
    }
    let Ok(rd) = std::fs::read_dir(index_dir(root)) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(tree) = serde_json::from_str::<CachedRepoTree>(&raw) else {
            continue;
        };
        for ct_path in tree.ct_paths {
            if sigs.iter().any(|sig| signature_matches_path(&ct_path, sig)) {
                let title = Path::new(&ct_path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| ct_path.clone());
                hits.push(RemoteCtHit {
                    repo: tree.repo.clone(),
                    path: ct_path,
                    title,
                });
            }
        }
    }
    hits.sort_by_key(|a| a.title.to_lowercase());
    hits.dedup_by(|a, b| a.repo == b.repo && a.path == b.path);
    hits
}

fn fetch_single_repo_tree(root: &AppRoot, repo: &str) -> Result<()> {
    let cache_path = repo_cache_file(root, repo);
    if let Ok(md) = cache_path.metadata()
        && let Ok(age) = md
            .modified()
            .and_then(|m| m.elapsed().map_err(std::io::Error::other))
        && age.as_secs() < 86_400
    {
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
                && p.to_lowercase().ends_with(".ct")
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

/// Rafraîchit l'index des 9 dépôts GitHub `.CT` ouverts et recherche `query` (+ `exe`).
pub fn refresh_remote_index_and_search(
    root: &AppRoot,
    query: &str,
    exe: Option<&Path>,
) -> Result<Vec<RemoteCtHit>> {
    let mut any_ok = false;
    let mut last_err = None;
    for repo in OPEN_CT_REPOS {
        match fetch_single_repo_tree(root, repo) {
            Ok(()) => any_ok = true,
            Err(e) => last_err = Some(e),
        }
    }
    let hits = cached_remote_hits_for_game(root, query, exe);
    if !any_ok && hits.is_empty() {
        return Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Aucun dépôt GitHub joignable")));
    }
    Ok(hits)
}

/// Préchauffe silencieusement le cache des dépôts `.CT` open-source en arrière-plan.
pub fn warm_open_ct_index_quiet(root: &AppRoot) {
    for repo in OPEN_CT_REPOS {
        let _ = fetch_single_repo_tree(root, repo);
    }
}

/// Télécharge une table `.CT` depuis GitHub, l'enregistre dans `<root>/cheats/<jeu>/`
/// et retourne `(chemin_local, nb_entrées_directes, nb_scripts_avancés)`.
pub fn download_remote_ct(
    root: &AppRoot,
    exe: &Path,
    hit: &RemoteCtHit,
) -> Result<(PathBuf, usize, usize)> {
    let url = hit.raw_download_url();
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "25", &url])
        .output()
        .context("téléchargement de la table .CT via curl")?;
    if !out.status.success() {
        anyhow::bail!("Téléchargement impossible depuis {}", hit.repo);
    }
    let xml = String::from_utf8_lossy(&out.stdout).into_owned();
    let fname = format!(
        "{}__{}.ct",
        slug(&hit.repo.replace('/', "_")),
        slug(&hit.title)
    );
    let tbl = parse_ct_xml(&xml, &fname)?;
    let dir = root.game_cheats_dir(exe);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(&fname);
    atomic_write(&dest, &xml)?;
    Ok((dest, tbl.entries.len(), tbl.advanced_scripts_skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_roman_numerals_subtitles_and_exe_stems_without_false_positives() {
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
                "Expedition 33/Expedition33.CT".into(),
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

        // 3. Correspondance par sous-titre après `:` ("Expedition 33")
        let exp_hits = cached_remote_hits_for_game(
            &root,
            "Clair Obscur: Expedition 33",
            Some(Path::new("/games/Expedition33_Steam.exe")),
        );
        assert_eq!(exp_hits.len(), 1);

        // 4. Zéro faux positif "Desktop Dungeons" pour "Minecraft Dungeons II" (Dungeons.exe générique)
        let mc_hits = cached_remote_hits_for_game(
            &root,
            "Minecraft Dungeons II",
            Some(Path::new("/games/Dungeons.exe")),
        );
        assert!(mc_hits.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
