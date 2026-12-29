// ============================================================================
// ui/list_row.rs — ligne de jeu responsive en mode Liste détaillée
//   - Colonne centrale extensible (`hexpand`) regroupant titre, sous-titre FR
//     et barre compacte de badges + chemin d'exécutable : le titre dispose de
//     toute la largeur centrale sans être écrasé en `...` par les badges ;
//   - Colonne d'actions droite toujours 100 % visible sans débordement à 760 px ;
//   - Sélecteurs Proton & Trainer logés proprement dans le menu `⚙ Options`.
// ============================================================================

use std::path::Path;

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Label, MenuButton, Orientation};

use super::actions::{UiCtx, build_game_actions, check_and_track_running};
use super::grid_card::{build_proton_and_trainer_dropdowns, connect_options_popover};
use super::metadata_win;
use crate::config::{self, Game};
use crate::metadata;

pub fn build_list_row(ctx: &UiCtx, game: &Game) -> GtkBox {
    let is_running = check_and_track_running(&ctx.root, game, &ctx.running);
    let actions = build_game_actions(ctx, game);

    let row = GtkBox::new(Orientation::Horizontal, 10);
    row.add_css_class("game-card");
    if is_running {
        row.add_css_class("game-card-running");
    }
    row.set_margin_top(2);
    row.set_margin_bottom(2);

    let cover = metadata_win::cover_widget(&ctx.root, &game.exe);

    let fav_btn = Button::with_label(if game.favorite { "★" } else { "☆" });
    fav_btn.add_css_class("flat");
    fav_btn.add_css_class("star-btn");
    if game.favorite {
        fav_btn.add_css_class("star-btn-active");
    }
    fav_btn.set_valign(Align::Center);
    fav_btn.set_tooltip_text(Some(if game.favorite {
        "Retirer des favoris"
    } else {
        "Épingler en favori"
    }));
    fav_btn.connect_clicked({
        let on_fav = actions.on_toggle_fav.clone();
        move |_| (on_fav)()
    });

    // Colonne centrale extensible : titre complet + résumé studio/année + ligne badges & chemin
    let vbox = GtkBox::new(Orientation::Vertical, 3);
    vbox.set_valign(Align::Center);
    vbox.set_hexpand(true);

    let name = Label::new(Some(&game.name));
    name.set_xalign(0.0);
    name.set_hexpand(true);
    name.set_width_chars(14);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    name.add_css_class("game-title");

    let cached_meta = metadata::load_cached(&ctx.root, &game.exe);
    if let Some(ref meta) = cached_meta
        && !meta.short_description.is_empty()
    {
        name.set_tooltip_text(Some(&format!(
            "{}\n\n{}",
            game.name, meta.short_description
        )));
    } else {
        name.set_tooltip_text(Some(&game.name));
    }
    vbox.append(&name);

    if let Some(ref meta) = cached_meta {
        if let Some(sub) = metadata_win::subtitle_summary(meta) {
            let sub_lbl = Label::new(Some(&sub));
            sub_lbl.set_xalign(0.0);
            sub_lbl.set_hexpand(true);
            sub_lbl.set_width_chars(12);
            sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            sub_lbl.add_css_class("dim-label");
            sub_lbl.set_tooltip_text(Some(&sub));
            vbox.append(&sub_lbl);
        }
    } else {
        let on_ref = actions.on_refresh.clone();
        metadata_win::ensure_game_metadata_async(ctx.root.clone(), game.clone(), move |res| {
            if res.is_ok() {
                (on_ref)();
            }
        });
    }

    // Ligne inférieure compacte : badges d'état + chemin de l'exécutable tronqué au milieu
    let trainers = crate::trainer::list_trainers(&ctx.root, &game.exe);
    let bottom_meta = GtkBox::new(Orientation::Horizontal, 5);
    bottom_meta.set_hexpand(true);
    bottom_meta.set_valign(Align::Center);

    if is_running {
        let running_badge = Label::new(Some("● En cours"));
        running_badge.add_css_class("badge-running");
        bottom_meta.append(&running_badge);
    }

    if !trainers.is_empty() {
        let tr_txt = if trainers.len() >= 2 {
            format!("🎯 {} FLiNG", trainers.len())
        } else {
            "🎯 FLiNG".to_string()
        };
        let pill = Label::new(Some(&tr_txt));
        pill.add_css_class("list-meta-pill-fling");
        pill.set_tooltip_text(Some(
            "Trainer FLiNG prêt — lancé automatiquement avec « ▶ Lancer »",
        ));
        bottom_meta.append(&pill);
    }

    if let Some(pt) = config::format_playtime_fr(game.playtime_secs) {
        let pill = Label::new(Some(&format!("⏱ {pt}")));
        pill.add_css_class("list-meta-pill");
        bottom_meta.append(&pill);
    }

    if game.use_umu {
        let pill = Label::new(Some("UMU"));
        pill.add_css_class("list-meta-pill");
        pill.set_tooltip_text(Some("Exécution via umu-run (Steam Linux Runtime)"));
        bottom_meta.append(&pill);
    }

    if game.use_mangohud {
        let pill = Label::new(Some("HUD"));
        pill.add_css_class("list-meta-pill");
        pill.set_tooltip_text(Some("Overlay MangoHud activé"));
        bottom_meta.append(&pill);
    }

    if let Some(ref custom_p) = game.proton {
        let short_p = Path::new(custom_p)
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Proton".to_string());
        let pill = Label::new(Some(&short_p));
        pill.add_css_class("list-meta-pill");
        pill.set_max_width_chars(12);
        pill.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        pill.set_tooltip_text(Some(custom_p));
        bottom_meta.append(&pill);
    }

    let exe_str = game.exe.display().to_string();
    let path_lbl = Label::new(Some(&exe_str));
    path_lbl.set_xalign(0.0);
    path_lbl.set_hexpand(true);
    path_lbl.set_width_chars(8);
    path_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    path_lbl.add_css_class("dim-label");
    path_lbl.set_tooltip_text(Some(&exe_str));
    bottom_meta.append(&path_lbl);

    vbox.append(&bottom_meta);

    let (proton_combo, trainer_combo, selected_proton) =
        build_proton_and_trainer_dropdowns(&ctx.root, game, &trainers);

    // Colonne d'actions droite compacte : 100 % visible même à 760 px de large
    let launch_btn = Button::with_label("▶ Lancer");
    launch_btn.add_css_class("btn-launch-green");
    launch_btn.set_valign(Align::Center);
    launch_btn.set_tooltip_text(Some(if !trainers.is_empty() {
        "Lancer le jeu avec son trainer FLiNG sélectionné"
    } else {
        "Lancer le jeu dans son préfixe isolé"
    }));
    launch_btn.set_visible(!is_running);

    let impulse_btn = Button::with_label("I");
    impulse_btn.add_css_class("btn-impulse-blue");
    impulse_btn.set_valign(Align::Center);
    impulse_btn.set_tooltip_text(Some(
        "Lancer ce jeu avec Impulse (trainers Wand/WeMod) dans son préfixe Proton dédié",
    ));
    impulse_btn.set_visible(!is_running);

    let stop_btn = Button::with_label("■ Arrêter");
    stop_btn.add_css_class("btn-stop-red");
    stop_btn.set_valign(Align::Center);
    stop_btn.set_tooltip_text(Some("Arrêter le jeu et tous les processus de son préfixe"));
    stop_btn.set_visible(is_running);

    let options_btn = MenuButton::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text(
            "Options du jeu : Proton, Trainers FLiNG, UMU/MangoHud, Synchro, Logs, Retrait",
        )
        .build();
    options_btn.set_valign(Align::Center);

    let pop = connect_options_popover(game, &proton_combo, trainer_combo.as_ref(), &actions);
    options_btn.set_popover(Some(&pop));

    launch_btn.connect_clicked({
        let get_p = selected_proton.clone();
        let tc = trainer_combo;
        let trs = trainers;
        let on_launch = actions.on_launch;
        move |_| {
            let sel_tr = tc
                .as_ref()
                .and_then(|c| trs.get(c.selected() as usize).cloned());
            (on_launch)(get_p(), sel_tr);
        }
    });

    impulse_btn.connect_clicked({
        let get_p = selected_proton;
        let on_impulse = actions.on_launch_impulse;
        move |btn| (on_impulse)(get_p(), btn)
    });

    stop_btn.connect_clicked({
        let on_stop = actions.on_stop;
        move |_| (on_stop)()
    });

    row.append(&cover);
    row.append(&fav_btn);
    row.append(&vbox);
    row.append(&launch_btn);
    row.append(&impulse_btn);
    row.append(&stop_btn);
    row.append(&options_btn);
    row
}
