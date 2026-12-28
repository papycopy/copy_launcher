// ============================================================================
// config.rs — racine de données, préférences UI et persistance JSON des jeux
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Version du lanceur — alignée sur `Cargo.toml` automatiquement.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Dossier de données par défaut : dossier caché du dossier personnel.
pub const DEFAULT_DIR_NAME: &str = ".copy_launcher";

/// Racine du programme : où vivent `prefixes/`, `cheats/`, `metadata/`, `backups/` et `games.json`.
#[derive(Debug, Clone)]
pub struct AppRoot(pub PathBuf);

impl AppRoot {
    pub fn prefixes(&self) -> PathBuf {
        self.0.join("prefixes")
    }
    pub fn cheats_dir(&self) -> PathBuf {
        self.0.join("cheats")
    }
    pub fn game_cheats_dir(&self, exe: &Path) -> PathBuf {
        let name = self.resolve_game_key(exe);
        self.cheats_dir().join(name)
    }
    pub fn games_file(&self) -> PathBuf {
        self.0.join("games.json")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.0.join("logs")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.0.join("backups")
    }
    pub fn game_log(&self, exe: &Path) -> PathBuf {
        let name = self.resolve_game_key(exe);
        self.logs_dir().join(format!("{name}.log"))
    }
    pub fn game_prefix(&self, exe: &Path) -> PathBuf {
        let name = self.resolve_game_key(exe);
        self.prefixes().join(name)
    }

    /// Clé effective d'un jeu dans cette racine de données : conserve l'ancien
    /// dossier `<stem>` s'il existe déjà sur le disque (rétrocompatibilité),
    /// sinon utilise `game_key(exe)` qui évite les collisions sur `Game.exe`…
    pub fn resolve_game_key(&self, exe: &Path) -> String {
        let legacy = slug(&exe.file_stem().unwrap_or_default().to_string_lossy());
        if !legacy.is_empty()
            && (self.prefixes().join(&legacy).exists() || self.cheats_dir().join(&legacy).exists())
        {
            let candidate = game_key(exe);
            if candidate != legacy && !self.prefixes().join(&candidate).exists() {
                return legacy;
            }
        }
        game_key(exe)
    }

    /// Calcule la taille disque occupée par le préfixe isolé d'un jeu (sans suivre les symlinks).
    pub fn prefix_size_bytes(&self, exe: &Path) -> u64 {
        dir_size_no_follow(&self.game_prefix(exe))
    }

    /// Supprime les données sur disque propres à un seul jeu (préfixe, cheats, log, métadonnées)
    /// lorsque l'utilisateur choisit un retrait complet avec libération d'espace disque.
    pub fn remove_single_game_artifacts(&self, exe: &Path) -> Result<Vec<String>> {
        let key = self.resolve_game_key(exe);
        if key.is_empty() {
            return Ok(Vec::new());
        }
        let targets = [
            (self.prefixes().join(&key), "préfixe"),
            (self.cheats_dir().join(&key), "cheats"),
            (self.logs_dir().join(format!("{key}.log")), "log"),
            (
                self.0.join("metadata").join(format!("{key}.json")),
                "métadonnées",
            ),
            (
                self.0.join("metadata").join(format!("{key}.jpg")),
                "jaquette",
            ),
            (
                self.0.join("metadata").join(format!("{key}_poster.jpg")),
                "affiche",
            ),
            (
                self.0.join("metadata").join(format!("{key}_hero.jpg")),
                "bannière",
            ),
        ];
        let mut removed = Vec::new();
        for (path, label) in targets {
            if path.symlink_metadata().is_ok() {
                remove_tree(&path).with_context(|| format!("suppression de {}", path.display()))?;
                removed.push(label.to_string());
            }
        }
        Ok(removed)
    }

    /// Sauvegarde préventivement les dossiers de sauvegarde détectés ou configurés
    /// dans `<root>/backups/<key>/` puis réinitialise le préfixe Proton/Wine du jeu.
    pub fn backup_and_reset_prefix(&self, game: &Game) -> Result<Option<PathBuf>> {
        let prefix_dir = self.game_prefix(&game.exe);
        if !prefix_dir.exists() {
            return Ok(None);
        }
        let pfx = crate::sync::effective_pfx(&prefix_dir);
        let folders = if !game.save_paths.is_empty() {
            game.save_paths.clone()
        } else {
            crate::sync::detect_save_folders(&pfx)
        };
        let mut saved_to = None;
        if !folders.is_empty() {
            let backup_pfx = self.backups_dir().join(self.resolve_game_key(&game.exe));
            crate::sync::sync_push(&backup_pfx, &pfx, &folders);
            if backup_pfx.exists() {
                saved_to = Some(backup_pfx);
            }
        }
        remove_tree(&prefix_dir)
            .with_context(|| format!("nettoyage du préfixe {}", prefix_dir.display()))?;
        Ok(saved_to)
    }

    /// Renomme les dossiers dérivés de l'ancien exe vers ceux du nouvel exe.
    pub fn rename_game_data(&self, old_exe: &Path, new_exe: &Path) -> Vec<String> {
        let mut done = Vec::new();
        let old_name = self.resolve_game_key(old_exe);
        let new_name = game_key(new_exe);
        if old_name.is_empty() || old_name == new_name {
            return done;
        }
        let moves = [
            (
                self.prefixes().join(&old_name),
                self.prefixes().join(&new_name),
                "préfixe",
            ),
            (
                self.cheats_dir().join(&old_name),
                self.cheats_dir().join(&new_name),
                "cheats",
            ),
            (
                self.logs_dir().join(format!("{old_name}.log")),
                self.logs_dir().join(format!("{new_name}.log")),
                "log",
            ),
            (
                self.0.join("metadata").join(format!("{old_name}.json")),
                self.0.join("metadata").join(format!("{new_name}.json")),
                "métadonnées",
            ),
            (
                self.0.join("metadata").join(format!("{old_name}.jpg")),
                self.0.join("metadata").join(format!("{new_name}.jpg")),
                "jaquette",
            ),
            (
                self.0
                    .join("metadata")
                    .join(format!("{old_name}_poster.jpg")),
                self.0
                    .join("metadata")
                    .join(format!("{new_name}_poster.jpg")),
                "affiche",
            ),
            (
                self.0.join("metadata").join(format!("{old_name}_hero.jpg")),
                self.0.join("metadata").join(format!("{new_name}_hero.jpg")),
                "bannière",
            ),
        ];
        for (src, dst, label) in moves {
            if !src.exists() || dst.exists() {
                continue;
            }
            match move_entry(&src, &dst) {
                Ok(()) => done.push(format!("{label} {old_name} → {new_name}")),
                Err(e) => done.push(format!("{label} {old_name} → {new_name} : échec ({e})")),
            }
        }
        done
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        std::fs::create_dir_all(self.0.join("prefixes"))
            .context("création du dossier prefixes/")?;
        std::fs::create_dir_all(self.0.join("cheats")).context("création du dossier cheats/")?;
        Ok(())
    }
}

fn dir_size_no_follow(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if md.file_type().is_symlink() {
            continue;
        }
        if md.file_type().is_dir() {
            total = total.saturating_add(dir_size_no_follow(&p));
        } else if md.file_type().is_file() {
            total = total.saturating_add(md.len());
        }
    }
    total
}

/// Formate une taille en octets en français lisible (`842 Mo`, `1,3 Go`).
pub fn format_bytes_fr(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes == 0 {
        return "0 o".to_string();
    }
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} Go", b / GIB).replace('.', ",")
    } else if b >= MIB {
        format!("{:.0} Mo", b / MIB)
    } else if b >= KIB {
        format!("{:.0} Ko", b / KIB)
    } else {
        format!("{bytes} o")
    }
}

/// Formate un temps de jeu cumulé (`playtime_secs`) en français concis (`45 min`, `12 h 30`).
pub fn format_playtime_fr(secs: u64) -> Option<String> {
    if secs < 60 {
        return None;
    }
    let mins = secs / 60;
    if mins < 60 {
        Some(format!("{mins} min"))
    } else {
        let h = mins / 60;
        let rem_m = mins % 60;
        if rem_m == 0 {
            Some(format!("{h} h"))
        } else {
            Some(format!("{h} h {rem_m:02}"))
        }
    }
}

/// Formate un timestamp Unix de dernière session en mention relative française.
pub fn format_last_played_fr(ts: u64) -> String {
    if ts == 0 {
        return "Jamais lancé".to_string();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(ts);
    let diff = now.saturating_sub(ts);
    if diff < 3600 {
        "À l'instant".to_string()
    } else if diff < 86_400 {
        "Aujourd'hui".to_string()
    } else if diff < 172_800 {
        "Hier".to_string()
    } else {
        let days = diff / 86_400;
        if days < 30 {
            format!("Il y a {days} j")
        } else {
            format!("Il y a {} mois", (days / 30).max(1))
        }
    }
}

/// Slug lisible pour un nom de jeu.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    out.trim_matches('-').to_string()
}

fn is_generic_exe_stem(stem: &str) -> bool {
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "game"
            | "launcher"
            | "start"
            | "play"
            | "client"
            | "main"
            | "app"
            | "shipping"
            | "win64-shipping"
            | "boot"
            | "run"
    )
}

pub fn game_key(exe: &Path) -> String {
    let stem = slug(&exe.file_stem().unwrap_or_default().to_string_lossy());
    if stem.is_empty() || !is_generic_exe_stem(&stem) {
        return stem;
    }
    const GENERIC_DIRS: [&str; 10] = [
        "bin", "binaries", "win64", "win32", "x64", "x86", "x86_64", "release", "game", "common",
    ];
    for anc in exe.ancestors().skip(1) {
        let Some(name) = anc.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            break;
        };
        let s = slug(&name);
        if s.is_empty() || GENERIC_DIRS.iter().any(|g| s.eq_ignore_ascii_case(g)) {
            continue;
        }
        return format!("{s}-{stem}");
    }
    stem
}

pub fn atomic_write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("création de {}", parent.display()))?;
    }
    let fname = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data".to_string());
    let tmp = path.with_file_name(format!(".{fname}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, content)
        .with_context(|| format!("écriture temporaire de {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| {
        let _ = std::fs::remove_file(&tmp);
        format!("remplacement atomique de {}", path.display())
    })
}

// ----------------------------------------------------------------------------
// Préférences globales ($XDG_CONFIG_HOME/copy_launcher/config.json)
// ----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GridScale {
    Compact,
    #[default]
    Normal,
    Large,
}

impl GridScale {
    pub fn poster_width(self) -> i32 {
        match self {
            GridScale::Compact => 140,
            GridScale::Normal => 168,
            GridScale::Large => 204,
        }
    }

    pub fn poster_height(self) -> i32 {
        (self.poster_width() * 3) / 2
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Added,
    Alpha,
    Recent,
    Playtime,
    RunningFirst,
    Metacritic,
}

impl SortOrder {
    pub const LABELS: [&'static str; 6] = [
        "Tri : Ajout",
        "Tri : A → Z",
        "Tri : Récents",
        "Tri : Temps de jeu",
        "Tri : En cours",
        "Tri : Note ★",
    ];

    pub fn to_index(self) -> u32 {
        match self {
            SortOrder::Added => 0,
            SortOrder::Alpha => 1,
            SortOrder::Recent => 2,
            SortOrder::Playtime => 3,
            SortOrder::RunningFirst => 4,
            SortOrder::Metacritic => 5,
        }
    }

    pub fn from_index(idx: u32) -> Self {
        match idx {
            1 => SortOrder::Alpha,
            2 => SortOrder::Recent,
            3 => SortOrder::Playtime,
            4 => SortOrder::RunningFirst,
            5 => SortOrder::Metacritic,
            _ => SortOrder::Added,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Main,
    Testing,
}

impl Default for UpdateChannel {
    fn default() -> Self {
        if VERSION.contains("-testing") {
            UpdateChannel::Testing
        } else {
            UpdateChannel::Main
        }
    }
}

impl UpdateChannel {
    pub fn label(self) -> &'static str {
        match self {
            UpdateChannel::Main => "Main (Stable)",
            UpdateChannel::Testing => "Testing (Pré-versions)",
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_root: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view_mode: Option<ViewMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grid_scale: Option<GridScale>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sort_order: Option<SortOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update_channel: Option<UpdateChannel>,
}

pub fn load_view_mode() -> ViewMode {
    load_settings().view_mode.unwrap_or_default()
}

pub fn save_view_mode(mode: ViewMode) {
    let mut s = load_settings();
    s.view_mode = Some(mode);
    let _ = save_settings(&s);
}

pub fn load_grid_scale() -> GridScale {
    load_settings().grid_scale.unwrap_or_default()
}

pub fn save_grid_scale(scale: GridScale) {
    let mut s = load_settings();
    s.grid_scale = Some(scale);
    let _ = save_settings(&s);
}

pub fn load_sort_order() -> SortOrder {
    load_settings().sort_order.unwrap_or_default()
}

pub fn save_sort_order(order: SortOrder) {
    let mut s = load_settings();
    s.sort_order = Some(order);
    let _ = save_settings(&s);
}

pub fn load_update_channel() -> UpdateChannel {
    load_settings().update_channel.unwrap_or_default()
}

pub fn save_update_channel(channel: UpdateChannel) {
    let mut s = load_settings();
    s.update_channel = Some(channel);
    let _ = save_settings(&s);
}

pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(base.join("copy_launcher"))
}

fn settings_path() -> Option<PathBuf> {
    Some(config_dir()?.join("config.json"))
}

pub fn settings_file() -> Option<PathBuf> {
    settings_path()
}

fn load_settings() -> Settings {
    let Some(p) = settings_path() else {
        return Settings::default();
    };
    let Ok(raw) = std::fs::read_to_string(&p) else {
        return Settings::default();
    };
    serde_json::from_str::<Settings>(&raw).unwrap_or_default()
}

fn save_settings(s: &Settings) -> Result<()> {
    let p = settings_path().context("fichier de préférences introuvable (HOME non défini ?)")?;
    let raw = serde_json::to_string_pretty(s).context("sérialisation des préférences")?;
    atomic_write(&p, &raw)
}

pub fn clear_preference() -> Result<()> {
    let mut s = load_settings();
    s.data_root = None;
    if s.view_mode.is_none()
        && s.grid_scale.is_none()
        && s.sort_order.is_none()
        && s.update_channel.is_none()
    {
        if let Some(p) = settings_path()
            && p.exists()
        {
            std::fs::remove_file(&p).with_context(|| format!("suppression de {}", p.display()))?;
        }
        Ok(())
    } else {
        save_settings(&s)
    }
}

impl AppRoot {
    pub fn detect() -> Result<AppRoot> {
        if let Some(dir) = std::env::var("COPY_LAUNCHER_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
        {
            return Ok(AppRoot(dir));
        }
        if let Some(dir) = load_settings().data_root {
            return Ok(AppRoot(dir));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(pdir) = exe.parent()
        {
            for cand in [
                pdir.to_path_buf(),
                pdir.parent().map(Path::to_path_buf).unwrap_or_default(),
            ] {
                if !cand.as_os_str().is_empty()
                    && (cand.join("games.json").exists() || cand.join("prefixes").exists())
                {
                    return Ok(AppRoot(cand));
                }
            }
        }
        let home = std::env::var("HOME").context("HOME non défini")?;
        let default_dir = PathBuf::from(&home).join(DEFAULT_DIR_NAME);
        if !default_dir.exists() {
            let legacy = PathBuf::from(&home).join(".local/share/copy_launcher");
            let has_data = legacy.join("games.json").is_file()
                || std::fs::read_dir(legacy.join("prefixes"))
                    .map(|mut d| d.next().is_some())
                    .unwrap_or(false);
            if has_data {
                return Ok(AppRoot(legacy));
            }
        }
        Ok(AppRoot(default_dir))
    }

    pub fn purge_data(&self) -> Result<Vec<String>> {
        const DATA_ENTRIES: [&str; 6] = [
            "games.json",
            "prefixes",
            "cheats",
            "logs",
            "metadata",
            "backups",
        ];
        let exe = std::env::current_exe()
            .ok()
            .and_then(|e| e.canonicalize().ok());
        let mut removed = Vec::new();
        for name in DATA_ENTRIES {
            let p = self.0.join(name);
            if p.symlink_metadata().is_err() {
                continue;
            }
            if let Some(exe_path) = &exe
                && exe_path.starts_with(&p)
            {
                anyhow::bail!(
                    "refus de supprimer {} : le programme s'y trouve",
                    p.display()
                );
            }
            remove_tree(&p).with_context(|| format!("suppression de {}", p.display()))?;
            removed.push(name.to_string());
        }
        self.ensure_dirs()?;
        Ok(removed)
    }

    pub fn relocate(&self, new_root: &Path, move_data: bool) -> Result<Vec<String>> {
        let old = &self.0;
        let new_abs = if new_root.is_absolute() {
            new_root.to_path_buf()
        } else {
            std::env::current_dir()?.join(new_root)
        };
        let old_c = old.canonicalize().unwrap_or_else(|_| old.clone());
        let new_c = new_abs.canonicalize().unwrap_or_else(|_| new_abs.clone());
        if old_c == new_c {
            anyhow::bail!("C'est déjà le dossier de données actuel.");
        }
        if new_c.starts_with(&old_c) || old_c.starts_with(&new_c) {
            anyhow::bail!("Le nouveau dossier doit être en dehors du dossier de données actuel.");
        }
        let mut moved = Vec::new();
        if move_data && old.exists() {
            let entries: Vec<_> = std::fs::read_dir(old)
                .context("lecture du dossier de données")?
                .collect::<std::io::Result<Vec<_>>>()?;
            for e in &entries {
                let dst = new_abs.join(e.file_name());
                if dst.symlink_metadata().is_ok() {
                    anyhow::bail!(
                        "« {} » existe déjà dans {} — choisis un dossier vide.",
                        e.file_name().to_string_lossy(),
                        new_abs.display()
                    );
                }
            }
            std::fs::create_dir_all(&new_abs)
                .with_context(|| format!("création de {}", new_abs.display()))?;
            for e in entries {
                let src = e.path();
                let dst = new_abs.join(e.file_name());
                move_entry(&src, &dst)
                    .with_context(|| format!("déplacement de {}", src.display()))?;
                moved.push(e.file_name().to_string_lossy().into_owned());
            }
        } else {
            std::fs::create_dir_all(&new_abs)
                .with_context(|| format!("création de {}", new_abs.display()))?;
        }
        let nr = AppRoot(new_abs);
        nr.ensure_dirs()?;
        let mut s = load_settings();
        s.data_root = Some(nr.0.clone());
        save_settings(&s)?;
        Ok(moved)
    }
}

fn move_entry(src: &Path, dst: &Path) -> Result<()> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            copy_tree(src, dst)?;
            remove_tree(src)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    let md = std::fs::symlink_metadata(src)?;
    let ft = md.file_type();
    if ft.is_symlink() {
        let target = std::fs::read_link(src)?;
        std::os::unix::fs::symlink(&target, dst)
            .with_context(|| format!("recréation du lien {}", dst.display()))?;
    } else if ft.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        }
    } else {
        std::fs::copy(src, dst).with_context(|| format!("copie de {}", src.display()))?;
    }
    Ok(())
}

pub fn remove_tree(p: &Path) -> Result<()> {
    let ft = std::fs::symlink_metadata(p)?.file_type();
    if ft.is_dir() {
        std::fs::remove_dir_all(p)?;
    } else {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

// ============================================================================
// Modèle persisté d'un jeu (`games.json`) — 100 % rétrocompatible
// ============================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Game {
    pub name: String,
    pub exe: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proton: Option<String>,
    /// Synchronise automatiquement les sauvegardes & paramètres avec le préfixe Steam.
    /// Toujours sérialisé (`true`/`false`) pour distinguer un jeu nouvellement migré
    /// d'une désactivation manuelle volontaire par l'utilisateur.
    #[serde(default)]
    pub sync_steam: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub save_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub launch_options: String,
    /// Jeu épinglé en favori (`★`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub favorite: bool,
    /// Temps de jeu cumulé en secondes.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub playtime_secs: u64,
    /// Horodatage Unix (secondes) de la dernière session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<u64>,
    /// Active MangoHud (`MANGOHUD=1`) au lieu de le couper (`MANGOHUD=0`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub use_mangohud: bool,
    /// Enveloppe le lancement dans `gamemoderun` (Feral GameMode) s'il est présent.
    #[serde(default, skip_serializing_if = "is_false")]
    pub use_gamemode: bool,
    /// Exécute via `umu-run` (Steam Linux Runtime unifié + protonfixes) s'il est installé.
    #[serde(default, skip_serializing_if = "is_false")]
    pub use_umu: bool,
    /// Variables d'environnement additionnelles (`PROTON_ENABLE_WAYLAND=1 DXVK_HUD=fps`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub env_vars: String,
    /// Identifiants des cheats open-source (.CT / .json) activés pour ce jeu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled_cheats: Vec<String>,
    /// Active le débloqueur open-source du moteur (UE4SS pour Unreal / BepInEx pour Unity).
    #[serde(default, skip_serializing_if = "is_false")]
    pub use_engine_unlocker: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Game {
    pub fn with_name(name: impl Into<String>, exe: impl AsRef<Path>) -> Self {
        let exe_p = exe.as_ref().to_path_buf();
        let sync_steam = crate::prefix::is_steam_game(&exe_p);
        Game {
            name: name.into(),
            exe: exe_p,
            sync_steam,
            ..Default::default()
        }
    }

    pub fn new(exe: impl AsRef<Path>) -> Self {
        let exe = exe.as_ref().to_path_buf();
        let sync_steam = crate::prefix::is_steam_game(&exe);
        let name = exe
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        Game {
            name,
            exe,
            sync_steam,
            ..Default::default()
        }
    }

    pub fn launch_args(&self) -> Vec<String> {
        split_shell_tokens(&self.launch_options)
    }

    /// Analyse `env_vars` en paires `(CLE, VALEUR)` valides (`CLE=VAL` ou `CLE="VAL AVEC ESPACE"`).
    pub fn parsed_env_vars(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for tok in split_shell_tokens(&self.env_vars) {
            let Some((raw_k, raw_v)) = tok.split_once('=') else {
                continue;
            };
            let key = raw_k.trim();
            if key.is_empty()
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || key.bytes().next().is_some_and(|b| b.is_ascii_digit())
            {
                continue;
            }
            out.push((key.to_string(), raw_v.to_string()));
        }
        out
    }
}

fn split_shell_tokens(input: &str) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    started = true;
                } else if ch.is_whitespace() {
                    if started {
                        args.push(std::mem::take(&mut cur));
                        started = false;
                    }
                } else {
                    cur.push(ch);
                    started = true;
                }
            }
        }
    }
    if started || !cur.is_empty() {
        args.push(cur);
    }
    args
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameList {
    #[serde(default)]
    pub games: Vec<Game>,
}

impl GameList {
    pub fn load(root: &AppRoot) -> Result<GameList> {
        let f = root.games_file();
        if !f.exists() {
            return Ok(GameList::default());
        }
        let raw = std::fs::read_to_string(&f).context("lecture de games.json")?;
        let mut parsed = serde_json::from_str::<GameList>(&raw)
            .context("parsing de games.json (JSON invalide ?)")?;

        // Migration transparente : les jeux Steam importés avant v1.3.0-testing.3 n'avaient
        // pas la clé `"sync_steam"` dans games.json. On l'active par défaut pour qu'ils
        // chargent automatiquement leurs sauvegardes et paramètres Steam.
        let mut migrated = false;
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(arr) = val.get("games").and_then(|g| g.as_array())
        {
            for (idx, item) in arr.iter().enumerate() {
                if item.get("sync_steam").is_none()
                    && let Some(game) = parsed.games.get_mut(idx)
                    && crate::prefix::is_steam_game(&game.exe)
                {
                    game.sync_steam = true;
                    migrated = true;
                }
            }
        }
        if migrated {
            let _ = parsed.save(root);
        }
        Ok(parsed)
    }

    pub fn save(&self, root: &AppRoot) -> Result<()> {
        let raw = serde_json::to_string_pretty(self).context("sérialisation games.json")?;
        atomic_write(&root.games_file(), &raw).context("écriture de games.json")
    }

    pub fn ensure_game(&mut self, exe: &Path) -> Result<usize> {
        if let Some(pos) = self
            .games
            .iter()
            .position(|g| crate::library::same_exe_path(&g.exe, exe))
        {
            return Ok(pos);
        }
        let game = Game::new(exe);
        self.games.push(game);
        Ok(self.games.len() - 1)
    }

    pub fn remove(&mut self, idx: usize) -> Option<Game> {
        if idx < self.games.len() {
            Some(self.games.remove(idx))
        } else {
            None
        }
    }

    pub fn upsert(&mut self, exe: &Path, root: &AppRoot) -> Result<()> {
        self.ensure_game(exe)?;
        self.save(root)
    }

    /// Enregistre la durée d'une session terminée et horodate `last_played`.
    pub fn record_session(&mut self, exe: &Path, elapsed_secs: u64, root: &AppRoot) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Some(gm) = self
            .games
            .iter_mut()
            .find(|g| crate::library::same_exe_path(&g.exe, exe))
        {
            gm.playtime_secs = gm.playtime_secs.saturating_add(elapsed_secs);
            if now > 0 {
                gm.last_played = Some(now);
            }
            let _ = self.save(root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> AppRoot {
        let dir = std::env::temp_dir().join(format!("cl_cfg_test_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        AppRoot(dir)
    }

    #[test]
    fn rename_game_data_moves_prefix_cheats_log() {
        let root = temp_root("move");
        std::fs::create_dir_all(root.prefixes().join("Control")).unwrap();
        std::fs::create_dir_all(root.cheats_dir().join("Control")).unwrap();
        std::fs::create_dir_all(root.logs_dir()).unwrap();
        std::fs::write(root.prefixes().join("Control").join("marker.txt"), b"save").unwrap();
        std::fs::write(root.cheats_dir().join("Control").join("c.json"), b"{}").unwrap();
        std::fs::write(root.logs_dir().join("Control.log"), b"log").unwrap();

        let done = root.rename_game_data(
            Path::new("/games/Control.exe"),
            Path::new("/games/Control_DX11.exe"),
        );
        assert_eq!(done.len(), 3, "{done:?}");
        assert!(root.prefixes().join("Control_DX11/marker.txt").is_file());
        assert!(root.cheats_dir().join("Control_DX11/c.json").is_file());
        assert!(root.logs_dir().join("Control_DX11.log").is_file());
        let _ = std::fs::remove_dir_all(&root.0);
    }

    #[test]
    fn rename_game_data_keeps_existing_target_and_same_slug_noop() {
        let root = temp_root("keep");
        std::fs::create_dir_all(root.prefixes().join("Control")).unwrap();
        std::fs::create_dir_all(root.prefixes().join("Control_DX11")).unwrap();
        std::fs::write(root.prefixes().join("Control/a.txt"), b"a").unwrap();
        std::fs::write(root.prefixes().join("Control_DX11/b.txt"), b"b").unwrap();

        assert!(
            root.rename_game_data(
                Path::new("/g/Control.exe"),
                Path::new("/g/Control_DX11.exe"),
            )
            .is_empty()
        );
        assert!(
            root.rename_game_data(Path::new("/g/Control.exe"), Path::new("/other/Control.exe"),)
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&root.0);
    }

    #[test]
    fn generic_exe_names_do_not_collide() {
        let k1 = game_key(Path::new("/games/AlphaQuest/Binaries/Win64/Game.exe"));
        let k2 = game_key(Path::new("/games/BetaRunner/bin/Game.exe"));
        assert_eq!(k1, "AlphaQuest-Game");
        assert_eq!(k2, "BetaRunner-Game");
        assert_ne!(k1, k2);
        assert_eq!(
            game_key(Path::new("/games/Control/Control_DX12.exe")),
            "Control_DX12"
        );
    }

    #[test]
    fn parses_env_vars_playtime_bytes_and_legacy_json_compat() {
        let legacy_json = r#"{"games":[{"name":"Hades","exe":"/games/Hades.exe"}]}"#;
        let gl: GameList = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(gl.games.len(), 1);
        assert!(!gl.games[0].favorite && gl.games[0].playtime_secs == 0 && !gl.games[0].use_umu);

        let mut g = Game::with_name("Hades", "/games/Hades.exe");
        g.env_vars = "PROTON_ENABLE_WAYLAND=1 DXVK_HUD=\"fps,frametimes\" 9BAD=1 =empty".into();
        assert_eq!(
            g.parsed_env_vars(),
            vec![
                ("PROTON_ENABLE_WAYLAND".into(), "1".into()),
                ("DXVK_HUD".into(), "fps,frametimes".into()),
            ]
        );
        assert_eq!(format_playtime_fr(30), None);
        assert_eq!(format_playtime_fr(2700).as_deref(), Some("45 min"));
        assert_eq!(format_playtime_fr(45000).as_deref(), Some("12 h 30"));
        assert_eq!(format_bytes_fr(880 * 1024 * 1024), "880 Mo");
    }

    #[test]
    fn remove_tree_does_not_follow_symlinks_and_prefix_size_ignores_symlinks() {
        let root = temp_root("symlinks");
        let external = root.0.join("external_keep");
        std::fs::create_dir_all(&external).unwrap();
        std::fs::write(external.join("precious.dat"), vec![0x55u8; 4096]).unwrap();

        let exe = Path::new("/games/Hades/Hades.exe");
        let pfx = root.game_prefix(exe);
        std::fs::create_dir_all(pfx.join("dosdevices")).unwrap();
        std::fs::write(pfx.join("system.reg"), vec![0x41u8; 2048]).unwrap();
        std::os::unix::fs::symlink(&external, pfx.join("dosdevices/z:")).unwrap();

        // La taille du préfixe ne doit compter que system.reg (2048 o), jamais la cible du symlink !
        assert_eq!(root.prefix_size_bytes(exe), 2048);

        // La suppression d'un lien symbolique ne doit jamais supprimer les fichiers de `external`
        remove_tree(&pfx.join("dosdevices/z:")).unwrap();
        assert!(external.join("precious.dat").is_file());

        // Ajout d'un second jeu témoin : remove_single_game_artifacts ne touche qu'à Hades
        let other_exe = Path::new("/games/Celeste/Celeste.exe");
        std::fs::create_dir_all(root.game_prefix(other_exe)).unwrap();
        std::fs::write(root.game_prefix(other_exe).join("keep.reg"), b"ok").unwrap();
        std::fs::create_dir_all(root.0.join("metadata")).unwrap();
        std::fs::write(root.0.join("metadata/Hades.json"), b"{}").unwrap();

        let removed = root.remove_single_game_artifacts(exe).unwrap();
        assert!(
            removed.contains(&"préfixe".to_string())
                && removed.contains(&"métadonnées".to_string())
        );
        assert!(!pfx.exists());
        assert!(root.game_prefix(other_exe).join("keep.reg").is_file());

        let _ = std::fs::remove_dir_all(&root.0);
    }

    #[test]
    fn backup_and_reset_prefix_saves_ue5_progress_and_sort_order_roundtrips() {
        let root = temp_root("reset_bkp");
        let exe = Path::new("/games/Expedition33/Expedition33.exe");
        let save_rel = "drive_c/users/steamuser/AppData/Local/Sandfall/Saved/SaveGames";
        let pfx_saves = root.game_prefix(exe).join("compatdata/pfx").join(save_rel);
        std::fs::create_dir_all(&pfx_saves).unwrap();
        std::fs::write(pfx_saves.join("slot0.sav"), b"act3-progress").unwrap();

        let game = Game::with_name("Clair Obscur", exe);
        let bkp = root
            .backup_and_reset_prefix(&game)
            .unwrap()
            .expect("backup dir");
        assert!(!root.game_prefix(exe).exists());
        assert_eq!(
            std::fs::read(bkp.join(save_rel).join("slot0.sav")).unwrap(),
            b"act3-progress"
        );

        for idx in 0..6 {
            assert_eq!(SortOrder::from_index(idx).to_index(), idx);
        }

        let mut gl = GameList::default();
        let mut g = Game::with_name("Clair Obscur", exe);
        g.launch_options = "-windowed -title \"Expédition 33\" 'arg simple'".into();
        assert_eq!(
            g.launch_args(),
            vec!["-windowed", "-title", "Expédition 33", "arg simple"]
        );
        gl.games.push(g);
        gl.record_session(exe, 125, &root);
        gl.record_session(exe, 55, &root);
        assert_eq!(gl.games[0].playtime_secs, 180);
        assert!(gl.games[0].last_played.is_some());

        let _ = std::fs::remove_dir_all(&root.0);
    }
}
