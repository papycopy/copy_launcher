// ============================================================================
// ui/update_ui.rs — popup interactive des canaux `Main ↔ Testing` & mise à jour
//   S'ouvre automatiquement à l'activation du switch Main/Testing (ou via le
//   bouton « Mise à jour ») :
//   - vérification en direct des releases GitHub `Main` (stable) et `Testing` ;
//   - tableau comparatif côte à côte (Installée vs Main vs Testing) ;
//   - barre de progression temps réel (vérification, téléchargement Mo/Mo,
//     contrôle cryptographique SHA-256, installation Polkit / binaire, relance).
// ============================================================================

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Expander, Label, LinkButton, Orientation,
    ProgressBar, ScrolledWindow, Switch, TextView, Window, WrapMode,
};

use crate::config::{self, UpdateChannel};
use crate::update::{self, ChannelsOverview, Update, UpdateEvent, compare_versions};

fn copy_text_to_clipboard(text: &str) -> bool {
    let Some(display) = gtk4::gdk::Display::default() else {
        return false;
    };
    display.clipboard().set_text(text);
    true
}

fn format_relation_badge(candidate: Option<&Update>, current: &str) -> String {
    let Some(u) = candidate else {
        return "Non publiée".to_string();
    };
    let date_suffix = u
        .published_at
        .as_deref()
        .and_then(|d| d.get(..10))
        .map(|d| format!(" • {d}"))
        .unwrap_or_default();
    let rel = match compare_versions(&u.latest, current) {
        Ordering::Equal => "✓ Installée",
        Ordering::Greater => "⬆ Plus récente",
        Ordering::Less => "↩ Antérieure",
    };
    format!("{rel}{date_suffix}")
}

fn build_version_col_card(
    caption: &str,
    ver_lbl: &Label,
    sub_lbl: &Label,
    accent_class: &str,
) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 4);
    card.set_hexpand(true);
    card.add_css_class("version-cmp-card");
    if !accent_class.is_empty() {
        card.add_css_class(accent_class);
    }

    let cap = Label::new(Some(caption));
    cap.set_xalign(0.0);
    cap.add_css_class("field-caption");

    ver_lbl.set_xalign(0.0);
    ver_lbl.set_selectable(true);
    ver_lbl.add_css_class("version-cmp-num");

    sub_lbl.set_xalign(0.0);
    sub_lbl.set_wrap(true);
    sub_lbl.add_css_class("dim-label");

    card.append(&cap);
    card.append(ver_lbl);
    card.append(sub_lbl);
    card
}

/// Ouvre la popup interactive de comparaison des versions `Main` vs `Testing`,
/// vérifie les releases GitHub avec barre de progression, et permet d'installer
/// en 1 clic la version du canal choisi.
pub fn open_channel_update_popup(
    parent: &ApplicationWindow,
    initial_channel: UpdateChannel,
    status: &Label,
    preloaded_overview: Option<ChannelsOverview>,
    on_channel_changed: Option<Rc<dyn Fn(UpdateChannel)>>,
) -> Window {
    let mode = update::detect_install_mode();
    let active_channel = Rc::new(Cell::new(initial_channel));
    let latest_overview: Rc<RefCell<Option<ChannelsOverview>>> =
        Rc::new(RefCell::new(preloaded_overview));
    let target_update: Rc<RefCell<Option<Update>>> = Rc::new(RefCell::new(None));

    let win = Window::builder()
        .title("Canaux Main / Testing & Mise à jour — Copy Launcher")
        .transient_for(parent)
        .modal(true)
        .default_width(700)
        .resizable(true)
        .build();

    let busy = Rc::new(Cell::new(false));
    win.connect_close_request({
        let busy = busy.clone();
        move |_| {
            if busy.get() {
                gtk4::glib::Propagation::Stop
            } else {
                gtk4::glib::Propagation::Proceed
            }
        }
    });

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_margin_top(18);
    content.set_margin_bottom(18);

    // --- En-tête + Switch Main <-> Testing synchronisé ---
    let top_row = GtkBox::new(Orientation::Horizontal, 12);
    let head_col = GtkBox::new(Orientation::Vertical, 2);
    head_col.set_hexpand(true);

    let header = Label::new(Some("🔀 Comparaison des versions & Mise à jour"));
    header.set_xalign(0.0);
    header.add_css_class("title-3");

    let channel_sub = Label::new(Some(&format!(
        "Canal sélectionné : {}",
        initial_channel.label()
    )));
    channel_sub.set_xalign(0.0);
    channel_sub.add_css_class("dim-label");

    head_col.append(&header);
    head_col.append(&channel_sub);

    let sw_pill = GtkBox::new(Orientation::Horizontal, 8);
    sw_pill.add_css_class("channel-switch-pill");
    sw_pill.set_valign(Align::Center);
    let lbl_main = Label::new(Some("Main"));
    let popup_switch = Switch::new();
    popup_switch.set_active(initial_channel == UpdateChannel::Testing);
    popup_switch.set_valign(Align::Center);
    popup_switch.set_tooltip_text(Some(
        "Basculer entre la branche stable (Main) et la branche de pré-version (Testing)",
    ));
    let lbl_testing = Label::new(Some("Testing"));
    sw_pill.append(&lbl_main);
    sw_pill.append(&popup_switch);
    sw_pill.append(&lbl_testing);

    top_row.append(&head_col);
    top_row.append(&sw_pill);
    content.append(&top_row);

    // --- Tableau comparatif côte à côte : Installée | Main (Stable) | Testing ---
    let cmp_row = GtkBox::new(Orientation::Horizontal, 10);
    cmp_row.set_homogeneous(true);

    let cur_ver_lbl = Label::new(Some(&format!("v{}", config::VERSION)));
    let cur_kind = if config::VERSION.contains('-') {
        "Branche Testing locale"
    } else {
        "Branche Main locale"
    };
    let cur_sub_lbl = Label::new(Some(cur_kind));

    let main_ver_lbl = Label::new(Some("…"));
    let main_sub_lbl = Label::new(Some("Vérification en cours…"));

    let test_ver_lbl = Label::new(Some("…"));
    let test_sub_lbl = Label::new(Some("Vérification en cours…"));

    let card_cur = build_version_col_card("VERSION INSTALLÉE", &cur_ver_lbl, &cur_sub_lbl, "");
    let card_main = build_version_col_card("CANAL MAIN (STABLE)", &main_ver_lbl, &main_sub_lbl, "");
    let card_test = build_version_col_card(
        "CANAL TESTING (PRÉ-VERSION)",
        &test_ver_lbl,
        &test_sub_lbl,
        "",
    );

    cmp_row.append(&card_cur);
    cmp_row.append(&card_main);
    cmp_row.append(&card_test);
    content.append(&cmp_row);

    // --- Verdict comparatif ---
    let verdict_lbl = Label::new(Some("Interrogation de GitHub Releases…"));
    verdict_lbl.set_xalign(0.0);
    verdict_lbl.set_wrap(true);
    verdict_lbl.add_css_class("deps-card");
    content.append(&verdict_lbl);

    // --- Barre de progression (vérification & téléchargement/installation) ---
    let progress_box = GtkBox::new(Orientation::Vertical, 6);
    let stage_lbl = Label::new(Some("Vérification des versions Main et Testing…"));
    stage_lbl.set_xalign(0.0);
    stage_lbl.set_wrap(true);

    let pb = ProgressBar::new();
    pb.set_show_text(true);
    pb.set_pulse_step(0.07);
    pb.set_hexpand(true);
    pb.add_css_class("update-progress");

    let err_lbl = Label::default();
    err_lbl.set_xalign(0.0);
    err_lbl.set_wrap(true);
    err_lbl.set_selectable(true);
    err_lbl.add_css_class("error");
    err_lbl.set_visible(false);

    progress_box.append(&stage_lbl);
    progress_box.append(&pb);
    progress_box.append(&err_lbl);
    content.append(&progress_box);

    // --- Notes de version du canal sélectionné ---
    let notes_title = Label::new(Some("Notes de version du canal sélectionné :"));
    notes_title.set_xalign(0.0);
    notes_title.add_css_class("dim-label");
    content.append(&notes_title);

    let tv = TextView::new();
    tv.set_editable(false);
    tv.set_cursor_visible(false);
    tv.set_wrap_mode(WrapMode::WordChar);
    tv.set_left_margin(12);
    tv.set_right_margin(12);
    tv.set_top_margin(10);
    tv.set_bottom_margin(10);
    tv.buffer()
        .set_text("Chargement des informations de release…");

    let notes_scroll = ScrolledWindow::new();
    notes_scroll.set_min_content_height(130);
    notes_scroll.set_max_content_height(200);
    notes_scroll.set_propagate_natural_height(true);
    notes_scroll.add_css_class("frame");
    notes_scroll.set_child(Some(&tv));
    content.append(&notes_scroll);

    let mode_lbl = Label::new(Some(&format!("Mode d'installation : {}", mode.describe())));
    mode_lbl.set_xalign(0.0);
    mode_lbl.set_wrap(true);
    mode_lbl.add_css_class("dim-label");
    content.append(&mode_lbl);

    // --- Commandes manuelles repliables ---
    let expander = Expander::new(Some("Commandes manuelles (terminal) & page GitHub"));
    expander.set_expanded(false);
    let manual_box = GtkBox::new(Orientation::Vertical, 8);
    manual_box.set_margin_top(8);
    expander.set_child(Some(&manual_box));
    content.append(&expander);

    // --- Barre d'actions ---
    let actions = GtkBox::new(Orientation::Horizontal, 10);
    actions.set_halign(Align::End);
    actions.set_margin_top(4);

    let refresh_btn = Button::with_label("🔄 Revérifier");
    let close_btn = Button::with_label("Fermer");
    let install_btn = Button::with_label("⬇ Mettre à jour et relancer");
    install_btn.add_css_class("suggested-action");
    install_btn.set_sensitive(false);

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    actions.append(&refresh_btn);
    actions.append(&close_btn);
    actions.append(&install_btn);
    content.append(&actions);

    // Helper : met à jour toute l'UI comparative à partir de `latest_overview` + `active_channel`
    let render_overview: Rc<dyn Fn()> = {
        let ac = active_channel.clone();
        let ov_ref = latest_overview.clone();
        let tu_ref = target_update.clone();
        let channel_sub = channel_sub.clone();
        let lbl_main = lbl_main.clone();
        let lbl_testing = lbl_testing.clone();
        let card_main = card_main.clone();
        let card_test = card_test.clone();
        let main_ver_lbl = main_ver_lbl.clone();
        let main_sub_lbl = main_sub_lbl.clone();
        let test_ver_lbl = test_ver_lbl.clone();
        let test_sub_lbl = test_sub_lbl.clone();
        let verdict_lbl = verdict_lbl.clone();
        let tv = tv.clone();
        let manual_box = manual_box.clone();
        let install_btn = install_btn.clone();
        Rc::new(move || {
            let ch = ac.get();
            channel_sub.set_label(&format!("Canal sélectionné : {}", ch.label()));
            if ch == UpdateChannel::Testing {
                lbl_testing.add_css_class("channel-lbl-active");
                lbl_main.remove_css_class("channel-lbl-active");
                card_test.add_css_class("version-cmp-card-selected");
                card_main.remove_css_class("version-cmp-card-selected");
            } else {
                lbl_main.add_css_class("channel-lbl-active");
                lbl_testing.remove_css_class("channel-lbl-active");
                card_main.add_css_class("version-cmp-card-selected");
                card_test.remove_css_class("version-cmp-card-selected");
            }

            let Some(ov) = ov_ref.borrow().clone() else {
                return;
            };

            match &ov.main_latest {
                Some(m) => {
                    main_ver_lbl.set_label(&format!("v{}", m.latest));
                    main_sub_lbl.set_label(&format_relation_badge(Some(m), &ov.current));
                }
                None => {
                    main_ver_lbl.set_label("—");
                    main_sub_lbl.set_label("Aucune release stable");
                }
            }

            match &ov.testing_latest {
                Some(t) => {
                    test_ver_lbl.set_label(&format!("v{}", t.latest));
                    test_sub_lbl.set_label(&format_relation_badge(Some(t), &ov.current));
                }
                None => {
                    test_ver_lbl.set_label("—");
                    test_sub_lbl.set_label("Aucune pré-version");
                }
            }

            verdict_lbl.set_label(&ov.comparison_verdict(ch));

            while let Some(child) = manual_box.first_child() {
                manual_box.remove(&child);
            }

            if let Some(shown) = ov.target_for_channel(ch) {
                let body = if shown.notes.trim().is_empty() {
                    "Aucune note de version détaillée pour cette release."
                } else {
                    shown.notes.trim()
                };
                tv.buffer().set_text(body);

                let link = LinkButton::with_label(
                    &shown.url,
                    &format!("Ouvrir la release v{} sur GitHub", shown.latest),
                );
                link.set_halign(Align::Start);
                manual_box.append(&link);

                for (distro_label, cmd) in update::manual_commands(shown) {
                    let row = GtkBox::new(Orientation::Vertical, 2);
                    let name = Label::new(Some(distro_label));
                    name.set_xalign(0.0);
                    name.add_css_class("dim-label");

                    let line = GtkBox::new(Orientation::Horizontal, 8);
                    let cmd_lbl = Label::new(Some(&cmd));
                    cmd_lbl.set_selectable(true);
                    cmd_lbl.set_xalign(0.0);
                    cmd_lbl.set_hexpand(true);
                    cmd_lbl.set_wrap(true);
                    cmd_lbl.add_css_class("monospace");

                    let copy_btn = Button::with_label("📋 Copier");
                    copy_btn.set_valign(Align::Center);
                    let cb = copy_btn.clone();
                    copy_btn.connect_clicked(move |_| {
                        cb.set_label(if copy_text_to_clipboard(&cmd) {
                            "✓ Copié"
                        } else {
                            "Échec"
                        });
                    });

                    line.append(&cmd_lbl);
                    line.append(&copy_btn);
                    row.append(&name);
                    row.append(&line);
                    manual_box.append(&row);
                }
            } else {
                tv.buffer()
                    .set_text("Aucune release publiée sur ce canal pour le moment.");
            }

            let cand = ov.candidate_for_channel(ch, true);
            match &cand {
                Some(u) => {
                    let action_verb =
                        if compare_versions(&u.latest, &ov.current) == Ordering::Greater {
                            "⬇ Mettre à jour vers"
                        } else {
                            "↩ Basculer vers"
                        };
                    install_btn.set_label(&format!("{action_verb} v{} et relancer", u.latest));
                    install_btn.set_sensitive(true);
                }
                None => {
                    install_btn.set_label("✓ Version du canal déjà installée");
                    install_btn.set_sensitive(false);
                }
            }
            *tu_ref.borrow_mut() = cand;
        })
    };

    // Fonction asynchrone de vérification GitHub avec animation de la barre de progression
    let trigger_fetch: Rc<dyn Fn()> = {
        let ov_ref = latest_overview.clone();
        let render = render_overview.clone();
        let stage_c = stage_lbl.clone();
        let pb_c = pb.clone();
        let err_c = err_lbl.clone();
        let pbox_c = progress_box.clone();
        let ref_btn = refresh_btn.clone();
        let sw_c = popup_switch.clone();
        let st_bar = status.clone();
        let ac = active_channel.clone();
        Rc::new(move || {
            pbox_c.set_visible(true);
            err_c.set_visible(false);
            ref_btn.set_sensitive(false);
            sw_c.set_sensitive(false);
            stage_c.set_label("Interrogation de GitHub Releases (Main & Testing)…");
            pb_c.set_text(Some("Vérification en cours…"));
            pb_c.pulse();

            let (tx, rx) = mpsc::channel::<Result<ChannelsOverview, String>>();
            std::thread::spawn(move || {
                let res =
                    update::fetch_channels_overview(config::VERSION).map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
            });

            let rx = Rc::new(RefCell::new(rx));
            let ov_slot = ov_ref.clone();
            let render2 = render.clone();
            let stage2 = stage_c.clone();
            let pb2 = pb_c.clone();
            let err2 = err_c.clone();
            let ref2 = ref_btn.clone();
            let sw2 = sw_c.clone();
            let st2 = st_bar.clone();
            let ac2 = ac.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(90), move || {
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(ov)) => {
                        ref2.set_sensitive(true);
                        sw2.set_sensitive(true);
                        pb2.set_fraction(1.0);
                        pb2.set_text(Some("100 % — Comparaison des versions à jour"));
                        stage2.set_label("Vérification terminée ✓");
                        st2.set_label(&ov.comparison_verdict(ac2.get()));
                        *ov_slot.borrow_mut() = Some(ov);
                        (render2)();
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        ref2.set_sensitive(true);
                        sw2.set_sensitive(true);
                        pb2.set_fraction(0.0);
                        pb2.set_text(Some("Échec de vérification"));
                        stage2.set_label("Impossible de contacter GitHub Releases");
                        err2.set_label(&format!("⚠ {e}"));
                        err2.set_visible(true);
                        st2.set_label(&format!("Vérification de mise à jour impossible : {e}"));
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => {
                        pb2.pulse();
                        gtk4::glib::ControlFlow::Continue
                    }
                    Err(TryRecvError::Disconnected) => {
                        ref2.set_sensitive(true);
                        sw2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        })
    };

    popup_switch.connect_state_set({
        let ac = active_channel;
        let render = render_overview.clone();
        let on_sync = on_channel_changed;
        let st_bar = status.clone();
        move |_, is_testing| {
            let next = if is_testing {
                UpdateChannel::Testing
            } else {
                UpdateChannel::Main
            };
            if ac.get() != next {
                ac.set(next);
                config::save_update_channel(next);
                st_bar.set_label(&format!(
                    "Canal de mise à jour basculé sur {}",
                    next.label()
                ));
                if let Some(cb) = &on_sync {
                    (cb)(next);
                }
                (render)();
            }
            gtk4::glib::Propagation::Proceed
        }
    });

    refresh_btn.connect_clicked({
        let tf = trigger_fetch.clone();
        move |_| (tf)()
    });

    install_btn.connect_clicked({
        let tu_ref = target_update;
        let mode_owned = mode;
        let busy_c = busy;
        let close_c = close_btn;
        let ref_c = refresh_btn;
        let sw_c = popup_switch;
        let inst_c = install_btn.clone();
        let pbox_c = progress_box;
        let stage_c = stage_lbl.clone();
        let pb_c = pb.clone();
        let err_c = err_lbl;
        let win_c = win.clone();
        let app_opt = parent.application();

        move |_| {
            let Some(u_owned) = tu_ref.borrow().clone() else {
                return;
            };
            busy_c.set(true);
            close_c.set_sensitive(false);
            ref_c.set_sensitive(false);
            sw_c.set_sensitive(false);
            inst_c.set_sensitive(false);
            err_c.set_visible(false);
            pbox_c.set_visible(true);
            stage_c.set_label("Initialisation du téléchargement…");
            pb_c.set_fraction(0.0);
            pb_c.set_text(Some("0 %"));

            let (tx, rx) = mpsc::channel::<UpdateEvent>();
            let (u_th, m_th) = (u_owned, mode_owned.clone());
            std::thread::spawn(move || update::perform_update(&u_th, &m_th, tx));

            let rx = Rc::new(RefCell::new(rx));
            let pulsing = Rc::new(Cell::new(false));
            let (busy2, close2, ref2, sw2, inst2) = (
                busy_c.clone(),
                close_c.clone(),
                ref_c.clone(),
                sw_c.clone(),
                inst_c.clone(),
            );
            let (stage2, pb2, err2) = (stage_c.clone(), pb_c.clone(), err_c.clone());
            let (win2, app2) = (win_c.clone(), app_opt.clone());

            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                let mut got_event = false;
                loop {
                    let msg = rx.borrow_mut().try_recv();
                    match msg {
                        Ok(UpdateEvent::Progress {
                            stage,
                            fraction,
                            detail,
                        }) => {
                            got_event = true;
                            stage2.set_label(&stage);
                            pb2.set_text(Some(&detail));
                            if let Some(f) = fraction {
                                pulsing.set(false);
                                pb2.set_fraction(f.clamp(0.0, 1.0));
                            } else {
                                pulsing.set(true);
                                pb2.pulse();
                            }
                        }
                        Ok(UpdateEvent::Finished(Ok(summary))) => {
                            busy2.set(false);
                            pulsing.set(false);
                            pb2.set_fraction(1.0);
                            pb2.set_text(Some("100 % — Redémarrage de Copy Launcher…"));
                            stage2.set_label(&summary);

                            match update::spawn_relaunch() {
                                Ok(()) => {
                                    let (w_close, app_quit) = (win2.clone(), app2.clone());
                                    gtk4::glib::timeout_add_local(
                                        Duration::from_millis(400),
                                        move || {
                                            w_close.close();
                                            match app_quit.as_ref() {
                                                Some(app) => app.quit(),
                                                None => std::process::exit(0),
                                            }
                                            gtk4::glib::ControlFlow::Break
                                        },
                                    );
                                }
                                Err(relaunch_err) => {
                                    err2.set_label(&format!(
                                        "Mise à jour installée, mais {relaunch_err}. Fermez puis rouvrez Copy Launcher."
                                    ));
                                    err2.set_visible(true);
                                    close2.set_sensitive(true);
                                }
                            }
                            return gtk4::glib::ControlFlow::Break;
                        }
                        Ok(UpdateEvent::Finished(Err(err))) => {
                            busy2.set(false);
                            pulsing.set(false);
                            stage2.set_label("Mise à jour interrompue");
                            pb2.set_fraction(0.0);
                            pb2.set_text(Some("Échec"));
                            err2.set_label(&format!("⚠ {err}"));
                            err2.set_visible(true);
                            close2.set_sensitive(true);
                            ref2.set_sensitive(true);
                            sw2.set_sensitive(true);
                            inst2.set_label("↻ Réessayer");
                            inst2.set_sensitive(true);
                            return gtk4::glib::ControlFlow::Break;
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            busy2.set(false);
                            pulsing.set(false);
                            close2.set_sensitive(true);
                            ref2.set_sensitive(true);
                            sw2.set_sensitive(true);
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                if !got_event && pulsing.get() {
                    pb2.pulse();
                }
                gtk4::glib::ControlFlow::Continue
            });
        }
    });

    (render_overview)();
    if latest_overview.borrow().is_some() {
        pb.set_fraction(1.0);
        pb.set_text(Some("100 % — Comparaison des versions prête"));
        stage_lbl.set_label("Versions comparées ✓");
    } else {
        (trigger_fetch)();
    }

    win.set_child(Some(&content));
    win.present();
    win
}
