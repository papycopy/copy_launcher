// ============================================================================
// cheats/engine_hooks.rs — détection 0 ms du moteur (Unreal 4/5, Unity Mono/IL2CPP,
//   Supergiant Lua), garde anti-cheat, et déploiement / retrait propre avec manifeste :
//   - RE-UE4SS + mod `CopyLauncherCheats` (MIT) pour Unreal Engine 4/5
//   - BepInEx (LGPL-2.1) + UnityExplorer (GPL-3.0, touche F7) pour Unity Mono & IL2CPP
//   - Hook Lua réversible pour Supergiant Lua (Hades)
// ============================================================================

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::builtin_mods::{
    deploy_ue4ss_cheat_mod_files, find_supergiant_scripts_dir, has_any_builtin_enabled,
    sync_builtin_live_state,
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
    Generic,
}

impl GameEngine {
    pub fn label(self) -> &'static str {
        match self {
            GameEngine::Unreal => "Unreal Engine 4/5",
            GameEngine::UnityMono => "Unity (Mono x64)",
            GameEngine::UnityIl2Cpp => "Unity (IL2CPP x64)",
            GameEngine::SupergiantLua => "Supergiant Lua Engine (Hades)",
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
            GameEngine::Generic => None,
        }
    }

    pub fn supports_unlocker(self) -> bool {
        self.unlocker_title().is_some()
    }

    pub fn dll_override_env(self) -> Option<(&'static str, &'static str)> {
        match self {
            GameEngine::Unreal => Some(("WINEDLLOVERRIDES", "dwmapi=n,b")),
            GameEngine::UnityMono | GameEngine::UnityIl2Cpp => {
                Some(("WINEDLLOVERRIDES", "winhttp=n,b"))
            }
            GameEngine::SupergiantLua | GameEngine::Generic => None,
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
    if engine == GameEngine::SupergiantLua {
        return find_supergiant_scripts_dir(exe)
            .is_some_and(|d| d.join("CopyLauncherCheats.lua").is_file());
    }
    let Some(target_dir) = resolve_hook_target_dir(exe, engine) else {
        return false;
    };
    target_dir.join(MANIFEST_FILENAME).is_file()
}

/// Supprime uniquement les fichiers déployés par Copy Launcher (tracés dans le manifeste).
pub fn remove_deployed_unlocker(exe: &Path) -> Result<usize> {
    let engine = detect_game_engine(exe);
    if engine == GameEngine::SupergiantLua {
        let mut dummy = Game::new(exe);
        dummy.enabled_cheats.clear();
        sync_builtin_live_state(&dummy, &std::collections::HashMap::new())?;
        return Ok(1);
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
    // Supprime aussi live_cheats.cfg s'il a été généré après coup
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

fn fetch_latest_zip_url(
    repo: &str,
    must_contain: &[&str],
    must_not_contain: &[&str],
) -> Result<String> {
    // per_page=25 est indispensable pour BepInEx où v6.0.0-pre.2 (IL2CPP) se situe
    // derrière plusieurs correctifs mineurs v5.4.23.x.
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
            if !name.ends_with(".zip") {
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
    anyhow::bail!("Aucune archive .zip compatible trouvée sur GitHub ({repo})")
}

fn download_cached_zip(
    cache_dir: &Path,
    cache_name: &str,
    repo: &str,
    req: &[&str],
    excl: &[&str],
) -> Result<PathBuf> {
    std::fs::create_dir_all(cache_dir)?;
    let zip_path = cache_dir.join(cache_name);
    if zip_path.is_file() && zip_path.metadata().map(|m| m.len() > 1024).unwrap_or(false) {
        return Ok(zip_path);
    }
    let dl_url = fetch_latest_zip_url(repo, req, excl)?;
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
    std::fs::rename(&tmp_path, &zip_path)?;
    Ok(zip_path)
}

fn ensure_cached_engine_zips(
    root: &AppRoot,
    engine: GameEngine,
) -> Result<Vec<(PathBuf, &'static str)>> {
    let cache_dir = root.cheats_dir().join("_engines");
    match engine {
        GameEngine::Unreal => {
            let ue = download_cached_zip(
                &cache_dir,
                "re_ue4ss_x64.zip",
                "UE4SS-RE/RE-UE4SS",
                &["ue4ss"],
                &["zdev", "docs", "custom", "mapgen"],
            )?;
            Ok(vec![(ue, "")])
        }
        GameEngine::UnityMono => {
            let bep = download_cached_zip(
                &cache_dir,
                "bepinex_mono_x64.zip",
                "BepInEx/BepInEx",
                &["win_x64", "5."],
                &["unix", "linux", "macos"],
            )?;
            let mut list = vec![(bep, "")];
            // Ajoute automatiquement le menu Cheat en jeu UnityExplorer (GPL-3.0, touche F7)
            if let Ok(uexp) = download_cached_zip(
                &cache_dir,
                "unityexplorer_bep5_mono.zip",
                "Yukieiji/UnityExplorer",
                &["bepinex5.mono"],
                &["editor", "standalone"],
            ) {
                list.push((uexp, "BepInEx"));
            }
            Ok(list)
        }
        GameEngine::UnityIl2Cpp => {
            let bep = download_cached_zip(
                &cache_dir,
                "bepinex_il2cpp_x64.zip",
                "BepInEx/BepInEx",
                &["unity.il2cpp", "win-x64"],
                &["macos", "linux"],
            )?;
            let mut list = vec![(bep, "")];
            if let Ok(uexp) = download_cached_zip(
                &cache_dir,
                "unityexplorer_bep6_il2cpp.zip",
                "Yukieiji/UnityExplorer",
                &["bepinex.unity.il2cpp.coreclr"],
                &["melon", "standalone"],
            ) {
                list.push((uexp, "BepInEx"));
            }
            Ok(list)
        }
        GameEngine::SupergiantLua | GameEngine::Generic => Ok(Vec::new()),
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
        // UnityExplorer contient déjà `plugins/...` à sa racine (ou `BepInEx/plugins/...`)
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
/// (RE-UE4SS + CopyLauncherCheats, ou BepInEx + UnityExplorer).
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
    if !engine.supports_unlocker() || engine == GameEngine::SupergiantLua {
        return Ok(Vec::new());
    }
    let target_dir =
        resolve_hook_target_dir(exe, engine).context("dossier de l'exécutable introuvable")?;
    let manifest_path = target_dir.join(MANIFEST_FILENAME);

    if !manifest_path.is_file() {
        let zips = ensure_cached_engine_zips(root, engine)?;
        let mut files = Vec::new();
        let mut dirs = Vec::new();

        for (idx, (zip_path, sub_prefix)) in zips.iter().enumerate() {
            let staging = root
                .cheats_dir()
                .join("_engines")
                .join(format!("staging_{}_{idx}", std::process::id()));
            extract_zip_to_staging(zip_path, &staging)?;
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
        // Mise à niveau transparente d'une installation RE-UE4SS existante (ex : Banishers)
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
        let envs = if engine == GameEngine::SupergiantLua {
            Vec::new()
        } else {
            ensure_unlocker_installed(root, &game.exe, engine)?
        };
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
    fn detects_unreal_unity_hades_and_anticheat_accurately() {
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
