// ============================================================================
// ui/list_row.rs — vue Liste éditoriale haute lisibilité (`☰ Liste`)
//   - Colonnes verticales strictes à toutes les résolutions (820px → 1920px+) :
//     1. Vignette HD `124×58` bord à bord (ou monogramme dégradé) cliquable (`on_info`)
//     2. Identité éditoriale : Titre fort cliquable, sous-titre `Année • Studio • Genres`
//        et pastilles harmonieuses (`★ Metacritic`, `🎮 Cheats`, `Steam`/source, options)
//     3. Colonne d'activité à largeur fixe (`⏱ Temps de jeu` + `Dernière session`)
//     4. Barre d'actions droite alignée au pixel (`★`, `🎮`, `▶ Lancer`/`■ Arrêter`, `⚙`)
// ============================================================================

use std::path::Path;

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, GestureClick, Image, Label, MenuButton, Orientation};

use super::actions::{UiCtx, build_game_actions, check_and_track_running};
use super::grid_card::{build_proton_dropdown, connect_options_popover};
use super::metadata_win;
use crate::config::{self, AppRoot, Game};
use crate::metadata::{self, GameMetadata};

const STATS_COL_W: i32 = 136;
const ACTION_ICON_SZ: i32 = 34;
const PRIMARY_BTN_W: i32 = 104;

/// Identifie proprement la bibliothèque d'origine d'un exécutable sans exposer son chemin brut.
pub fn detect_game_origin(exe: &Path, meta: Option<&GameMetadata>) -> &'static str {
    if crate::prefix::is_steam_game(exe) {
        return "Steam";
    }
    let lower = exe.to_string_lossy().to_ascii_lowercase();
    if lower.contains("steamapps") {
        "Steam"
    } else if lower.contains("heroic") || lower.contains(".hgl") {
        "Heroic"
    } else if lower.contains("gog games") || lower.contains("/gog/") {
        "GOG"
    } else if lower.contains("lutris") {
        "Lutris"
    } else if lower.contains("bottles") {
        "Bottles"
    } else if lower.contains("faugus") {
        "Faugus"
    } else if let Some(m) = meta
        && m.source.eq_ignore_ascii_case("GOG")
    {
        "GOG"
    } else {
        "Local"
    }
}

/// Construit les deux lignes (`primaire`, `secondaire`, `a_deja_joue`) de la colonne d'activité.
pub fn format_activity_column(game: &Game, is_running: bool) -> (String, String, bool) {
    let pt = config::format_playtime_fr(game.playtime_secs);
    if is_running {
        let top = match pt {
            Some(ref p) => format!("● {p}"),
            None => "● Session live".to_string(),
        };
        return (top, "En exécution".to_string(), true);
    }
    match (pt, game.last_played) {
        (Some(p), Some(lp)) => (p, config::format_last_played_fr(lp), true),
        (Some(p), None) => (p, "Session enregistrée".to_string(), true),
        (None, Some(lp)) if lp > 0 => (
            "< 1 min".to_string(),
            config::format_last_played_fr(lp),
            true,
        ),
        _ => (
            "Aucune session".to_string(),
            config::format_last_played_fr(0),
            false,
        ),
    }
}

/// Construit une infobulle riche regroupant synopsis, exécutable et préfixe isolé.
fn build_rich_tooltip(root: &AppRoot, game: &Game, meta: Option<&GameMetadata>) -> String {
    let mut lines = vec![game.name.clone()];
    if let Some(m) = meta {
        if let Some(ed) = metadata_win::editorial_subtitle(m) {
            lines.push(ed);
        }
        if !m.short_description.trim().is_empty() {
            lines.push(String::new());
            lines.push(m.short_description.trim().to_string());
        }
    }
    lines.push(String::new());
    lines.push(format!("Exécutable : {}", game.exe.display()));
    lines.push(format!(
        "Préfixe isolé : {}",
        root.game_prefix(&game.exe).display()
    ));
    lines.push("💡 Cliquer pour ouvrir la fiche détaillée & le stockage".to_string());
    lines.join("\n")
}

fn fallback_editorial_subtitle(game: &Game) -> String {
    let exe_name = game
        .exe
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Windows (.exe)".to_string());
    format!("{exe_name}  •  Préfixe Proton isolé")
}

fn make_fixed_primary_button(icon_name: &str, text: &str, css_class: &str) -> Button {
    let btn = Button::new();
    btn.set_size_request(PRIMARY_BTN_W, ACTION_ICON_SZ);
    btn.set_hexpand(false);
    btn.set_valign(Align::Center);
    btn.add_css_class(css_class);
    btn.set_cursor_from_name(Some("pointer"));

    let inner = GtkBox::new(Orientation::Horizontal, 6);
    inner.set_halign(Align::Center);
    inner.set_valign(Align::Center);
    let icon = Image::from_icon_name(icon_name);
    icon.set_pixel_size(14);
    let lbl = Label::new(Some(text));
    inner.append(&icon);
    inner.append(&lbl);
    btn.set_child(Some(&inner));
    btn
}

pub fn build_list_row(ctx: &UiCtx, game: &Game) -> GtkBox {
    let is_running = check_and_track_running(&ctx.root, game, &ctx.running);
    let actions = build_game_actions(ctx, game);

    let row = GtkBox::new(Orientation::Horizontal, 14);
    row.add_css_class("game-card");
    if is_running {
        row.add_css_class("game-card-running");
    } else if game.favorite {
        row.add_css_class("game-card-fav");
    }
    row.set_margin_top(2);
    row.set_margin_bottom(2);

    let cached_meta = metadata::load_cached(&ctx.root, &game.exe);
    if cached_meta.is_none() {
        let on_ref = actions.on_refresh.clone();
        metadata_win::ensure_game_metadata_async(ctx.root.clone(), game.clone(), move |res| {
            if res.is_ok() {
                (on_ref)();
            }
        });
    }

    let rich_tooltip = build_rich_tooltip(&ctx.root, game, cached_meta.as_ref());

    // ---------- 1. Colonne Vignette fixe 124×58 (cliquable -> Fiche Infos) ----------
    let cover = metadata_win::cover_widget(&ctx.root, game);
    cover.set_cursor_from_name(Some("pointer"));
    cover.set_tooltip_text(Some(&rich_tooltip));
    {
        let click = GestureClick::new();
        let on_info = actions.on_info.clone();
        click.connect_released(move |_, _, _, _| {
            (on_info)();
        });
        cover.add_controller(click);
    }

    // ---------- 2. Colonne Identité éditoriale & Pastilles (seule zone hexpand) ----------
    let vbox = GtkBox::new(Orientation::Vertical, 3);
    vbox.set_valign(Align::Center);
    vbox.set_hexpand(true);

    let title_row = GtkBox::new(Orientation::Horizontal, 8);
    title_row.set_hexpand(true);
    title_row.set_valign(Align::Center);

    let name = Label::new(Some(&game.name));
    name.set_xalign(0.0);
    name.set_hexpand(true);
    name.set_width_chars(8);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    name.add_css_class("game-title");
    name.add_css_class("list-title-clickable");
    name.set_cursor_from_name(Some("pointer"));
    name.set_tooltip_text(Some(&rich_tooltip));
    {
        let click = GestureClick::new();
        let on_info = actions.on_info.clone();
        click.connect_released(move |_, _, _, _| {
            (on_info)();
        });
        name.add_controller(click);
    }
    title_row.append(&name);
    vbox.append(&title_row);

    let subtitle_text = cached_meta
        .as_ref()
        .and_then(metadata_win::editorial_subtitle)
        .unwrap_or_else(|| fallback_editorial_subtitle(game));
    let sub_lbl = Label::new(Some(&subtitle_text));
    sub_lbl.set_xalign(0.0);
    sub_lbl.set_hexpand(true);
    sub_lbl.set_width_chars(8);
    sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    sub_lbl.add_css_class("list-game-subtitle");
    sub_lbl.set_tooltip_text(Some(&subtitle_text));
    vbox.append(&sub_lbl);

    // Pastilles sémantiques épurées (sans chemin disque brut)
    let cheat_sum = crate::cheats::summarize_game_cheats(&ctx.root, game);
    let pills_row = GtkBox::new(Orientation::Horizontal, 6);
    pills_row.set_valign(Align::Center);
    pills_row.set_margin_top(2);

    if is_running {
        let running_badge = Label::new(Some("● En cours"));
        running_badge.add_css_class("badge-running");
        pills_row.append(&running_badge);
    }

    if let Some(score) = cached_meta.as_ref().and_then(|m| m.metacritic) {
        let score_pill = Label::new(Some(&format!("★ {score}")));
        score_pill.add_css_class(if score >= 75 {
            "list-pill-score-gold"
        } else {
            "list-pill-score-mid"
        });
        score_pill.set_tooltip_text(Some(&format!("Score Metacritic : {score} / 100")));
        pills_row.append(&score_pill);
    }

    if cheat_sum.active_count > 0 {
        let plural = if cheat_sum.active_count > 1 { "s" } else { "" };
        let pill = Label::new(Some(&format!(
            "🎮 {} actif{}",
            cheat_sum.active_count, plural
        )));
        pill.add_css_class("list-meta-pill-cheats-active");
        pill.set_tooltip_text(Some(
            "Cheats open-source activés — modifiables avant ou pendant le jeu",
        ));
        pills_row.append(&pill);
    } else if cheat_sum.is_compatible() {
        let pill = Label::new(Some("🎮 Cheats dispo"));
        pill.add_css_class("list-meta-pill-cheats");
        pill.set_tooltip_text(Some(&format!(
            "Compatible cheats open-source ({})",
            cheat_sum.engine.label()
        )));
        pills_row.append(&pill);
    }

    let origin = detect_game_origin(&game.exe, cached_meta.as_ref());
    let origin_pill = Label::new(Some(origin));
    origin_pill.add_css_class("list-pill-source");
    origin_pill.set_tooltip_text(Some(&format!("Source : {origin}\n{}", game.exe.display())));
    pills_row.append(&origin_pill);

    let mut tech_flags: Vec<String> = Vec::new();
    let mut tech_tips: Vec<String> = Vec::new();
    if game.sync_steam {
        tech_flags.push("Sync".to_string());
        tech_tips.push("• Synchronisation sauvegardes Steam activée".to_string());
    }
    if game.use_umu {
        tech_flags.push("UMU".to_string());
        tech_tips.push("• Exécution via umu-run (Steam Linux Runtime)".to_string());
    }
    if game.use_mangohud {
        tech_flags.push("HUD".to_string());
        tech_tips.push("• Overlay MangoHud activé".to_string());
    }
    if game.use_gamemode {
        tech_flags.push("GameMode".to_string());
        tech_tips.push("• Feral GameMode activé".to_string());
    }
    if let Some(ref custom_p) = game.proton {
        let short_p = Path::new(custom_p)
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Proton".to_string());
        tech_flags.push(short_p);
        tech_tips.push(format!("• Proton dédié : {custom_p}"));
    }

    if !tech_flags.is_empty() {
        let joined = tech_flags.join(" • ");
        let pill = Label::new(Some(&joined));
        pill.add_css_class("list-meta-pill");
        if tech_flags.len() > 1 || game.proton.is_some() {
            pill.set_width_chars(4);
            pill.set_max_width_chars(24);
            pill.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        }
        pill.set_tooltip_text(Some(&tech_tips.join("\n")));
        pills_row.append(&pill);
    }

    vbox.append(&pills_row);

    // ---------- 3. Colonne Statistique dédiée à largeur fixe (136 px) ----------
    let (stat_top, stat_sub, has_activity) = format_activity_column(game, is_running);
    let stats_col = GtkBox::new(Orientation::Vertical, 2);
    stats_col.set_size_request(STATS_COL_W, -1);
    stats_col.set_hexpand(false);
    stats_col.set_valign(Align::Center);
    stats_col.add_css_class("list-stats-col");

    let stat_top_row = GtkBox::new(Orientation::Horizontal, 5);
    stat_top_row.set_halign(Align::Start);
    stat_top_row.set_valign(Align::Center);

    if has_activity && !is_running {
        let clock_icon = Image::from_icon_name("document-open-recent-symbolic");
        clock_icon.set_pixel_size(13);
        clock_icon.set_opacity(0.78);
        stat_top_row.append(&clock_icon);
    }

    let stat_top_lbl = Label::new(Some(&stat_top));
    stat_top_lbl.set_xalign(0.0);
    stat_top_lbl.set_max_width_chars(15);
    stat_top_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    stat_top_lbl.add_css_class(if is_running {
        "list-stat-running"
    } else if has_activity {
        "list-stat-primary"
    } else {
        "list-stat-empty"
    });
    stat_top_row.append(&stat_top_lbl);

    let stat_sub_lbl = Label::new(Some(&stat_sub));
    stat_sub_lbl.set_xalign(0.0);
    stat_sub_lbl.set_max_width_chars(16);
    stat_sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    stat_sub_lbl.add_css_class(if is_running {
        "list-stat-sub-running"
    } else if has_activity {
        "list-stat-sub"
    } else {
        "list-stat-sub-empty"
    });

    stats_col.set_tooltip_text(Some(&format!("Activité : {stat_top} ({stat_sub})")));
    stats_col.append(&stat_top_row);
    stats_col.append(&stat_sub_lbl);

    // ---------- 4. Barre d'actions droite strictement alignée d'une ligne à l'autre ----------
    let actions_bar = GtkBox::new(Orientation::Horizontal, 6);
    actions_bar.set_hexpand(false);
    actions_bar.set_valign(Align::Center);

    let fav_btn = Button::with_label(if game.favorite { "★" } else { "☆" });
    fav_btn.set_size_request(ACTION_ICON_SZ, ACTION_ICON_SZ);
    fav_btn.set_hexpand(false);
    fav_btn.set_valign(Align::Center);
    fav_btn.set_cursor_from_name(Some("pointer"));
    fav_btn.add_css_class("list-icon-btn");
    fav_btn.add_css_class("star-btn");
    if game.favorite {
        fav_btn.add_css_class("star-btn-active");
    }
    fav_btn.set_tooltip_text(Some(if game.favorite {
        "Retirer des favoris (★)"
    } else {
        "Épingler en favori (★)"
    }));
    fav_btn.connect_clicked({
        let on_fav = actions.on_toggle_fav.clone();
        move |_| (on_fav)()
    });

    let cheats_btn = Button::new();
    let cheats_icon = Image::from_icon_name("applications-games-symbolic");
    cheats_icon.set_pixel_size(16);
    cheats_btn.set_child(Some(&cheats_icon));
    cheats_btn.set_size_request(ACTION_ICON_SZ, ACTION_ICON_SZ);
    cheats_btn.set_hexpand(false);
    cheats_btn.set_valign(Align::Center);
    cheats_btn.set_cursor_from_name(Some("pointer"));
    cheats_btn.add_css_class("list-icon-btn");
    cheats_btn.add_css_class("list-cheats-btn");
    if cheat_sum.active_count > 0 {
        cheats_btn.add_css_class("list-cheats-btn-active");
    } else if cheat_sum.is_compatible() {
        cheats_btn.add_css_class("list-cheats-btn-ready");
    }
    cheats_btn.set_tooltip_text(Some(if is_running {
        "Activer ou modifier les cheats open-source en direct pendant la partie"
    } else {
        "Configurer les cheats & modificateurs open-source avant le lancement"
    }));

    let (proton_combo, selected_proton) = build_proton_dropdown(game);

    let launch_btn = make_fixed_primary_button(
        "media-playback-start-symbolic",
        "Lancer",
        "btn-launch-green",
    );
    launch_btn.set_tooltip_text(Some(&if cheat_sum.active_count > 0 {
        format!(
            "Lancer « {} » dans son préfixe isolé ({} cheat(s) actif(s))",
            game.name, cheat_sum.active_count
        )
    } else {
        format!("Lancer « {} » dans son préfixe isolé", game.name)
    }));
    launch_btn.set_visible(!is_running);

    let stop_btn =
        make_fixed_primary_button("media-playback-stop-symbolic", "Arrêter", "btn-stop-red");
    stop_btn.set_tooltip_text(Some("Arrêter le jeu et tous les processus de son préfixe"));
    stop_btn.set_visible(is_running);

    let options_btn = MenuButton::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text(
            "Options du jeu : Cheats open-source, Proton, UMU/MangoHud, Synchro, Logs, Retrait",
        )
        .build();
    options_btn.set_size_request(ACTION_ICON_SZ, ACTION_ICON_SZ);
    options_btn.set_hexpand(false);
    options_btn.set_valign(Align::Center);
    options_btn.add_css_class("list-opts-menubutton");

    let pop = connect_options_popover(game, &proton_combo, &actions);
    options_btn.set_popover(Some(&pop));

    launch_btn.connect_clicked({
        let get_p = selected_proton;
        let on_launch = actions.on_launch;
        move |_| (on_launch)(get_p())
    });

    stop_btn.connect_clicked({
        let on_stop = actions.on_stop;
        move |_| (on_stop)()
    });

    cheats_btn.connect_clicked({
        let on_cheats = actions.on_cheats;
        move |_| (on_cheats)()
    });

    actions_bar.append(&fav_btn);
    actions_bar.append(&cheats_btn);
    actions_bar.append(&launch_btn);
    actions_bar.append(&stop_btn);
    actions_bar.append(&options_btn);

    row.append(&cover);
    row.append(&vbox);
    row.append(&stats_col);
    row.append(&actions_bar);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_launcher_origin_without_exposing_raw_paths() {
        assert_eq!(
            detect_game_origin(
                Path::new("/home/u/.local/share/Steam/steamapps/common/Hades/Hades.exe"),
                None
            ),
            "Steam"
        );
        assert_eq!(
            detect_game_origin(
                Path::new("/home/u/Games/Heroic/Cyberpunk/bin/x64/cp.exe"),
                None
            ),
            "Heroic"
        );
        assert_eq!(
            detect_game_origin(Path::new("/opt/Jeux/MonJeuInde/Game.exe"), None),
            "Local"
        );
    }

    #[test]
    fn formats_fixed_activity_column_for_all_session_states() {
        let mut g = Game::with_name("Hades", "/games/Hades.exe");
        let (top0, sub0, active0) = format_activity_column(&g, false);
        assert_eq!(top0, "Aucune session");
        assert_eq!(sub0, "Jamais lancé");
        assert!(!active0);

        g.playtime_secs = 545;
        g.last_played = Some(1);
        let (top1, _sub1, active1) = format_activity_column(&g, false);
        assert_eq!(top1, "9 min");
        assert!(active1);

        let (top_run, sub_run, active_run) = format_activity_column(&g, true);
        assert_eq!(top_run, "● 9 min");
        assert_eq!(sub_run, "En exécution");
        assert!(active_run);
    }
}
