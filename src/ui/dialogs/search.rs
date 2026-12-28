// ============================================================================
// ui/dialogs/search.rs — scan ASYNCHRONE des bibliothèques (Steam, Heroic,
//   Lutris, Bottles, Faugus) sans blocage GTK4, avec bouton « + Tout importer »
//   et file de téléchargement bornée pour éviter toute saturation réseau.
// ============================================================================

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Entry, Label, ListBox, Orientation,
    ScrolledWindow, Spinner, Window,
};

use crate::config::{AppRoot, Game};
use crate::library::{FoundGame, NativeLinuxSteamGame};
use crate::ui::actions::{UiCtx, spawn_trainer_download};
use crate::ui::metadata_win;
use crate::ui::tex_cache::invalidate_textures;

type ScanPayload = (Vec<FoundGame>, Vec<NativeLinuxSteamGame>);

pub fn open_search_window(parent: &ApplicationWindow, ctx: &UiCtx) {
    let win = Window::new();
    win.set_title(Some("Rechercher des jeux installés…"));
    win.set_default_size(840, 540);
    win.set_transient_for(Some(parent));
    win.set_modal(true);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_margin_top(14);
    content.set_margin_bottom(14);

    let top_row = GtkBox::new(Orientation::Horizontal, 10);
    let head = Label::new(Some(
        "Jeux détectés dans Steam, Heroic, Lutris, Bottles et Faugus :",
    ));
    head.set_halign(Align::Start);
    head.set_hexpand(true);
    head.set_wrap(true);

    let import_all_btn = Button::with_label("+ Tout importer");
    import_all_btn.add_css_class("suggested-action");
    import_all_btn.set_sensitive(false);
    import_all_btn.set_tooltip_text(Some(
        "Ajoute en un clic tous les jeux affichés qui ne sont pas encore dans votre bibliothèque",
    ));
    top_row.append(&head);
    top_row.append(&import_all_btn);

    let entry = Entry::new();
    entry.set_placeholder_text(Some(
        "Filtrer par titre, source (Steam / Heroic / Lutris / Bottles / Faugus) ou chemin…",
    ));
    entry.set_hexpand(true);

    let status_row = GtkBox::new(Orientation::Horizontal, 8);
    let spinner = Spinner::new();
    spinner.start();
    let info = Label::new(Some(
        "Analyse asynchrone de vos disques et lanceurs en cours…",
    ));
    info.set_halign(Align::Start);
    info.set_wrap(true);
    status_row.append(&spinner);
    status_row.append(&info);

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

    content.append(&top_row);
    content.append(&entry);
    content.append(&status_row);
    content.append(&scroll);
    content.append(&hbar);
    win.set_child(Some(&content));
    win.present();

    // Scan asynchrone dans un thread dédié (zéro gel UI même sur disques externes lents)
    let (tx, rx) = std::sync::mpsc::channel::<ScanPayload>();
    std::thread::spawn(move || {
        let found = crate::library::scan_all();
        let native = crate::library::scan_steam_linux_native();
        let _ = tx.send((found, native));
    });

    let rx = Rc::new(RefCell::new(rx));
    let all_games: Rc<RefCell<Vec<FoundGame>>> = Rc::new(RefCell::new(Vec::new()));
    let native_games: Rc<RefCell<Vec<NativeLinuxSteamGame>>> = Rc::new(RefCell::new(Vec::new()));
    let rows_tracker: Rc<RefCell<Vec<GtkBox>>> = Rc::new(RefCell::new(Vec::new()));

    entry.connect_changed({
        let all_c = all_games.clone();
        let nat_c = native_games.clone();
        let ctx_c = ctx.clone();
        let info_c = info.clone();
        let lbox_c = lbox.clone();
        let rt_c = rows_tracker.clone();
        let imp_c = import_all_btn.clone();
        move |e| {
            let q = e.text().to_string();
            rebuild_found_list(RebuildListArgs {
                all: &all_c.borrow(),
                native_linux: &nat_c.borrow(),
                q: &q,
                ctx: &ctx_c,
                info: &info_c,
                lbox: &lbox_c,
                rows: &rt_c,
                import_all_btn: &imp_c,
            });
        }
    });

    import_all_btn.connect_clicked({
        let all_c = all_games.clone();
        let nat_c = native_games.clone();
        let entry_c = entry.clone();
        let ctx_c = ctx.clone();
        let info_c = info.clone();
        let lbox_c = lbox.clone();
        let rt_c = rows_tracker.clone();
        move |btn| {
            let ql = entry_c.text().trim().to_lowercase();
            let to_import: Vec<FoundGame> = {
                let gb = ctx_c.games.borrow();
                all_c
                    .borrow()
                    .iter()
                    .filter(|g| {
                        (ql.is_empty()
                            || g.name.to_lowercase().contains(&ql)
                            || g.source.to_lowercase().contains(&ql)
                            || g.exe.to_string_lossy().to_lowercase().contains(&ql))
                            && !gb
                                .games
                                .iter()
                                .any(|existing| crate::library::same_exe_path(&existing.exe, &g.exe))
                    })
                    .cloned()
                    .collect()
            };
            if to_import.is_empty() {
                return;
            }
            let added_games: Vec<Game> = {
                let mut gb = ctx_c.games.borrow_mut();
                let mut added = Vec::with_capacity(to_import.len());
                for fg in &to_import {
                    let g = Game::with_name(fg.name.clone(), fg.exe.clone());
                    let _ = crate::metadata::seed_covers_from_local_steam_cache(&ctx_c.root, &g.exe);
                    gb.games.push(g.clone());
                    added.push(g);
                }
                let _ = gb.save(&ctx_c.root);
                added
            };
            btn.set_sensitive(false);
            ctx_c.status.set_label(&format!(
                "✓ {} jeu(x) importé(s) — récupération séquentielle des métadonnées et trainers en arrière-plan…",
                added_games.len()
            ));
            ctx_c.refresh();
            let q = entry_c.text().to_string();
            rebuild_found_list(RebuildListArgs {
                all: &all_c.borrow(),
                native_linux: &nat_c.borrow(),
                q: &q,
                ctx: &ctx_c,
                info: &info_c,
                lbox: &lbox_c,
                rows: &rt_c,
                import_all_btn: btn,
            });
            spawn_batch_enrichment_queue(ctx_c.clone(), added_games);
        }
    });

    let win_c = win;
    let ctx_poll = ctx.clone();
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok((found, native)) => {
                spinner.stop();
                spinner.set_visible(false);
                win_c.set_title(Some(&format!(
                    "Rechercher un jeu — {} détecté(s)",
                    found.len()
                )));
                *all_games.borrow_mut() = found;
                *native_games.borrow_mut() = native;
                let q = entry.text().to_string();
                rebuild_found_list(RebuildListArgs {
                    all: &all_games.borrow(),
                    native_linux: &native_games.borrow(),
                    q: &q,
                    ctx: &ctx_poll,
                    info: &info,
                    lbox: &lbox,
                    rows: &rows_tracker,
                    import_all_btn: &import_all_btn,
                });
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(TryRecvError::Disconnected) => {
                spinner.stop();
                spinner.set_visible(false);
                gtk4::glib::ControlFlow::Break
            }
        }
    });
}

/// File séquentielle d'arrière-plan pour enrichir un lot de jeux importés (évite de lancer
/// 30 processus `curl` concurrents lors d'un « + Tout importer »).
fn spawn_batch_enrichment_queue(ctx: UiCtx, games: Vec<Game>) {
    let (tx, rx) = std::sync::mpsc::channel::<usize>();
    let root_th: AppRoot = ctx.root.clone();
    std::thread::spawn(move || {
        for (idx, g) in games.into_iter().enumerate() {
            let _ = crate::metadata::fetch_for_game(&root_th, &g);
            let key = root_th.resolve_game_key(&g.exe);
            let _ = crate::trainer::fetch_trainer_named(&root_th, &key, &g.name);
            let _ = tx.send(idx + 1);
        }
    });

    let rx = Rc::new(RefCell::new(rx));
    let meta_dir = crate::metadata::metadata_dir(&ctx.root);
    gtk4::glib::timeout_add_local(Duration::from_millis(350), move || {
        use std::sync::mpsc::TryRecvError;
        let mut updated = false;
        loop {
            match rx.borrow_mut().try_recv() {
                Ok(_done_count) => updated = true,
                Err(TryRecvError::Empty) => {
                    if updated {
                        invalidate_textures(Some(&meta_dir));
                        ctx.refresh();
                    }
                    return gtk4::glib::ControlFlow::Continue;
                }
                Err(TryRecvError::Disconnected) => {
                    invalidate_textures(Some(&meta_dir));
                    ctx.refresh();
                    return gtk4::glib::ControlFlow::Break;
                }
            }
        }
    });
}

struct RebuildListArgs<'a> {
    all: &'a [FoundGame],
    native_linux: &'a [NativeLinuxSteamGame],
    q: &'a str,
    ctx: &'a UiCtx,
    info: &'a Label,
    lbox: &'a ListBox,
    rows: &'a Rc<RefCell<Vec<GtkBox>>>,
    import_all_btn: &'a Button,
}

fn rebuild_found_list(a: RebuildListArgs<'_>) {
    {
        let mut pr = a.rows.borrow_mut();
        for r in pr.drain(..) {
            match r.parent() {
                Some(p) => a.lbox.remove(&p),
                None => a.lbox.remove(&r),
            }
        }
    }
    let ql = a.q.trim().to_lowercase();
    let matches: Vec<&FoundGame> = a
        .all
        .iter()
        .filter(|g| {
            ql.is_empty()
                || g.name.to_lowercase().contains(&ql)
                || g.source.to_lowercase().contains(&ql)
                || g.exe.to_string_lossy().to_lowercase().contains(&ql)
        })
        .collect();
    let native_matches: Vec<&NativeLinuxSteamGame> = a
        .native_linux
        .iter()
        .filter(|g| {
            ql.is_empty()
                || g.name.to_lowercase().contains(&ql)
                || "steam".contains(&ql)
                || g.dir.to_string_lossy().to_lowercase().contains(&ql)
        })
        .collect();

    let importable_count = {
        let gb = a.ctx.games.borrow();
        matches
            .iter()
            .filter(|fg| {
                !gb.games
                    .iter()
                    .any(|g| crate::library::same_exe_path(&g.exe, &fg.exe))
            })
            .count()
    };
    a.import_all_btn.set_sensitive(importable_count > 0);
    if importable_count > 0 {
        a.import_all_btn
            .set_label(&format!("+ Tout importer ({importable_count})"));
    } else {
        a.import_all_btn.set_label("✓ Tout est importé");
    }

    if matches.is_empty() && native_matches.is_empty() {
        if ql.is_empty() {
            a.info.set_label(
                "Aucun jeu Windows (.exe) détecté dans Steam, Heroic, Lutris, Bottles ou Faugus.",
            );
        } else {
            a.info
                .set_label(&format!("Aucun jeu ne correspond à « {} ».", a.q.trim()));
        }
        return;
    }

    a.info.set_label(&format!(
        "{} jeu(x) Windows (.exe) détecté(s){}",
        matches.len(),
        if native_matches.is_empty() {
            String::new()
        } else {
            format!(" (+ {} en version Linux native)", native_matches.len())
        }
    ));

    for fg in matches {
        let row = GtkBox::new(Orientation::Horizontal, 10);
        row.set_margin_top(6);
        row.set_margin_bottom(6);
        let src = Label::new(Some(fg.source));
        src.add_css_class("list-meta-pill");
        src.set_valign(Align::Center);

        let vb = GtkBox::new(Orientation::Vertical, 2);
        vb.set_hexpand(true);
        let nm = Label::new(Some(&fg.name));
        nm.set_hexpand(true);
        nm.set_xalign(0.0);
        nm.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        nm.set_tooltip_text(Some(&fg.name));
        let ex = Label::new(Some(&fg.exe.display().to_string()));
        ex.add_css_class("dim-label");
        ex.set_hexpand(true);
        ex.set_xalign(0.0);
        ex.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        ex.set_tooltip_text(Some(&fg.exe.display().to_string()));
        vb.append(&nm);
        vb.append(&ex);

        let already = a
            .ctx
            .games
            .borrow()
            .games
            .iter()
            .any(|g| crate::library::same_exe_path(&g.exe, &fg.exe));
        let add_btn = Button::with_label(if already { "✓ Ajouté" } else { "+ Ajouter" });
        add_btn.set_valign(Align::Center);
        add_btn.set_sensitive(!already);
        add_btn.connect_clicked({
            let fg = fg.clone();
            let c = a.ctx.clone();
            move |btn| {
                let exe_key = c.root.resolve_game_key(&fg.exe);
                {
                    let mut gb = c.games.borrow_mut();
                    if gb
                        .games
                        .iter()
                        .any(|g| crate::library::same_exe_path(&g.exe, &fg.exe))
                    {
                        return;
                    }
                    let _ = crate::metadata::seed_covers_from_local_steam_cache(&c.root, &fg.exe);
                    gb.games
                        .push(Game::with_name(fg.name.clone(), fg.exe.clone()));
                    if let Err(e) = gb.save(&c.root) {
                        c.status
                            .set_label(&format!("Erreur d'enregistrement : {e}"));
                        return;
                    }
                }
                btn.set_sensitive(false);
                btn.set_label("✓ Ajouté");
                c.status.set_label(&format!(
                    "« {} » ajouté — métadonnées et trainer FLiNG en cours…",
                    fg.name
                ));
                c.refresh();
                let added_game = Game::with_name(fg.name.clone(), fg.exe.clone());
                let c_meta = c.clone();
                metadata_win::ensure_game_metadata_async(c.root.clone(), added_game, move |res| {
                    if res.is_ok() {
                        c_meta.refresh();
                    }
                });
                spawn_trainer_download(&c, exe_key, fg.name.clone(), None);
            }
        });

        row.append(&src);
        row.append(&vb);
        row.append(&add_btn);
        a.rows.borrow_mut().push(row.clone());
        a.lbox.append(&row);
    }

    for ng in native_matches {
        let row = GtkBox::new(Orientation::Horizontal, 10);
        row.set_margin_top(6);
        row.set_margin_bottom(6);
        let src = Label::new(Some("Steam"));
        src.add_css_class("list-meta-pill");
        src.set_valign(Align::Center);
        let vb = GtkBox::new(Orientation::Vertical, 2);
        vb.set_hexpand(true);
        let nm = Label::new(Some(&ng.name));
        nm.set_hexpand(true);
        nm.set_xalign(0.0);
        nm.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let hint = Label::new(Some(
            "Version Linux native (sans .exe) — activer Proton dans Steam (Propriétés → Compatibilité) pour obtenir le .exe Windows",
        ));
        hint.add_css_class("dim-label");
        hint.set_hexpand(true);
        hint.set_xalign(0.0);
        hint.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        vb.append(&nm);
        vb.append(&hint);

        let badge = Button::with_label("Linux natif");
        badge.set_sensitive(false);
        badge.set_valign(Align::Center);
        row.append(&src);
        row.append(&vb);
        row.append(&badge);
        a.rows.borrow_mut().push(row.clone());
        a.lbox.append(&row);
    }
}
