// ============================================================================
// cheats/catalog.rs — catalogue local (`.ct` / `.json`) par jeu & recherche
//   dans les dépôts communautaires open-source de tables Cheat Engine sur GitHub
//   (index mis en cache localement pour un affichage 0 ms de la pastille UI).
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::ct_parser::{CheatEntry, CheatTable, parse_cheat_file, parse_ct_xml};
use crate::config::{AppRoot, atomic_write, slug};

/// Dépôts GitHub publics et ouverts hébergeant des tables `.CT` inspectables.
pub const OPEN_CT_REPOS: [&str; 4] = [
    "Hexorg/CheatEngineTables",
    "MBRKiNG/CE-Tables",
    "bbfox0703/Mydev-Cheat-Engine-Tables",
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
        })
    } else {
        CheatTable {
            title: "Cheats personnalisés (Scanner Linux)".into(),
            source: "custom.json".into(),
            entries: Vec::new(),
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

/// Importe un fichier `.ct` ou `.json` depuis le disque de l'utilisateur, vérifie sa
/// validité et retourne `(chemin_importé, nb_entrées_reconnues)`.
pub fn import_cheat_file(root: &AppRoot, exe: &Path, src: &Path) -> Result<(PathBuf, usize)> {
    let tbl = parse_cheat_file(src)?;
    if tbl.entries.is_empty() {
        anyhow::bail!(
            "Aucune entrée mémoire compatible (pointeur, adresse ou patch AOB simple) trouvée dans « {} ».",
            src.display()
        );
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
    Ok((dest, tbl.entries.len()))
}

fn normalize_match_tokens(s: &str) -> Vec<String> {
    const STOP_WORDS: [&str; 9] = [
        "the",
        "edition",
        "definitive",
        "complete",
        "director",
        "cut",
        "goty",
        "remastered",
        "game",
    ];
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2 && !STOP_WORDS.contains(w))
        .map(String::from)
        .collect()
}

fn path_matches_game(ct_path: &str, game_tokens: &[String]) -> bool {
    if game_tokens.is_empty() {
        return false;
    }
    let path_tokens = normalize_match_tokens(ct_path);
    if path_tokens.is_empty() {
        return false;
    }
    // Tous les jetons significatifs du titre du jeu doivent apparaître dans le chemin .CT
    game_tokens.iter().all(|gt| {
        path_tokens
            .iter()
            .any(|pt| pt == gt || (gt.len() >= 4 && pt.contains(gt)))
    })
}

/// Recherche instantanée (0 ms, sans réseau) dans l'index GitHub déjà mis en cache
/// localement sous `<root>/cheats/_index/` — utilisé pour la pastille `🎮 Cheats dispo`.
pub fn cached_remote_hits_for_game(root: &AppRoot, game_name: &str) -> Vec<RemoteCtHit> {
    let tokens = normalize_match_tokens(game_name);
    if tokens.is_empty() {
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
            if path_matches_game(&ct_path, &tokens) {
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
    hits.sort_by(|a, b| a.title.cmp(&b.title));
    hits
}

fn fetch_single_repo_tree(root: &AppRoot, repo: &str) -> Result<()> {
    let cache_path = repo_cache_file(root, repo);
    // Réutilise le cache s'il a moins de 24 h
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

/// Rafraîchit l'index des dépôts GitHub `.CT` ouverts et retourne les tables
/// correspondant à `query` (ex : titre du jeu ou mot-clé libre saisi par l'utilisateur).
pub fn refresh_remote_index_and_search(root: &AppRoot, query: &str) -> Result<Vec<RemoteCtHit>> {
    let mut any_ok = false;
    let mut last_err = None;
    for repo in OPEN_CT_REPOS {
        match fetch_single_repo_tree(root, repo) {
            Ok(()) => any_ok = true,
            Err(e) => last_err = Some(e),
        }
    }
    let hits = cached_remote_hits_for_game(root, query);
    if !any_ok && hits.is_empty() {
        return Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Aucun dépôt GitHub joignable")));
    }
    Ok(hits)
}

/// Préchauffe silencieusement le cache des dépôts `.CT` open-source en arrière-plan
/// (utilisé lors du scan de bibliothèque pour allumer automatiquement les pastilles).
pub fn warm_open_ct_index_quiet(root: &AppRoot) {
    for repo in OPEN_CT_REPOS {
        let _ = fetch_single_repo_tree(root, repo);
    }
}

/// Télécharge une table `.CT` depuis GitHub, valide ses entrées compatibles et
/// l'enregistre dans `<root>/cheats/<jeu>/`.
pub fn download_remote_ct(
    root: &AppRoot,
    exe: &Path,
    hit: &RemoteCtHit,
) -> Result<(PathBuf, usize)> {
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
    Ok((dest, tbl.entries.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_index_matches_game_titles_and_custom_entries_persist() {
        let tmp = std::env::temp_dir().join(format!("cl_cat_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = AppRoot(tmp.clone());
        root.ensure_dirs().unwrap();

        std::fs::create_dir_all(index_dir(&root)).unwrap();
        let tree = CachedRepoTree {
            repo: "Hexorg/CheatEngineTables".into(),
            ct_paths: vec![
                "Tables/Elden Ring/EldenRing_v1.12.CT".into(),
                "Tables/Cyberpunk 2077/Cyberpunk2077.ct".into(),
            ],
        };
        std::fs::write(
            repo_cache_file(&root, "Hexorg/CheatEngineTables"),
            serde_json::to_string(&tree).unwrap(),
        )
        .unwrap();

        let hits = cached_remote_hits_for_game(&root, "Elden Ring");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].repo, "Hexorg/CheatEngineTables");
        assert!(
            hits[0]
                .raw_download_url()
                .contains("Tables/Elden%20Ring/EldenRing_v1.12.CT")
        );

        let exe = tmp.join("EldenRing.exe");
        save_custom_entry(
            &root,
            &exe,
            CheatEntry {
                id: "runes_99999".into(),
                description: "Runes x99999".into(),
                target: super::super::ct_parser::CheatTarget::AbsoluteAddr {
                    addr: 0x7FFF_0000,
                    value_type: super::super::ct_parser::CheatValueType::I32,
                    default_value: "99999".into(),
                },
            },
        )
        .unwrap();

        let loaded = load_all_local_entries(&root, &exe);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].description, "Runes x99999");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
