// ============================================================================
// ui/update_ui.rs — fenêtre interactive de mise à jour (GTK4)
//   Affiche les notes de version, le mode d'installation détecté (.deb, .rpm,
//   .eopkg, pacman Arch/CachyOS ou binaire local), la progression temps réel
//   (téléchargement + vérification SHA-256 + Polkit) et relance Copy Launcher.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Expander, Label, LinkButton, Orientation,
    ProgressBar, ScrolledWindow, TextView, Window, WrapMode,
};

use crate::update::{self, Update, UpdateEvent};

fn copy_text_to_clipboard(text: &str) -> bool {
    let Some(display) = gtk4::gdk::Display::default() else {
        return false;
    };
    display.clipboard().set_text(text);
    true
}

pub fn show_update_popup(parent: &ApplicationWindow, u: &Update) {
    let mode = update::detect_install_mode();

    let win = Window::builder()
        .title(format!(
            "Mise à jour disponible — Copy Launcher v{}",
            u.latest
        ))
        .transient_for(parent)
        .modal(true)
        .default_width(640)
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

    let header = Label::new(Some(&format!(
        "⬆ Mise à jour disponible : Copy Launcher v{}",
        u.latest
    )));
    header.set_xalign(0.0);
    header.set_wrap(true);
    header.add_css_class("title-3");
    content.append(&header);

    let sub_text = match u.published_at.as_deref().and_then(|d| d.get(..10)) {
        Some(date) => format!("Version actuelle : v{}  •  Publiée le {date}", u.current),
        None => format!("Version actuelle : v{}", u.current),
    };
    let sub = Label::new(Some(&sub_text));
    sub.set_xalign(0.0);
    sub.set_wrap(true);
    sub.add_css_class("dim-label");
    content.append(&sub);

    let notes_title = Label::new(Some("Notes de version :"));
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
    let body = if u.notes.trim().is_empty() {
        "Aucune note de version détaillée pour cette release."
    } else {
        u.notes.trim()
    };
    tv.buffer().set_text(body);

    let notes_scroll = ScrolledWindow::new();
    notes_scroll.set_min_content_height(145);
    notes_scroll.set_max_content_height(220);
    notes_scroll.set_propagate_natural_height(true);
    notes_scroll.add_css_class("frame");
    notes_scroll.set_child(Some(&tv));
    content.append(&notes_scroll);

    let mode_lbl = Label::new(Some(&format!("Mode détecté : {}", mode.describe())));
    mode_lbl.set_xalign(0.0);
    mode_lbl.set_wrap(true);
    content.append(&mode_lbl);

    let progress_box = GtkBox::new(Orientation::Vertical, 6);
    progress_box.set_visible(false);

    let stage_lbl = Label::new(Some("Préparation…"));
    stage_lbl.set_xalign(0.0);
    stage_lbl.set_wrap(true);

    let pb = ProgressBar::new();
    pb.set_show_text(true);
    pb.set_pulse_step(0.07);
    pb.set_hexpand(true);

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

    let expander = Expander::new(Some("Commandes manuelles (terminal) & lien GitHub"));
    expander.set_expanded(false);
    let manual_box = GtkBox::new(Orientation::Vertical, 8);
    manual_box.set_margin_top(8);

    let link = LinkButton::with_label(&u.url, "Ouvrir la page de la release sur GitHub");
    link.set_halign(Align::Start);
    manual_box.append(&link);

    for (distro_label, cmd) in update::manual_commands(u) {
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
        cmd_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::None);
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
    expander.set_child(Some(&manual_box));
    content.append(&expander);

    let actions = GtkBox::new(Orientation::Horizontal, 10);
    actions.set_halign(Align::End);
    actions.set_margin_top(4);

    let later_btn = Button::with_label("Plus tard");
    let update_btn = Button::with_label("⬇ Mettre à jour et relancer");
    update_btn.add_css_class("suggested-action");

    later_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    update_btn.connect_clicked({
        let u_owned = u.clone();
        let mode_owned = mode;
        let (busy_c, later_c, update_c) = (busy, later_btn.clone(), update_btn.clone());
        let (pbox_c, stage_c, pb_c, err_c) = (progress_box, stage_lbl, pb, err_lbl);
        let win_c = win.clone();
        let app_opt = parent.application();

        move |_| {
            busy_c.set(true);
            later_c.set_sensitive(false);
            update_c.set_sensitive(false);
            err_c.set_visible(false);
            pbox_c.set_visible(true);
            stage_c.set_label("Initialisation du téléchargement…");
            pb_c.set_fraction(0.0);
            pb_c.set_text(Some("0 %"));

            let (tx, rx) = mpsc::channel::<UpdateEvent>();
            let (u_th, m_th) = (u_owned.clone(), mode_owned.clone());
            std::thread::spawn(move || update::perform_update(&u_th, &m_th, tx));

            let rx = Rc::new(RefCell::new(rx));
            let pulsing = Rc::new(Cell::new(false));
            let (busy2, later2, update2) = (busy_c.clone(), later_c.clone(), update_c.clone());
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
                                    later2.set_label("Fermer");
                                    later2.set_sensitive(true);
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
                            later2.set_sensitive(true);
                            update2.set_label("↻ Réessayer");
                            update2.set_sensitive(true);
                            return gtk4::glib::ControlFlow::Break;
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            busy2.set(false);
                            pulsing.set(false);
                            stage2.set_label("Mise à jour interrompue");
                            err2.set_label(
                                "⚠ Le processus de mise à jour s'est arrêté de façon inattendue.",
                            );
                            err2.set_visible(true);
                            later2.set_sensitive(true);
                            update2.set_label("↻ Réessayer");
                            update2.set_sensitive(true);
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

    actions.append(&later_btn);
    actions.append(&update_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();
}

pub fn check_and_prompt_manual(parent: &ApplicationWindow, status: &Label) {
    status.set_label("Vérification des mises à jour sur GitHub…");
    let (tx, rx) = mpsc::channel::<Result<Option<Update>, String>>();
    std::thread::spawn(move || {
        let _ = tx.send(update::check(crate::config::VERSION).map_err(|e| format!("{e:#}")));
    });

    let rx = Rc::new(RefCell::new(rx));
    let (win, st) = (parent.clone(), status.clone());
    gtk4::glib::timeout_add_local(Duration::from_millis(120), move || {
        match rx.borrow_mut().try_recv() {
            Ok(Ok(Some(u))) => {
                st.set_label(&format!(
                    "Nouvelle version v{} disponible (actuelle : v{}).",
                    u.latest, u.current
                ));
                show_update_popup(&win, &u);
                gtk4::glib::ControlFlow::Break
            }
            Ok(Ok(None)) => {
                st.set_label(&format!(
                    "Copy Launcher v{} est déjà à jour ✓",
                    crate::config::VERSION
                ));
                gtk4::glib::ControlFlow::Break
            }
            Ok(Err(e)) => {
                st.set_label(&format!("Vérification de mise à jour impossible : {e}"));
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
        }
    });
}
