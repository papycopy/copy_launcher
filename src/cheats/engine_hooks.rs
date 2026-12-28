// ============================================================================
// cheats/engine_hooks.rs — détection 0 ms du moteur (Unreal 4/5, Unity Mono/IL2CPP,
//   Supergiant Lua, Godot 3/4, Ren'Py, Insomniac Engine, Ubisoft Snowdrop),
//   garde anti-cheat, et déploiement / retrait propre avec manifeste :
//   - RE-UE4SS + mod `CopyLauncherCheats` (MIT) pour Unreal Engine 4/5
//   - BepInEx (LGPL-2.1) + UnityExplorer (GPL-3.0, touche F7) pour Unity Mono & IL2CPP
//   - Universal-Snowdrop-Modloader (MIT, `version.dll`) pour Snowdrop (Avatar)
//   - Overstrike / paramètres natifs pour Insomniac Engine (Spider-Man)
//   - Hooks natifs 0-téléchargement réversibles pour Supergiant Lua, Godot et Ren'Py
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::builtin_mods::{
    deploy_ue4ss_cheat_mod_files, find_godot_pck, find_renpy_game_dir, find_supergiant_scripts_dir,
    has_any_builtin_enabled, is_script_hook_deployed, remove_script_hook, sync_builtin_live_state,
};
use crate::config::{AppRoot, Game, atomic_write};

const MANIFEST_FILENAME: &str = ".copy_launcher_unlocker.json";

/// Moteur de jeu identifié localement autour de l'exécutable Windows (`.exe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameEngine {
    Unreal,
    UnityMono,
    UnityIl2Cpp,
    SupergiantLua,
    Godot,
    RenPy,
    Insomniac,
    Snowdrop,
    Generic,
}

impl GameEngine {
    pub fn label(self) -> &'static str {
        match self {
            GameEngine::Unreal => "Unreal Engine 4/5",
            GameEngine::UnityMono => "Unity (Mono x64)",
            GameEngine::UnityIl2Cpp => "Unity (IL2CPP x64)",
            GameEngine::SupergiantLua => "Supergiant Lua Engine (Hades)",
            GameEngine::Godot => "Godot Engine 3/4",
            GameEngine::RenPy => "Ren'Py Visual Novel Engine",
            GameEngine::Insomniac => "Insomniac / Nixxes PC Engine",
            GameEngine::Snowdrop => "Ubisoft Snowdrop Engine",
            GameEngine::Generic => "Windows x86_64 générique",
        }
    }

    pub fn unlocker_title(self) -> Option<&'static str> {
        match self {
            GameEngine::Unreal => {
                Some("RE-UE4SS v4 + Mod CopyLauncher (MIT — Cheats UE4/5, Console ~ / F10 & Lua)")
            }
            GameEngine::UnityMono => {
                Some("BepInEx 5 + UnityExplorer (LGPL/GPL — Menu Cheat en jeu F7 & Plugins)")
            }
            GameEngine::UnityIl2Cpp => {
                Some("BepInEx 6 IL2CPP + UnityExplorer (LGPL/GPL — Menu Cheat en jeu F7)")
            }
            GameEngine::SupergiantLua => {
                Some("Injecteur Lua natif Supergiant (Scripts Content/Scripts réversibles)")
            }
            GameEngine::Godot => {
                Some("Hook GDScript natif Godot (override.cfg — Vitesse TimeScale & Pause F8)")
            }
            GameEngine::RenPy => {
                Some("Débloqueur Console & Menu Développeur Ren'Py (Shift+O / Shift+D)")
            }
            GameEngine::Insomniac => {
                Some("Options Développeur & Support Mods Overstrike Insomniac (winmm / -scripts)")
            }
            GameEngine::Snowdrop => {
                Some("Universal Snowdrop Modloader (MIT — Chargeur ASI version.dll & Mods)")
            }
            GameEngine::Generic => None,
        }
    }

    pub fn supports_unlocker(self) -> bool {
        self.unlocker_title().is_some()
    }

    /// Indique si le moteur repose sur un hook script/CLI local sans archive GitHub externe.
    pub fn is_local_script_or_cli_hook(self) -> bool {
        matches!(
            self,
            GameEngine::SupergiantLua
                | GameEngine::Godot
                | GameEngine::RenPy
                | GameEngine::Insomniac
        )
    }

    pub fn dll_override_env(self) -> Option<(&'static str, &'static str)> {
        match self {
            GameEngine::Unreal => Some(("WINEDLLOVERRIDES", "dwmapi=n,b")),
            GameEngine::UnityMono | GameEngine::UnityIl2Cpp => {
                Some(("WINEDLLOVERRIDES", "winhttp=n,b"))
            }
            GameEngine::Snowdrop => Some(("WINEDLLOVERRIDES", "version=n,b")),
            GameEngine::Insomniac => Some(("WINEDLLOVERRIDES", "winmm=n,b")),
            GameEngine::SupergiantLua
            | GameEngine::Godot
            | GameEngine::RenPy
            | GameEngine::Generic => None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct DeployedManifest {
    engine: GameEngine,
    files: Vec<String>,
    dirs: Vec<String>,
}

/// Détecte en 0 ms le moteur du jeu à partir de la signature des fichiers voisins.
pub fn detect_game_engine(exe: &Path) -> GameEngine {
    let fname = exe
        .file_name()
        .map(|f| f.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if fname.ends_with("-win64-shipping.exe")
        || fname.ends_with("-wingdk-shipping.exe")
        || fname.ends_with("-win32-shipping.exe")
    {
        return GameEngine::Unreal;
    }

    if find_supergiant_scripts_dir(exe).is_some() {
        return GameEngine::SupergiantLua;
    }

    let Some(exe_dir) = exe.parent() else {
        return GameEngine::Generic;
    };

    // Ren'Py : présence conjointe de `renpy/` et `game/`
    if find_renpy_game_dir(exe).is_some() {
        return GameEngine::RenPy;
    }

    // Insomniac / Nixxes (Spider-Man Remastered, Miles Morales, Ratchet & Clank)
    if exe_dir.join("asset_archive").join("toc").is_file()
        || fname == "milesmorales.exe"
        || fname == "spider-man.exe"
    {
        return GameEngine::Insomniac;
    }

    // Ubisoft Snowdrop (Avatar: Frontiers of Pandora, Star Wars Outlaws)
    if exe_dir.join("chunkmapping.mchunks").is_file()
        || exe_dir.join("rogue").join("sdf").is_dir()
        || fname == "afop.exe"
    {
        return GameEngine::Snowdrop;
    }

    // Unity Mono & IL2CPP
    let stem = exe
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let data_dir = exe_dir.join(format!("{stem}_Data"));
    let has_unity_player = exe_dir.join("UnityPlayer.dll").is_file();
    if has_unity_player || data_dir.is_dir() {
        if exe_dir.join("GameAssembly.dll").is_file() || data_dir.join("il2cpp_data").is_dir() {
            return GameEngine::UnityIl2Cpp;
        }
        return GameEngine::UnityMono;
    }

    // Godot 3/4 : fichier `<stem>.pck` ou pack Godot principal voisin
    if find_godot_pck(exe).is_some() {
        return GameEngine::Godot;
    }

    // Unreal Engine 4/5 (exécutable stub à la racine ou dans Binaries/Win64)
    let mut anc_opt = Some(exe_dir);
    for _ in 0..4 {
        let Some(anc) = anc_opt else {
            break;
        };
        if anc.join("Engine").join("Binaries").is_dir() || anc.join("Content").join("Paks").is_dir()
        {
            return GameEngine::Unreal;
        }
        if let Ok(rd) = std::fs::read_dir(anc) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() && p.join("Content").join("Paks").is_dir() {
                    return GameEngine::Unreal;
                }
            }
        }
        anc_opt = anc.parent();
    }

    GameEngine::Generic
}

/// Recherche des marqueurs d'anti-cheat connus autour de l'exécutable.
pub fn detect_anticheat(exe: &Path) -> Option<&'static str> {
    const MARKERS: [(&str, &str); 8] = [
        ("EasyAntiCheat", "EasyAntiCheat"),
        ("EasyAntiCheat_EOS.exe", "EasyAntiCheat"),
        ("EasyAntiCheat_x64.dll", "EasyAntiCheat"),
        ("BattlEye", "BattlEye"),
        ("BEService.exe", "BattlEye"),
        ("BEService_x64.exe", "BattlEye"),
        ("EAAntiCheat.GameServiceLauncher.exe", "EA AntiCheat"),
        ("vgk.sys", "Riot Vanguard"),
    ];

    let mut cur = exe.parent();
    for _ in 0..4 {
        let Some(dir) = cur else {
            break;
        };
        for (entry, name) in MARKERS {
            if dir.join(entry).exists() {
                return Some(name);
            }
        }
        cur = dir.parent();
    }
    None
}

/// Localise le dossier contenant réellement le binaire cible pour l'injection DLL proxy.
pub fn resolve_hook_target_dir(exe: &Path, engine: GameEngine) -> Option<PathBuf> {
    let exe_dir = exe.parent()?;
    if engine == GameEngine::Unreal {
        let fname = exe
            .file_name()
            .map(|f| f.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if fname.contains("-shipping.exe") {
            return Some(exe_dir.to_path_buf());
        }
        if let Ok(rd) = std::fs::read_dir(exe_dir) {
            for e in rd.flatten() {
                let sub = e.path().join("Binaries").join("Win64");
                if sub.is_dir() {
                    return Some(sub);
                }
            }
        }
    }
    Some(exe_dir.to_path_buf())
}

pub fn is_unlocker_deployed(exe: &Path) -> bool {
    let engine = detect_game_engine(exe);
    if engine.is_local_script_or_cli_hook() {
        return is_script_hook_deployed(exe, engine);
    }
    let Some(target_dir) = resolve_hook_target_dir(exe, engine) else {
        return false;
    };
    target_dir.join(MANIFEST_FILENAME).is_file()
}

/// Supprime uniquement les fichiers déployés par Copy Launcher (tracés dans le manifeste).
pub fn remove_deployed_unlocker(exe: &Path) -> Result<usize> {
    let engine = detect_game_engine(exe);
    if engine.is_local_script_or_cli_hook() {
        return remove_script_hook(exe, engine);
    }

    let Some(target_dir) = resolve_hook_target_dir(exe, engine) else {
        return Ok(0);
    };
    let manifest_path = target_dir.join(MANIFEST_FILENAME);
    if !manifest_path.is_file() {
        return Ok(0);
    }
    let raw = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("lecture de {}", manifest_path.display()))?;
    let manifest: DeployedManifest =
        serde_json::from_str(&raw).context("manifeste unlocker invalide")?;

    let mut removed = 0usize;
    let live_cfg = target_dir.join("ue4ss/Mods/CopyLauncherCheats/live_cheats.cfg");
    if live_cfg.is_file() && std::fs::remove_file(&live_cfg).is_ok() {
        removed += 1;
    }
    for rel in &manifest.files {
        if rel.contains("..") {
            continue;
        }
        let p = target_dir.join(rel);
        if p.is_file() && std::fs::remove_file(&p).is_ok() {
            removed += 1;
        }
    }
    let mut dirs = manifest.dirs;
    dirs.sort_by_key(|a| std::cmp::Reverse(a.len()));
    for rel in &dirs {
        if rel.contains("..") {
            continue;
        }
        let d = target_dir.join(rel);
        let _ = std::fs::remove_dir(&d);
    }
    let _ = std::fs::remove_file(&manifest_path);
    Ok(removed)
}

fn fetch_latest_asset_url(
    repo: &str,
    allowed_exts: &[&str],
    must_contain: &[&str],
    must_not_contain: &[&str],
) -> Result<String> {
    let api_url = format!("https://api.github.com/repos/{repo}/releases?per_page=25");
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: copy-launcher",
            &api_url,
        ])
        .output()
        .context("exécution de curl pour interroger GitHub Releases")?;
    if !out.status.success() {
        anyhow::bail!("GitHub API ({repo}) indisponible");
    }
    let val: serde_json::Value =
        serde_json::from_slice(&out.stdout).context("JSON GitHub Releases invalide")?;
    let releases = val
        .as_array()
        .context("réponse GitHub Releases inattendue")?;

    for rel in releases {
        let Some(assets) = rel.get("assets").and_then(|a| a.as_array()) else {
            continue;
        };
        for asset in assets {
            let name = asset
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or_default()
                .to_lowercase();
            if !allowed_exts.iter().any(|ext| name.ends_with(ext)) {
                continue;
            }
            if must_contain.iter().all(|k| name.contains(k))
                && must_not_contain.iter().all(|k| !name.contains(k))
                && let Some(dl) = asset.get("browser_download_url").and_then(|u| u.as_str())
            {
                return Ok(dl.to_string());
            }
        }
    }
    anyhow::bail!("Aucune archive compatible trouvée sur GitHub ({repo})")
}

fn download_cached_asset(
    cache_dir: &Path,
    cache_name: &str,
    repo: &str,
    allowed_exts: &[&str],
    req: &[&str],
    excl: &[&str],
) -> Result<PathBuf> {
    std::fs::create_dir_all(cache_dir)?;
    let dest_path = cache_dir.join(cache_name);
    if dest_path.is_file()
        && dest_path
            .metadata()
            .map(|m| m.len() > 1024)
            .unwrap_or(false)
    {
        return Ok(dest_path);
    }
    let dl_url = fetch_latest_asset_url(repo, allowed_exts, req, excl)?;
    let tmp_path = cache_dir.join(format!("{cache_name}.part"));
    let status = Command::new("curl")
        .args(["-fL", "--max-time", "90", "-o"])
        .arg(&tmp_path)
        .arg(&dl_url)
        .status()
        .context("téléchargement de l'archive open-source via curl")?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        anyhow::bail!("Échec du téléchargement depuis {dl_url}");
    }
    std::fs::rename(&tmp_path, &dest_path)?;
    Ok(dest_path)
}

enum EngineAssetKind {
    ZipArchive {
        path: PathBuf,
        sub_prefix: &'static str,
    },
    SingleFile {
        path: PathBuf,
        dest_rel: &'static str,
    },
}

fn ensure_cached_engine_assets(root: &AppRoot, engine: GameEngine) -> Result<Vec<EngineAssetKind>> {
    let cache_dir = root.cheats_dir().join("_engines");
    match engine {
        GameEngine::Unreal => {
            let ue = download_cached_asset(
                &cache_dir,
                "re_ue4ss_x64.zip",
                "UE4SS-RE/RE-UE4SS",
                &[".zip"],
                &["ue4ss"],
                &["zdev", "docs", "custom", "mapgen"],
            )?;
            Ok(vec![EngineAssetKind::ZipArchive {
                path: ue,
                sub_prefix: "",
            }])
        }
        GameEngine::UnityMono => {
            let bep = download_cached_asset(
                &cache_dir,
                "bepinex_mono_x64.zip",
                "BepInEx/BepInEx",
                &[".zip"],
                &["win_x64", "5."],
                &["unix", "linux", "macos"],
            )?;
            let mut list = vec![EngineAssetKind::ZipArchive {
                path: bep,
                sub_prefix: "",
            }];
            if let Ok(uexp) = download_cached_asset(
                &cache_dir,
                "unityexplorer_bep5_mono.zip",
                "Yukieiji/UnityExplorer",
                &[".zip"],
                &["bepinex5.mono"],
                &["editor", "standalone"],
            ) {
                list.push(EngineAssetKind::ZipArchive {
                    path: uexp,
                    sub_prefix: "BepInEx",
                });
            }
            Ok(list)
        }
        GameEngine::UnityIl2Cpp => {
            let bep = download_cached_asset(
                &cache_dir,
                "bepinex_il2cpp_x64.zip",
                "BepInEx/BepInEx",
                &[".zip"],
                &["unity.il2cpp", "win-x64"],
                &["macos", "linux"],
            )?;
            let mut list = vec![EngineAssetKind::ZipArchive {
                path: bep,
                sub_prefix: "",
            }];
            if let Ok(uexp) = download_cached_asset(
                &cache_dir,
                "unityexplorer_bep6_il2cpp.zip",
                "Yukieiji/UnityExplorer",
                &[".zip"],
                &["bepinex.unity.il2cpp.coreclr"],
                &["melon", "standalone"],
            ) {
                list.push(EngineAssetKind::ZipArchive {
                    path: uexp,
                    sub_prefix: "BepInEx",
                });
            }
            Ok(list)
        }
        GameEngine::Snowdrop => {
            if let Ok(zip_p) = download_cached_asset(
                &cache_dir,
                "universal_snowdrop_modloader.zip",
                "patrickmollohan/Universal-Snowdrop-Modloader",
                &[".zip"],
                &[],
                &["src", "source"],
            ) {
                Ok(vec![EngineAssetKind::ZipArchive {
                    path: zip_p,
                    sub_prefix: "",
                }])
            } else {
                let dll_p = download_cached_asset(
                    &cache_dir,
                    "universal_snowdrop_version.dll",
                    "patrickmollohan/Universal-Snowdrop-Modloader",
                    &[".dll"],
                    &["version"],
                    &[],
                )?;
                Ok(vec![EngineAssetKind::SingleFile {
                    path: dll_p,
                    dest_rel: "version.dll",
                }])
            }
        }
        GameEngine::SupergiantLua
        | GameEngine::Godot
        | GameEngine::RenPy
        | GameEngine::Insomniac
        | GameEngine::Generic => Ok(Vec::new()),
    }
}

fn extract_zip_to_staging(zip_path: &Path, staging: &Path) -> Result<()> {
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging)?;
    let py = Command::new("python3")
        .args([
            "-c",
            "import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])",
        ])
        .arg(zip_path)
        .arg(staging)
        .status();
    if let Ok(st) = py
        && st.success()
    {
        return Ok(());
    }
    let unz = Command::new("unzip")
        .args(["-oq"])
        .arg(zip_path)
        .arg("-d")
        .arg(staging)
        .status()
        .context("extraction ZIP impossible (python3 ou unzip requis)")?;
    if !unz.success() {
        anyhow::bail!("Archive ZIP corrompue : {}", zip_path.display());
    }
    Ok(())
}

fn copy_staging_tracked(
    base: &Path,
    cur: &Path,
    target_dir: &Path,
    sub_prefix: &str,
    files: &mut Vec<String>,
    dirs: &mut Vec<String>,
) -> Result<()> {
    for entry in std::fs::read_dir(cur)? {
        let entry = entry?;
        let path = entry.path();
        let inner_rel = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let rel = if !sub_prefix.is_empty() && !inner_rel.starts_with("BepInEx") {
            format!("{sub_prefix}/{inner_rel}")
        } else {
            inner_rel
        };
        let dest = target_dir.join(&rel);
        if path.is_dir() {
            if !dest.exists() {
                std::fs::create_dir_all(&dest)?;
                dirs.push(rel);
            }
            copy_staging_tracked(base, &path, target_dir, sub_prefix, files, dirs)?;
        } else if path.is_file() {
            if let Some(parent) = dest.parent()
                && !parent.exists()
            {
                std::fs::create_dir_all(parent)?;
            }
            if !dest.exists() {
                std::fs::copy(&path, &dest)?;
                files.push(rel);
            }
        }
    }
    Ok(())
}

fn enable_ue4ss_console_ini(target_dir: &Path) {
    for rel in ["UE4SS-settings.ini", "ue4ss/UE4SS-settings.ini"] {
        let ini = target_dir.join(rel);
        if let Ok(raw) = std::fs::read_to_string(&ini) {
            let patched = raw
                .replace("ConsoleEnabled = 0", "ConsoleEnabled = 1")
                .replace("GuiConsoleEnabled = 0", "GuiConsoleEnabled = 1");
            let _ = atomic_write(&ini, &patched);
        }
    }
}

/// Télécharge (si absent du cache) et déploie le débloqueur open-source du moteur
/// (RE-UE4SS + CopyLauncherCheats, BepInEx + UnityExplorer, ou Universal-Snowdrop-Modloader).
pub fn ensure_unlocker_installed(
    root: &AppRoot,
    exe: &Path,
    engine: GameEngine,
) -> Result<Vec<(String, String)>> {
    if let Some(ac) = detect_anticheat(exe) {
        anyhow::bail!(
            "Anti-cheat détecté ({ac}) : déploiement bloqué par sécurité pour éviter tout bannissement."
        );
    }
    if !engine.supports_unlocker() {
        return Ok(Vec::new());
    }
    if engine.is_local_script_or_cli_hook() {
        if engine == GameEngine::Insomniac
            && exe.parent().is_some_and(|d| d.join("winmm.dll").is_file())
        {
            return Ok(vec![(
                "WINEDLLOVERRIDES".to_string(),
                "winmm=n,b".to_string(),
            )]);
        }
        return Ok(Vec::new());
    }

    let target_dir =
        resolve_hook_target_dir(exe, engine).context("dossier de l'exécutable introuvable")?;
    let manifest_path = target_dir.join(MANIFEST_FILENAME);

    if !manifest_path.is_file() {
        let assets = ensure_cached_engine_assets(root, engine)?;
        let mut files = Vec::new();
        let mut dirs = Vec::new();

        for (idx, asset) in assets.iter().enumerate() {
            match asset {
                EngineAssetKind::ZipArchive { path, sub_prefix } => {
                    let staging = root
                        .cheats_dir()
                        .join("_engines")
                        .join(format!("staging_{}_{idx}", std::process::id()));
                    extract_zip_to_staging(path, &staging)?;
                    copy_staging_tracked(
                        &staging,
                        &staging,
                        &target_dir,
                        sub_prefix,
                        &mut files,
                        &mut dirs,
                    )?;
                    let _ = std::fs::remove_dir_all(&staging);
                }
                EngineAssetKind::SingleFile { path, dest_rel } => {
                    let dest = target_dir.join(dest_rel);
                    if !dest.exists() {
                        std::fs::copy(path, &dest)?;
                        files.push((*dest_rel).to_string());
                    }
                }
            }
        }

        if engine == GameEngine::Snowdrop {
            let scripts_dir = target_dir.join("scripts");
            if !scripts_dir.exists() {
                std::fs::create_dir_all(&scripts_dir)?;
                dirs.push("scripts".to_string());
            }
        }

        if engine == GameEngine::Unreal {
            enable_ue4ss_console_ini(&target_dir);
            let (m_files, m_dirs) = deploy_ue4ss_cheat_mod_files(&target_dir)?;
            files.extend(m_files);
            dirs.extend(m_dirs);
        }

        let manifest = DeployedManifest {
            engine,
            files,
            dirs,
        };
        let json = serde_json::to_string_pretty(&manifest)?;
        atomic_write(&manifest_path, &json)?;
    } else if engine == GameEngine::Unreal
        && !target_dir
            .join("ue4ss/Mods/CopyLauncherCheats/Scripts/main.lua")
            .is_file()
    {
        let (m_files, m_dirs) = deploy_ue4ss_cheat_mod_files(&target_dir)?;
        if let Ok(raw) = std::fs::read_to_string(&manifest_path)
            && let Ok(mut manifest) = serde_json::from_str::<DeployedManifest>(&raw)
        {
            manifest.files.extend(m_files);
            manifest.dirs.extend(m_dirs);
            if let Ok(json) = serde_json::to_string_pretty(&manifest) {
                let _ = atomic_write(&manifest_path, &json);
            }
        }
    }

    Ok(engine
        .dll_override_env()
        .map(|(k, v)| vec![(k.to_string(), v.to_string())])
        .unwrap_or_default())
}

/// Appelé juste avant `run_prefixed_with_extras` : active ou retire proprement
/// le débloqueur moteur et pousse l'état des cheats intégrés.
pub fn sync_prelaunch_hooks(root: &AppRoot, game: &Game) -> Result<Vec<(String, String)>> {
    let engine = detect_game_engine(&game.exe);
    let want_hooks = game.use_engine_unlocker || has_any_builtin_enabled(game);

    if want_hooks && engine.supports_unlocker() && detect_anticheat(&game.exe).is_none() {
        let envs = ensure_unlocker_installed(root, &game.exe, engine)?;
        let overrides = super::load_value_overrides(root, &game.exe);
        let _ = sync_builtin_live_state(game, &overrides);
        Ok(envs)
    } else {
        if is_unlocker_deployed(&game.exe) {
            let _ = remove_deployed_unlocker(&game.exe);
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_all_supported_engines_and_anticheat_accurately() {
        let tmp = std::env::temp_dir().join(format!("cl_eng_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        let ue_dir = tmp.join("Expedition33/Sandfall/Binaries/Win64");
        std::fs::create_dir_all(&ue_dir).unwrap();
        let ue_exe = ue_dir.join("Sandfall-Win64-Shipping.exe");
        std::fs::write(&ue_exe, b"MZ").unwrap();
        assert_eq!(detect_game_engine(&ue_exe), GameEngine::Unreal);
        assert_eq!(detect_anticheat(&ue_exe), None);

        let u_mono_dir = tmp.join("HollowKnight");
        std::fs::create_dir_all(u_mono_dir.join("hollow_knight_Data/Managed")).unwrap();
        let u_mono_exe = u_mono_dir.join("hollow_knight.exe");
        std::fs::write(&u_mono_exe, b"MZ").unwrap();
        assert_eq!(detect_game_engine(&u_mono_exe), GameEngine::UnityMono);

        std::fs::write(u_mono_dir.join("GameAssembly.dll"), b"MZ").unwrap();
        assert_eq!(detect_game_engine(&u_mono_exe), GameEngine::UnityIl2Cpp);

        let hades_dir = tmp.join("Hades");
        std::fs::create_dir_all(hades_dir.join("Content/Scripts")).unwrap();
        std::fs::create_dir_all(hades_dir.join("x64Vk")).unwrap();
        std::fs::write(hades_dir.join("Content/Scripts/RoomManager.lua"), "--").unwrap();
        std::fs::write(hades_dir.join("Content/Scripts/HeroData.lua"), "--").unwrap();
        let hades_exe = hades_dir.join("x64Vk/Hades.exe");
        std::fs::write(&hades_exe, b"MZ").unwrap();
        assert_eq!(detect_game_engine(&hades_exe), GameEngine::SupergiantLua);

        let godot_dir = tmp.join("Brotato");
        std::fs::create_dir_all(&godot_dir).unwrap();
        let godot_exe = godot_dir.join("Brotato.exe");
        std::fs::write(&godot_exe, b"MZ").unwrap();
        std::fs::write(godot_dir.join("Brotato.pck"), b"GDPC").unwrap();
        assert_eq!(detect_game_engine(&godot_exe), GameEngine::Godot);

        let renpy_dir = tmp.join("DDLC");
        std::fs::create_dir_all(renpy_dir.join("renpy")).unwrap();
        std::fs::create_dir_all(renpy_dir.join("game")).unwrap();
        let renpy_exe = renpy_dir.join("DDLC.exe");
        std::fs::write(&renpy_exe, b"MZ").unwrap();
        assert_eq!(detect_game_engine(&renpy_exe), GameEngine::RenPy);

        let ins_dir = tmp.join("SpiderManMM");
        std::fs::create_dir_all(ins_dir.join("asset_archive")).unwrap();
        std::fs::write(ins_dir.join("asset_archive/toc"), b"TOC").unwrap();
        let ins_exe = ins_dir.join("MilesMorales.exe");
        std::fs::write(&ins_exe, b"MZ").unwrap();
        assert_eq!(detect_game_engine(&ins_exe), GameEngine::Insomniac);

        let snow_dir = tmp.join("AFOP");
        std::fs::create_dir_all(snow_dir.join("rogue/sdf")).unwrap();
        let snow_exe = snow_dir.join("afop.exe");
        std::fs::write(&snow_exe, b"MZ").unwrap();
        assert_eq!(detect_game_engine(&snow_exe), GameEngine::Snowdrop);

        std::fs::create_dir_all(ue_dir.parent().unwrap().join("EasyAntiCheat")).unwrap();
        assert_eq!(detect_anticheat(&ue_exe), Some("EasyAntiCheat"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn manifest_removal_never_deletes_original_game_files() {
        let tmp = std::env::temp_dir().join(format!("cl_unlocker_rm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("ue4ss")).unwrap();

        let game_exe = tmp.join("MyGame-Win64-Shipping.exe");
        std::fs::write(&game_exe, b"ORIGINAL_EXE").unwrap();
        std::fs::write(tmp.join("dwmapi.dll"), b"PROXY_DLL").unwrap();
        std::fs::write(tmp.join("ue4ss/UE4SS.dll"), b"CORE_DLL").unwrap();

        let manifest = DeployedManifest {
            engine: GameEngine::Unreal,
            files: vec!["dwmapi.dll".into(), "ue4ss/UE4SS.dll".into()],
            dirs: vec!["ue4ss".into()],
        };
        std::fs::write(
            tmp.join(MANIFEST_FILENAME),
            serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();

        assert!(is_unlocker_deployed(&game_exe));
        let count = remove_deployed_unlocker(&game_exe).unwrap();
        assert_eq!(count, 2);
        assert!(!is_unlocker_deployed(&game_exe));
        assert!(game_exe.is_file(), "original game exe must remain intact");
        assert!(!tmp.join("dwmapi.dll").exists());
        assert!(!tmp.join("ue4ss").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
