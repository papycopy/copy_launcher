// ============================================================================
// cheats/mod.rs — orchestration unifiée de la solution de cheats open-source :
//   1. Débloqueurs moteur open-source (RE-UE4SS MIT / BepInEx LGPL) ;
//   2. Tables ouvertes `.CT` (Cheat Engine XML) & `.json` locales ou GitHub ;
//   3. Moteur mémoire & scanner Linux temps réel (`/proc/<pid>/mem`), activable
//      aussi bien AVANT le lancement que PENDANT la partie.
// ============================================================================

pub mod catalog;
pub mod ct_parser;
pub mod engine_hooks;
pub mod mem_engine;

use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub use catalog::{
    RemoteCtHit, cached_remote_hits_for_game, download_remote_ct, import_cheat_file,
    load_all_local_entries, refresh_remote_index_and_search, save_custom_entry,
    warm_open_ct_index_quiet,
};
pub use ct_parser::{CheatEntry, CheatTarget, CheatValueType};
pub use engine_hooks::{
    GameEngine, detect_anticheat, detect_game_engine, ensure_unlocker_installed,
    is_unlocker_deployed, remove_deployed_unlocker,
};
pub use mem_engine::{LiveScanner, ScanHit};

use crate::config::{AppRoot, Game, atomic_write};
use mem_engine::ActivePatchTracker;

/// Synthèse rapide (0 ms, sans réseau) de la disponibilité et de l'état des cheats
/// pour un jeu donné — pilote la pastille `🎮 Cheats dispo` / `🎮 N actif(s)`.
#[derive(Debug, Clone)]
pub struct GameCheatSummary {
    pub engine: GameEngine,
    pub anticheat: Option<&'static str>,
    pub unlocker_deployed: bool,
    pub local_entries_count: usize,
    pub remote_tables_cached: usize,
    pub active_count: usize,
}

impl GameCheatSummary {
    /// Indique si le jeu affiche la pastille `🎮 Cheats dispo` sur sa carte / ligne :
    /// aucun anti-cheat bloquant ET (moteur Unreal/Unity compatible débloqueur open-source,
    /// ou table `.CT`/`.json` locale présente, ou table GitHub ouverte détectée en cache).
    pub fn is_compatible(&self) -> bool {
        self.anticheat.is_none()
            && (self.engine.supports_unlocker()
                || self.local_entries_count > 0
                || self.remote_tables_cached > 0)
    }
}

pub fn summarize_game_cheats(root: &AppRoot, game: &Game) -> GameCheatSummary {
    let engine = detect_game_engine(&game.exe);
    let anticheat = detect_anticheat(&game.exe);
    let unlocker_deployed = is_unlocker_deployed(&game.exe);
    let local_entries = load_all_local_entries(root, &game.exe);
    let local_entries_count = local_entries.len();
    let remote_tables_cached = cached_remote_hits_for_game(root, &game.name).len();

    let valid_enabled = game
        .enabled_cheats
        .iter()
        .filter(|id| local_entries.iter().any(|e| &e.id == *id))
        .count();
    let active_count = if anticheat.is_some() {
        0
    } else {
        valid_enabled + usize::from(game.use_engine_unlocker && engine.supports_unlocker())
    };

    GameCheatSummary {
        engine,
        anticheat,
        unlocker_deployed,
        local_entries_count,
        remote_tables_cached,
        active_count,
    }
}

/// Prépare les hooks pré-lancement (RE-UE4SS / BepInEx) avant l'exécution Proton/Wine.
pub fn prepare_prelaunch_hooks(root: &AppRoot, game: &Game) -> Result<Vec<(String, String)>> {
    engine_hooks::sync_prelaunch_hooks(root, game)
}

// ============================================================================
// Persistance des valeurs cibles personnalisées (`overrides.json`)
// ============================================================================

fn overrides_path(root: &AppRoot, exe: &Path) -> PathBuf {
    root.game_cheats_dir(exe).join("overrides.json")
}

pub fn load_value_overrides(root: &AppRoot, exe: &Path) -> HashMap<String, String> {
    let p = overrides_path(root, exe);
    let Ok(raw) = std::fs::read_to_string(&p) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_value_override(root: &AppRoot, exe: &Path, entry_id: &str, value: &str) -> Result<()> {
    let dir = root.game_cheats_dir(exe);
    std::fs::create_dir_all(&dir)?;
    let mut map = load_value_overrides(root, exe);
    map.insert(entry_id.to_string(), value.trim().to_string());
    let raw = serde_json::to_string_pretty(&map)?;
    atomic_write(&overrides_path(root, exe), &raw)
}

// ============================================================================
// Gestionnaire de sessions mémoire temps réel (avant lancement & en plein jeu)
// ============================================================================

struct SharedSessionConfig {
    enabled_ids: Vec<String>,
    overrides: HashMap<String, String>,
    entries: Vec<CheatEntry>,
}

struct LiveSessionHandle {
    exe_path: PathBuf,
    state: Mutex<SharedSessionConfig>,
    stop: AtomicBool,
}

fn sessions_registry() -> &'static Mutex<HashMap<String, Arc<LiveSessionHandle>>> {
    static REG: OnceLock<Mutex<HashMap<String, Arc<LiveSessionHandle>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Synchronise immédiatement le worker mémoire temps réel d'un jeu :
/// - si un worker tourne déjà pour ce jeu, met à jour à chaud ses cheats actifs
///   (ce qui applique les nouveaux cheats ou restaure les patchs AOB décochés en < 150 ms) ;
/// - sinon, si des cheats mémoire sont activés, démarre le worker qui s'attache au PID
///   du jeu dès qu'il est présent dans le préfixe Proton/Wine.
pub fn sync_live_session_for_game(root: &AppRoot, game: &Game) {
    if detect_anticheat(&game.exe).is_some() {
        stop_live_session(&game.exe);
        return;
    }

    let key = root.resolve_game_key(&game.exe);
    let entries = load_all_local_entries(root, &game.exe);
    let overrides = load_value_overrides(root, &game.exe);
    let enabled_ids = game.enabled_cheats.clone();

    let mut reg = sessions_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    if let Some(existing) = reg.get(&key) {
        if !existing.stop.load(Ordering::Relaxed) {
            let mut st = existing.state.lock().unwrap_or_else(|e| e.into_inner());
            st.enabled_ids = enabled_ids;
            st.overrides = overrides;
            st.entries = entries;
            return;
        }
        reg.remove(&key);
    }

    if enabled_ids.is_empty() || entries.is_empty() {
        return;
    }

    let handle = Arc::new(LiveSessionHandle {
        exe_path: game.exe.clone(),
        state: Mutex::new(SharedSessionConfig {
            enabled_ids,
            overrides,
            entries,
        }),
        stop: AtomicBool::new(false),
    });
    reg.insert(key.clone(), handle.clone());
    drop(reg);

    let prefix_dir = root.game_prefix(&game.exe);
    let exe_path = game.exe.clone();
    std::thread::spawn(move || {
        run_live_cheat_worker(key, prefix_dir, exe_path, handle);
    });
}

/// Arrête proprement le worker temps réel d'un jeu (et restaure les octets originaux
/// si le processus existe encore).
pub fn stop_live_session(exe: &Path) {
    let reg = sessions_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    for h in reg.values() {
        if crate::library::same_exe_path(&h.exe_path, exe) {
            h.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn run_live_cheat_worker(
    key: String,
    prefix_dir: PathBuf,
    exe_path: PathBuf,
    handle: Arc<LiveSessionHandle>,
) {
    let started = Instant::now();
    let mut seen_process = false;
    let mut last_pid: Option<u32> = None;
    let mut tracker = ActivePatchTracker::default();

    while !handle.stop.load(Ordering::Relaxed) {
        if let Some(pid) = crate::prefix::find_game_pid(&prefix_dir, &exe_path) {
            seen_process = true;
            last_pid = Some(pid);

            let (entries, enabled_ids, overrides) = {
                let st = handle.state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.entries.clone(),
                    st.enabled_ids.clone(),
                    st.overrides.clone(),
                )
            };

            let _ = tracker.tick_apply(pid, &entries, &enabled_ids, &overrides);

            if enabled_ids.is_empty() && !tracker.has_applied_patches() {
                break;
            }
            std::thread::sleep(Duration::from_millis(160));
        } else if seen_process || started.elapsed() > Duration::from_secs(45) {
            break;
        } else {
            std::thread::sleep(Duration::from_millis(600));
        }
    }

    if let Some(pid) = last_pid {
        tracker.restore_all(pid);
    }
    handle.stop.store(true, Ordering::Relaxed);

    let mut reg = sessions_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(cur) = reg.get(&key)
        && Arc::ptr_eq(cur, &handle)
    {
        reg.remove(&key);
    }
}
