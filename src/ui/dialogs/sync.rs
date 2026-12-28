// ============================================================================
// ui/dialogs/sync.rs — configuration de la synchronisation des sauvegardes Steam
//   + dialogue de résolution de conflit anti-écrasement au lancement.
// ============================================================================

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DropDown, FileDialog, Label, Orientation, Window};

use crate::config::Game;
use crate::prefix::SyncLaunchPolicy;
use crate::ui::actions::UiCtx;

fn refresh_sync_display(display: &Label, paths: &Rc<RefCell<Vec<String>>>) {
    let ps = paths.borrow();
    let disp = if ps.is_empty() {
        "(aucun dossier forcé — détection automatique au lancement)".to_string()
    } else {
        ps.join("\n")
    };
    display.set_label(&disp);
}

/// Dialogue affiché avant le lancement lorsque les sauvegardes du préfixe Copy Launcher
/// sont plus récentes que celles du préfixe Steam (évite toute perte de progression).
pub fn open_sync_conflict_dialog(
    game_name: &str,
    on_choice: impl FnOnce(SyncLaunchPolicy) + 'static,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Protection des sauvegardes"));
    dlg.set_default_size(580, -1);
    dlg.set_modal(true);
    dlg.set_resizable(false);

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some("⚠ Sauvegardes locales plus récentes détectées"));
    head.set_xalign(0.0);
    head.add_css_class("title-3");
    content.append(&head);

    let msg = Label::new(Some(&format!(
        "Le préfixe Copy Launcher de « {game_name} » contient des sauvegardes plus récentes que celles du préfixe Steam.\n\n\
Que souhaitez-vous faire ? (Dans les deux cas, une copie de secours préalable est enregistrée dans backups/.)"
    )));
    msg.set_xalign(0.0);
    msg.set_wrap(true);
    content.append(&msg);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(Align::End);

    let cb = Rc::new(RefCell::new(Some(on_choice)));

    let cancel_btn = Button::with_label("Annuler");
    cancel_btn.connect_clicked({
        let d = dlg.clone();
        move |_| d.close()
    });

    let pull_btn = Button::with_label("Remplacer depuis Steam");
    pull_btn.add_css_class("destructive-action");
    pull_btn.connect_clicked({
        let d = dlg.clone();
        let cb_c = cb.clone();
        move |_| {
            d.close();
            if let Some(f) = cb_c.borrow_mut().take() {
                f(SyncLaunchPolicy::ForcePullFromSteam);
            }
        }
    });

    let keep_btn = Button::with_label("✓ Conserver mes saves locales (recommandé)");
    keep_btn.add_css_class("suggested-action");
    keep_btn.connect_clicked({
        let d = dlg.clone();
        move |_| {
            d.close();
            if let Some(f) = cb.borrow_mut().take() {
                f(SyncLaunchPolicy::KeepLocalAndPush);
            }
        }
    });

    hbar.append(&cancel_btn);
    hbar.append(&pull_btn);
    hbar.append(&keep_btn);
    content.append(&hbar);

    dlg.set_child(Some(&content));
    dlg.present();
}

pub fn open_sync_window(ctx: &UiCtx, game: &Game) {
    let win = Window::new();
    win.set_title(Some(&format!("Synchro sauvegardes Steam — {}", game.name)));
    win.set_default_size(640, 460);
    win.set_modal(true);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_margin_top(14);
    content.set_margin_bottom(14);

    let sync_combo = DropDown::from_strings(&["Sync Steam : Désactivée", "Sync Steam : Activée"]);
    sync_combo.set_selected(u32::from(game.sync_steam));

    let launcher_pfx = crate::sync::effective_pfx(&ctx.root.game_prefix(&game.exe));
    let steam_pfx_opt = crate::sync::resolve_steam_prefix(&game.exe);
    let steam_info = match &steam_pfx_opt {
        Some(sp) => format!("Préfixe Steam : {}", sp.display()),
        None => "Aucun préfixe Steam trouvé pour ce jeu (hors bibliothèque Steam ?).".to_string(),
    };
    let steam_lbl = Label::new(Some(&steam_info));
    steam_lbl.set_halign(Align::Start);
    steam_lbl.set_wrap(true);

    let detected =
        crate::sync::effective_save_folders(&[], &launcher_pfx, steam_pfx_opt.as_deref());
    let det_info = if detected.is_empty() {
        "Détection auto : rien trouvé (ajoutez un dossier ou interrogez PCGamingWiki).".to_string()
    } else {
        format!("Détection auto : {}", detected.join(" — "))
    };
    let det_lbl = Label::new(Some(&det_info));
    det_lbl.set_halign(Align::Start);
    det_lbl.set_wrap(true);

    let paths: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(game.save_paths.clone()));
    let paths_title = Label::new(Some(
        "Dossiers de sauvegarde à synchroniser (relatifs au préfixe) :",
    ));
    paths_title.set_halign(Align::Start);
    paths_title.add_css_class("heading");
    let display = Label::new(Some(""));
    display.set_halign(Align::Start);
    display.set_wrap(true);
    display.add_css_class("monospace");
    refresh_sync_display(&display, &paths);

    let bar = GtkBox::new(Orientation::Horizontal, 8);

    let pick_btn = Button::with_label("📁 Parcourir…");
    let pfx_c = launcher_pfx;
    let paths_p = paths.clone();
    let disp_p = display.clone();
    let st_p = ctx.status.clone();
    pick_btn.connect_clicked(move |_| {
        let fdlg = FileDialog::new();
        fdlg.set_title("Choisir le dossier de sauvegarde (dans le préfixe)");
        let pfx2 = pfx_c.clone();
        let paths2 = paths_p.clone();
        let disp2 = disp_p.clone();
        let st2 = st_p.clone();
        fdlg.select_folder(
            Option::<&Window>::None,
            Option::<&gtk4::gio::Cancellable>::None,
            move |res| {
                if let Ok(file) = res
                    && let Some(abs) = file.path()
                {
                    match abs.strip_prefix(&pfx2) {
                        Ok(rel) => {
                            let rel = rel.to_string_lossy().into_owned();
                            {
                                let mut ps = paths2.borrow_mut();
                                if !ps.contains(&rel) {
                                    ps.push(rel);
                                }
                            }
                            refresh_sync_display(&disp2, &paths2);
                            st2.set_label("Dossier de sauvegarde ajouté.");
                        }
                        Err(_) => {
                            st2.set_label("Le dossier doit résider dans le préfixe du jeu.");
                        }
                    }
                }
            },
        );
    });

    let wiki_btn = Button::with_label("🌐 PCGamingWiki");
    let name_w = game.name.clone();
    let paths_w = paths.clone();
    let disp_w = display.clone();
    let st_w = ctx.status.clone();
    wiki_btn.connect_clicked(move |btn| {
        btn.set_sensitive(false);
        btn.set_label("⏳ PCGamingWiki…");
        st_w.set_label("Recherche des dossiers de sauvegarde sur PCGamingWiki…");
        let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
        let n_thread = name_w.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::sync::fetch_wiki_save_paths(&n_thread));
        });
        let rx = Rc::new(RefCell::new(rx));
        let paths2 = paths_w.clone();
        let disp2 = disp_w.clone();
        let st2 = st_w.clone();
        let wb2 = btn.clone();
        gtk4::glib::timeout_add_local(Duration::from_millis(200), move || {
            use std::sync::mpsc::TryRecvError;
            match rx.borrow_mut().try_recv() {
                Ok(found) => {
                    wb2.set_label("🌐 PCGamingWiki");
                    wb2.set_sensitive(true);
                    if found.is_empty() {
                        st2.set_label("PCGamingWiki : aucun chemin de sauvegarde trouvé.");
                    } else {
                        {
                            let mut ps = paths2.borrow_mut();
                            for p in &found {
                                if !ps.contains(p) {
                                    ps.push(p.clone());
                                }
                            }
                        }
                        refresh_sync_display(&disp2, &paths2);
                        st2.set_label(&format!(
                            "PCGamingWiki : {} chemin(s) ajouté(s).",
                            found.len()
                        ));
                    }
                    gtk4::glib::ControlFlow::Break
                }
                Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                Err(_) => {
                    wb2.set_label("🌐 PCGamingWiki");
                    wb2.set_sensitive(true);
                    gtk4::glib::ControlFlow::Break
                }
            }
        });
    });

    let clear_btn = Button::with_label("🗑 Tout effacer");
    let paths_cl = paths.clone();
    let disp_cl = display.clone();
    clear_btn.connect_clicked(move |_| {
        paths_cl.borrow_mut().clear();
        refresh_sync_display(&disp_cl, &paths_cl);
    });

    bar.append(&pick_btn);
    bar.append(&wiki_btn);
    bar.append(&clear_btn);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(Align::End);
    let close_btn = Button::with_label("Fermer");
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    let save_btn = Button::with_label("💾 Enregistrer");
    save_btn.add_css_class("suggested-action");
    let sc = sync_combo.clone();
    let exe = game.exe.clone();
    let c = ctx.clone();
    let w_save = win.clone();
    save_btn.connect_clicked(move |_| {
        let sync = sc.selected() == 1;
        let sp = paths.borrow().clone();
        {
            let mut gb = c.games.borrow_mut();
            if let Some(gm) = gb
                .games
                .iter_mut()
                .find(|x| crate::library::same_exe_path(&x.exe, &exe))
            {
                gm.sync_steam = sync;
                gm.save_paths = sp;
            }
            let _ = gb.save(&c.root);
        }
        c.status.set_label(if sync {
            "✓ Synchro Steam activée (avec protection anti-écrasement)."
        } else {
            "Synchro Steam désactivée."
        });
        c.refresh();
        w_save.close();
    });

    hbar.append(&close_btn);
    hbar.append(&save_btn);

    content.append(&sync_combo);
    content.append(&steam_lbl);
    content.append(&det_lbl);
    content.append(&paths_title);
    content.append(&display);
    content.append(&bar);
    content.append(&hbar);
    win.set_child(Some(&content));
    win.present();
}
