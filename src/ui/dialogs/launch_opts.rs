// ============================================================================
// ui/dialogs/launch_opts.rs — options de lancement & environnement Gaming Linux
//   (arguments CLI, UMU-Launcher, MangoHud, Feral GameMode et variables CLE=VAL).
// ============================================================================

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, Entry, Label, Orientation, Separator, Window,
};

use crate::config::Game;
use crate::ui::actions::UiCtx;

pub fn open_launch_options_window(ctx: &UiCtx, game: &Game) {
    let win = Window::new();
    win.set_title(Some(&format!("Options & Environnement — {}", game.name)));
    win.set_default_size(600, -1);
    win.set_modal(true);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some(&format!(
        "Arguments de ligne de commande pour « {} » :",
        game.name
    )));
    head.set_wrap(true);
    head.set_xalign(0.0);
    head.add_css_class("heading");
    content.append(&head);

    let args_entry = Entry::new();
    args_entry.set_placeholder_text(Some("-windowed -nosplash -skipintro"));
    args_entry.set_text(&game.launch_options);
    args_entry.set_hexpand(true);
    content.append(&args_entry);

    let args_hint = Label::new(Some(
        "Exemples : « -windowed », « -skipintro », « -dx12 ». Pris en compte par l'interface et le CLI.",
    ));
    args_hint.set_wrap(true);
    args_hint.set_xalign(0.0);
    args_hint.add_css_class("dim-label");
    content.append(&args_hint);

    content.append(&Separator::new(Orientation::Horizontal));

    let cheats_sum = crate::cheats::summarize_game_cheats(&ctx.root, game);
    let cheats_row = GtkBox::new(Orientation::Horizontal, 10);
    cheats_row.add_css_class("deps-card");
    let cheats_txt = GtkBox::new(Orientation::Vertical, 2);
    cheats_txt.set_hexpand(true);
    let ch_head = Label::new(Some("🎮 Cheats & Modificateurs Open-Source"));
    ch_head.set_xalign(0.0);
    ch_head.add_css_class("heading");
    let ch_sub = Label::new(Some(&if let Some(ac) = cheats_sum.anticheat {
        format!("Anti-cheat détecté ({ac}) — modificateurs désactivés par sécurité")
    } else if cheats_sum.active_count > 0 {
        format!(
            "{} cheat(s) actif(s) • Moteur : {} (modifiable avant ou pendant le jeu)",
            cheats_sum.active_count,
            cheats_sum.engine.label()
        )
    } else {
        format!(
            "Moteur : {} • Tables .CT/.json, débloqueur moteur & scanner mémoire temps réel",
            cheats_sum.engine.label()
        )
    }));
    ch_sub.set_xalign(0.0);
    ch_sub.set_wrap(true);
    ch_sub.add_css_class("dim-label");
    cheats_txt.append(&ch_head);
    cheats_txt.append(&ch_sub);

    let open_ch_btn = Button::with_label("🎮 Configurer les cheats…");
    open_ch_btn.set_valign(Align::Center);
    open_ch_btn.connect_clicked({
        let c = ctx.clone();
        let g = game.clone();
        move |_| {
            let _ = super::open_cheats_window(&c, &g);
        }
    });
    cheats_row.append(&cheats_txt);
    cheats_row.append(&open_ch_btn);
    content.append(&cheats_row);

    content.append(&Separator::new(Orientation::Horizontal));

    let rt_head = Label::new(Some("Intégrations Gaming Linux (par jeu) :"));
    rt_head.set_xalign(0.0);
    rt_head.add_css_class("heading");
    content.append(&rt_head);

    let have_umu = crate::prefix::find_umu_run().is_some();
    let umu_chk = CheckButton::with_label(if have_umu {
        "Exécuter via UMU-Launcher (umu-run — Steam Linux Runtime + protonfixes)"
    } else {
        "Exécuter via UMU-Launcher (umu-run non détecté sur le système)"
    });
    umu_chk.set_active(game.use_umu);
    umu_chk.set_sensitive(have_umu || game.use_umu);
    content.append(&umu_chk);

    let have_mh = crate::deps::have("mangohud");
    let mh_chk = CheckButton::with_label(if have_mh {
        "Activer l'overlay MangoHud (FPS, frametime, températures — MANGOHUD=1)"
    } else {
        "Activer MangoHud (MANGOHUD=1 — binaire mangohud non détecté dans PATH)"
    });
    mh_chk.set_active(game.use_mangohud);
    content.append(&mh_chk);

    let have_gm = crate::deps::have("gamemoderun");
    let gm_chk = CheckButton::with_label(if have_gm {
        "Activer Feral GameMode (gamemoderun — gouverneur CPU performance)"
    } else {
        "Activer Feral GameMode (gamemoderun non détecté sur le système)"
    });
    gm_chk.set_active(game.use_gamemode);
    gm_chk.set_sensitive(have_gm || game.use_gamemode);
    content.append(&gm_chk);

    content.append(&Separator::new(Orientation::Horizontal));

    let env_head = Label::new(Some(
        "Variables d'environnement personnalisées (CLE=VALEUR) :",
    ));
    env_head.set_xalign(0.0);
    env_head.add_css_class("heading");
    content.append(&env_head);

    let env_entry = Entry::new();
    env_entry.set_placeholder_text(Some("PROTON_ENABLE_WAYLAND=1 PROTON_USE_NTSYNC=1"));
    env_entry.set_text(&game.env_vars);
    env_entry.set_hexpand(true);
    content.append(&env_entry);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(Align::End);
    hbar.set_margin_top(6);
    let close_btn = Button::with_label("Annuler");
    let save_btn = Button::with_label("💾 Enregistrer");
    save_btn.add_css_class("suggested-action");

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    save_btn.connect_clicked({
        let c = ctx.clone();
        let exe = game.exe.clone();
        let w = win.clone();
        move |_| {
            let opts = args_entry.text().trim().to_string();
            let env_s = env_entry.text().trim().to_string();
            let u_umu = umu_chk.is_active();
            let u_mh = mh_chk.is_active();
            let u_gm = gm_chk.is_active();
            {
                let mut gb = c.games.borrow_mut();
                if let Some(gm) = gb
                    .games
                    .iter_mut()
                    .find(|x| crate::library::same_exe_path(&x.exe, &exe))
                {
                    gm.launch_options = opts;
                    gm.env_vars = env_s;
                    gm.use_umu = u_umu;
                    gm.use_mangohud = u_mh;
                    gm.use_gamemode = u_gm;
                }
                let _ = gb.save(&c.root);
            }
            c.status
                .set_label("✓ Options de lancement et environnement enregistrés.");
            c.refresh();
            w.close();
        }
    });

    hbar.append(&close_btn);
    hbar.append(&save_btn);
    content.append(&hbar);

    win.set_child(Some(&content));
    win.present();
}
