// ============================================================================
// ui/impulse_ui.rs — chargement CSS, bannière Impulse masquable (`✕` persisté),
//   popups de progression annulables et section Impulse de « Dépendances ».
// ============================================================================

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Once};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, CssProvider, Image, Label,
    Orientation, ProgressBar, Window,
};

use crate::config::{self, AppRoot};
use crate::impulse::{self, ImpulseInstallEvent};

static IMPULSE_INSTALLING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static IMPULSE_BANNER: RefCell<Option<gtk4::glib::WeakRef<GtkBox>>> = const { RefCell::new(None) };
    static ACTIVE_INSTALL_WIN: RefCell<Option<gtk4::glib::WeakRef<Window>>> = const { RefCell::new(None) };
}

const APP_CSS: &str = include_str!("style.css");

/// Charge une seule fois la feuille de style CSS de Copy Launcher sur l'écran GTK4.
pub fn install_app_css() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        if let Some(display) = gtk4::gdk::Display::default() {
            let provider = CssProvider::new();
            provider.load_from_data(APP_CSS);
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
}

fn should_display_banner(root: &AppRoot) -> bool {
    !impulse::is_installed(root) && !config::load_impulse_banner_dismissed()
}

/// Bannière d'information affichée sous la barre d'outils lorsque Impulse n'est pas
/// installé et que l'utilisateur ne l'a pas masquée via le bouton `✕`.
pub fn build_impulse_banner(
    parent: &ApplicationWindow,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) -> GtkBox {
    let banner = GtkBox::new(Orientation::Horizontal, 10);
    banner.set_widget_name("impulse-banner");
    banner.add_css_class("impulse-banner");
    banner.set_visible(should_display_banner(root));

    let warn_icon = Image::from_icon_name("dialog-information-symbolic");
    warn_icon.set_pixel_size(18);
    warn_icon.set_valign(Align::Center);

    let text_col = GtkBox::new(Orientation::Vertical, 1);
    text_col.set_hexpand(true);
    text_col.set_valign(Align::Center);

    let title = Label::new(Some("Impulse n'est pas encore installé"));
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.add_css_class("impulse-banner-title");

    let sub = Label::new(Some(
        "Optionnel : installez Impulse en un clic pour activer le bouton bleu « I » (trainers Wand/WeMod + tables Cheat Engine).",
    ));
    sub.set_xalign(0.0);
    sub.set_wrap(true);
    sub.add_css_class("dim-label");

    text_col.append(&title);
    text_col.append(&sub);

    let install_btn = Button::new();
    let ib_row = GtkBox::new(Orientation::Horizontal, 6);
    ib_row.set_halign(Align::Center);
    let ib_icon = Image::from_icon_name("folder-download-symbolic");
    ib_icon.set_pixel_size(15);
    ib_row.append(&ib_icon);
    ib_row.append(&Label::new(Some("Installer Impulse")));
    install_btn.set_child(Some(&ib_row));
    install_btn.add_css_class("btn-impulse-blue");
    install_btn.set_valign(Align::Center);
    install_btn.set_tooltip_text(Some(
        "Télécharger et installer Impulse (~25 Mo, WebView2 au 1er lancement)",
    ));

    install_btn.connect_clicked({
        let p = parent.clone();
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed;
        move |_| {
            open_impulse_install_popup(Some(p.upcast_ref::<Window>()), &r, &st, cb.clone(), None);
        }
    });

    let close_btn = Button::new();
    close_btn.set_child(Some(&Image::from_icon_name("window-close-symbolic")));
    close_btn.add_css_class("flat");
    close_btn.add_css_class("impulse-banner-close");
    close_btn.set_valign(Align::Center);
    close_btn.set_tooltip_text(Some(
        "Masquer cette bannière (Impulse reste installable à tout moment dans « Dépendances »)",
    ));
    close_btn.connect_clicked({
        let b = banner.clone();
        move |_| {
            config::save_impulse_banner_dismissed(true);
            b.set_visible(false);
        }
    });

    banner.append(&warn_icon);
    banner.append(&text_col);
    banner.append(&install_btn);
    banner.append(&close_btn);

    let weak = banner.downgrade();
    IMPULSE_BANNER.with(|slot| {
        *slot.borrow_mut() = Some(weak);
    });

    banner
}

pub fn sync_impulse_banner(root: &AppRoot) {
    let show = should_display_banner(root);
    IMPULSE_BANNER.with(|slot| {
        if let Some(weak) = slot.borrow().as_ref()
            && let Some(banner) = weak.upgrade()
        {
            banner.set_visible(show);
        }
    });
}

pub fn open_impulse_missing_dialog(
    parent: Option<&Window>,
    root: &AppRoot,
    game_name: &str,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
    on_launch_after: Option<Rc<dyn Fn()>>,
) {
    let win = Window::builder()
        .title("Impulse requis")
        .modal(true)
        .default_width(500)
        .resizable(false)
        .build();
    if let Some(p) = parent {
        win.set_transient_for(Some(p));
    }

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_margin_top(18);
    content.set_margin_bottom(18);

    let header = Label::new(Some("⚠ Impulse n'est pas installé"));
    header.set_xalign(0.0);
    header.set_wrap(true);
    header.add_css_class("title-3");
    content.append(&header);

    let msg = Label::new(Some(&format!(
        "Impulse n'est pas encore installé dans Copy Launcher.\n\n\
         Installez-le maintenant (~25 Mo ; le navigateur WebView2 est installé automatiquement au premier lancement) \
         pour lancer « {game_name} » avec ses trainers Wand/WeMod et tables Cheat Engine."
    )));
    msg.set_xalign(0.0);
    msg.set_wrap(true);
    content.append(&msg);

    let note = Label::new(Some(
        "Astuce : les trainers autonomes FLiNG se lancent quant à eux directement via le bouton vert « ▶ Lancer ».",
    ));
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("dim-label");
    content.append(&note);

    let actions = GtkBox::new(Orientation::Horizontal, 10);
    actions.set_halign(Align::End);
    actions.set_margin_top(6);

    let cancel_btn = Button::with_label("Plus tard");
    cancel_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    let install_btn = Button::with_label("⬇ Installer Impulse");
    install_btn.add_css_class("btn-impulse-blue");
    install_btn.connect_clicked({
        let w = win.clone();
        let parent_opt = parent.cloned();
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed;
        let after = on_launch_after;
        move |_| {
            w.close();
            let p_clone = parent_opt.clone();
            let r_clone = r.clone();
            let st_clone = st.clone();
            let cb_clone = cb.clone();
            let after_clone = after.clone();
            gtk4::glib::idle_add_local_once(move || {
                open_impulse_install_popup(
                    p_clone.as_ref(),
                    &r_clone,
                    &st_clone,
                    cb_clone,
                    after_clone,
                );
            });
        }
    });

    actions.append(&cancel_btn);
    actions.append(&install_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();
}

/// Opération Impulse déclenchée depuis l'interface : installation première ou
/// mise à jour vers la dernière release GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpulseOp {
    Install,
    Update,
}

impl ImpulseOp {
    fn is_update(self) -> bool {
        self == ImpulseOp::Update
    }
}

pub fn open_impulse_install_popup(
    parent: Option<&Window>,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
    after_install: Option<Rc<dyn Fn()>>,
) {
    open_impulse_popup(parent, root, status, on_changed, after_install, ImpulseOp::Install);
}

/// Met à jour Impulse vers la dernière release GitHub (remplace `Impulse.exe`
/// atomiquement, après vérification SHA-256). Les données partagées sont
/// conservées.
pub fn open_impulse_update_popup(
    parent: Option<&Window>,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) {
    open_impulse_popup(parent, root, status, on_changed, None, ImpulseOp::Update);
}

fn open_impulse_popup(
    parent: Option<&Window>,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
    after_install: Option<Rc<dyn Fn()>>,
    op: ImpulseOp,
) {
    if !op.is_update() && impulse::is_installed(root) {
        status.set_label(&format!(
            "Impulse est déjà installé : {}",
            impulse::impulse_exe(root).display()
        ));
        sync_impulse_banner(root);
        (on_changed)();
        return;
    }

    if IMPULSE_INSTALLING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        ACTIVE_INSTALL_WIN.with(|slot| {
            if let Some(weak) = slot.borrow().as_ref()
                && let Some(existing) = weak.upgrade()
            {
                existing.present();
            }
        });
        return;
    }

    let win = Window::builder()
        .title(if op.is_update() {
            "Mise à jour d'Impulse"
        } else {
            "Installation d'Impulse"
        })
        .modal(true)
        .default_width(540)
        .resizable(false)
        .build();
    if let Some(p) = parent {
        win.set_transient_for(Some(p));
    }
    ACTIVE_INSTALL_WIN.with(|slot| {
        *slot.borrow_mut() = Some(win.downgrade());
    });

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let busy = Rc::new(Cell::new(true));
    let closed = Rc::new(Cell::new(false));

    win.connect_close_request({
        let busy = busy.clone();
        let closed = closed.clone();
        let cancel_flag = cancel_flag.clone();
        move |_| {
            if busy.get() {
                cancel_flag.store(true, Ordering::Relaxed);
                gtk4::glib::Propagation::Stop
            } else {
                closed.set(true);
                gtk4::glib::Propagation::Proceed
            }
        }
    });

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(22);
    content.set_margin_end(22);
    content.set_margin_top(20);
    content.set_margin_bottom(20);

    let header = Label::new(Some(if op.is_update() {
        "🔄 Mise à jour d'Impulse"
    } else {
        "⬇ Installation d'Impulse"
    }));
    header.set_xalign(0.0);
    header.add_css_class("title-3");
    content.append(&header);

    let subtitle = Label::new(Some(&format!(
        "Destination : {}",
        impulse::impulse_root(root).display()
    )));
    subtitle.set_xalign(0.0);
    subtitle.set_wrap(true);
    subtitle.add_css_class("dim-label");
    content.append(&subtitle);

    let card = GtkBox::new(Orientation::Vertical, 8);
    card.add_css_class("deps-card");

    let stage_lbl = Label::new(Some("Initialisation du téléchargement…"));
    stage_lbl.set_xalign(0.0);
    stage_lbl.set_wrap(true);

    let pb = ProgressBar::new();
    pb.set_show_text(true);
    pb.set_pulse_step(0.06);
    pb.set_fraction(0.01);
    pb.set_text(Some("1 %"));
    pb.add_css_class("impulse-progress");

    let detail_lbl = Label::new(Some("Connexion à l'API GitHub de tweak-for-me/impulse…"));
    detail_lbl.set_xalign(0.0);
    detail_lbl.set_wrap(true);
    detail_lbl.add_css_class("dim-label");
    detail_lbl.add_css_class("monospace");

    card.append(&stage_lbl);
    card.append(&pb);
    card.append(&detail_lbl);
    content.append(&card);

    let err_lbl = Label::new(None);
    err_lbl.set_xalign(0.0);
    err_lbl.set_wrap(true);
    err_lbl.set_selectable(true);
    err_lbl.set_visible(false);
    content.append(&err_lbl);

    let actions = GtkBox::new(Orientation::Horizontal, 10);
    actions.set_halign(Align::End);

    let cancel_btn = Button::with_label("Annuler");
    cancel_btn.connect_clicked({
        let cf = cancel_flag.clone();
        let st = stage_lbl.clone();
        move |btn| {
            btn.set_sensitive(false);
            btn.set_label("Annulation…");
            st.set_label("Annulation en cours…");
            cf.store(true, Ordering::Relaxed);
        }
    });

    let close_btn = Button::with_label("✓ Terminer");
    close_btn.add_css_class("btn-launch-green");
    close_btn.set_visible(false);

    let finalized = Rc::new(Cell::new(false));
    let finish_and_notify: Rc<dyn Fn()> = {
        let w = win.clone();
        let closed = closed.clone();
        let cb = on_changed;
        let after = after_install;
        let r_done = root.clone();
        Rc::new(move || {
            if finalized.replace(true) {
                return;
            }
            if !closed.get() {
                closed.set(true);
                w.close();
            }
            let cb2 = cb.clone();
            let after2 = after.clone();
            let r2 = r_done.clone();
            gtk4::glib::idle_add_local_once(move || {
                sync_impulse_banner(&r2);
                (cb2)();
                if let Some(run_after) = &after2 {
                    (run_after)();
                }
            });
        })
    };

    close_btn.connect_clicked({
        let fin = finish_and_notify.clone();
        move |_| (fin)()
    });

    actions.append(&cancel_btn);
    actions.append(&close_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();

    status.set_label(if op.is_update() {
        "Mise à jour d'Impulse en cours…"
    } else {
        "Installation d'Impulse en cours…"
    });

    let (tx, rx) = mpsc::channel::<ImpulseInstallEvent>();
    let root_thread = root.clone();
    let cancel_thread = cancel_flag.clone();
    std::thread::spawn(move || {
        if op.is_update() {
            impulse::update_with_progress(&root_thread, tx, cancel_thread);
        } else {
            impulse::install_with_progress(&root_thread, tx, cancel_thread);
        }
    });

    let rx = Rc::new(RefCell::new(rx));
    let st_c = status.clone();
    let win_c = win;
    let closed_c = closed;
    let root_done = root.clone();
    let fin_c = finish_and_notify;
    gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
        loop {
            match rx.borrow_mut().try_recv() {
                Ok(ImpulseInstallEvent::Progress {
                    stage,
                    fraction,
                    detail,
                }) => {
                    stage_lbl.set_label(&stage);
                    if !detail.is_empty() {
                        detail_lbl.set_label(&detail);
                    }
                    match fraction {
                        Some(f) => {
                            let clamped = f.clamp(0.0, 1.0);
                            pb.set_fraction(clamped);
                            pb.set_text(Some(&format!("{} %", (clamped * 100.0).round() as u32)));
                        }
                        None => {
                            pb.set_text(None);
                            pb.pulse();
                        }
                    }
                }
                Ok(ImpulseInstallEvent::UpToDate(tag)) => {
                    // Déjà à la dernière version : on s'arrête ici, sans
                    // télécharger (l'événement Finished suivant est ignoré).
                    IMPULSE_INSTALLING.store(false, Ordering::SeqCst);
                    busy.set(false);
                    cancel_btn.set_visible(false);
                    close_btn.set_label("Fermer");
                    close_btn.remove_css_class("btn-launch-green");
                    close_btn.set_visible(true);
                    pb.set_fraction(1.0);
                    pb.set_text(Some("100 %"));
                    stage_lbl.set_label(&format!(
                        "✓ Impulse est déjà à la dernière version ({tag})"
                    ));
                    detail_lbl.set_label("Aucune mise à jour disponible — rien à télécharger.");
                    st_c.set_label(&format!(
                        "Impulse déjà à la dernière version ({tag}) ✓"
                    ));
                    sync_impulse_banner(&root_done);
                    return gtk4::glib::ControlFlow::Break;
                }
                Ok(ImpulseInstallEvent::Finished(Ok(exe_path))) => {
                    IMPULSE_INSTALLING.store(false, Ordering::SeqCst);
                    busy.set(false);
                    cancel_btn.set_visible(false);
                    close_btn.set_visible(true);
                    pb.set_fraction(1.0);
                    pb.set_text(Some("100 %"));
                    stage_lbl.set_label(if op.is_update() {
                        "✓ Impulse a été mis à jour avec succès !"
                    } else {
                        "✓ Impulse a été installé avec succès !"
                    });
                    detail_lbl.set_label(&format!("Installé dans : {}", exe_path.display()));
                    let ok_msg = if op.is_update() {
                        format!("Impulse mis à jour ✓ ({})", exe_path.display())
                    } else {
                        format!("Impulse installé ✓ ({})", exe_path.display())
                    };
                    st_c.set_label(&ok_msg);
                    sync_impulse_banner(&root_done);

                    let fin_auto = fin_c.clone();
                    gtk4::glib::timeout_add_local(Duration::from_millis(700), move || {
                        (fin_auto)();
                        gtk4::glib::ControlFlow::Break
                    });
                    return gtk4::glib::ControlFlow::Break;
                }
                Ok(ImpulseInstallEvent::Finished(Err(err))) => {
                    IMPULSE_INSTALLING.store(false, Ordering::SeqCst);
                    busy.set(false);
                    if cancel_flag.load(Ordering::Relaxed) {
                        st_c.set_label(if op.is_update() {
                            "Mise à jour d'Impulse annulée."
                        } else {
                            "Installation d'Impulse annulée."
                        });
                        if !closed_c.get() {
                            closed_c.set(true);
                            win_c.close();
                        }
                    } else {
                        stage_lbl.set_label(if op.is_update() {
                            "⚠ Échec de la mise à jour d'Impulse"
                        } else {
                            "⚠ Échec de l'installation d'Impulse"
                        });
                        err_lbl.set_label(&format!("Détail : {err}"));
                        err_lbl.set_visible(true);
                        let err_msg = if op.is_update() {
                            format!("Mise à jour d'Impulse : échec — {err}")
                        } else {
                            format!("Installation d'Impulse : échec — {err}")
                        };
                        st_c.set_label(&err_msg);
                        cancel_btn.set_visible(false);
                        close_btn.set_label("Fermer");
                        close_btn.remove_css_class("btn-launch-green");
                        close_btn.set_visible(true);
                    }
                    return gtk4::glib::ControlFlow::Break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    IMPULSE_INSTALLING.store(false, Ordering::SeqCst);
                    busy.set(false);
                    cancel_btn.set_visible(false);
                    close_btn.set_label("Fermer");
                    close_btn.set_visible(true);
                    return gtk4::glib::ControlFlow::Break;
                }
            }
        }
        gtk4::glib::ControlFlow::Continue
    });
}

/// Confirmation « Désinstaller Impulse » : propose de conserver les données
/// partagées (défaut) ou de tout supprimer (connexion, cache WebView2, tables
/// Cheat Engine — `impulse_data/` et ancien login WeMod `wemod_login/`).
pub fn open_impulse_uninstall_confirm(
    parent: Option<&Window>,
    root: &AppRoot,
    status: &Label,
    on_done: Rc<dyn Fn()>,
) {
    let win = Window::builder()
        .title("Désinstaller Impulse")
        .modal(true)
        .default_width(580)
        .resizable(false)
        .build();
    if let Some(p) = parent {
        win.set_transient_for(Some(p));
    }

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_margin_top(18);
    content.set_margin_bottom(18);

    let head = Label::new(Some("🗑 Désinstaller Impulse ?"));
    head.set_xalign(0.0);
    head.add_css_class("title-3");
    content.append(&head);

    let msg = Label::new(Some(
        "Sont supprimés : Impulse.exe, le marqueur de version et les liens AppData partagés des préfixes de jeux.\n\n\
         Par défaut, les données partagées sont CONSERVÉES (connexion Impulse, cache WebView2, tables Cheat Engine) : \
         une réinstallation vous reconnectera automatiquement.",
    ));
    msg.set_xalign(0.0);
    msg.set_wrap(true);
    content.append(&msg);

    let purge_chk = CheckButton::with_label(
        "Supprimer aussi les données partagées (connexion, cache, tables) — impulse_data/ et wemod_login/",
    );
    purge_chk.set_tooltip_text(Some(
        "La réinstallation d'Impulse repartira alors de zéro : déconnexion et cache régénéré.",
    ));
    content.append(&purge_chk);

    let actions = GtkBox::new(Orientation::Horizontal, 10);
    actions.set_halign(Align::End);
    actions.set_margin_top(6);

    let cancel_btn = Button::with_label("Annuler");
    cancel_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    let uninstall_btn = Button::with_label("🗑 Désinstaller");
    uninstall_btn.add_css_class("destructive-action");
    uninstall_btn.connect_clicked({
        let w = win.clone();
        let r = root.clone();
        let st = status.clone();
        let purge = purge_chk.clone();
        let done = on_done;
        move |btn| {
            let purge_shared = purge.is_active();
            btn.set_sensitive(false);
            match impulse::uninstall(&r, purge_shared) {
                Ok(()) => {
                    st.set_label(if purge_shared {
                        "Impulse et ses données partagées ont été supprimés."
                    } else {
                        "Impulse a été désinstallé (données partagées conservées)."
                    });
                    sync_impulse_banner(&r);
                    (done)();
                    w.close();
                }
                Err(e) => {
                    btn.set_sensitive(true);
                    st.set_label(&format!("Désinstallation d'Impulse : échec — {e:#}"));
                }
            }
        }
    });

    actions.append(&cancel_btn);
    actions.append(&uninstall_btn);
    content.append(&actions);

    win.set_child(Some(&content));
    win.present();
}

pub fn build_deps_impulse_section(
    deps_win: &Window,
    root: &AppRoot,
    status: &Label,
    on_changed: Rc<dyn Fn()>,
) -> GtkBox {
    let container = GtkBox::new(Orientation::Vertical, 8);
    container.add_css_class("deps-card");

    let top = GtkBox::new(Orientation::Horizontal, 12);
    let info_col = GtkBox::new(Orientation::Vertical, 4);
    info_col.set_hexpand(true);

    let title_lbl = Label::new(None);
    title_lbl.set_xalign(0.0);

    let loc_lbl = Label::new(None);
    loc_lbl.set_xalign(0.0);
    loc_lbl.set_wrap(true);
    loc_lbl.set_selectable(true);
    loc_lbl.add_css_class("dim-label");

    info_col.append(&title_lbl);
    info_col.append(&loc_lbl);

    let inst_btn = Button::with_label("⬇ Installer Impulse");
    inst_btn.add_css_class("btn-impulse-blue");
    inst_btn.set_valign(Align::Center);

    let uninst_btn = Button::with_label("🗑 Désinstaller Impulse");
    uninst_btn.add_css_class("destructive-action");
    uninst_btn.set_valign(Align::Center);

    top.append(&info_col);
    top.append(&inst_btn);
    top.append(&uninst_btn);
    container.append(&top);

    let refresh_card: Rc<dyn Fn()> = {
        let r = root.clone();
        let ib = inst_btn.clone();
        let ub = uninst_btn.clone();
        Rc::new(move || {
            if impulse::is_installed(&r) {
                let exe = impulse::impulse_exe(&r);
                title_lbl.set_label("✓ Impulse est installé");
                title_lbl.remove_css_class("impulse-warn-title");
                title_lbl.add_css_class("impulse-ok-title");
                loc_lbl.set_label(&format!("Emplacement : {}", exe.display()));
                loc_lbl.add_css_class("monospace");
                ib.set_visible(false);
                ub.set_visible(true);
                ub.set_sensitive(true);
            } else {
                title_lbl.set_label("⚠ Impulse n'est pas installé");
                title_lbl.remove_css_class("impulse-ok-title");
                title_lbl.add_css_class("impulse-warn-title");
                loc_lbl.set_label(&format!(
                    "Dossier d'installation prévu : {}",
                    impulse::impulse_root(&r).display()
                ));
                loc_lbl.remove_css_class("monospace");
                ub.set_visible(false);
                ib.set_visible(true);
                ib.set_sensitive(true);
            }
        })
    };

    (refresh_card)();

    uninst_btn.connect_clicked({
        let dw = deps_win.clone();
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed.clone();
        let rc = refresh_card.clone();
        move |_| {
            let rc2 = rc.clone();
            let cb2 = cb.clone();
            let done: Rc<dyn Fn()> = Rc::new(move || {
                (rc2)();
                (cb2)();
            });
            open_impulse_uninstall_confirm(Some(&dw), &r, &st, done);
        }
    });

    inst_btn.connect_clicked({
        let dw = deps_win.clone();
        let r = root.clone();
        let st = status.clone();
        let cb = on_changed;
        let rc = refresh_card;
        move |_| {
            let cb2 = cb.clone();
            let rc2 = rc.clone();
            let refresh_both: Rc<dyn Fn()> = Rc::new(move || {
                (rc2)();
                (cb2)();
            });
            open_impulse_install_popup(Some(&dw), &r, &st, refresh_both, None);
        }
    });

    container
}
