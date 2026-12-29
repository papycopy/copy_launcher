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
    BusyWin, open_edit_game_window, open_folder_in_file_manager, open_launch_options_window,
    open_log_window, open_remove_game_dialog, open_sync_conflict_dialog, open_sync_window,
    open_trainer_search_window,
};
use super::impulse_ui;
use super::metadata_win;
use crate::config::{AppRoot, Game, GameList};
use crate::prefix::SyncLaunchPolicy;

pub type Rows = Rc<RefCell<Vec<GtkBox>>>;
pub type Running = Rc<RefCell<HashMap<String, (u32, Option<u32>, Instant)>>>;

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

pub type LaunchFn = Rc<dyn Fn(Option<PathBuf>, Option<PathBuf>)>;
pub type ImpulseLaunchFn = Rc<dyn Fn(Option<PathBuf>, &Button)>;
pub type ButtonActionFn = Rc<dyn Fn(&Button)>;
pub type SimpleActionFn = Rc<dyn Fn()>;

/// Ensemble complet d'actions attachées à une carte Grille ou une ligne Liste.
pub struct GameActions {
    pub on_launch: LaunchFn,
    pub on_launch_impulse: ImpulseLaunchFn,
    pub on_stop: SimpleActionFn,
    pub on_toggle_fav: SimpleActionFn,
    pub on_info: Rc<dyn Fn()>,
    pub on_edit: SimpleActionFn,
    pub on_open_game_dir: SimpleActionFn,
    pub on_open_prefix_dir: SimpleActionFn,
    pub on_download_trainer: ButtonActionFn,
    pub on_find_trainer: SimpleActionFn,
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
            .insert(key_str, (0, None, Instant::now() - Duration::from_secs(30)));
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
        Rc::new(move |sel_proton, sel_trainer| {
            prelaunch_unified(&c, &g, sel_proton, sel_trainer, false);
        })
    };

    let on_launch_impulse: ImpulseLaunchFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move |sel_proton, btn| {
            if crate::impulse::is_installed(&c.root) {
                prelaunch_unified(&c, &g, sel_proton, None, true);
            } else {
                let parent_win = btn.root().and_then(|rt| rt.downcast::<Window>().ok());
                let after_install: Rc<dyn Fn()> = {
                    let c_after = c.clone();
                    let g_after = g.clone();
                    let p_after = sel_proton.clone();
                    Rc::new(move || {
                        prelaunch_unified(&c_after, &g_after, p_after.clone(), None, true);
                    })
                };
                impulse_ui::open_impulse_missing_dialog(
                    parent_win.as_ref(),
                    &c.root,
                    &g.name,
                    &c.status,
                    c.refresh_cb(),
                    Some(after_install),
                );
            }
        })
    };

    let on_stop: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || stop_running_game(&c, &g))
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

    let on_download_trainer: ButtonActionFn = {
        let c = ctx.clone();
        let n = game.name.clone();
        let key = ctx.root.resolve_game_key(&game.exe);
        Rc::new(move |btn| {
            btn.set_sensitive(false);
            c.status.set_label(&format!(
                "Téléchargement du trainer FLiNG pour « {n} » en cours…"
            ));
            spawn_trainer_download(&c, key.clone(), n.clone(), Some(btn.clone()));
        })
    };

    let on_find_trainer: SimpleActionFn = {
        let c = ctx.clone();
        let g = game.clone();
        Rc::new(move || open_trainer_search_window(&c, &g))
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
        on_launch_impulse,
        on_stop,
        on_toggle_fav,
        on_info,
        on_edit,
        on_open_game_dir,
        on_open_prefix_dir,
        on_download_trainer,
        on_find_trainer,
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
    let elapsed_opt = ctx
        .running
        .borrow_mut()
        .remove(&key)
        .map(|(gpid, tpid, started)| {
            crate::prefix::stop_prefix(&pfx, game.proton.as_deref().map(Path::new));
            if gpid > 0 {
                crate::prefix::stop(gpid);
            }
            if let Some(tp) = tpid {
                crate::prefix::stop(tp);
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

pub fn spawn_trainer_download(
    ctx: &UiCtx,
    dir_key: String,
    title: String,
    btn_to_reenable: Option<Button>,
) {
    let (tx, rx) = std::sync::mpsc::channel::<Result<PathBuf, String>>();
    let r_thread = ctx.root.clone();
    std::thread::spawn(move || {
        let res = crate::trainer::fetch_trainer_named(&r_thread, &dir_key, &title)
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(res);
    });
    let rx = Rc::new(RefCell::new(rx));
    let c = ctx.clone();
    gtk4::glib::timeout_add_local(Duration::from_millis(250), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(Ok(p)) => {
                if let Some(b) = &btn_to_reenable {
                    b.set_sensitive(true);
                }
                c.status
                    .set_label(&format!("Trainer FLiNG installé : {}", p.display()));
                c.refresh();
                gtk4::glib::ControlFlow::Break
            }
            Ok(Err(e)) => {
                if let Some(b) = &btn_to_reenable {
                    b.set_sensitive(true);
                }
                c.status.set_label(&format!(
                    "Trainer FLiNG non trouvé automatiquement ({e}) — utilisez « 🔎 Chercher un autre Trainer »."
                ));
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(_) => {
                if let Some(b) = &btn_to_reenable {
                    b.set_sensitive(true);
                }
                gtk4::glib::ControlFlow::Break
            }
        }
    });
}

// ----------------------------------------------------------------------------
// Chaîne unifiée de pré-vol au lancement :
//   1. Nettoyage préventif du préfixe (avec sauvegarde auto) si Proton a changé ;
//   2. Détection de conflit de sauvegardes si le préfixe local est plus récent que Steam ;
//   3. Avertissement / démarrage automatique du client Steam si fermé ;
//   4. Lancement effectif (jeu + trainer FLiNG, ou Impulse + jeu).
// ----------------------------------------------------------------------------

fn prelaunch_unified(
    ctx: &UiCtx,
    game0: &Game,
    sel_proton: Option<PathBuf>,
    sel_trainer: Option<PathBuf>,
    with_impulse: bool,
) {
    let mut g = game0.clone();
    g.proton = sel_proton.map(|p| p.to_string_lossy().into_owned());
    let saved_proton = ctx
        .games
        .borrow()
        .games
        .iter()
        .find(|x| crate::library::same_exe_path(&x.exe, &g.exe))
        .and_then(|x| x.proton.clone());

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
                sync_conflict_gate(&c_clean, &g_next, sel_trainer.clone(), with_impulse);
            },
            move || c_cancel.refresh(),
        );
        return;
    }

    sync_conflict_gate(ctx, &g, sel_trainer, with_impulse);
}

fn sync_conflict_gate(ctx: &UiCtx, game: &Game, sel_trainer: Option<PathBuf>, with_impulse: bool) {
    if crate::prefix::has_newer_local_saves_conflict(&ctx.root, game) {
        let c = ctx.clone();
        let g = game.clone();
        open_sync_conflict_dialog(&game.name, move |chosen_policy| {
            steam_gate_then_execute(&c, &g, sel_trainer.clone(), with_impulse, chosen_policy);
        });
    } else {
        steam_gate_then_execute(
            ctx,
            game,
            sel_trainer,
            with_impulse,
            SyncLaunchPolicy::SafeAuto,
        );
    }
}

fn steam_gate_then_execute(
    ctx: &UiCtx,
    game: &Game,
    sel_trainer: Option<PathBuf>,
    with_impulse: bool,
    policy: SyncLaunchPolicy,
) {
    if crate::prefix::is_steam_game(&game.exe) && !crate::prefix::steam_client_running() {
        let appid = crate::prefix::steam_appid(&game.exe);
        let c = ctx.clone();
        let g = game.clone();
        open_steam_client_confirm(game, appid, move || {
            execute_launch(&c, &g, sel_trainer, with_impulse, policy);
        });
    } else {
        execute_launch(ctx, game, sel_trainer, with_impulse, policy);
    }
}

fn execute_launch(
    ctx: &UiCtx,
    game: &Game,
    sel_trainer: Option<PathBuf>,
    with_impulse: bool,
    policy: SyncLaunchPolicy,
) {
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

    if with_impulse {
        execute_impulse_launch(ctx, game, policy);
    } else {
        execute_normal_launch(ctx, game, sel_trainer, policy);
    }
}

fn execute_normal_launch(
    ctx: &UiCtx,
    game: &Game,
    sel_trainer: Option<PathBuf>,
    policy: SyncLaunchPolicy,
) {
    match crate::prefix::launch_with_policy(&ctx.root, game, policy) {
        Ok(pid) => {
            let resolved_trainer =
                sel_trainer.or_else(|| crate::trainer::find_latest_trainer(&ctx.root, &game.exe));
            let key = game.exe.to_string_lossy().into_owned();
            ctx.running
                .borrow_mut()
                .insert(key.clone(), (pid, None, Instant::now()));
            ctx.refresh();

            if let Some(tr_path) = resolved_trainer {
                ctx.status.set_label(&format!(
                    "« {} » lancé (pid {pid}) — lancement du trainer FLiNG dans 2,5 s…",
                    game.name
                ));
                let c = ctx.clone();
                let g_c = game.clone();
                gtk4::glib::timeout_add_local(Duration::from_millis(2500), move || {
                    if c.running.borrow().contains_key(&key) {
                        let tr =
                            crate::trainer::spawn_trainer(&c.root, &g_c, Some(tr_path.as_path()));
                        if let Some(entry) = c.running.borrow_mut().get_mut(&key) {
                            entry.1 = tr;
                        }
                        if let Some(tpid) = tr {
                            c.status.set_label(&format!(
                                "« {} » lancé (pid {pid}) — trainer FLiNG actif (pid {tpid})",
                                g_c.name
                            ));
                        }
                    }
                    gtk4::glib::ControlFlow::Break
                });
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

fn execute_impulse_launch(ctx: &UiCtx, game: &Game, policy: SyncLaunchPolicy) {
    let first_setup = crate::impulse::needs_first_setup(&ctx.root, game);
    let busy = first_setup.then(|| {
        BusyWin::show(
            "Lancement d'Impulse",
            &format!(
                "Premier lancement d'Impulse + « {} » : préparation du préfixe Proton \
(liens AppData partagés, polices)… le navigateur WebView2 peut s'installer au premier démarrage.",
                game.name
            ),
        )
    });
    let (tx, rx) = std::sync::mpsc::channel::<Result<u32, String>>();
    let r2 = ctx.root.clone();
    let g2c = game.clone();
    std::thread::spawn(move || {
        let res = crate::impulse::launch_with_game_and_policy(
            &r2,
            &g2c,
            g2c.proton.as_deref().map(Path::new),
            policy,
        )
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send(res);
    });
    ctx.status
        .set_label(&format!("Lancement d'Impulse + « {} »…", game.name));
    let rx = Rc::new(RefCell::new(rx));
    let c = ctx.clone();
    let key = game.exe.to_string_lossy().into_owned();
    let gname = game.name.clone();
    gtk4::glib::timeout_add_local(Duration::from_millis(250), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(Ok(pid)) => {
                if let Some(b) = &busy {
                    b.close();
                }
                c.running
                    .borrow_mut()
                    .insert(key.clone(), (pid, None, Instant::now()));
                c.status
                    .set_label(&format!("Impulse + « {gname} » lancés (pid {pid})"));
                c.refresh();
                gtk4::glib::ControlFlow::Break
            }
            Ok(Err(e)) => {
                if let Some(b) = &busy {
                    b.close();
                }
                c.status.set_label(&format!("Impulse : {e}"));
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(_) => {
                if let Some(b) = &busy {
                    b.close();
                }
                gtk4::glib::ControlFlow::Break
            }
        }
    });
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
