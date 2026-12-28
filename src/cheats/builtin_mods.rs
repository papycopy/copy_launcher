// ============================================================================
// cheats/builtin_mods.rs — cheats open-source prêts à l'emploi par moteur :
//   - Unreal Engine 4/5 (via mod Lua temps réel RE-UE4SS `CopyLauncherCheats`) :
//     8 cheats universels (Mode Dieu, NoClip, Vol, Vitesse, Saut, Slomo, Pause IA,
//     FOV) pilotables AVANT le lancement comme EN PLEIN JEU via `live_cheats.cfg` ;
//   - Unity Mono & IL2CPP (via BepInEx + UnityExplorer GPL-3.0) :
//     Menu Cheat & Inspecteur complet en jeu (`F7` : TimeScale, Freecam, PV/Or/Stats) ;
//   - Supergiant Lua (Hades / Hades II — `Content/Scripts/`) :
//     Cheats Lua natifs réversibles avec sauvegarde intégrale `.cl_orig` ;
//   - Godot 3/4 (`override.cfg` + `copy_launcher_cheats.gd`) :
//     Contrôle de `Engine.time_scale` et pause scène F8 ;
//   - Ren'Py (`game/00_copy_launcher_cheats.rpy`) :
//     Console développeur `Shift+O`, Menu Debug `Shift+D` et Fast-Skip ;
//   - Insomniac / Nixxes (Spider-Man : `-nolauncher`, `-fakepreorderentitlements`, `-scripts`) ;
//   - Snowdrop (Avatar : `Universal-Snowdrop-Modloader` `version.dll` + dossier ASI `scripts/`).
// ============================================================================

use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::ct_parser::{CheatEntry, CheatTarget, CheatUiControl, CheatValueType};
use super::engine_hooks::{
    GameEngine, detect_anticheat, detect_game_engine, resolve_hook_target_dir,
};
use crate::config::{Game, atomic_write};

pub const BUILTIN_PREFIX: &str = "builtin_";

/// Retourne les entrées de cheats open-source intégrées pour le moteur détecté.
pub fn builtin_entries_for_engine(engine: GameEngine) -> Vec<CheatEntry> {
    match engine {
        GameEngine::Unreal => vec![
            mk_toggle(
                "builtin_ue_god",
                "🛡 Mode Dieu / Invincibilité (UE God + Ctrl+F1)",
            ),
            mk_toggle(
                "builtin_ue_ghost",
                "👻 Mode Fantôme / NoClip — traverser les murs (Ctrl+F2)",
            ),
            mk_toggle(
                "builtin_ue_fly",
                "🕊 Vol libre dans les niveaux (UE Fly + Ctrl+F3)",
            ),
            mk_val(
                "builtin_ue_speed",
                "⚡ Multiplicateur de vitesse de déplacement",
                CheatValueType::F32,
                "2.0",
            ),
            mk_val(
                "builtin_ue_jump",
                "🦘 Multiplicateur de hauteur de saut",
                CheatValueType::F32,
                "2.0",
            ),
            mk_val(
                "builtin_ue_slomo",
                "⏱ Vitesse globale du jeu / Bullet-Time (0.5 = ralenti, 1.5 = turbo)",
                CheatValueType::F32,
                "1.5",
            ),
            mk_toggle(
                "builtin_ue_freeze_ai",
                "❄ Figer les ennemis & l'IA (PlayersOnly + Ctrl+F4)",
            ),
            mk_val(
                "builtin_ue_fov",
                "🔭 Champ de vision caméra personnalisé (FOV degrés)",
                CheatValueType::F32,
                "110.0",
            ),
        ],
        GameEngine::UnityMono | GameEngine::UnityIl2Cpp => vec![
            mk_toggle(
                "builtin_unity_explorer",
                "🎛 Menu Cheat & Inspecteur en jeu UnityExplorer (Touche F7 : Vitesse TimeScale, Freecam, PV/Or/Inventaire C#)",
            ),
            mk_toggle(
                "builtin_unity_autoshow",
                "👁 Ouvrir automatiquement l'overlay Cheat au démarrage du jeu (sans appuyer sur F7)",
            ),
        ],
        GameEngine::SupergiantLua => vec![
            mk_val(
                "builtin_hades_hp",
                "❤ Santé maximale de départ boostée (MaxHealth)",
                CheatValueType::I32,
                "500",
            ),
            mk_toggle(
                "builtin_hades_god",
                "🛡 Immunité étendue après impact (InvulnerableFrame x6)",
            ),
            mk_val(
                "builtin_hades_money",
                "💰 Oboles de Charon garanties à chaque salle",
                CheatValueType::I32,
                "5000",
            ),
            mk_toggle(
                "builtin_hades_dash",
                "💨 Fenêtre d'élan parfait & esquive élargie (PerfectDash x3)",
            ),
        ],
        GameEngine::Godot => vec![
            mk_val(
                "builtin_godot_slomo",
                "⏱ Vitesse globale Godot (Engine.time_scale + touches F9 ralenti / F10 normal / F11 turbo)",
                CheatValueType::F32,
                "1.5",
            ),
            mk_toggle(
                "builtin_godot_pause",
                "❄ Raccourci F8 pour figer / reprendre l'arbre de scène (SceneTree.paused)",
            ),
        ],
        GameEngine::RenPy => vec![
            mk_toggle(
                "builtin_renpy_console",
                "💻 Console développeur Python (Shift+O) & Menu Debug complet (Shift+D)",
            ),
            mk_toggle(
                "builtin_renpy_fastskip",
                "⏩ Avance rapide autorisée sur tous les dialogues & Rollback étendu",
            ),
        ],
        GameEngine::Insomniac => vec![
            mk_toggle(
                "builtin_insomniac_nolauncher",
                "🚀 Démarrage direct sans fenêtre de pré-lancement (-nolauncher)",
            ),
            mk_toggle(
                "builtin_insomniac_preorder",
                "🕷 Débloquer les tenues, gadgets & points de compétence bonus (-fakepreorderentitlements)",
            ),
        ],
        GameEngine::Snowdrop => vec![mk_toggle(
            "builtin_snowdrop_modloader",
            "🌿 Chargeur ASI & Mods Snowdrop actif (version.dll + dossier scripts/)",
        )],
        GameEngine::Generic => Vec::new(),
    }
}

pub fn is_builtin_id(id: &str) -> bool {
    id.starts_with(BUILTIN_PREFIX)
}

pub fn has_any_builtin_enabled(game: &Game) -> bool {
    game.enabled_cheats.iter().any(|id| is_builtin_id(id))
}

/// Retourne les arguments CLI additionnels injectés au lancement par les cheats intégrés.
pub fn extra_launch_args_for_builtins(game: &Game) -> Vec<String> {
    if detect_anticheat(&game.exe).is_some() {
        return Vec::new();
    }
    let engine = detect_game_engine(&game.exe);
    let mut out = Vec::new();
    if engine == GameEngine::Insomniac {
        let has = |id: &str| game.enabled_cheats.iter().any(|x| x == id);
        if has("builtin_insomniac_nolauncher") {
            out.push("-nolauncher".to_string());
        }
        if has("builtin_insomniac_preorder") {
            out.push("-fakepreorderentitlements".to_string());
        }
        if (game.use_engine_unlocker || has_any_builtin_enabled(game))
            && game
                .exe
                .parent()
                .is_some_and(|d| d.join("scripts.txt").is_file())
        {
            out.push("-scripts".to_string());
        }
    }
    out
}

fn mk_toggle(id: &str, desc: &str) -> CheatEntry {
    let mut entry = CheatEntry::simple(
        id,
        desc,
        CheatTarget::EngineBuiltin {
            value_type: None,
            default_value: None,
        },
    );
    entry.control = CheatUiControl::BooleanToggle {
        off_value: "0".to_string(),
        on_value: "1".to_string(),
    };
    entry
}

fn mk_val(id: &str, desc: &str, vt: CheatValueType, def: &str) -> CheatEntry {
    CheatEntry::simple(
        id,
        desc,
        CheatTarget::EngineBuiltin {
            value_type: Some(vt),
            default_value: Some(def.to_string()),
        },
    )
}

// ============================================================================
// Détecteurs de dossiers moteurs scripts (Supergiant Lua, Godot, Ren'Py)
// ============================================================================

pub fn find_supergiant_scripts_dir(exe: &Path) -> Option<PathBuf> {
    let mut cur = exe.parent();
    for _ in 0..3 {
        let dir = cur?;
        let scripts = dir.join("Content").join("Scripts");
        if scripts.join("RoomManager.lua").is_file() && scripts.join("HeroData.lua").is_file() {
            return Some(scripts);
        }
        cur = dir.parent();
    }
    None
}

pub fn find_godot_pck(exe: &Path) -> Option<PathBuf> {
    let exe_dir = exe.parent()?;
    let stem = exe.file_stem()?.to_string_lossy();
    let exact = exe_dir.join(format!("{stem}.pck"));
    if exact.is_file() {
        return Some(exact);
    }
    let rd = std::fs::read_dir(exe_dir).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_file()
            && p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pck"))
        {
            return Some(p);
        }
    }
    None
}

pub fn find_renpy_game_dir(exe: &Path) -> Option<PathBuf> {
    let exe_dir = exe.parent()?;
    if exe_dir.join("renpy").is_dir() && exe_dir.join("game").is_dir() {
        return Some(exe_dir.join("game"));
    }
    None
}

pub fn is_script_hook_deployed(exe: &Path, engine: GameEngine) -> bool {
    match engine {
        GameEngine::SupergiantLua => find_supergiant_scripts_dir(exe)
            .is_some_and(|d| d.join("CopyLauncherCheats.lua").is_file()),
        GameEngine::Godot => exe
            .parent()
            .is_some_and(|d| d.join("copy_launcher_cheats.gd").is_file()),
        GameEngine::RenPy => find_renpy_game_dir(exe)
            .is_some_and(|d| d.join("00_copy_launcher_cheats.rpy").is_file()),
        GameEngine::Insomniac => exe
            .parent()
            .is_some_and(|d| d.join("winmm.dll").is_file() || d.join("scripts.txt").is_file()),
        _ => false,
    }
}

pub fn remove_script_hook(exe: &Path, engine: GameEngine) -> Result<usize> {
    let mut dummy = Game::new(exe);
    dummy.enabled_cheats.clear();
    dummy.use_engine_unlocker = false;
    match engine {
        GameEngine::SupergiantLua => {
            sync_supergiant_lua(exe, &[], &HashMap::new())?;
            Ok(1)
        }
        GameEngine::Godot => sync_godot_override(exe, &[], &HashMap::new()),
        GameEngine::RenPy => sync_renpy_rpy(exe, false, &[]),
        _ => Ok(0),
    }
}

// ============================================================================
// 1. Unreal Engine 4/5 — Mod Lua temps réel RE-UE4SS (`CopyLauncherCheats`)
// ============================================================================

const UE4SS_LUA_MOD: &str = r#"-- Copy Launcher Open-Source Live Cheat Mod for RE-UE4SS (MIT / GPL-3.0)
local UEHelpers = require("UEHelpers")

local state = {
    god = false,
    ghost = false,
    fly = false,
    freeze_ai = false,
    speed = nil,
    jump = nil,
    slomo = nil,
    fov = nil,
}

local applied = {
    god = false,
    ghost = false,
    fly = false,
    freeze_ai = false,
    slomo = 1.0,
    fov = 0.0,
}

local orig_walk_speed = nil
local orig_jump_vel = nil

local function get_cfg_path()
    local info = debug.getinfo(1, "S")
    local src = info and info.source or ""
    if src:sub(1, 1) == "@" then
        src = src:sub(2)
    end
    local dir = src:match("^(.*[/\\])Scripts[/\\]main%.lua$")
    if dir then
        return dir .. "live_cheats.cfg"
    end
    return "ue4ss/Mods/CopyLauncherCheats/live_cheats.cfg"
end

local CFG_PATH = get_cfg_path()

local function read_live_cfg()
    local f = io.open(CFG_PATH, "r")
    if not f then return end
    local next_st = {
        god = false, ghost = false, fly = false, freeze_ai = false,
        speed = nil, jump = nil, slomo = nil, fov = nil,
    }
    for line in f:lines() do
        local k, v = line:match("^%s*([%w_]+)%s*=%s*(.-)%s*$")
        if k and v then
            if v == "1" or v == "true" then
                next_st[k] = true
            elseif v ~= "0" and v ~= "false" and v ~= "" then
                next_st[k] = tonumber(v)
            end
        end
    end
    f:close()
    state = next_st
end

local function ensure_cheat_manager(pc)
    if not pc or not pc:IsValid() then return nil end
    local cm = pc.CheatManager
    if cm and cm:IsValid() then return cm end
    local cls = pc.CheatClass
    if not cls or not cls:IsValid() then
        cls = StaticFindObject("/Script/Engine.CheatManager")
    end
    if cls and cls:IsValid() then
        local created = StaticConstructObject(cls, pc)
        if created and created:IsValid() then
            pc.CheatManager = created
            return created
        end
    end
    return nil
end

local function apply_tick()
    local pc = UEHelpers.GetPlayerController()
    if not pc or not pc:IsValid() then return end
    local cm = ensure_cheat_manager(pc)
    local pawn = pc.Pawn

    if state.god ~= applied.god then
        if cm and cm.God then pcall(function() cm:God() end) end
        if pawn and pawn:IsValid() and pawn.SetCanBeDamaged then
            pcall(function() pawn:SetCanBeDamaged(not state.god) end)
        end
        applied.god = state.god
    elseif state.god and pawn and pawn:IsValid() and pawn.SetCanBeDamaged then
        pcall(function() pawn:SetCanBeDamaged(false) end)
    end

    if state.ghost ~= applied.ghost then
        if cm then
            pcall(function()
                if state.ghost and cm.Ghost then cm:Ghost()
                elseif cm.Walk then cm:Walk() end
            end)
        end
        applied.ghost = state.ghost
    end

    if state.fly ~= applied.fly and not state.ghost then
        if cm then
            pcall(function()
                if state.fly and cm.Fly then cm:Fly()
                elseif cm.Walk then cm:Walk() end
            end)
        end
        applied.fly = state.fly
    end

    if state.freeze_ai ~= applied.freeze_ai then
        if cm and cm.PlayersOnly then pcall(function() cm:PlayersOnly() end) end
        applied.freeze_ai = state.freeze_ai
    end

    local target_slomo = state.slomo or 1.0
    if math.abs(target_slomo - applied.slomo) > 0.01 then
        if cm and cm.Slomo then pcall(function() cm:Slomo(target_slomo) end) end
        local ws = UEHelpers.GetWorldSettings()
        if ws and ws:IsValid() then
            pcall(function() ws.TimeDilation = target_slomo end)
        end
        applied.slomo = target_slomo
    end

    if state.fov and math.abs(state.fov - applied.fov) > 0.1 then
        pcall(function()
            if pc.FOV then pc:FOV(state.fov)
            elseif cm and cm.FOV then cm:FOV(state.fov) end
        end)
        applied.fov = state.fov
    end

    if pawn and pawn:IsValid() then
        local mov = pawn.CharacterMovement
        if mov and mov:IsValid() then
            pcall(function()
                if not orig_walk_speed and mov.MaxWalkSpeed and mov.MaxWalkSpeed > 1.0 then
                    orig_walk_speed = mov.MaxWalkSpeed
                end
                if orig_walk_speed then
                    mov.MaxWalkSpeed = orig_walk_speed * (state.speed or 1.0)
                end
                if not orig_jump_vel and mov.JumpZVelocity and mov.JumpZVelocity > 1.0 then
                    orig_jump_vel = mov.JumpZVelocity
                end
                if orig_jump_vel then
                    mov.JumpZVelocity = orig_jump_vel * (state.jump or 1.0)
                end
            end)
        end
    end
end

if type(RegisterKeyBind) == "function" and Key and ModifierKey then
    pcall(function()
        RegisterKeyBind(Key.F1, {ModifierKey.CONTROL}, function()
            state.god = not state.god
            ExecuteInGameThread(apply_tick)
        end)
        RegisterKeyBind(Key.F2, {ModifierKey.CONTROL}, function()
            state.ghost = not state.ghost
            ExecuteInGameThread(apply_tick)
        end)
        RegisterKeyBind(Key.F3, {ModifierKey.CONTROL}, function()
            state.fly = not state.fly
            ExecuteInGameThread(apply_tick)
        end)
        RegisterKeyBind(Key.F4, {ModifierKey.CONTROL}, function()
            state.freeze_ai = not state.freeze_ai
            ExecuteInGameThread(apply_tick)
        end)
    end)
end

if type(LoopAsync) == "function" then
    LoopAsync(450, function()
        pcall(read_live_cfg)
        pcall(function() ExecuteInGameThread(apply_tick) end)
        return false
    end)
end

pcall(function()
    RegisterHook("/Script/Engine.PlayerController:ClientRestart", function()
        orig_walk_speed = nil
        orig_jump_vel = nil
        applied.god = false
        pcall(read_live_cfg)
        pcall(apply_tick)
    end)
end)
"#;

/// Déploie les fichiers du mod `CopyLauncherCheats` dans `<target_dir>/ue4ss/Mods/`
/// et retourne les chemins relatifs créés afin de les suivre dans le manifeste.
pub fn deploy_ue4ss_cheat_mod_files(target_dir: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let mut added_files = Vec::new();
    let mut added_dirs = Vec::new();

    let mod_root_rel = "ue4ss/Mods/CopyLauncherCheats";
    let scripts_rel = "ue4ss/Mods/CopyLauncherCheats/Scripts";
    for d_rel in [mod_root_rel, scripts_rel] {
        let d = target_dir.join(d_rel);
        if !d.exists() {
            std::fs::create_dir_all(&d)?;
            added_dirs.push(d_rel.to_string());
        }
    }

    let enabled_rel = "ue4ss/Mods/CopyLauncherCheats/enabled.txt";
    let main_lua_rel = "ue4ss/Mods/CopyLauncherCheats/Scripts/main.lua";
    let cfg_rel = "ue4ss/Mods/CopyLauncherCheats/live_cheats.cfg";

    if !target_dir.join(enabled_rel).exists() {
        added_files.push(enabled_rel.to_string());
    }
    atomic_write(&target_dir.join(enabled_rel), "1\n")?;

    if !target_dir.join(main_lua_rel).exists() {
        added_files.push(main_lua_rel.to_string());
    }
    atomic_write(&target_dir.join(main_lua_rel), UE4SS_LUA_MOD)?;

    if !target_dir.join(cfg_rel).exists() {
        added_files.push(cfg_rel.to_string());
        atomic_write(&target_dir.join(cfg_rel), "")?;
    }

    Ok((added_files, added_dirs))
}

/// Synchronise à chaud la configuration des cheats intégrés.
pub fn sync_builtin_live_state(game: &Game, overrides: &HashMap<String, String>) -> Result<()> {
    if detect_anticheat(&game.exe).is_some() {
        return Ok(());
    }
    let engine = detect_game_engine(&game.exe);
    match engine {
        GameEngine::Unreal => sync_unreal_live_cfg(&game.exe, &game.enabled_cheats, overrides),
        GameEngine::UnityMono | GameEngine::UnityIl2Cpp => {
            sync_unity_explorer_cfg(&game.exe, &game.enabled_cheats)
        }
        GameEngine::SupergiantLua => {
            sync_supergiant_lua(&game.exe, &game.enabled_cheats, overrides)
        }
        GameEngine::Godot => {
            let _ = sync_godot_override(&game.exe, &game.enabled_cheats, overrides)?;
            Ok(())
        }
        GameEngine::RenPy => {
            let _ = sync_renpy_rpy(&game.exe, game.use_engine_unlocker, &game.enabled_cheats)?;
            Ok(())
        }
        GameEngine::Insomniac | GameEngine::Snowdrop | GameEngine::Generic => Ok(()),
    }
}

fn sync_unreal_live_cfg(
    exe: &Path,
    enabled: &[String],
    overrides: &HashMap<String, String>,
) -> Result<()> {
    let Some(target_dir) = resolve_hook_target_dir(exe, GameEngine::Unreal) else {
        return Ok(());
    };
    let mod_dir = target_dir.join("ue4ss/Mods/CopyLauncherCheats");
    if !mod_dir.is_dir() {
        if target_dir.join("ue4ss/Mods").is_dir() {
            let _ = deploy_ue4ss_cheat_mod_files(&target_dir);
        } else {
            return Ok(());
        }
    }

    let has = |id: &str| enabled.iter().any(|x| x == id);
    let val_of = |id: &str, def: &str| -> String {
        overrides
            .get(id)
            .cloned()
            .unwrap_or_else(|| def.to_string())
            .replace(',', ".")
    };

    let mut cfg = String::new();
    cfg.push_str(&format!("god={}\n", u8::from(has("builtin_ue_god"))));
    cfg.push_str(&format!("ghost={}\n", u8::from(has("builtin_ue_ghost"))));
    cfg.push_str(&format!("fly={}\n", u8::from(has("builtin_ue_fly"))));
    cfg.push_str(&format!(
        "freeze_ai={}\n",
        u8::from(has("builtin_ue_freeze_ai"))
    ));
    if has("builtin_ue_speed") {
        cfg.push_str(&format!("speed={}\n", val_of("builtin_ue_speed", "2.0")));
    }
    if has("builtin_ue_jump") {
        cfg.push_str(&format!("jump={}\n", val_of("builtin_ue_jump", "2.0")));
    }
    if has("builtin_ue_slomo") {
        cfg.push_str(&format!("slomo={}\n", val_of("builtin_ue_slomo", "1.5")));
    }
    if has("builtin_ue_fov") {
        cfg.push_str(&format!("fov={}\n", val_of("builtin_ue_fov", "110.0")));
    }

    atomic_write(&mod_dir.join("live_cheats.cfg"), &cfg)
}

fn sync_unity_explorer_cfg(exe: &Path, enabled: &[String]) -> Result<()> {
    let Some(exe_dir) = exe.parent() else {
        return Ok(());
    };
    let bep_dir = exe_dir.join("BepInEx");
    if !bep_dir.is_dir() {
        return Ok(());
    }
    let cfg_dir = bep_dir.join("config");
    std::fs::create_dir_all(&cfg_dir)?;
    let autoshow = enabled.iter().any(|x| x == "builtin_unity_autoshow");
    let hide_str = if autoshow { "false" } else { "true" };
    let cfg_path = cfg_dir.join("com.sinai.unityexplorer.cfg");

    if let Ok(existing) = std::fs::read_to_string(&cfg_path) {
        let updated = existing
            .replace(
                "Hide_On_Startup = true",
                &format!("Hide_On_Startup = {hide_str}"),
            )
            .replace(
                "Hide_On_Startup = false",
                &format!("Hide_On_Startup = {hide_str}"),
            );
        atomic_write(&cfg_path, &updated)?;
    } else {
        let content = format!(
            "[UnityExplorer]\nUnityExplorer_Toggle = F7\nHide_On_Startup = {hide_str}\nStartup_Delay_Time = 1\n"
        );
        atomic_write(&cfg_path, &content)?;
    }
    Ok(())
}

// ============================================================================
// 3. Supergiant Lua Engine (Hades / Hades II — `Content/Scripts/`)
// ============================================================================

fn sync_supergiant_lua(
    exe: &Path,
    enabled: &[String],
    overrides: &HashMap<String, String>,
) -> Result<()> {
    let Some(scripts_dir) = find_supergiant_scripts_dir(exe) else {
        return Ok(());
    };
    let room_mgr = scripts_dir.join("RoomManager.lua");
    let backup = scripts_dir.join(".RoomManager.lua.cl_orig");
    let mod_lua = scripts_dir.join("CopyLauncherCheats.lua");
    let hook_line = "\nImport \"CopyLauncherCheats.lua\"\n";

    let any_hades = enabled.iter().any(|x| x.starts_with("builtin_hades_"));
    if !any_hades {
        if backup.is_file() {
            let orig = std::fs::read_to_string(&backup)?;
            atomic_write(&room_mgr, &orig)?;
            let _ = std::fs::remove_file(&backup);
        }
        let _ = std::fs::remove_file(&mod_lua);
        return Ok(());
    }

    let raw_room = std::fs::read_to_string(&room_mgr)?;
    if !raw_room.contains("CopyLauncherCheats.lua") {
        if !backup.is_file() {
            atomic_write(&backup, &raw_room)?;
        }
        let mut hooked = raw_room;
        hooked.push_str(hook_line);
        atomic_write(&room_mgr, &hooked)?;
    }

    let has = |id: &str| enabled.iter().any(|x| x == id);
    let int_of = |id: &str, def: i64| -> i64 {
        overrides
            .get(id)
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(def)
            .max(1)
    };

    let mut lua = String::from("-- Copy Launcher Open-Source Lua Cheats (Hades)\n");
    if has("builtin_hades_hp") {
        let hp = int_of("builtin_hades_hp", 500);
        lua.push_str(&format!(
            "if HeroData and HeroData.DefaultHero then HeroData.DefaultHero.MaxHealth = {hp} end\n"
        ));
    }
    if has("builtin_hades_god") {
        lua.push_str(
            "if HeroData and HeroData.DefaultHero then\n  \
               HeroData.DefaultHero.InvulnerableFrameDuration = 6.0\n  \
               HeroData.DefaultHero.InvulnerableFrameMinDamage = 1\n\
             end\n",
        );
    }
    if has("builtin_hades_dash") {
        lua.push_str(
            "if HeroData and HeroData.DefaultHero then\n  \
               HeroData.DefaultHero.DashManeuverTimeThreshold = 1.2\n  \
               HeroData.DefaultHero.PerfectDashHitDisableDuration = 1.0\n\
             end\n",
        );
    }
    if has("builtin_hades_money") {
        let money = int_of("builtin_hades_money", 5000);
        lua.push_str(&format!(
            "if OnAnyLoad then\n  \
               OnAnyLoad{{ function()\n    \
                 if CurrentRun and (CurrentRun.Money or 0) < {money} then CurrentRun.Money = {money} end\n  \
               end }}\n\
             end\n"
        ));
    }

    atomic_write(&mod_lua, &lua)
}

// ============================================================================
// 4. Godot Engine 3/4 (`override.cfg` + `copy_launcher_cheats.gd`)
// ============================================================================

fn sync_godot_override(
    exe: &Path,
    enabled: &[String],
    overrides: &HashMap<String, String>,
) -> Result<usize> {
    let Some(exe_dir) = exe.parent() else {
        return Ok(0);
    };
    let gd_path = exe_dir.join("copy_launcher_cheats.gd");
    let cfg_path = exe_dir.join("override.cfg");
    let backup_cfg = exe_dir.join(".override.cfg.cl_orig");

    let has_slomo = enabled.iter().any(|x| x == "builtin_godot_slomo");
    let has_pause = enabled.iter().any(|x| x == "builtin_godot_pause");

    if !has_slomo && !has_pause {
        let mut removed = 0usize;
        if gd_path.is_file() && std::fs::remove_file(&gd_path).is_ok() {
            removed += 1;
        }
        if backup_cfg.is_file() {
            let orig = std::fs::read_to_string(&backup_cfg)?;
            atomic_write(&cfg_path, &orig)?;
            let _ = std::fs::remove_file(&backup_cfg);
        } else if cfg_path.is_file()
            && std::fs::read_to_string(&cfg_path)
                .map(|s| s.contains("CopyLauncherCheats"))
                .unwrap_or(false)
            && std::fs::remove_file(&cfg_path).is_ok()
        {
            removed += 1;
        }
        return Ok(removed);
    }

    if cfg_path.is_file()
        && !backup_cfg.is_file()
        && let Ok(existing) = std::fs::read_to_string(&cfg_path)
        && !existing.contains("CopyLauncherCheats")
    {
        atomic_write(&backup_cfg, &existing)?;
    }

    let scale: f32 = if has_slomo {
        overrides
            .get("builtin_godot_slomo")
            .and_then(|s| s.replace(',', ".").parse::<f32>().ok())
            .unwrap_or(1.5)
            .clamp(0.1, 10.0)
    } else {
        1.0
    };

    // Script GDScript compatible Godot 3 & Godot 4 (`KEY_F8` = 4194339 en GD4 / 16777251 en GD3 via OS/Input)
    let gd_script = format!(
        "extends Node\n\
         func _ready():\n\
         \tpause_mode_setup()\n\
         \tEngine.time_scale = {scale:.2}\n\
         func pause_mode_setup():\n\
         \tif \"process_mode\" in self:\n\
         \t\tself.set(\"process_mode\", 3)\n\
         \telif \"pause_mode\" in self:\n\
         \t\tself.set(\"pause_mode\", 2)\n\
         func _unhandled_key_input(event):\n\
         \tif not event.pressed:\n\
         \t\treturn\n\
         \tvar lbl = event.as_text()\n\
         \tif {pause_cond} and lbl == \"F8\":\n\
         \t\tget_tree().paused = not get_tree().paused\n\
         \telif {slomo_cond} and lbl == \"F9\":\n\
         \t\tEngine.time_scale = 0.5\n\
         \telif {slomo_cond} and lbl == \"F10\":\n\
         \t\tEngine.time_scale = 1.0\n\
         \telif {slomo_cond} and lbl == \"F11\":\n\
         \t\tEngine.time_scale = {scale:.2}\n",
        pause_cond = if has_pause { "true" } else { "false" },
        slomo_cond = if has_slomo { "true" } else { "false" },
    );
    atomic_write(&gd_path, &gd_script)?;

    let mut cfg = if backup_cfg.is_file() {
        std::fs::read_to_string(&backup_cfg).unwrap_or_default()
    } else {
        String::new()
    };
    if !cfg.is_empty() && !cfg.ends_with('\n') {
        cfg.push('\n');
    }
    cfg.push_str(
        "; CopyLauncherCheats\n[autoload]\nCopyLauncherCheats=\"*res://copy_launcher_cheats.gd\"\n",
    );
    atomic_write(&cfg_path, &cfg)?;
    Ok(2)
}

// ============================================================================
// 5. Ren'Py Visual Novel Engine (`game/00_copy_launcher_cheats.rpy`)
// ============================================================================

fn sync_renpy_rpy(exe: &Path, unlocker_on: bool, enabled: &[String]) -> Result<usize> {
    let Some(game_dir) = find_renpy_game_dir(exe) else {
        return Ok(0);
    };
    let rpy = game_dir.join("00_copy_launcher_cheats.rpy");
    let rpyc = game_dir.join("00_copy_launcher_cheats.rpyc");

    let has_console = unlocker_on || enabled.iter().any(|x| x == "builtin_renpy_console");
    let has_skip = enabled.iter().any(|x| x == "builtin_renpy_fastskip");

    if !has_console && !has_skip {
        let mut removed = 0usize;
        if rpy.is_file() && std::fs::remove_file(&rpy).is_ok() {
            removed += 1;
        }
        if rpyc.is_file() && std::fs::remove_file(&rpyc).is_ok() {
            removed += 1;
        }
        return Ok(removed);
    }

    let mut content = String::from("# Copy Launcher Open-Source Ren'Py Cheats\ninit 999 python:\n");
    if has_console {
        content.push_str("    config.console = True\n    config.developer = True\n");
    }
    if has_skip {
        content.push_str(
            "    config.allow_skipping = True\n    config.fast_skipping = True\n    config.rollback_enabled = True\n",
        );
    }
    atomic_write(&rpy, &content)?;
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreal_unity_hades_godot_and_renpy_provide_builtin_cheats_and_revert_cleanly() {
        assert_eq!(builtin_entries_for_engine(GameEngine::Unreal).len(), 8);
        assert_eq!(builtin_entries_for_engine(GameEngine::UnityMono).len(), 2);
        assert_eq!(
            builtin_entries_for_engine(GameEngine::SupergiantLua).len(),
            4
        );
        assert_eq!(builtin_entries_for_engine(GameEngine::Godot).len(), 2);
        assert_eq!(builtin_entries_for_engine(GameEngine::RenPy).len(), 2);
        assert_eq!(builtin_entries_for_engine(GameEngine::Insomniac).len(), 2);
        assert_eq!(builtin_entries_for_engine(GameEngine::Snowdrop).len(), 1);

        let tmp = std::env::temp_dir().join(format!("cl_hades_lua_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let scripts = tmp.join("Content/Scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        let exe = tmp.join("x64Vk/Hades.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"MZ").unwrap();

        let orig_room = "Import \"Color.lua\"\n-- Original RoomManager\n";
        std::fs::write(scripts.join("RoomManager.lua"), orig_room).unwrap();
        std::fs::write(scripts.join("HeroData.lua"), "HeroData = {}").unwrap();

        let mut overrides = HashMap::new();
        overrides.insert("builtin_hades_hp".into(), "750".into());
        sync_supergiant_lua(&exe, &["builtin_hades_hp".into()], &overrides).unwrap();
        assert!(scripts.join("CopyLauncherCheats.lua").is_file());
        assert!(
            std::fs::read_to_string(scripts.join("CopyLauncherCheats.lua"))
                .unwrap()
                .contains("MaxHealth = 750")
        );

        sync_supergiant_lua(&exe, &[], &overrides).unwrap();
        assert!(!scripts.join("CopyLauncherCheats.lua").exists());
        assert_eq!(
            std::fs::read_to_string(scripts.join("RoomManager.lua")).unwrap(),
            orig_room
        );

        // Vérifie aussi Ren'Py
        let renpy_dir = tmp.join("RenPyGame");
        std::fs::create_dir_all(renpy_dir.join("renpy")).unwrap();
        std::fs::create_dir_all(renpy_dir.join("game")).unwrap();
        let renpy_exe = renpy_dir.join("VN.exe");
        std::fs::write(&renpy_exe, b"MZ").unwrap();
        sync_renpy_rpy(&renpy_exe, false, &["builtin_renpy_console".into()]).unwrap();
        assert!(renpy_dir.join("game/00_copy_launcher_cheats.rpy").is_file());
        sync_renpy_rpy(&renpy_exe, false, &[]).unwrap();
        assert!(!renpy_dir.join("game/00_copy_launcher_cheats.rpy").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
