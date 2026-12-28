// ============================================================================
// ui/grid_card.rs — mode Grille (« Poster Gallery » 2:3) de Copy Launcher
//   - Textures GDK mises en cache + fond flouté ambiant pour les bannières 16:9
//   - Pastille flottante `🎮 Cheats dispo` / `🎮 N actif(s)` sur les jeux compatibles
//   - Bouton rapide `🎮` + menu d'options `▾` actifs avant comme pendant le jeu
// ============================================================================

use std::path::PathBuf;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, ContentFit, DropDown, GestureClick, Image, Label, MenuButton,
    Orientation, Overflow, Overlay, Picture, Popover, Separator,
};

use super::actions::GameActions;
use super::metadata_win;
use super::tex_cache::{cached_proton_list, load_poster_2x3_texture};
use crate::config::{self, AppRoot, Game, GridScale};
use crate::metadata::{self, GameMetadata};

pub(crate) fn monogram_initials(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('G');
        let b = words[1].chars().next().unwrap_or('M');
        format!("{a}{b}").to_uppercase()
    } else {
        title
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect::<String>()
            .to_uppercase()
    }
}

pub(crate) fn monogram_gradient_class(title: &str) -> &'static str {
    const CLASSES: [&str; 6] = [
        "monogram-grad-0",
        "monogram-grad-1",
        "monogram-grad-2",
        "monogram-grad-3",
        "monogram-grad-4",
        "monogram-grad-5",
    ];
    let hash: usize = title.bytes().fold(5381usize, |acc, b| {
        acc.wrapping_mul(33).wrapping_add(b as usize)
    });
    CLASSES[hash % CLASSES.len()]
}

/// Sous-titre concis plaçant l'année (ou le temps de jeu) EN TÊTE pour ne jamais
/// être coupé en mode Compact (`140 px`).
pub fn short_card_subtitle(meta: Option<&GameMetadata>, game: &Game) -> String {
    let pt_opt = config::format_playtime_fr(game.playtime_secs);
    if let Some(m) = meta {
        let studio = m
            .developers
            .first()
            .or_else(|| m.publishers.first())
            .map(String::as_str)
            .unwrap_or("");
        let year = m
            .release_date
            .split(|c: char| !c.is_ascii_digit())
            .find(|t| t.len() == 4 && (t.starts_with("19") || t.starts_with("20")));
        match (year, pt_opt.as_deref(), !studio.is_empty()) {
            (Some(y), Some(pt), _) => return format!("{y} • ⏱ {pt}"),
            (Some(y), None, true) => return format!("{y} • {studio}"),
            (None, Some(pt), true) => return format!("⏱ {pt} • {studio}"),
            (Some(y), None, false) => return y.to_string(),
            (None, None, true) => return studio.to_string(),
            _ => {}
        }
        if let Some(genre) = m.genres.first() {
            return genre.clone();
        }
    }
    if let Some(pt) = pt_opt {
        return format!("⏱ {pt}");
    }
    game.exe
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Windows (.exe)".to_string())
}

fn build_poster_visual(root: &AppRoot, game: &Game, scale: GridScale) -> GtkBox {
    let w = scale.poster_width();
    let h = scale.poster_height();

    let box_frame = GtkBox::new(Orientation::Vertical, 0);
    box_frame.set_size_request(w, h);
    box_frame.set_halign(Align::Start);
    box_frame.set_valign(Align::Start);
    box_frame.set_hexpand(false);
    box_frame.set_vexpand(false);
    box_frame.set_overflow(Overflow::Hidden);
    box_frame.add_css_class("grid-poster-wrap");
    box_frame.set_cursor_from_name(Some("pointer"));

    let _ = metadata::seed_covers_from_local_steam_cache(root, &game.exe);

    let poster = metadata::poster_path(root, &game.exe);
    let header = metadata::cover_path(root, &game.exe);
    let chosen = if poster.is_file() {
        Some(poster)
    } else if header.is_file() {
        Some(header)
    } else {
        None
    };

    if let Some(img_path) = chosen
        && let Some(tex) = load_poster_2x3_texture(&img_path, w, h)
    {
        let pic = Picture::for_paintable(&tex);
        pic.set_can_shrink(false);
        pic.set_content_fit(ContentFit::Contain);
        pic.set_halign(Align::Center);
        pic.set_valign(Align::Center);
        pic.set_vexpand(true);
        box_frame.append(&pic);
        return box_frame;
    }

    let mono = GtkBox::new(Orientation::Vertical, 8);
    mono.set_size_request(w, h);
    mono.set_valign(Align::Fill);
    mono.set_halign(Align::Fill);
    mono.add_css_class(monogram_gradient_class(&game.name));

    let center = GtkBox::new(Orientation::Vertical, 5);
    center.set_valign(Align::Center);
    center.set_halign(Align::Center);
    center.set_vexpand(true);
    center.set_margin_start(10);
    center.set_margin_end(10);

    let wm_icon = Image::from_icon_name("applications-games-symbolic");
    wm_icon.set_pixel_size(24);
    wm_icon.set_opacity(0.55);

    let initials = Label::new(Some(&monogram_initials(&game.name)));
    initials.add_css_class("monogram-letters");

    let cap = Label::new(Some(&game.name));
    cap.set_wrap(true);
    cap.set_justify(gtk4::Justification::Center);
    cap.set_width_chars(1);
    cap.set_max_width_chars(14);
    cap.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    cap.set_lines(2);
    cap.add_css_class("monogram-caption");

    center.append(&wm_icon);
    center.append(&initials);
    center.append(&cap);
    mono.append(&center);
    box_frame.append(&mono);
    box_frame
}

pub fn build_grid_card(
    game: &Game,
    root: &AppRoot,
    scale: GridScale,
    is_running: bool,
    actions: GameActions,
) -> GtkBox {
    let card_w = scale.poster_width();

    let card = GtkBox::new(Orientation::Vertical, 0);
    card.set_size_request(card_w, -1);
    card.set_halign(Align::Start);
    card.set_valign(Align::Start);
    card.set_hexpand(false);
    card.set_vexpand(false);
    card.set_overflow(Overflow::Hidden);
    card.add_css_class("grid-card");
    if is_running {
        card.add_css_class("grid-card-running");
    }

    let cached_meta = metadata::load_cached(root, &game.exe);
    if cached_meta.is_none() {
        let on_ref = actions.on_refresh.clone();
        metadata_win::ensure_game_metadata_async(root.clone(), game.clone(), move |res| {
            if res.is_ok() {
                (on_ref)();
            }
        });
    } else if !metadata::poster_path(root, &game.exe).is_file() {
        let on_ref = actions.on_refresh.clone();
        metadata_win::ensure_game_poster_async(root.clone(), game.clone(), move || {
            (on_ref)();
        });
    }

    let cheat_sum = crate::cheats::summarize_game_cheats(root, game);

    // ---------- Affiche 2:3 + badges flottants haute lisibilité ----------
    let overlay = Overlay::new();
    overlay.set_size_request(card_w, scale.poster_height());
    overlay.set_halign(Align::Start);

    let poster_frame = build_poster_visual(root, game, scale);
    let tooltip = match cached_meta.as_ref() {
        Some(m) if !m.short_description.is_empty() => format!(
            "{}\n\n{}\n\n💡 Cliquer sur la jaquette pour ouvrir la fiche détaillée",
            game.name, m.short_description
        ),
        _ => format!(
            "{}\n{}\n\n💡 Cliquer sur la jaquette pour ouvrir la fiche détaillée",
            game.name,
            game.exe.display()
        ),
    };
    poster_frame.set_tooltip_text(Some(&tooltip));

    let click = GestureClick::new();
    let on_info_click = actions.on_info.clone();
    click.connect_released(move |_, _, _, _| {
        (on_info_click)();
    });
    poster_frame.add_controller(click);
    overlay.set_child(Some(&poster_frame));

    if is_running {
        let run_pill = Label::new(Some("● ACTIF"));
        run_pill.add_css_class("poster-badge-running");
        run_pill.set_halign(Align::Start);
        run_pill.set_valign(Align::Start);
        run_pill.set_margin_start(7);
        run_pill.set_margin_top(7);
        run_pill.set_can_target(false);
        overlay.add_overlay(&run_pill);
    } else if game.favorite {
        let fav_pill = Label::new(Some("★"));
        fav_pill.add_css_class("poster-badge-fav");
        fav_pill.set_halign(Align::Start);
        fav_pill.set_valign(Align::Start);
        fav_pill.set_margin_start(7);
        fav_pill.set_margin_top(7);
        fav_pill.set_can_target(false);
        overlay.add_overlay(&fav_pill);
    }

    if let Some(score) = cached_meta.as_ref().and_then(|m| m.metacritic) {
        let sc_pill = Label::new(Some(&format!("★ {score}")));
        sc_pill.add_css_class(if score >= 75 {
            "poster-badge-score-gold"
        } else {
            "poster-badge-score-mid"
        });
        sc_pill.set_halign(Align::End);
        sc_pill.set_valign(Align::Start);
        sc_pill.set_margin_end(7);
        sc_pill.set_margin_top(7);
        sc_pill.set_can_target(false);
        overlay.add_overlay(&sc_pill);
    }

    if cheat_sum.active_count > 0 {
        let ch_pill = Label::new(Some(&format!("🎮 {} actif", cheat_sum.active_count)));
        ch_pill.add_css_class("poster-badge-cheats-active");
        ch_pill.set_halign(Align::Start);
        ch_pill.set_valign(Align::End);
        ch_pill.set_margin_start(7);
        ch_pill.set_margin_bottom(7);
        ch_pill.set_can_target(false);
        overlay.add_overlay(&ch_pill);
    } else if cheat_sum.is_compatible() {
        let ch_pill = Label::new(Some("🎮 Cheats dispo"));
        ch_pill.add_css_class("poster-badge-cheats");
        ch_pill.set_halign(Align::Start);
        ch_pill.set_valign(Align::End);
        ch_pill.set_margin_start(7);
        ch_pill.set_margin_bottom(7);
        ch_pill.set_can_target(false);
        overlay.add_overlay(&ch_pill);
    }

    card.append(&overlay);

    // ---------- Pied de carte strictement borné à card_w ----------
    let footer = GtkBox::new(Orientation::Vertical, 6);
    footer.set_margin_start(8);
    footer.set_margin_end(8);
    footer.set_margin_top(7);
    footer.set_margin_bottom(8);

    let text_box = GtkBox::new(Orientation::Vertical, 1);
    let title_lbl = Label::new(Some(&game.name));
    title_lbl.set_xalign(0.0);
    title_lbl.set_hexpand(true);
    title_lbl.set_width_chars(1);
    title_lbl.set_max_width_chars(1);
    title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title_lbl.add_css_class("grid-card-title");
    title_lbl.set_tooltip_text(Some(&game.name));

    let sub_str = short_card_subtitle(cached_meta.as_ref(), game);
    let sub_lbl = Label::new(Some(&sub_str));
    sub_lbl.set_xalign(0.0);
    sub_lbl.set_hexpand(true);
    sub_lbl.set_width_chars(1);
    sub_lbl.set_max_width_chars(1);
    sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    sub_lbl.add_css_class("grid-card-sub");
    sub_lbl.set_tooltip_text(Some(&sub_str));

    text_box.append(&title_lbl);
    text_box.append(&sub_lbl);
    footer.append(&text_box);

    let (proton_combo, selected_proton) = build_proton_dropdown(game);

    // Barre d'actions : [ ▶ vert (ou ■ rouge) ] + [ 🎮 Cheats ] + [ ▾ Options ]
    let btn_row = GtkBox::new(Orientation::Horizontal, 5);

    let play_btn = Button::new();
    let play_icon = Image::from_icon_name("media-playback-start-symbolic");
    play_icon.set_pixel_size(15);
    play_btn.set_child(Some(&play_icon));
    play_btn.set_hexpand(true);
    play_btn.add_css_class("grid-btn-play-green");
    play_btn.set_cursor_from_name(Some("pointer"));
    play_btn.set_tooltip_text(Some(&if cheat_sum.active_count > 0 {
        format!(
            "Lancer « {} » ({} cheat(s) open-source pré-activé(s))",
            game.name, cheat_sum.active_count
        )
    } else {
        format!("Lancer « {} »", game.name)
    }));
    play_btn.set_visible(!is_running);

    let stop_btn = Button::new();
    let stop_icon = Image::from_icon_name("media-playback-stop-symbolic");
    stop_icon.set_pixel_size(15);
    stop_btn.set_child(Some(&stop_icon));
    stop_btn.set_hexpand(true);
    stop_btn.add_css_class("grid-btn-stop-red");
    stop_btn.set_cursor_from_name(Some("pointer"));
    stop_btn.set_tooltip_text(Some(&format!("Arrêter « {} »", game.name)));
    stop_btn.set_visible(is_running);

    let cheats_btn = Button::with_label("🎮");
    cheats_btn.add_css_class("grid-btn-cheats");
    if cheat_sum.active_count > 0 {
        cheats_btn.add_css_class("grid-btn-cheats-active");
    }
    cheats_btn.set_cursor_from_name(Some("pointer"));
    cheats_btn.set_tooltip_text(Some(if is_running {
        "Activer ou modifier les cheats open-source en direct pendant la partie"
    } else {
        "Configurer les cheats & modificateurs open-source avant le lancement"
    }));

    let opts_btn = MenuButton::builder()
        .icon_name("pan-down-symbolic")
        .tooltip_text("Options du jeu, Cheats open-source, Proton, Favori & Dossiers")
        .build();
    opts_btn.add_css_class("grid-btn-chevron");

    let pop = connect_options_popover(game, &proton_combo, &actions);
    opts_btn.set_popover(Some(&pop));

    play_btn.connect_clicked({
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

    for w in [&play_btn, &stop_btn, &cheats_btn] {
        w.set_valign(Align::Fill);
    }
    opts_btn.set_valign(Align::Fill);

    btn_row.append(&play_btn);
    btn_row.append(&stop_btn);
    btn_row.append(&cheats_btn);
    btn_row.append(&opts_btn);
    footer.append(&btn_row);

    card.append(&footer);
    card
}

pub fn build_proton_dropdown(
    game: &Game,
) -> (DropDown, impl Fn() -> Option<PathBuf> + Clone + 'static) {
    let proton_paths = cached_proton_list();
    let mut proton_labels: Vec<String> = vec!["Proton : auto".to_string()];
    for p in proton_paths.iter() {
        let label = match p.parent().and_then(|d| d.file_name()) {
            Some(n) if n != "bin" => n.to_string_lossy().into_owned(),
            _ => p.to_string_lossy().into_owned(),
        };
        proton_labels.push(label);
    }
    let proton_refs: Vec<&str> = proton_labels.iter().map(String::as_str).collect();
    let proton_combo = DropDown::from_strings(&proton_refs);
    let initial_p = game
        .proton
        .as_deref()
        .and_then(|sel| proton_paths.iter().position(|p| p.to_str() == Some(sel)))
        .map(|pos| pos as u32 + 1);
    proton_combo.set_selected(initial_p.unwrap_or(0));

    let pp = proton_paths;
    let pc = proton_combo.clone();
    let selected_proton = move || -> Option<PathBuf> {
        let i = pc.selected();
        if i == 0 {
            None
        } else {
            pp.get(i as usize - 1).cloned()
        }
    };

    (proton_combo, selected_proton)
}

pub fn connect_options_popover(
    game: &Game,
    proton_combo: &DropDown,
    actions: &GameActions,
) -> Popover {
    let pop = Popover::new();
    let pop_box = GtkBox::new(Orientation::Vertical, 5);
    pop_box.set_margin_start(8);
    pop_box.set_margin_end(8);
    pop_box.set_margin_top(8);
    pop_box.set_margin_bottom(8);

    let p_cap = Label::new(Some("Version Proton"));
    p_cap.set_xalign(0.0);
    p_cap.add_css_class("field-caption");
    pop_box.append(&p_cap);
    pop_box.append(proton_combo);

    pop_box.append(&Separator::new(Orientation::Horizontal));

    let cheats_item = Button::with_label("🎮 Cheats & Modificateurs…");
    cheats_item.add_css_class("suggested-action");

    let fav_label = if game.favorite {
        "★ Retirer des favoris"
    } else {
        "☆ Épingler en favori"
    };
    let fav_item = Button::with_label(fav_label);
    let info_item = Button::with_label("ℹ Fiche & Stockage");
    let lopts_item = Button::with_label("🎛 Options & Environnement");
    let edit_item = Button::with_label("✏ Modifier le jeu");
    let dir_item = Button::with_label("📂 Ouvrir le dossier du jeu");
    let pfx_item = Button::with_label("📁 Ouvrir le préfixe Proton");
    let sync_item = Button::with_label("🔄 Synchro sauvegardes Steam");
    let log_item = Button::with_label("📜 Journal de lancement");
    let rm_item = Button::with_label("🗑 Retirer le jeu…");
    rm_item.add_css_class("destructive-action");

    for item in [
        &cheats_item,
        &fav_item,
        &info_item,
        &lopts_item,
        &edit_item,
        &dir_item,
        &pfx_item,
        &sync_item,
        &log_item,
        &rm_item,
    ] {
        item.set_halign(Align::Fill);
        let p_close = pop.clone();
        item.connect_clicked(move |_| p_close.popdown());
        pop_box.append(item);
    }

    cheats_item.connect_clicked({
        let cb = actions.on_cheats.clone();
        move |_| (cb)()
    });
    fav_item.connect_clicked({
        let cb = actions.on_toggle_fav.clone();
        move |_| (cb)()
    });
    info_item.connect_clicked({
        let cb = actions.on_info.clone();
        move |_| (cb)()
    });
    lopts_item.connect_clicked({
        let cb = actions.on_launch_opts.clone();
        move |_| (cb)()
    });
    edit_item.connect_clicked({
        let cb = actions.on_edit.clone();
        move |_| (cb)()
    });
    dir_item.connect_clicked({
        let cb = actions.on_open_game_dir.clone();
        move |_| (cb)()
    });
    pfx_item.connect_clicked({
        let cb = actions.on_open_prefix_dir.clone();
        move |_| (cb)()
    });
    sync_item.connect_clicked({
        let cb = actions.on_sync.clone();
        move |_| (cb)()
    });
    log_item.connect_clicked({
        let cb = actions.on_log.clone();
        move |_| (cb)()
    });
    rm_item.connect_clicked({
        let cb = actions.on_remove.clone();
        move |_| (cb)()
    });

    pop.set_child(Some(&pop_box));
    pop
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_card_subtitle_prioritizes_year_and_playtime_for_compact_cards() {
        let meta = GameMetadata {
            source: "Steam".into(),
            developers: vec!["Sandfall Interactive".into()],
            release_date: "24 avr. 2025".into(),
            ..Default::default()
        };
        let mut g = Game::with_name("Clair Obscur", "/games/Expedition33.exe");
        assert_eq!(
            short_card_subtitle(Some(&meta), &g),
            "2025 • Sandfall Interactive"
        );
        g.playtime_secs = 3600 * 12 + 30 * 60;
        assert_eq!(short_card_subtitle(Some(&meta), &g), "2025 • ⏱ 12 h 30");
        assert_eq!(short_card_subtitle(None, &g), "⏱ 12 h 30");
    }

    #[test]
    fn monogram_initials_handle_unicode_safely() {
        assert_eq!(monogram_initials("Clair Obscur: Expedition 33"), "CO");
        assert_eq!(monogram_initials("Hades"), "HA");
        assert_eq!(monogram_initials("Édition Spéciale"), "ÉS");
        assert!(monogram_gradient_class("Hades").starts_with("monogram-grad-"));
    }
}
