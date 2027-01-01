// ============================================================================
// ui/dialogs/deps_data.rs — fenêtres « Dépendances & Impulse », « Dossier de
//   données » (relocalisation + purge double confirmation) et « Journal (Log) ».
// ============================================================================

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, FileDialog, Label, Orientation,
    ScrolledWindow, Separator, TextView, Window,
};

use super::{BusyWin, copy_to_clipboard};
use crate::config::{self, AppRoot, Game};
use crate::ui::impulse_ui;
use crate::ui::tex_cache::{invalidate_proton_cache, invalidate_textures};

pub fn open_deps_window(
    parent: &ApplicationWindow,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) {
    let report = crate::deps::check_all();
    let missing = report
        .distro
        .as_ref()
        .map(crate::deps::missing_packages)
        .unwrap_or_default();

    if report.missing_runtime.is_empty() && missing.is_empty() {
        status.set_label("Dépendances runtime : tout est prêt ✓");
    }

    let win = Window::new();
    win.set_title(Some("Dépendances & Impulse"));
    win.set_transient_for(Some(parent));
    win.set_modal(true);
    win.set_default_size(640, -1);

    let content = GtkBox::new(Orientation::Vertical, 14);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_margin_top(18);
    content.set_margin_bottom(18);

    let impulse_hdr = Label::new(Some("Impulse (trainers Wand/WeMod & tables Cheat Engine)"));
    impulse_hdr.set_xalign(0.0);
    impulse_hdr.add_css_class("title-4");
    content.append(&impulse_hdr);

    let impulse_card = impulse_ui::build_deps_impulse_section(&win, root, status, on_changed);
    content.append(&impulse_card);

    let sys_hdr = Label::new(Some("Paquets système & Écosystème Gaming Linux"));
    sys_hdr.set_xalign(0.0);
    sys_hdr.add_css_class("title-4");
    content.append(&sys_hdr);

    let sys_card = GtkBox::new(Orientation::Vertical, 10);
    sys_card.add_css_class("deps-card");

    let summary = Label::new(Some(&report.render()));
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    summary.set_selectable(true);
    summary.add_css_class("monospace");
    sys_card.append(&summary);

    let pkgs_txt = if missing.is_empty() {
        "✓ Tous les paquets runtime requis sont installés".to_string()
    } else {
        format!("Paquets runtime manquants : {}", missing.join(" "))
    };
    let pkgs_lbl = Label::new(Some(&pkgs_txt));
    pkgs_lbl.set_xalign(0.0);
    pkgs_lbl.set_wrap(true);
    pkgs_lbl.set_selectable(true);
    if missing.is_empty() {
        pkgs_lbl.add_css_class("impulse-ok-title");
    }
    sys_card.append(&pkgs_lbl);
    content.append(&sys_card);

    let result = Label::default();
    result.set_xalign(0.0);
    result.set_wrap(true);
    content.append(&result);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(Align::End);
    let close_btn = Button::with_label("Fermer");
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    if !missing.is_empty()
        && let Some(distro) = report.distro.clone()
    {
        let install_btn = Button::with_label("⬇ Installer les dépendances");
        install_btn.add_css_class("suggested-action");
        let ib = install_btn.clone();
        let res2 = result.clone();
        let st2 = status.clone();
        let w2 = win.clone();
        install_btn.connect_clicked(move |_| {
            ib.set_sensitive(false);
            res2.set_label("Installation en cours (authentification Polkit)…");
            let busy = BusyWin::show(
                "Installation des dépendances",
                &format!("Installation de : {}…", missing.join(" ")),
            );
            let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
            let d_thread = distro.clone();
            let m_thread = missing.clone();
            std::thread::spawn(move || {
                let r = crate::deps::install_packages(&d_thread, &m_thread)
                    .map_err(|e| format!("{e:#}"));
                let _ = tx.send(r);
            });
            let rx = Rc::new(RefCell::new(rx));
            let ib2 = ib.clone();
            let res3 = res2.clone();
            let st3 = st2.clone();
            let w3 = w2.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(250), move || {
                use std::sync::mpsc::TryRecvError;
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(())) => {
                        busy.close();
                        invalidate_proton_cache();
                        let msg = "Dépendances installées avec succès ✓";
                        res3.set_label(msg);
                        st3.set_label(msg);
                        w3.close();
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        busy.close();
                        let msg = format!("Installation des dépendances : échec — {e}");
                        res3.set_label(&msg);
                        st3.set_label(&msg);
                        ib2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(_) => {
                        busy.close();
                        ib2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        });
        hbar.append(&install_btn);
    }
    hbar.append(&close_btn);
    content.append(&hbar);

    win.set_child(Some(&content));
    win.present();
}

pub fn open_data_window(parent: &ApplicationWindow, root: &AppRoot, status: &Label) {
    let win = Window::new();
    win.set_title(Some("Dossier de données"));
    win.set_transient_for(Some(parent));
    win.set_modal(true);
    win.set_default_size(700, -1);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some(&format!(
        "Dossier de données actuel :\n{}",
        root.0.display()
    )));
    head.set_wrap(true);
    head.set_xalign(0.0);
    head.set_selectable(true);
    content.append(&head);

    let mut names: Vec<String> = std::fs::read_dir(&root.0)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let info = Label::new(Some(&format!(
        "Contenu actuel : {}",
        if names.is_empty() {
            "(vide)".to_string()
        } else {
            names.join(", ")
        }
    )));
    info.set_wrap(true);
    info.set_xalign(0.0);
    content.append(&info);

    let row = GtkBox::new(Orientation::Horizontal, 8);
    let chosen = Label::new(Some("(aucun dossier choisi)"));
    chosen.set_hexpand(true);
    chosen.set_xalign(0.0);
    chosen.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    chosen.set_selectable(true);
    let pick_btn = Button::with_label("Choisir un dossier…");
    row.append(&chosen);
    row.append(&pick_btn);
    content.append(&row);

    let chosen_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    pick_btn.connect_clicked({
        let chosen = chosen.clone();
        let cp = chosen_path.clone();
        move |_| {
            let cp2 = cp.clone();
            let chosen2 = chosen.clone();
            let fdlg = FileDialog::new();
            fdlg.set_title("Choisir le nouveau dossier de données");
            fdlg.select_folder(
                Option::<&Window>::None,
                Option::<&gtk4::gio::Cancellable>::None,
                move |res| {
                    if let Ok(file) = res
                        && let Some(p) = file.path()
                    {
                        chosen2.set_label(&p.display().to_string());
                        chosen2.set_tooltip_text(Some(&p.display().to_string()));
                        *cp2.borrow_mut() = Some(p);
                    }
                },
            );
        }
    });

    let move_chk = CheckButton::with_label("Déplacer les données existantes vers ce dossier");
    move_chk.set_active(true);
    content.append(&move_chk);

    let result = Label::default();
    result.set_wrap(true);
    result.set_xalign(0.0);
    content.append(&result);

    let btns = GtkBox::new(Orientation::Horizontal, 8);
    let reset_btn = Button::with_label("Réinitialiser (détection auto)");
    let apply_btn = Button::with_label("Appliquer");
    apply_btn.add_css_class("suggested-action");
    let close_btn = Button::with_label("Fermer");
    let spacer = Label::default();
    spacer.set_hexpand(true);
    btns.append(&reset_btn);
    btns.append(&spacer);
    btns.append(&apply_btn);
    btns.append(&close_btn);
    content.append(&btns);

    content.append(&Separator::new(Orientation::Horizontal));
    let purge_btn = Button::with_label("🧹 Purger toutes les données et relancer Copy Launcher…");
    purge_btn.add_css_class("destructive-action");
    purge_btn.set_halign(Align::Start);
    purge_btn.connect_clicked({
        let parent_c = parent.clone();
        let win_c = win.clone();
        let root_c = root.clone();
        let status_c = status.clone();
        move |_| open_purge_confirm1(&parent_c, &win_c, &root_c, &status_c)
    });
    content.append(&purge_btn);

    content.append(&Separator::new(Orientation::Horizontal));
    let imp_hdr = Label::new(Some("Impulse (trainers Wand/WeMod & tables Cheat Engine)"));
    imp_hdr.set_xalign(0.0);
    imp_hdr.add_css_class("title-4");
    content.append(&imp_hdr);

    let imp_card = GtkBox::new(Orientation::Vertical, 8);
    imp_card.add_css_class("deps-card");
    let imp_top = GtkBox::new(Orientation::Horizontal, 12);
    let imp_info = GtkBox::new(Orientation::Vertical, 4);
    imp_info.set_hexpand(true);
    let imp_title = Label::new(None);
    imp_title.set_xalign(0.0);
    let imp_loc = Label::new(None);
    imp_loc.set_xalign(0.0);
    imp_loc.set_wrap(true);
    imp_loc.set_selectable(true);
    imp_loc.add_css_class("dim-label");
    imp_info.append(&imp_title);
    imp_info.append(&imp_loc);

    let imp_upd_btn = Button::with_label("🔄 Mettre à jour Impulse");
    imp_upd_btn.add_css_class("suggested-action");
    imp_upd_btn.set_valign(Align::Center);
    imp_upd_btn.set_tooltip_text(Some(
        "Télécharger la dernière release GitHub de tweak-for-me/impulse (SHA-256 vérifié)",
    ));
    let imp_inst_btn = Button::with_label("⬇ Installer Impulse");
    imp_inst_btn.add_css_class("btn-impulse-blue");
    imp_inst_btn.set_valign(Align::Center);
    let imp_uninst_btn = Button::with_label("🗑 Désinstaller Impulse");
    imp_uninst_btn.add_css_class("destructive-action");
    imp_uninst_btn.set_valign(Align::Center);
    imp_uninst_btn.set_tooltip_text(Some(
        "Supprime Impulse.exe et les liens des préfixes ; option pour supprimer aussi les données partagées (impulse_data/, wemod_login/)",
    ));

    imp_top.append(&imp_info);
    imp_top.append(&imp_upd_btn);
    imp_top.append(&imp_inst_btn);
    imp_top.append(&imp_uninst_btn);
    imp_card.append(&imp_top);
    content.append(&imp_card);

    let imp_refresh: Rc<dyn Fn()> = {
        let r = root.clone();
        let t = imp_title.clone();
        let l = imp_loc.clone();
        let ub = imp_upd_btn.clone();
        let ib = imp_inst_btn.clone();
        let xb = imp_uninst_btn.clone();
        Rc::new(move || {
            if crate::impulse::is_installed(&r) {
                let exe = crate::impulse::impulse_exe(&r);
                t.set_label("✓ Impulse est installé");
                l.set_label(&format!("Emplacement : {}", exe.display()));
                ub.set_visible(true);
                ib.set_visible(false);
                xb.set_visible(true);
            } else {
                t.set_label("⚠ Impulse n'est pas installé");
                l.set_label(&format!(
                    "Dossier d'installation prévu : {}",
                    crate::impulse::impulse_root(&r).display()
                ));
                ub.set_visible(false);
                ib.set_visible(true);
                xb.set_visible(false);
            }
        })
    };
    (imp_refresh)();

    imp_uninst_btn.connect_clicked({
        let w = win.clone();
        let r = root.clone();
        let st = status.clone();
        let rf = imp_refresh.clone();
        move |_| {
            let rf2 = rf.clone();
            let done: Rc<dyn Fn()> = Rc::new(move || (rf2)());
            impulse_ui::open_impulse_uninstall_confirm(Some(&w), &r, &st, done);
        }
    });

    imp_upd_btn.connect_clicked({
        let w = win.clone();
        let r = root.clone();
        let st = status.clone();
        let rf = imp_refresh.clone();
        move |_| {
            let rf2 = rf.clone();
            let cb: Rc<dyn Fn()> = Rc::new(move || (rf2)());
            impulse_ui::open_impulse_update_popup(Some(&w), &r, &st, cb);
        }
    });

    imp_inst_btn.connect_clicked({
        let w = win.clone();
        let r = root.clone();
        let st = status.clone();
        let rf = imp_refresh;
        move |_| {
            let rf2 = rf.clone();
            let cb: Rc<dyn Fn()> = Rc::new(move || (rf2)());
            impulse_ui::open_impulse_install_popup(Some(&w), &r, &st, cb, None);
        }
    });

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    reset_btn.connect_clicked({
        let status_c = status.clone();
        let result_c = result.clone();
        move |_| match config::clear_preference() {
            Ok(()) => {
                let msg =
                    "Choix réinitialisé — au prochain lancement, ~/.copy_launcher sera utilisé.";
                result_c.set_label(msg);
                status_c.set_label(msg);
            }
            Err(e) => result_c.set_label(&format!("Échec : {e:#}")),
        }
    });

    apply_btn.connect_clicked({
        let cp = chosen_path;
        let root_c = root.clone();
        let status_c = status.clone();
        let result_c = result;
        let win_c = win.clone();
        move |ab| {
            let Some(new_path) = cp.borrow().clone() else {
                result_c.set_label("Choisissez d'abord un dossier.");
                return;
            };
            let move_data = move_chk.is_active();
            ab.set_sensitive(false);
            result_c.set_label("Déplacement en cours…");
            let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
            let old = root_c.clone();
            let dest = new_path.clone();
            std::thread::spawn(move || {
                let _ = tx.send(old.relocate(&dest, move_data).map_err(|e| format!("{e:#}")));
            });
            let rx = Rc::new(RefCell::new(rx));
            let st2 = status_c.clone();
            let res2 = result_c.clone();
            let ab2 = ab.clone();
            let w2 = win_c.clone();
            let target = new_path;
            gtk4::glib::timeout_add_local(Duration::from_millis(200), move || {
                use std::sync::mpsc::TryRecvError;
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(moved)) => {
                        let msg = if moved.is_empty() {
                            format!(
                                "Dossier enregistré : {} — redémarrez Copy Launcher.",
                                target.display()
                            )
                        } else {
                            format!(
                                "Données déplacées vers {} ({}) — redémarrez Copy Launcher.",
                                target.display(),
                                moved.join(", ")
                            )
                        };
                        res2.set_label(&msg);
                        st2.set_label(&msg);
                        w2.close();
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        res2.set_label(&format!("Échec : {e}"));
                        ab2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(_) => gtk4::glib::ControlFlow::Break,
                }
            });
        }
    });

    win.set_child(Some(&content));
    win.present();
}

fn purge_data_entries() -> &'static str {
    "• la liste des jeux (games.json)\n\
     • les préfixes Proton/Wine de chaque jeu (prefixes/)\n\
     • les trainers FLiNG (trainers/) et jaquettes (metadata/)\n\
     • Impulse installé (impulse/), sauvegardes de secours (backups/) et logs (logs/)\n\
     • les données partagées d'Impulse et l'ancien login WeMod (impulse_data/, wemod_login/ — hors du dossier de données)"
}

fn open_purge_confirm1(
    parent: &ApplicationWindow,
    data_win: &Window,
    root: &AppRoot,
    status: &Label,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Réinitialiser Copy Launcher"));
    dlg.set_transient_for(Some(data_win));
    dlg.set_modal(true);
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some("⚠ Réinitialiser Copy Launcher ?"));
    head.set_xalign(0.0);
    head.add_css_class("title-3");
    content.append(&head);

    let msg = Label::new(Some(&format!(
        "Cette opération va supprimer TOUTES les données de Copy Launcher dans :\n{}\n\n{}\n\n\
Les jeux installés dans Steam, Heroic, Lutris ou Bottles ne sont pas touchés.\n\nContinuer ?",
        root.0.display(),
        purge_data_entries()
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    let cancel_btn = Button::with_label("Annuler");
    let spacer = Label::default();
    spacer.set_hexpand(true);
    let next_btn = Button::with_label("Continuer…");
    next_btn.add_css_class("destructive-action");
    hbar.append(&cancel_btn);
    hbar.append(&spacer);
    hbar.append(&next_btn);
    content.append(&hbar);

    cancel_btn.connect_clicked({
        let d = dlg.clone();
        move |_| d.close()
    });
    next_btn.connect_clicked({
        let d = dlg.clone();
        let p = parent.clone();
        let dw = data_win.clone();
        let r = root.clone();
        let st = status.clone();
        move |_| {
            d.close();
            open_purge_confirm2(&p, &dw, &r, &st);
        }
    });

    dlg.set_child(Some(&content));
    dlg.present();
}

fn open_purge_confirm2(
    parent: &ApplicationWindow,
    data_win: &Window,
    root: &AppRoot,
    status: &Label,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Dernière confirmation"));
    dlg.set_transient_for(Some(data_win));
    dlg.set_modal(true);
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some("Dernière confirmation (irréversible)"));
    head.set_xalign(0.0);
    head.add_css_class("title-3");
    content.append(&head);

    let msg = Label::new(Some(&format!(
        "Suppression définitive de toutes les données dans :\n{}\n\n{}",
        root.0.display(),
        purge_data_entries()
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);

    let result = Label::default();
    result.set_wrap(true);
    result.set_xalign(0.0);
    content.append(&result);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    let cancel_btn = Button::with_label("Annuler");
    let spacer = Label::default();
    spacer.set_hexpand(true);
    let purge_btn = Button::with_label("Oui, supprimer et relancer");
    purge_btn.add_css_class("destructive-action");
    hbar.append(&cancel_btn);
    hbar.append(&spacer);
    hbar.append(&purge_btn);
    content.append(&hbar);

    cancel_btn.connect_clicked({
        let d = dlg.clone();
        move |_| d.close()
    });

    purge_btn.connect_clicked({
        let root_c = root.clone();
        let st = status.clone();
        let res = result;
        let cb = cancel_btn.clone();
        let d = dlg.clone();
        let dw = data_win.clone();
        let p = parent.clone();
        move |ab| {
            ab.set_sensitive(false);
            cb.set_sensitive(false);
            res.set_label("Suppression des données en cours…");
            let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
            let r = root_c.clone();
            std::thread::spawn(move || {
                if let Ok(gl) = config::GameList::load(&r) {
                    for g in &gl.games {
                        let pfx = r.game_prefix(&g.exe);
                        if pfx.exists() {
                            crate::prefix::stop_prefix(&pfx, g.proton.as_deref().map(Path::new));
                        }
                    }
                }
                // Données partagées hors racine (Impulse : connexion, cache,
                // tables ; ancien login WeMod) — supprimées avec le reste.
                let res = crate::impulse::remove_shared_data()
                    .and_then(|shared| {
                        let mut removed = r.purge_data()?;
                        removed.extend(shared);
                        Ok(removed)
                    });
                let _ = tx.send(res.map_err(|e| format!("{e:#}")));
            });
            let rx = Rc::new(RefCell::new(rx));
            let res2 = res.clone();
            let ab2 = ab.clone();
            let st2 = st.clone();
            let dw2 = dw.clone();
            let d2 = d.clone();
            let app_opt = p.application();
            gtk4::glib::timeout_add_local(Duration::from_millis(200), move || {
                use std::sync::mpsc::TryRecvError;
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(removed)) => {
                        invalidate_textures(None);
                        let msg = format!("Données supprimées ({}) — relance…", removed.join(", "));
                        res2.set_label(&msg);
                        st2.set_label(&msg);
                        match crate::update::spawn_relaunch() {
                            Ok(()) => {
                                d2.close();
                                dw2.close();
                                match app_opt.clone() {
                                    Some(app) => {
                                        gtk4::glib::timeout_add_local(
                                            Duration::from_millis(300),
                                            move || {
                                                app.quit();
                                                gtk4::glib::ControlFlow::Break
                                            },
                                        );
                                    }
                                    None => std::process::exit(0),
                                }
                            }
                            Err(e) => {
                                res2.set_label(&format!("{msg}\n{e}"));
                                ab2.set_sensitive(true);
                            }
                        }
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        res2.set_label(&format!("Échec : {e}"));
                        ab2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(_) => gtk4::glib::ControlFlow::Break,
                }
            });
        }
    });

    dlg.set_child(Some(&content));
    dlg.present();
}

pub fn open_log_window(root: &AppRoot, game: &Game) {
    let log_path = root.game_log(&game.exe);
    let win = Window::new();
    win.set_title(Some(&format!("Log — {}", game.name)));
    win.set_default_size(900, 600);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.set_margin_top(12);
    content.set_margin_bottom(12);

    let head = Label::new(Some(&format!(
        "Journal de lancement : {}",
        log_path.display()
    )));
    head.set_xalign(0.0);
    head.set_wrap(true);
    head.set_selectable(true);
    head.add_css_class("dim-label");

    let text_view = TextView::new();
    text_view.set_editable(false);
    text_view.set_cursor_visible(false);
    text_view.set_monospace(true);
    text_view.set_wrap_mode(gtk4::WrapMode::WordChar);

    let scroll = ScrolledWindow::default();
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_child(Some(&text_view));

    let result = Label::default();
    result.set_xalign(0.0);
    result.set_wrap(true);
    result.set_hexpand(true);

    let copy_btn = Button::with_label("📋 Copier dans le presse-papier");
    let refresh_btn = Button::with_label("🔄 Rafraîchir");
    let close_btn = Button::with_label("Fermer");

    fill_log(&log_path, &text_view, &result);

    refresh_btn.connect_clicked({
        let p = log_path.clone();
        let tv = text_view.clone();
        let res = result.clone();
        move |_| fill_log(&p, &tv, &res)
    });

    copy_btn.connect_clicked({
        let tv = text_view.clone();
        let res = result.clone();
        move |_| {
            let buf = tv.buffer();
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            if text.trim().is_empty()
                || text.starts_with("(aucun log")
                || text.starts_with("(log vide")
            {
                res.set_label("Rien à copier — lancez le jeu d'abord.");
            } else if copy_to_clipboard(&text) {
                res.set_label(&format!(
                    "✓ Log copié dans le presse-papier ({} caractères).",
                    text.chars().count()
                ));
            } else {
                res.set_label("Impossible de copier (presse-papier indisponible).");
            }
        }
    });

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.append(&copy_btn);
    hbar.append(&refresh_btn);
    hbar.append(&result);
    hbar.append(&close_btn);

    content.append(&head);
    content.append(&scroll);
    content.append(&hbar);
    win.set_child(Some(&content));
    win.present();
}

fn fill_log(path: &Path, tv: &TextView, result: &Label) {
    let txt = std::fs::read_to_string(path).unwrap_or_default();
    let buf = tv.buffer();
    if txt.trim().is_empty() {
        let msg = if path.exists() {
            "(log vide — relancez le jeu pour l'alimenter.)".to_string()
        } else {
            format!(
                "(aucun log pour l'instant — lancez le jeu : le journal sera créé dans {})",
                path.display()
            )
        };
        buf.set_text(&msg);
        result.set_label("Aucun log à copier pour le moment.");
    } else {
        buf.set_text(&txt);
        result.set_label(&format!("{} caractères.", txt.chars().count()));
    }
}
