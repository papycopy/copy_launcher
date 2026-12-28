// ============================================================================
// ui/dialogs/cheats.rs — fenêtre « Cheats & Modificateurs Open-Source » d'un jeu
//   - Affiche immédiatement les cheats intégrés au moteur (Unreal 4/5 RE-UE4SS,
//     Unity BepInEx + UnityExplorer F7, Supergiant Lua Hades) sans table externe ;
//   - Permet de chercher dans 9 dépôts GitHub .CT (~6 500+ tables) avec barre
//     de recherche libre, d'importer un .CT/.json ou de scanner /proc/<pid>/mem.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Entry, Expander, FileDialog, FileFilter, Label,
    Orientation, ScrolledWindow, Separator, Spinner, Switch, Window,
};

use crate::cheats::{
    self, CheatEntry, CheatTarget, CheatValueType, GameEngine, LiveScanner, RemoteCtHit, ScanHit,
};
use crate::config::{Game, slug};
use crate::ui::actions::UiCtx;

fn ct_json_filter() -> Option<FileFilter> {
    let f = FileFilter::new();
    f.set_name(Some("Tables de cheats ouvertes (.ct, .json)"));
    f.add_pattern("*.ct");
    f.add_pattern("*.CT");
    f.add_pattern("*.json");
    Some(f)
}

pub fn open_cheats_window(ctx: &UiCtx, game: &Game) -> Window {
    let current_game: Rc<RefCell<Game>> = Rc::new(RefCell::new(
        ctx.games
            .borrow()
            .games
            .iter()
            .find(|g| crate::library::same_exe_path(&g.exe, &game.exe))
            .cloned()
            .unwrap_or_else(|| game.clone()),
    ));

    let win = Window::builder()
        .title(format!("Cheats & Modificateurs — {}", game.name))
        .default_width(760)
        .default_height(610)
        .modal(true)
        .build();

    let root_box = GtkBox::new(Orientation::Vertical, 10);
    root_box.set_margin_start(18);
    root_box.set_margin_end(18);
    root_box.set_margin_top(14);
    root_box.set_margin_bottom(14);

    let live_card = GtkBox::new(Orientation::Vertical, 4);
    live_card.add_css_class("deps-card");

    let sum0 = cheats::summarize_game_cheats(&ctx.root, &current_game.borrow());
    let engine_lbl = Label::new(Some(&format!(
        "Moteur détecté : {}  •  Cheats open-source natifs Linux",
        sum0.engine.label()
    )));
    engine_lbl.set_xalign(0.0);
    engine_lbl.add_css_class("heading");

    let live_state_lbl = Label::default();
    live_state_lbl.set_xalign(0.0);
    live_state_lbl.set_wrap(true);

    let live_pid: Rc<Cell<Option<u32>>> = Rc::new(Cell::new(None));
    let update_live_banner = {
        let root_c = ctx.root.clone();
        let exe_c = game.exe.clone();
        let lbl = live_state_lbl.clone();
        let pid_cell = live_pid.clone();
        let ac = sum0.anticheat;
        Rc::new(move || {
            if let Some(ac_name) = ac {
                pid_cell.set(None);
                lbl.set_label(&format!(
                    "🛡 Protection anti-cheat détectée ({ac_name}) : écriture mémoire et hooks DLL désactivés par sécurité."
                ));
                return;
            }
            let pfx = root_c.game_prefix(&exe_c);
            if let Some(pid) = crate::prefix::find_game_pid(&pfx, &exe_c) {
                pid_cell.set(Some(pid));
                lbl.set_label(&format!(
                    "● Jeu en cours d'exécution (PID {pid}) — toute activation ou modification ci-dessous s'applique en direct !"
                ));
            } else {
                pid_cell.set(None);
                lbl.set_label(
                    "⏸ Jeu arrêté — cochez vos cheats maintenant : ils s'activeront dès le lancement (et restent pilotables en plein jeu).",
                );
            }
        })
    };
    update_live_banner();

    live_card.append(&engine_lbl);
    live_card.append(&live_state_lbl);
    root_box.append(&live_card);

    {
        let w_weak = win.downgrade();
        let upd = update_live_banner;
        gtk4::glib::timeout_add_local(Duration::from_millis(1500), move || {
            if w_weak.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            upd();
            gtk4::glib::ControlFlow::Continue
        });
    }

    let feedback_lbl = Label::default();
    feedback_lbl.set_xalign(0.0);
    feedback_lbl.set_wrap(true);
    feedback_lbl.add_css_class("dim-label");

    // --- Section 1 : Module moteur open-source (RE-UE4SS / BepInEx+UnityExplorer / Lua) ---
    let unlocker_sw_opt: Rc<RefCell<Option<Switch>>> = Rc::new(RefCell::new(None));
    let deploy_engine_async: Rc<dyn Fn()> = {
        let c = ctx.clone();
        let cg = current_game.clone();
        let fb = feedback_lbl.clone();
        let eng = sum0.engine;
        Rc::new(move || {
            if !eng.supports_unlocker() || eng == GameEngine::SupergiantLua {
                return;
            }
            fb.set_label(
                "Téléchargement / déploiement du module moteur open-source depuis GitHub…",
            );
            let (tx, rx) = mpsc::channel::<Result<(), String>>();
            let r_th = c.root.clone();
            let exe_th = cg.borrow().exe.clone();
            std::thread::spawn(move || {
                let res = cheats::ensure_unlocker_installed(&r_th, &exe_th, eng)
                    .map(|_| ())
                    .map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
            });
            let rx = Rc::new(RefCell::new(rx));
            let fb2 = fb.clone();
            let c2 = c.clone();
            let cg2 = cg.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(120), move || {
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(())) => {
                        let g_snap = cg2.borrow().clone();
                        cheats::sync_live_session_for_game(&c2.root, &g_snap);
                        fb2.set_label("✓ Module open-source déployé et synchronisé avec le jeu.");
                        c2.refresh();
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        fb2.set_label(&format!("⚠ Déploiement différé au lancement ({e})"));
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
                }
            });
        })
    };

    if let Some(unlocker_title) = sum0.engine.unlocker_title()
        && sum0.anticheat.is_none()
    {
        let unlocker_card = GtkBox::new(Orientation::Horizontal, 12);
        unlocker_card.add_css_class("deps-card");

        let u_vbox = GtkBox::new(Orientation::Vertical, 3);
        u_vbox.set_hexpand(true);
        let u_head = Label::new(Some(&format!("🔓 {unlocker_title}")));
        u_head.set_xalign(0.0);
        u_head.add_css_class("heading");

        let deployed_now = cheats::is_unlocker_deployed(&game.exe);
        let u_sub = Label::new(Some(if deployed_now {
            "✓ Installé sur ce jeu — console développeur & cheats moteurs prêts"
        } else {
            "S'installe automatiquement dès que vous activez ce switch ou l'un des cheats intégrés ci-dessous"
        }));
        u_sub.set_xalign(0.0);
        u_sub.set_wrap(true);
        u_sub.add_css_class("dim-label");
        u_vbox.append(&u_head);
        u_vbox.append(&u_sub);

        let u_sw = Switch::new();
        u_sw.set_valign(Align::Center);
        u_sw.set_active(
            current_game.borrow().use_engine_unlocker
                || cheats::has_any_builtin_enabled(&current_game.borrow()),
        );
        *unlocker_sw_opt.borrow_mut() = Some(u_sw.clone());

        u_sw.connect_state_set({
            let c = ctx.clone();
            let cg = current_game.clone();
            let u_sub_c = u_sub;
            let deploy_fn = deploy_engine_async.clone();
            move |sw, active| {
                sw.set_state(active);
                {
                    let mut g_mut = cg.borrow_mut();
                    g_mut.use_engine_unlocker = active;
                    if !active {
                        g_mut.enabled_cheats.retain(|id| !cheats::is_builtin_id(id));
                    }
                    let mut gb = c.games.borrow_mut();
                    if let Some(slot) = gb
                        .games
                        .iter_mut()
                        .find(|x| crate::library::same_exe_path(&x.exe, &g_mut.exe))
                    {
                        slot.use_engine_unlocker = active;
                        slot.enabled_cheats = g_mut.enabled_cheats.clone();
                    }
                    let _ = gb.save(&c.root);
                }
                c.refresh();

                if active {
                    u_sub_c.set_label("✓ Activé — déploiement du module open-source…");
                    deploy_fn();
                } else {
                    let removed = cheats::remove_deployed_unlocker(&cg.borrow().exe).unwrap_or(0);
                    u_sub_c.set_label(&format!(
                        "Désactivé ({removed} fichier(s) retiré(s) proprement)."
                    ));
                    c.refresh();
                }
                gtk4::glib::Propagation::Stop
            }
        });

        unlocker_card.append(&u_vbox);
        unlocker_card.append(&u_sw);
        root_box.append(&unlocker_card);
    }

    // --- Section 2 : Barre d'actions & liste unifiée (Cheats intégrés + Tables .CT/.json) ---
    let bar_row = GtkBox::new(Orientation::Horizontal, 8);
    let sec_title = Label::new(Some("Cheats activables (avant ou pendant le jeu) :"));
    sec_title.set_xalign(0.0);
    sec_title.set_hexpand(true);
    sec_title.add_css_class("heading");

    let gh_btn = Button::with_label("🌐 Chercher table .CT (GitHub)");
    let import_btn = Button::with_label("📂 Importer .CT / .json…");
    bar_row.append(&sec_title);
    bar_row.append(&gh_btn);
    bar_row.append(&import_btn);
    root_box.append(&bar_row);

    // Panneau de recherche GitHub interactif (9 dépôts, barre de filtre libre)
    let gh_panel = GtkBox::new(Orientation::Vertical, 6);
    gh_panel.set_visible(false);
    gh_panel.add_css_class("deps-card");
    let gh_search_row = GtkBox::new(Orientation::Horizontal, 6);
    let gh_query_entry = Entry::new();
    gh_query_entry.set_hexpand(true);
    gh_query_entry.set_text(&game.name);
    gh_query_entry.set_placeholder_text(Some("Titre du jeu ou mot-clé (ex : ff7, hogwarts, drg)…"));
    let gh_go_btn = Button::with_label("🔎 Chercher");
    gh_go_btn.add_css_class("suggested-action");
    let gh_hide_btn = Button::with_label("✕");
    gh_search_row.append(&gh_query_entry);
    gh_search_row.append(&gh_go_btn);
    gh_search_row.append(&gh_hide_btn);
    let gh_results_box = GtkBox::new(Orientation::Vertical, 5);
    gh_panel.append(&gh_search_row);
    gh_panel.append(&gh_results_box);
    root_box.append(&gh_panel);

    gh_hide_btn.connect_clicked({
        let gp = gh_panel.clone();
        move |_| gp.set_visible(false)
    });

    let entries_vbox = GtkBox::new(Orientation::Vertical, 6);
    let scroll = ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_min_content_height(195);
    scroll.set_child(Some(&entries_vbox));
    root_box.append(&scroll);

    let rebuild_entries: Rc<dyn Fn()> = {
        let ev = entries_vbox;
        let c = ctx.clone();
        let cg = current_game.clone();
        let fb = feedback_lbl.clone();
        let usw = unlocker_sw_opt;
        let deploy_fn = deploy_engine_async;
        let locked = sum0.anticheat.is_some();
        let eng = sum0.engine;
        Rc::new(move || {
            while let Some(ch) = ev.first_child() {
                ev.remove(&ch);
            }
            let exe = cg.borrow().exe.clone();
            let builtins = cheats::builtin_entries_for_engine(eng);
            let local_entries = cheats::load_all_local_entries(&c.root, &exe);
            let overrides = cheats::load_value_overrides(&c.root, &exe);

            let rctx = EntryRowCtx {
                ctx: &c,
                current_game: &cg,
                overrides: &overrides,
                locked,
                feedback: &fb,
                unlocker_sw: &usw,
                deploy_engine: &deploy_fn,
            };

            if !builtins.is_empty() {
                let cap = Label::new(Some(&format!(
                    "✨ Cheats intégrés automatiquement pour {} (sans table .CT externe) :",
                    eng.label()
                )));
                cap.set_xalign(0.0);
                cap.add_css_class("field-caption");
                ev.append(&cap);
                for entry in &builtins {
                    ev.append(&build_cheat_entry_row(entry, &rctx));
                }
            }

            if !local_entries.is_empty() {
                let cap = Label::new(Some("📋 Tables .CT / .json & adresses personnalisées :"));
                cap.set_xalign(0.0);
                cap.set_margin_top(6);
                cap.add_css_class("field-caption");
                ev.append(&cap);
                for entry in &local_entries {
                    ev.append(&build_cheat_entry_row(entry, &rctx));
                }
            } else if builtins.is_empty() {
                let empty = Label::new(Some(
                    "Ce jeu utilise un moteur propriétaire personnalisé (ni Unreal Engine, ni Unity).\n\
• Cliquez sur « 🌐 Chercher table .CT (GitHub) » ou « 📂 Importer .CT / .json… » si vous avez une table ;\n\
• Ou lancez le jeu et ouvrez le « 🔬 Scanner mémoire temps réel » ci-dessous pour trouver et figer votre Or, vos PV ou vos Munitions en quelques secondes !",
                ));
                empty.set_xalign(0.0);
                empty.set_wrap(true);
                empty.add_css_class("dim-label");
                empty.set_margin_top(10);
                empty.set_margin_bottom(10);
                ev.append(&empty);
            }
        })
    };
    rebuild_entries();

    import_btn.connect_clicked({
        let w = win.clone();
        let c = ctx.clone();
        let cg = current_game.clone();
        let reb = rebuild_entries.clone();
        let fb = feedback_lbl.clone();
        move |_| {
            let fd = FileDialog::new();
            fd.set_title("Importer une table .CT ou .json");
            fd.set_default_filter(ct_json_filter().as_ref());
            let c2 = c.clone();
            let cg2 = cg.clone();
            let reb2 = reb.clone();
            let fb2 = fb.clone();
            fd.open(
                Some(&w),
                Option::<&gtk4::gio::Cancellable>::None,
                move |res| {
                    if let Ok(file) = res
                        && let Some(src) = file.path()
                    {
                        let exe = cg2.borrow().exe.clone();
                        match cheats::import_cheat_file(&c2.root, &exe, &src) {
                            Ok((_dst, count, adv)) => {
                                if count > 0 {
                                    fb2.set_label(&format!(
                                        "✓ Table importée : {count} cheat(s) direct(s) ajouté(s)."
                                    ));
                                } else {
                                    fb2.set_label(&format!(
                                        "ℹ Table enregistrée ({adv} script(s) Auto-Assembler x86_64 avancés détectés — privilégiez les cheats moteurs intégrés ci-dessus ou le scanner mémoire live)."
                                    ));
                                }
                                reb2();
                                c2.refresh();
                            }
                            Err(e) => fb2.set_label(&format!("⚠ Import impossible : {e:#}")),
                        }
                    }
                },
            );
        }
    });

    let run_gh_search: Rc<dyn Fn()> = {
        let gp = gh_panel.clone();
        let gh_box = gh_results_box;
        let q_entry = gh_query_entry.clone();
        let go_btn = gh_go_btn.clone();
        let c = ctx.clone();
        let cg = current_game.clone();
        let reb = rebuild_entries.clone();
        let fb = feedback_lbl.clone();
        Rc::new(move || {
            gp.set_visible(true);
            go_btn.set_sensitive(false);
            while let Some(ch) = gh_box.first_child() {
                gh_box.remove(&ch);
            }
            let wait_row = GtkBox::new(Orientation::Horizontal, 8);
            let sp = Spinner::new();
            sp.start();
            let wl = Label::new(Some(
                "Indexation des 9 dépôts GitHub open-source (~6 500 tables .CT)…",
            ));
            wl.set_xalign(0.0);
            wait_row.append(&sp);
            wait_row.append(&wl);
            gh_box.append(&wait_row);

            let query = q_entry.text().trim().to_string();
            let use_exe = query.eq_ignore_ascii_case(&cg.borrow().name);
            let exe_opt = use_exe.then(|| cg.borrow().exe.clone());
            let (tx, rx) = mpsc::channel::<Result<Vec<RemoteCtHit>, String>>();
            let r_th = c.root.clone();
            std::thread::spawn(move || {
                let res =
                    cheats::refresh_remote_index_and_search(&r_th, &query, exe_opt.as_deref())
                        .map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
            });

            let rx = Rc::new(RefCell::new(rx));
            let go2 = go_btn.clone();
            let gh_box2 = gh_box.clone();
            let c2 = c.clone();
            let cg2 = cg.clone();
            let reb2 = reb.clone();
            let fb2 = fb.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(120), move || {
                match rx.borrow_mut().try_recv() {
                    Ok(res) => {
                        go2.set_sensitive(true);
                        c2.refresh();
                        populate_github_hits(&gh_box2, res, &c2, &cg2, &reb2, &fb2);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(TryRecvError::Disconnected) => {
                        go2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        })
    };

    gh_btn.connect_clicked({
        let f = run_gh_search.clone();
        move |_| f()
    });
    gh_go_btn.connect_clicked({
        let f = run_gh_search.clone();
        move |_| f()
    });
    gh_query_entry.connect_activate({
        let f = run_gh_search;
        move |_| f()
    });

    if sum0.anticheat.is_none() {
        let scanner_exp = build_live_scanner_expander(
            ctx,
            &current_game,
            &live_pid,
            &rebuild_entries,
            &feedback_lbl,
        );
        root_box.append(&Separator::new(Orientation::Horizontal));
        root_box.append(&scanner_exp);
    }

    root_box.append(&feedback_lbl);

    let footer = GtkBox::new(Orientation::Horizontal, 8);
    footer.set_halign(Align::End);
    let open_dir_btn = Button::with_label("📁 Dossier cheats du jeu");
    open_dir_btn.connect_clicked({
        let dir = ctx.root.game_cheats_dir(&game.exe);
        let st = ctx.status.clone();
        move |_| {
            let _ = std::fs::create_dir_all(&dir);
            super::open_folder_in_file_manager(&dir, &st);
        }
    });
    let close_btn = Button::with_label("Fermer");
    close_btn.add_css_class("suggested-action");
    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });
    footer.append(&open_dir_btn);
    footer.append(&close_btn);
    root_box.append(&footer);

    win.set_child(Some(&root_box));
    win.present();
    win
}

struct EntryRowCtx<'a> {
    ctx: &'a UiCtx,
    current_game: &'a Rc<RefCell<Game>>,
    overrides: &'a std::collections::HashMap<String, String>,
    locked: bool,
    feedback: &'a Label,
    unlocker_sw: &'a Rc<RefCell<Option<Switch>>>,
    deploy_engine: &'a Rc<dyn Fn()>,
}

fn build_cheat_entry_row(entry: &CheatEntry, rctx: &EntryRowCtx<'_>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 8);
    row.add_css_class("deps-card");

    let badge = Label::new(Some(entry.kind_badge()));
    badge.add_css_class(if cheats::is_builtin_id(&entry.id) {
        "list-meta-pill-cheats-active"
    } else {
        "list-meta-pill-cheats"
    });
    badge.set_valign(Align::Center);

    let desc = Label::new(Some(&entry.description));
    desc.set_xalign(0.0);
    desc.set_hexpand(true);
    desc.set_wrap(true);
    desc.set_valign(Align::Center);

    row.append(&badge);
    row.append(&desc);

    if let (Some(vtype), Some(def_val)) = (entry.value_type(), entry.default_value()) {
        let val_entry = Entry::new();
        val_entry.set_width_chars(8);
        val_entry.set_max_width_chars(12);
        val_entry.set_valign(Align::Center);
        val_entry.set_tooltip_text(Some(&format!(
            "Valeur cible ({}) — appuyez sur Entrée pour appliquer",
            vtype.short_label()
        )));
        let init_val = rctx
            .overrides
            .get(&entry.id)
            .map(String::as_str)
            .unwrap_or(def_val);
        val_entry.set_text(init_val);
        val_entry.set_sensitive(!rctx.locked);

        val_entry.connect_activate({
            let c = rctx.ctx.clone();
            let cg = rctx.current_game.clone();
            let eid = entry.id.clone();
            let fb = rctx.feedback.clone();
            move |e| {
                let txt = e.text().trim().to_string();
                if let Err(err) = vtype.parse_to_le_bytes(&txt) {
                    fb.set_label(&format!("⚠ Valeur invalide : {err}"));
                    return;
                }
                let g_snap = cg.borrow().clone();
                let _ = cheats::save_value_override(&c.root, &g_snap.exe, &eid, &txt);
                cheats::sync_live_session_for_game(&c.root, &g_snap);
                fb.set_label(&format!("✓ Valeur cible mise à jour ({txt})."));
            }
        });
        row.append(&val_entry);
    }

    let sw = Switch::new();
    sw.set_valign(Align::Center);
    sw.set_sensitive(!rctx.locked);
    let is_on = rctx
        .current_game
        .borrow()
        .enabled_cheats
        .iter()
        .any(|id| id == &entry.id);
    sw.set_active(is_on);

    sw.connect_state_set({
        let c = rctx.ctx.clone();
        let cg = rctx.current_game.clone();
        let eid = entry.id.clone();
        let edesc = entry.description.clone();
        let fb = rctx.feedback.clone();
        let usw = rctx.unlocker_sw.clone();
        let deploy_fn = rctx.deploy_engine.clone();
        move |s, active| {
            s.set_state(active);
            let is_builtin = cheats::is_builtin_id(&eid);
            let mut need_deploy = false;
            let g_snap = {
                let mut gm = cg.borrow_mut();
                if active {
                    if !gm.enabled_cheats.iter().any(|x| x == &eid) {
                        gm.enabled_cheats.push(eid.clone());
                    }
                    if is_builtin {
                        if !gm.use_engine_unlocker || !cheats::is_unlocker_deployed(&gm.exe) {
                            need_deploy = true;
                        }
                        gm.use_engine_unlocker = true;
                    }
                } else {
                    gm.enabled_cheats.retain(|x| x != &eid);
                }
                let mut gb = c.games.borrow_mut();
                if let Some(slot) = gb
                    .games
                    .iter_mut()
                    .find(|x| crate::library::same_exe_path(&x.exe, &gm.exe))
                {
                    slot.enabled_cheats = gm.enabled_cheats.clone();
                    slot.use_engine_unlocker = gm.use_engine_unlocker;
                }
                let _ = gb.save(&c.root);
                gm.clone()
            };

            if is_builtin
                && active
                && let Some(ref main_sw) = *usw.borrow()
            {
                main_sw.set_state(true);
                main_sw.set_active(true);
            }
            if need_deploy {
                deploy_fn();
            }
            cheats::sync_live_session_for_game(&c.root, &g_snap);
            c.refresh();
            fb.set_label(&if active {
                format!("✓ « {edesc} » activé.")
            } else {
                format!("« {edesc} » désactivé.")
            });
            gtk4::glib::Propagation::Stop
        }
    });

    row.append(&sw);
    row
}

fn populate_github_hits(
    gh_box: &GtkBox,
    res: Result<Vec<RemoteCtHit>, String>,
    ctx: &UiCtx,
    current_game: &Rc<RefCell<Game>>,
    rebuild_entries: &Rc<dyn Fn()>,
    feedback: &Label,
) {
    while let Some(ch) = gh_box.first_child() {
        gh_box.remove(&ch);
    }
    match res {
        Err(e) => {
            let lbl = Label::new(Some(&format!("⚠ Recherche GitHub indisponible : {e}")));
            lbl.set_xalign(0.0);
            lbl.set_wrap(true);
            gh_box.append(&lbl);
        }
        Ok(hits) if hits.is_empty() => {
            let lbl = Label::new(Some(
                "Aucune table .CT trouvée pour ces mots-clés dans les 9 dépôts GitHub indexés.\n\
💡 Astuce : utilisez directement les « ✨ Cheats intégrés » ci-dessous (actifs sans table .CT sur Unreal Engine, Unity et Hades), essayez un mot-clé court dans le champ ci-dessus, ou ouvrez le « 🔬 Scanner mémoire temps réel » en jeu.",
            ));
            lbl.set_xalign(0.0);
            lbl.set_wrap(true);
            lbl.add_css_class("dim-label");
            gh_box.append(&lbl);
        }
        Ok(hits) => {
            for hit in hits.into_iter().take(8) {
                let r = GtkBox::new(Orientation::Horizontal, 8);
                let title = Label::new(Some(&format!("{}  —  {}", hit.title, hit.repo)));
                title.set_xalign(0.0);
                title.set_hexpand(true);
                title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                title.set_tooltip_text(Some(&hit.path));
                let dl_btn = Button::with_label("⬇ Installer");
                dl_btn.add_css_class("suggested-action");

                dl_btn.connect_clicked({
                    let c = ctx.clone();
                    let exe = current_game.borrow().exe.clone();
                    let h = hit.clone();
                    let reb = rebuild_entries.clone();
                    let fb = feedback.clone();
                    move |b| {
                        b.set_sensitive(false);
                        fb.set_label(&format!("Téléchargement de « {} »…", h.title));
                        let (tx, rx) = mpsc::channel::<Result<(PathBuf, usize, usize), String>>();
                        let r_th = c.root.clone();
                        let h_th = h.clone();
                        let exe_th = exe.clone();
                        std::thread::spawn(move || {
                            let r = cheats::download_remote_ct(&r_th, &exe_th, &h_th)
                                .map_err(|e| format!("{e:#}"));
                            let _ = tx.send(r);
                        });
                        let rx = Rc::new(RefCell::new(rx));
                        let b2 = b.clone();
                        let c2 = c.clone();
                        let reb2 = reb.clone();
                        let fb2 = fb.clone();
                        gtk4::glib::timeout_add_local(Duration::from_millis(120), move || {
                            match rx.borrow_mut().try_recv() {
                                Ok(Ok((_p, cnt, adv))) => {
                                    b2.set_label("✓ Installée");
                                    if cnt > 0 {
                                        fb2.set_label(&format!(
                                            "✓ Table GitHub installée ({cnt} entrée(s) mémoire prête(s))."
                                        ));
                                    } else {
                                        fb2.set_label(&format!(
                                            "✓ Table enregistrée dans le dossier cheats du jeu ({adv} script(s) Auto-Assembler x86_64 détectés — utilisez les cheats moteurs intégrés ou le scanner live)."
                                        ));
                                    }
                                    reb2();
                                    c2.refresh();
                                    gtk4::glib::ControlFlow::Break
                                }
                                Ok(Err(e)) => {
                                    b2.set_sensitive(true);
                                    fb2.set_label(&format!("⚠ Téléchargement impossible : {e}"));
                                    gtk4::glib::ControlFlow::Break
                                }
                                Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                                Err(TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
                            }
                        });
                    }
                });

                r.append(&title);
                r.append(&dl_btn);
                gh_box.append(&r);
            }
        }
    }
}

fn build_live_scanner_expander(
    ctx: &UiCtx,
    current_game: &Rc<RefCell<Game>>,
    live_pid: &Rc<Cell<Option<u32>>>,
    rebuild_entries: &Rc<dyn Fn()>,
    feedback: &Label,
) -> Expander {
    let exp = Expander::new(Some(
        "🔬 Scanner mémoire temps réel (/proc/<pid>/mem — chercher & figer Or / PV / Munitions en jeu)",
    ));
    let vbox = GtkBox::new(Orientation::Vertical, 8);
    vbox.set_margin_top(8);

    let ctrl_row = GtkBox::new(Orientation::Horizontal, 6);
    let type_dd = DropDown::from_strings(&CheatValueType::LABELS);
    type_dd.set_selected(0);

    let val_entry = Entry::new();
    val_entry.set_placeholder_text(Some("Valeur actuelle en jeu (ex : 100)"));
    val_entry.set_hexpand(true);

    let first_btn = Button::with_label("1er Scan");
    let next_btn = Button::with_label("Affiner");
    next_btn.set_sensitive(false);
    let reset_btn = Button::with_label("Réinit.");

    ctrl_row.append(&type_dd);
    ctrl_row.append(&val_entry);
    ctrl_row.append(&first_btn);
    ctrl_row.append(&next_btn);
    ctrl_row.append(&reset_btn);
    vbox.append(&ctrl_row);

    let hits_info = Label::new(Some(
        "Fonctionne sur 100 % des jeux solo : lancez la partie, saisissez une valeur visible (or, PV, munitions), cliquez sur « 1er Scan », faites varier la valeur en jeu puis cliquez sur « Affiner ».",
    ));
    hits_info.set_xalign(0.0);
    hits_info.set_wrap(true);
    hits_info.add_css_class("dim-label");
    vbox.append(&hits_info);

    let hits_box = GtkBox::new(Orientation::Vertical, 4);
    vbox.append(&hits_box);

    let candidates: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));

    let render_hits: Rc<dyn Fn(u32, CheatValueType)> = {
        let hb = hits_box.clone();
        let cands = candidates.clone();
        let hi = hits_info.clone();
        let c = ctx.clone();
        let cg = current_game.clone();
        let reb = rebuild_entries.clone();
        let fb = feedback.clone();
        Rc::new(move |pid, vtype| {
            while let Some(ch) = hb.first_child() {
                hb.remove(&ch);
            }
            let total = cands.borrow().len();
            hi.set_label(&format!(
                "{total} adresse(s) correspondante(s) trouvée(s) dans le processus PID {pid}."
            ));
            let preview: Vec<ScanHit> = LiveScanner::read_preview(pid, &cands.borrow(), vtype, 8);
            for hit in preview {
                let r = GtkBox::new(Orientation::Horizontal, 6);
                let addr_lbl =
                    Label::new(Some(&format!("0x{:012X}  =  {}", hit.addr, hit.current)));
                addr_lbl.set_xalign(0.0);
                addr_lbl.add_css_class("monospace");
                addr_lbl.set_hexpand(true);

                let new_val = Entry::new();
                new_val.set_width_chars(8);
                new_val.set_text(vtype.default_freeze_value());

                let write_btn = Button::with_label("Écrire");
                write_btn.connect_clicked({
                    let nv = new_val.clone();
                    let fb2 = fb.clone();
                    let addr = hit.addr;
                    move |_| {
                        let txt = nv.text().trim().to_string();
                        match LiveScanner::write_single(pid, addr, vtype, &txt) {
                            Ok(()) => fb2.set_label(&format!("✓ 0x{addr:X} modifié à {txt}")),
                            Err(e) => fb2.set_label(&format!("⚠ Écriture refusée : {e:#}")),
                        }
                    }
                });

                let save_btn = Button::with_label("+ Figer en cheat");
                save_btn.connect_clicked({
                    let nv = new_val.clone();
                    let c2 = c.clone();
                    let cg2 = cg.clone();
                    let reb2 = reb.clone();
                    let fb2 = fb.clone();
                    let addr = hit.addr;
                    move |_| {
                        let txt = nv.text().trim().to_string();
                        let entry = CheatEntry {
                            id: format!("scan_{addr:x}_{}", slug(&txt)),
                            description: format!(
                                "Adresse figée 0x{addr:X} ({})",
                                vtype.short_label()
                            ),
                            target: CheatTarget::AbsoluteAddr {
                                addr,
                                value_type: vtype,
                                default_value: txt,
                            },
                        };
                        let exe = cg2.borrow().exe.clone();
                        if let Err(e) = cheats::save_custom_entry(&c2.root, &exe, entry.clone()) {
                            fb2.set_label(&format!("⚠ Sauvegarde impossible : {e:#}"));
                            return;
                        }
                        let g_snap = {
                            let mut gm = cg2.borrow_mut();
                            if !gm.enabled_cheats.contains(&entry.id) {
                                gm.enabled_cheats.push(entry.id.clone());
                            }
                            let mut gb = c2.games.borrow_mut();
                            if let Some(slot) = gb
                                .games
                                .iter_mut()
                                .find(|x| crate::library::same_exe_path(&x.exe, &gm.exe))
                            {
                                slot.enabled_cheats = gm.enabled_cheats.clone();
                            }
                            let _ = gb.save(&c2.root);
                            gm.clone()
                        };
                        cheats::sync_live_session_for_game(&c2.root, &g_snap);
                        reb2();
                        c2.refresh();
                        fb2.set_label("✓ Cheat ajouté et activé en temps réel !");
                    }
                });

                r.append(&addr_lbl);
                r.append(&new_val);
                r.append(&write_btn);
                r.append(&save_btn);
                hb.append(&r);
            }
        })
    };

    first_btn.connect_clicked({
        let lp = live_pid.clone();
        let td = type_dd.clone();
        let ve = val_entry.clone();
        let cands = candidates.clone();
        let nb = next_btn.clone();
        let hi = hits_info.clone();
        let rh = render_hits.clone();
        move |b| {
            let Some(pid) = lp.get() else {
                hi.set_label("⚠ Le jeu n'est pas en cours d'exécution — lancez-le d'abord pour scanner sa mémoire.");
                return;
            };
            let vtype = CheatValueType::from_index(td.selected());
            let query = ve.text().trim().to_string();
            if query.is_empty() {
                hi.set_label("Saisissez la valeur numérique à rechercher.");
                return;
            }
            b.set_sensitive(false);
            hi.set_label("Scan mémoire en cours…");
            let (tx, rx) = mpsc::channel::<Result<Vec<u64>, String>>();
            std::thread::spawn(move || {
                let res = LiveScanner::first_scan(pid, vtype, &query, 50_000)
                    .map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
            });
            let rx = Rc::new(RefCell::new(rx));
            let b2 = b.clone();
            let nb2 = nb.clone();
            let cands2 = cands.clone();
            let hi2 = hi.clone();
            let rh2 = rh.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(found)) => {
                        b2.set_sensitive(true);
                        nb2.set_sensitive(!found.is_empty());
                        *cands2.borrow_mut() = found;
                        rh2(pid, vtype);
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        b2.set_sensitive(true);
                        hi2.set_label(&format!("⚠ {e}"));
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(TryRecvError::Disconnected) => {
                        b2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        }
    });

    next_btn.connect_clicked({
        let lp = live_pid.clone();
        let td = type_dd;
        let ve = val_entry;
        let cands = candidates.clone();
        let hi = hits_info.clone();
        let rh = render_hits;
        move |b| {
            let Some(pid) = lp.get() else {
                hi.set_label("⚠ Le processus du jeu s'est terminé.");
                return;
            };
            let vtype = CheatValueType::from_index(td.selected());
            let query = ve.text().trim().to_string();
            let prev = cands.borrow().clone();
            match LiveScanner::next_scan(pid, &prev, vtype, &query) {
                Ok(filtered) => {
                    b.set_sensitive(!filtered.is_empty());
                    *cands.borrow_mut() = filtered;
                    rh(pid, vtype);
                }
                Err(e) => hi.set_label(&format!("⚠ {e:#}")),
            }
        }
    });

    reset_btn.connect_clicked({
        let cands = candidates;
        let hb = hits_box;
        let nb = next_btn;
        let hi = hits_info;
        move |_| {
            cands.borrow_mut().clear();
            while let Some(ch) = hb.first_child() {
                hb.remove(&ch);
            }
            nb.set_sensitive(false);
            hi.set_label("Scanner réinitialisé.");
        }
    });

    exp.set_child(Some(&vbox));
    exp
}
