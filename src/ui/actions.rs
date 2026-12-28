// ============================================================================
// ui/actions.rs — contrôleur d'actions unifié partagé entre la vue Grille
//   et la vue Liste : zéro duplication, zéro divergence de comportement.
// ============================================================================

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Label, ListBox, Orientation, Window};

use super::dialogs::{
    BusyWin, open_cheats_window, open_edit_game_window, open_folder_in_file_manager,
    open_launch_options_window, open_log_window, open_remove_game_dialog,
    open_sync_conflict_dialog, open_sync_window,
};
use super::metadata_win;
use crate::config::{AppRoot, Game, GameList};
use crate::prefix::SyncLaunchPolicy;

pub type Rows = Rc<RefCell<Vec<GtkBox>>>;
pub type Running = Rc<RefCell<HashMap<String, (u32, Instant)>>>;

/// Contexte UI partagé éliminant les signatures à 8+ arguments.
#[derive(Clone)]
pub struct UiCtx {
    pub root: AppRoot,
    pub games: Rc<RefCell<GameList>>,
    pub list: ListBox,
    pub status: Label,
    pub rows: Rows,
    pub running: Running,
}

impl UiCtx {
    pub fn refresh(&self) {
        super::refresh_library(self);
    }

    pub fn refresh_cb(&self) -> Rc<dyn Fn()> {
        let ctx = self.clone();
        Rc::new(move || ctx.refresh())
    }
}

pub type LaunchFn = Rc<dyn Fn(Option<PathBuf>)>;
pub type SimpleActionFn = Rc<dyn Fn()>;

/// Ensemble complet d'actions attachées à une carte Grille ou une ligne Liste.
pub struct GameActions {
    pub on_launch: LaunchFn,
    pub on_stop: SimpleActionFn,
    pub on_cheats: SimpleActionFn,
    pub on_toggle_fav: SimpleActionFn,
    pub on_info: Rc<dyn Fn()>,
    pub on_edit: SimpleActionFn,
    pub on_open_game_dir: SimpleActionFn,
    pub on_open_prefix_dir: SimpleActionFn,
    pub on_sync: SimpleActionFn,
    pub on_log: SimpleActionFn,
    pub on_launch_opts: SimpleActionFn,
    pub on_remove: SimpleActionFn,
    pub on_refresh: Rc<dyn Fn()>,
}

pub fn check_and_track_running(root: &AppRoot, game: &Game, running: &Running) -> bool {
    let key_str = game.exe.to_string_lossy().into_owned();
    if running.borrow().contains_key(&key_str) {
        return true;
    }
    let pfx_dir = root.game_prefix(&game.exe);
    if pfx_dir.exists() && crate::prefix::game_process_running(&pfx_dir, &game.exe) {
        running
            .borrow_mut()
            .insert(key_str, (0, Instant::now() - Duration::from_secs(30)));
        true
    } else {
        false
    }
}

pub fn build_game_actions(ctx: &UiCtx, game: &Game) -> GameActions {
    let on_refresh = ctx.refresh_cb();

    let on_launch: LaunchFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move |sel_proton| {
            prelaunch_unified(&c, &g, sel_proton);
        })
    };

    let on_stop: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || stop_running_game(&c, &g))
    };

    let on_cheats: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || {
            let _ = open_cheats_window(&c, &g);
        })
    };

    let on_toggle_fav: SimpleActionFn = {
        let c = ctx.clone();
        let exe = game.exe.clone();
        let gname = game.name.clone();
        Rc::new(move || {
            let mut fav_now = false;
            {
                let mut gb = c.games.borrow_mut();
                if let Some(gm) = gb
                    .games
                    .iter_mut()
                    .find(|x| crate::library::same_exe_path(&x.exe, &exe))
                {
                    gm.favorite = !gm.favorite;
                    fav_now = gm.favorite;
                }
                let _ = gb.save(&c.root);
            }
            c.status.set_label(&if fav_now {
                format!("★ « {gname} » épinglé dans vos favoris.")
            } else {
                format!("« {gname} » retiré des favoris.")
            });
            c.refresh();
        })
    };

    let on_info: Rc<dyn Fn()> = {
        let r = ctx.root.clone();
        let g = game.clone();
        let on_ref = on_refresh.clone();
        Rc::new(move || {
            let cb = on_ref.clone();
            metadata_win::open_info_window(&r, &g, move || (cb)());
        })
    };

    let on_edit: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || open_edit_game_window(&c, &g))
    };

    let on_open_game_dir: SimpleActionFn = {
        let exe = game.exe.clone();
        let st = ctx.status.clone();
        Rc::new(move || {
            if let Some(dir) = exe.parent() {
                open_folder_in_file_manager(dir, &st);
            }
        })
    };

    let on_open_prefix_dir: SimpleActionFn = {
        let pfx = ctx.root.game_prefix(&game.exe);
        let st = ctx.status.clone();
        Rc::new(move || open_folder_in_file_manager(&pfx, &st))
    };

    let on_sync: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || open_sync_window(&c, &g))
    };

    let on_log: SimpleActionFn = {
        let r = ctx.root.clone();
        let g = game.clone();
        Rc::new(move || open_log_window(&r, &g))
    };

    let on_launch_opts: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || open_launch_options_window(&c, &g))
    };

    let on_remove: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || open_remove_game_dialog(&c, &g))
    };

    GameActions {
        on_launch,
        on_stop,
        on_cheats,
        on_toggle_fav,
        on_info,
        on_edit,
        on_open_game_dir,
        on_open_prefix_dir,
        on_sync,
        on_log,
        on_launch_opts,
        on_remove,
        on_refresh,
    }
}

pub fn stop_running_game(ctx: &UiCtx, game: &Game) {
    let pfx = ctx.root.game_prefix(&game.exe);
    let key = game.exe.to_string_lossy().into_owned();
    crate::cheats::stop_live_session(&game.exe);
    let elapsed_opt = ctx
        .running
        .borrow_mut()
        .remove(&key)
        .map(|(gpid, started)| {
            crate::prefix::stop_prefix(&pfx, game.proton.as_deref().map(Path::new));
            if gpid > 0 {
                crate::prefix::stop(gpid);
            }
            started.elapsed().as_secs()
        });

    if let Some(secs) = elapsed_opt {
        if secs >= 5 {
            ctx.games
                .borrow_mut()
                .record_session(&game.exe, secs, &ctx.root);
        }
    } else {
        crate::prefix::stop_prefix(&pfx, game.proton.as_deref().map(Path::new));
    }
    ctx.status.set_label(&format!(
        "« {} » arrêté (processus du préfixe terminés).",
        game.name
    ));
    ctx.refresh();
}

// ----------------------------------------------------------------------------
// Chaîne unifiée de pré-vol au lancement :
//   1. Nettoyage préventif du préfixe (avec sauvegarde auto) si Proton a changé ;
//   2. Détection de conflit de sauvegardes si le préfixe local est plus récent que Steam ;
//   3. Avertissement / démarrage automatique du client Steam si fermé ;
//   4. Lancement effectif (avec hooks moteur & cheats mémoire open-source pré-activés).
// ----------------------------------------------------------------------------

fn prelaunch_unified(ctx: &UiCtx, game0: &Game, sel_proton: Option<PathBuf>) {
    let mut g = ctx
        .games
        .borrow()
        .games
        .iter()
        .find(|x| crate::library::same_exe_path(&x.exe, &game0.exe))
        .cloned()
        .unwrap_or_else(|| game0.clone());
    let saved_proton = g.proton.clone();
    g.proton = sel_proton.map(|p| p.to_string_lossy().into_owned());

    let prefix_dir = ctx.root.game_prefix(&g.exe);
    if saved_proton != g.proton
        && prefix_dir.exists()
        && !crate::prefix::game_process_running(&prefix_dir, &g.exe)
    {
        let label_of = |s: Option<&String>| -> String {
            match s {
                Some(p) => Path::new(p)
                    .parent()
                    .and_then(|d| d.file_name())
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.clone()),
                None => "auto (détection)".to_string(),
            }
        };
        let c_clean = ctx.clone();
        let c_cancel = ctx.clone();
        let g_next = g.clone();
        open_proton_clean_confirm(
            &g.name,
            &prefix_dir,
            &label_of(saved_proton.as_ref()),
            &label_of(g.proton.as_ref()),
            move || {
                match c_clean.root.backup_and_reset_prefix(&g_next) {
                    Ok(Some(bdir)) => c_clean.status.set_label(&format!(
                        "Préfixe « {} » nettoyé (sauvegardes copiées dans {}) — recréation au lancement.",
                        g_next.name,
                        bdir.display()
                    )),
                    _ => c_clean.status.set_label(&format!(
                        "Préfixe « {} » nettoyé (changement de Proton) — recréation au lancement.",
                        g_next.name
                    )),
                }
                sync_conflict_gate(&c_clean, &g_next);
            },
            move || c_cancel.refresh(),
        );
        return;
    }

    sync_conflict_gate(ctx, &g);
}

fn sync_conflict_gate(ctx: &UiCtx, game: &Game) {
    if crate::prefix::has_newer_local_saves_conflict(&ctx.root, game) {
        let c = ctx.clone();
        let g = game.clone();
        open_sync_conflict_dialog(&game.name, move |chosen_policy| {
            steam_gate_then_execute(&c, &g, chosen_policy);
        });
    } else {
        steam_gate_then_execute(ctx, game, SyncLaunchPolicy::SafeAuto);
    }
}

fn steam_gate_then_execute(ctx: &UiCtx, game: &Game, policy: SyncLaunchPolicy) {
    if crate::prefix::is_steam_game(&game.exe) && !crate::prefix::steam_client_running() {
        let appid = crate::prefix::steam_appid(&game.exe);
        let c = ctx.clone();
        let g = game.clone();
        open_steam_client_confirm(game, appid, move || {
            execute_launch(&c, &g, policy);
        });
    } else {
        execute_launch(ctx, game, policy);
    }
}

fn execute_launch(ctx: &UiCtx, game: &Game, policy: SyncLaunchPolicy) {
    {
        let mut gb = ctx.games.borrow_mut();
        if let Some(gm) = gb
            .games
            .iter_mut()
            .find(|x| crate::library::same_exe_path(&x.exe, &game.exe))
        {
            gm.proton = game.proton.clone();
        }
        let _ = gb.save(&ctx.root);
    }

    match crate::prefix::launch_with_policy(&ctx.root, game, policy) {
        Ok(pid) => {
            let key = game.exe.to_string_lossy().into_owned();
            ctx.running.borrow_mut().insert(key, (pid, Instant::now()));
            let sum = crate::cheats::summarize_game_cheats(&ctx.root, game);
            ctx.refresh();
            if sum.active_count > 0 {
                ctx.status.set_label(&format!(
                    "« {} » lancé (pid {pid}) — {} cheat(s) open-source actif(s).",
                    game.name, sum.active_count
                ));
            } else {
                ctx.status
                    .set_label(&format!("« {} » lancé (pid {pid})", game.name));
            }
        }
        Err(e) => ctx
            .status
            .set_label(&format!("Lancement impossible : {e:#}")),
    }
}

fn open_steam_client_confirm(
    game: &Game,
    appid: Option<String>,
    on_continue: impl FnOnce() + 'static,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Client Steam non lancé"));
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);
    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let head = Label::new(Some("⚠ Le client Steam n'est pas lancé"));
    head.add_css_class("title-3");
    head.set_xalign(0.0);
    content.append(&head);
    let appid_txt = appid.map(|a| format!(" (AppID {a})")).unwrap_or_default();
    let msg = Label::new(Some(&format!(
        "« {}{} » est un jeu Steam.\n\n\
Sans le client Steam actif en arrière-plan, l'initialisation SteamAPI peut figer \
le jeu avant le menu principal.",
        game.name, appid_txt
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(gtk4::Align::End);
    let cancel = Button::with_label("Annuler");
    cancel.connect_clicked({
        let dlg = dlg.clone();
        move |_| dlg.close()
    });
    let on_continue = Rc::new(RefCell::new(Some(on_continue)));
    let start_steam_btn = Button::with_label("🚀 Démarrer Steam et lancer");
    start_steam_btn.add_css_class("suggested-action");
    start_steam_btn.set_visible(crate::deps::have("steam"));
    start_steam_btn.connect_clicked({
        let dlg = dlg.clone();
        let on_cont = on_continue.clone();
        let gname = game.name.clone();
        move |_| {
            dlg.close();
            if !crate::prefix::start_steam_background() {
                if let Some(f) = on_cont.borrow_mut().take() {
                    f();
                }
                return;
            }
            let busy = BusyWin::show(
                "Démarrage du client Steam",
                &format!("Démarrage de Steam en arrière-plan avant « {gname} »…"),
            );
            let ticks = Rc::new(RefCell::new(0u32));
            let ready_ticks = Rc::new(RefCell::new(0u32));
            let on_cont2 = on_cont.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(500), move || {
                let mut t = ticks.borrow_mut();
                *t += 1;
                if crate::prefix::steam_client_running() {
                    let mut rt = ready_ticks.borrow_mut();
                    *rt += 1;
                    if *rt >= 6 {
                        busy.close();
                        if let Some(f) = on_cont2.borrow_mut().take() {
                            f();
                        }
                        return gtk4::glib::ControlFlow::Break;
                    }
                }
                if *t >= 40 {
                    busy.close();
                    if let Some(f) = on_cont2.borrow_mut().take() {
                        f();
                    }
                    return gtk4::glib::ControlFlow::Break;
                }
                gtk4::glib::ControlFlow::Continue
            });
        }
    });

    let go = Button::with_label("Lancer quand même");
    go.connect_clicked({
        let dlg = dlg.clone();
        move |_| {
            dlg.close();
            if let Some(f) = on_continue.borrow_mut().take() {
                f();
            }
        }
    });
    hbar.append(&cancel);
    hbar.append(&go);
    hbar.append(&start_steam_btn);
    content.append(&hbar);
    dlg.set_child(Some(&content));
    dlg.present();
}

fn open_proton_clean_confirm(
    game_name: &str,
    prefix_dir: &Path,
    old_proton: &str,
    new_proton: &str,
    on_clean: impl FnOnce() + 'static,
    on_cancel: impl FnOnce() + 'static,
) {
    let dlg = Window::new();
    dlg.set_title(Some("Changement de version Proton"));
    dlg.set_default_size(560, -1);
    dlg.set_resizable(false);
    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let head = Label::new(Some("⚠ Changement de version Proton détecté"));
    head.add_css_class("title-3");
    head.set_xalign(0.0);
    content.append(&head);
    let msg = Label::new(Some(&format!(
        "Le préfixe de « {game_name} » utilisait {old_proton} et va basculer vers {new_proton}.\n\n\
Pour éviter toute corruption (« Prefix has an invalid version?! »), Copy Launcher va \
sauvegarder vos dossiers de saves détectés dans backups/ puis recréer un préfixe propre."
    )));
    msg.set_wrap(true);
    msg.set_xalign(0.0);
    content.append(&msg);
    let path_lbl = Label::new(Some(&prefix_dir.to_string_lossy()));
    path_lbl.add_css_class("dim-label");
    path_lbl.set_wrap(true);
    path_lbl.set_xalign(0.0);
    content.append(&path_lbl);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(gtk4::Align::End);
    let on_cancel_rc = RefCell::new(Some(on_cancel));
    let on_clean_rc = RefCell::new(Some(on_clean));
    let cancel = Button::with_label("Annuler");
    cancel.connect_clicked({
        let dlg = dlg.clone();
        move |_| {
            dlg.close();
            if let Some(f) = on_cancel_rc.borrow_mut().take() {
                f();
            }
        }
    });
    let go = Button::with_label("Sauvegarder et recréer");
    go.add_css_class("suggested-action");
    go.connect_clicked({
        let dlg = dlg.clone();
        move |_| {
            dlg.close();
            if let Some(f) = on_clean_rc.borrow_mut().take() {
                f();
            }
        }
    });
    hbar.append(&cancel);
    hbar.append(&go);
    content.append(&hbar);
    dlg.set_child(Some(&content));
    dlg.present();
}
