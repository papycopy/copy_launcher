// ============================================================================
// ui/dialogs/trainer.rs — recherche manuelle et téléchargement de trainers FLiNG
// ============================================================================

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Entry, Label, ListBox, Orientation, ScrolledWindow, Window,
};

use crate::config::Game;
use crate::ui::actions::UiCtx;

pub fn open_trainer_search_window(ctx: &UiCtx, game: &Game) {
    let exe_stem = ctx.root.resolve_game_key(&game.exe);
    let win = Window::new();
    win.set_title(Some(&format!("Trainers FLiNG — {}", game.name)));
    win.set_default_size(760, 520);
    win.set_modal(true);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_margin_top(14);
    content.set_margin_bottom(14);

    let head = Label::new(Some(
        "Recherche d'un trainer FLiNG — affinez la requête si besoin :",
    ));
    head.set_halign(Align::Start);
    head.set_wrap(true);

    let qbar = GtkBox::new(Orientation::Horizontal, 8);
    let entry = Entry::new();
    entry.set_hexpand(true);
    entry.set_text(&game.name);
    let go_btn = Button::with_label("🔍 Rechercher");
    go_btn.add_css_class("suggested-action");
    qbar.append(&entry);
    qbar.append(&go_btn);

    let info = Label::new(Some(""));
    info.set_halign(Align::Start);
    info.set_wrap(true);

    let scroll = ScrolledWindow::default();
    scroll.set_vexpand(true);
    let lbox = ListBox::default();
    lbox.set_selection_mode(gtk4::SelectionMode::None);
    scroll.set_child(Some(&lbox));

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(Align::End);
    let close_btn = Button::with_label("Fermer");
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });
    hbar.append(&close_btn);

    content.append(&head);
    content.append(&qbar);
    content.append(&info);
    content.append(&scroll);
    content.append(&hbar);
    win.set_child(Some(&content));
    win.present();

    let picker_rows: Rc<RefCell<Vec<GtkBox>>> = Rc::new(RefCell::new(Vec::new()));

    go_btn.connect_clicked({
        let c = ctx.clone();
        let key = exe_stem.clone();
        let info2 = info.clone();
        let lbox2 = lbox.clone();
        let pr2 = picker_rows.clone();
        let e = entry.clone();
        move |_| {
            let q = e.text().trim().to_string();
            if !q.is_empty() {
                run_trainer_search(&c, &key, &q, &info2, &lbox2, &pr2);
            }
        }
    });

    entry.connect_activate({
        let c = ctx.clone();
        let key = exe_stem.clone();
        let info2 = info.clone();
        let lbox2 = lbox.clone();
        let pr2 = picker_rows.clone();
        move |e| {
            let q = e.text().trim().to_string();
            if !q.is_empty() {
                run_trainer_search(&c, &key, &q, &info2, &lbox2, &pr2);
            }
        }
    });

    run_trainer_search(ctx, &exe_stem, &game.name, &info, &lbox, &picker_rows);
}

fn run_trainer_search(
    ctx: &UiCtx,
    exe_key: &str,
    query: &str,
    info: &Label,
    lbox: &ListBox,
    picker_rows: &Rc<RefCell<Vec<GtkBox>>>,
) {
    {
        let mut pr = picker_rows.borrow_mut();
        for r in pr.drain(..) {
            match r.parent() {
                Some(p) => lbox.remove(&p),
                None => lbox.remove(&r),
            }
        }
    }
    info.set_label("Recherche en cours sur FLiNG…");
    let qmsg = query.to_string();
    let qthread = query.to_string();
    let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
    std::thread::spawn(move || {
        let _ = tx.send(crate::trainer::find_pages(&qthread));
    });

    let rx = Rc::new(RefCell::new(rx));
    let ctx = ctx.clone();
    let exe_key = exe_key.to_string();
    let info = info.clone();
    let lbox = lbox.clone();
    let picker_rows = picker_rows.clone();

    gtk4::glib::timeout_add_local(Duration::from_millis(250), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(pages) => {
                if pages.is_empty() {
                    info.set_label(&format!(
                        "Aucun article FLiNG trouvé pour « {qmsg} » — essayez une requête plus courte."
                    ));
                } else {
                    info.set_label(&format!(
                        "{} article(s) trouvé(s) — cliquez sur « Télécharger » :",
                        pages.len()
                    ));
                    for page in pages {
                        let row = build_trainer_result_row(&ctx, &exe_key, &page);
                        picker_rows.borrow_mut().push(row.clone());
                        lbox.append(&row);
                    }
                }
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(_) => gtk4::glib::ControlFlow::Break,
        }
    });
}

fn build_trainer_result_row(ctx: &UiCtx, exe_key: &str, page: &str) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    row.set_margin_top(6);
    row.set_margin_bottom(6);

    let vb = GtkBox::new(Orientation::Vertical, 2);
    vb.set_hexpand(true);
    let pt = crate::trainer::page_title(page);
    let t = Label::new(Some(&pt));
    t.set_hexpand(true);
    t.set_xalign(0.0);
    t.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    t.set_tooltip_text(Some(&pt));

    let ul = Label::new(Some(page));
    ul.add_css_class("dim-label");
    ul.set_hexpand(true);
    ul.set_xalign(0.0);
    ul.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    ul.set_tooltip_text(Some(page));
    vb.append(&t);
    vb.append(&ul);

    let dl_btn = Button::with_label("⬇ Télécharger");
    dl_btn.set_valign(Align::Center);
    dl_btn.connect_clicked({
        let page = page.to_string();
        let key = exe_key.to_string();
        let c = ctx.clone();
        move |btn| {
            btn.set_sensitive(false);
            btn.set_label("⏳ Téléchargement…");
            c.status.set_label(&format!(
                "Téléchargement : {}",
                crate::trainer::page_title(&page)
            ));
            let (tx, rx) = std::sync::mpsc::channel::<Result<PathBuf, String>>();
            let r_thread = c.root.clone();
            let k_thread = key.clone();
            let p_thread = page.clone();
            std::thread::spawn(move || {
                let res = crate::trainer::fetch_trainer_from_page(&r_thread, &k_thread, &p_thread)
                    .map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
            });
            let rx = Rc::new(RefCell::new(rx));
            let btn2 = btn.clone();
            let c2 = c.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(250), move || {
                use std::sync::mpsc::TryRecvError;
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(p)) => {
                        c2.status
                            .set_label(&format!("Trainer installé : {}", p.display()));
                        btn2.set_label("✓ Installé");
                        c2.refresh();
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        c2.status
                            .set_label(&format!("Échec du téléchargement : {e}"));
                        btn2.set_label("⬇ Télécharger");
                        btn2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(_) => {
                        btn2.set_label("⬇ Télécharger");
                        btn2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        }
    });

    row.append(&vb);
    row.append(&dl_btn);
    row
}
