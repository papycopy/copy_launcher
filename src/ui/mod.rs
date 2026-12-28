// ============================================================================
// ui/mod.rs — fenêtre principale GTK4, barre d'outils avec switch `Main | Testing`
//   ouvrant la popup de comparaison des versions, sous-barre bibliothèque et grille.
// ============================================================================

pub mod actions;
pub mod dialogs;
pub mod grid_card;
pub mod list_row;
pub mod metadata_win;
pub mod tex_cache;
pub mod update_ui;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, DropDown,
    FileDialog, Image, Label, ListBox, Orientation, PolicyType, ScrolledWindow, SearchEntry, Stack,
    StackTransitionType, Switch, Window,
};

use crate::config::{self, AppRoot, Game, GameList, GridScale, SortOrder, UpdateChannel, ViewMode};
use actions::{Rows, Running, UiCtx, build_game_actions, check_and_track_running};

struct LibraryViewState {
    mode: Rc<Cell<ViewMode>>,
    scale: Rc<Cell<GridScale>>,
    sort: Rc<Cell<SortOrder>>,
    fav_only: Rc<Cell<bool>>,
    filter: Rc<RefCell<String>>,
    stack: Stack,
    grid_scroll: ScrolledWindow,
    grid_box: GtkBox,
    grid_cards: Rc<RefCell<Vec<GtkBox>>>,
    grid_cols: Rc<Cell<usize>>,
    stats_lbl: Label,
    empty_title: Label,
    empty_sub: Label,
    empty_cta_row: GtkBox,
}

fn install_app_css() {
    thread_local! {
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }
    INSTALLED.with(|done| {
        if done.get() {
            return;
        }
        let Some(display) = gtk4::gdk::Display::default() else {
            return;
        };
        let provider = CssProvider::new();
        provider.load_from_data(include_str!("style.css"));
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        done.set(true);
    });
}

fn compute_grid_cols(avail_w: i32, scale: GridScale) -> usize {
    let card_w = scale.poster_width();
    let gap = 14;
    let eff_w = if avail_w > 60 {
        (avail_w - 24).max(card_w)
    } else {
        920
    };
    ((eff_w + gap) / (card_w + gap)).clamp(1, 24) as usize
}

fn make_icon_button(icon_name: &str, text: &str, tooltip: &str) -> (Button, Label) {
    let btn = Button::new();
    let row = GtkBox::new(Orientation::Horizontal, 6);
    row.set_halign(Align::Center);
    let img = Image::from_icon_name(icon_name);
    img.set_pixel_size(15);
    let lbl = Label::new(Some(text));
    row.append(&img);
    row.append(&lbl);
    btn.set_child(Some(&row));
    btn.set_tooltip_text(Some(tooltip));
    (btn, lbl)
}

fn repack_grid_rows(grid_box: &GtkBox, cards: &[GtkBox], cols: usize) {
    let cols = cols.max(1);
    for card in cards {
        if let Some(parent_row) = card.parent().and_then(|p| p.downcast::<GtkBox>().ok()) {
            parent_row.remove(card);
        }
    }
    while let Some(old_row) = grid_box.first_child() {
        grid_box.remove(&old_row);
    }
    for chunk in cards.chunks(cols) {
        let row = GtkBox::new(Orientation::Horizontal, 14);
        row.set_halign(Align::Start);
        row.set_valign(Align::Start);
        for card in chunk {
            row.append(card);
        }
        grid_box.append(&row);
    }
}

thread_local! {
    static VIEW_STATE: RefCell<Option<LibraryViewState>> = const { RefCell::new(None) };
}

pub fn run(root: AppRoot) -> anyhow::Result<()> {
    let is_screenshot_run =
        std::env::var_os("COPY_LAUNCHER_SCREENSHOT").is_some_and(|v| !v.is_empty());
    let flags = if is_screenshot_run {
        gtk4::gio::ApplicationFlags::NON_UNIQUE
    } else {
        gtk4::gio::ApplicationFlags::FLAGS_NONE
    };

    let app = Application::builder()
        .application_id("fr.julien68.CopyLauncher")
        .flags(flags)
        .build();

    let main_win: Rc<RefCell<Option<ApplicationWindow>>> = Rc::new(RefCell::new(None));
    app.connect_activate({
        let w = main_win;
        move |app| {
            if let Some(win) = w.borrow().as_ref() {
                win.present();
                return;
            }
            let win = build_ui(app, root.clone());
            *w.borrow_mut() = Some(win);
        }
    });
    app.run_with_args::<&str>(&[]);
    Ok(())
}

fn build_ui(app: &Application, root: AppRoot) -> ApplicationWindow {
    install_app_css();

    let games = Rc::new(RefCell::new(GameList::load(&root).unwrap_or_default()));
    let rows: Rows = Rc::new(RefCell::new(Vec::new()));
    let running: Running = Rc::new(RefCell::new(HashMap::new()));
    if std::env::var("COPY_LAUNCHER_TEST_RUNNING").ok().as_deref() == Some("1")
        && let Some(first) = games.borrow().games.first()
    {
        running.borrow_mut().insert(
            first.exe.to_string_lossy().into_owned(),
            (999_999, Instant::now()),
        );
    }

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_margin_top(14);
    content.set_margin_bottom(14);

    let bar = GtkBox::new(Orientation::Horizontal, 7);
    bar.add_css_class("toolbar-box");
    let title = Label::new(Some("Ma bibliothèque"));
    title.set_hexpand(true);
    title.set_xalign(0.0);
    title.set_width_chars(6);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.add_css_class("app-title");

    let (add_btn, _) = make_icon_button(
        "list-add-symbolic",
        "Ajouter",
        "Ajouter manuellement un exécutable Windows (.exe)",
    );
    let (search_btn, _) = make_icon_button(
        "system-search-symbolic",
        "Rechercher",
        "Scanner les jeux installés (Steam, Heroic, Lutris, Bottles, Faugus)",
    );
    let (deps_btn, _) = make_icon_button(
        "emblem-system-symbolic",
        "Dépendances",
        "Vérifier les paquets système requis et outils gaming Linux",
    );
    let (data_btn, _) = make_icon_button(
        "folder-symbolic",
        "Données",
        &format!("Dossier de données : {}", root.0.display()),
    );
    let (update_btn, update_lbl) = make_icon_button(
        "view-refresh-symbolic",
        "Mise à jour",
        "Comparer les versions Main / Testing et vérifier les mises à jour GitHub",
    );

    // Switch de canal `Main | Testing` dans la barre supérieure
    let initial_channel = config::load_update_channel();
    let channel_pill = GtkBox::new(Orientation::Horizontal, 6);
    channel_pill.set_valign(Align::Center);
    channel_pill.add_css_class("channel-switch-pill");
    channel_pill.set_tooltip_text(Some(
        "Basculer entre le canal Main (stable) et Testing (pré-versions) et ouvrir le comparateur de versions",
    ));
    let lbl_main = Label::new(Some("Main"));
    lbl_main.add_css_class("channel-lbl");
    let channel_switch = Switch::new();
    channel_switch.set_valign(Align::Center);
    channel_switch.set_active(initial_channel == UpdateChannel::Testing);
    let lbl_testing = Label::new(Some("Testing"));
    lbl_testing.add_css_class("channel-lbl");

    channel_pill.append(&lbl_main);
    channel_pill.append(&channel_switch);
    channel_pill.append(&lbl_testing);

    let apply_channel_pill_style: Rc<dyn Fn(UpdateChannel)> = {
        let pill = channel_pill.clone();
        let lm = lbl_main;
        let lt = lbl_testing;
        Rc::new(move |ch| {
            if ch == UpdateChannel::Testing {
                pill.add_css_class("channel-switch-pill-testing");
                lm.remove_css_class("channel-lbl-active");
                lt.add_css_class("channel-lbl-testing-active");
            } else {
                pill.remove_css_class("channel-switch-pill-testing");
                lt.remove_css_class("channel-lbl-testing-active");
                lm.add_css_class("channel-lbl-active");
            }
        })
    };
    apply_channel_pill_style(initial_channel);

    let cached_overview: Rc<RefCell<Option<crate::update::ChannelsOverview>>> =
        Rc::new(RefCell::new(None));

    let list = ListBox::default();
    list.set_selection_mode(gtk4::SelectionMode::None);
    list.add_css_class("games-list");
    let list_scroll = ScrolledWindow::default();
    list_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    list_scroll.set_overlay_scrolling(false);
    list_scroll.set_kinetic_scrolling(true);
    list_scroll.set_vexpand(true);
    list_scroll.set_child(Some(&list));

    let grid_box = GtkBox::new(Orientation::Vertical, 14);
    grid_box.set_halign(Align::Center);
    grid_box.set_valign(Align::Start);
    grid_box.set_margin_top(6);
    grid_box.set_margin_bottom(10);
    grid_box.set_margin_start(6);
    grid_box.set_margin_end(6);
    grid_box.add_css_class("games-grid");

    let grid_scroll = ScrolledWindow::default();
    grid_scroll.set_policy(PolicyType::External, PolicyType::Automatic);
    grid_scroll.set_overlay_scrolling(false);
    grid_scroll.set_kinetic_scrolling(true);
    grid_scroll.set_vexpand(true);
    grid_scroll.set_child(Some(&grid_box));

    let empty_wrap = GtkBox::new(Orientation::Vertical, 12);
    empty_wrap.set_valign(Align::Center);
    empty_wrap.set_halign(Align::Center);
    empty_wrap.set_vexpand(true);
    empty_wrap.add_css_class("empty-hero");
    let empty_icon = Image::from_icon_name("applications-games-symbolic");
    empty_icon.set_pixel_size(48);
    empty_icon.add_css_class("dim-label");
    let empty_title = Label::new(Some("Aucun jeu dans votre bibliothèque"));
    empty_title.add_css_class("title-3");
    let empty_sub = Label::new(Some(
        "Scannez automatiquement vos jeux Steam, Heroic, Lutris, Bottles et Faugus, ou sélectionnez un fichier Windows (.exe).",
    ));
    empty_sub.set_wrap(true);
    empty_sub.set_max_width_chars(56);
    empty_sub.set_justify(gtk4::Justification::Center);
    empty_sub.add_css_class("dim-label");

    let empty_cta_row = GtkBox::new(Orientation::Horizontal, 10);
    empty_cta_row.set_halign(Align::Center);
    empty_cta_row.set_margin_top(6);
    let (cta_scan_btn, _) = make_icon_button(
        "system-search-symbolic",
        "Scanner mes bibliothèques",
        "Détecter les jeux installés sur ce poste",
    );
    cta_scan_btn.add_css_class("suggested-action");
    let (cta_add_btn, _) = make_icon_button(
        "list-add-symbolic",
        "Ajouter un .exe",
        "Choisir manuellement un exécutable Windows (.exe)",
    );
    empty_cta_row.append(&cta_scan_btn);
    empty_cta_row.append(&cta_add_btn);

    empty_wrap.append(&empty_icon);
    empty_wrap.append(&empty_title);
    empty_wrap.append(&empty_sub);
    empty_wrap.append(&empty_cta_row);

    let stack = Stack::new();
    stack.set_vexpand(true);
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(180);
    stack.add_named(&grid_scroll, Some("grid"));
    stack.add_named(&list_scroll, Some("list"));
    stack.add_named(&empty_wrap, Some("empty"));

    let mut initial_mode = config::load_view_mode();
    let mut initial_scale = config::load_grid_scale();
    if let Ok(tv) = std::env::var("COPY_LAUNCHER_TEST_VIEW") {
        match tv.as_str() {
            "list" => initial_mode = ViewMode::List,
            "grid_s" => {
                initial_mode = ViewMode::Grid;
                initial_scale = GridScale::Compact;
            }
            "grid_l" => {
                initial_mode = ViewMode::Grid;
                initial_scale = GridScale::Large;
            }
            "grid" => initial_mode = ViewMode::Grid,
            _ => {}
        }
    }
    let initial_sort = config::load_sort_order();
    let view_mode = Rc::new(Cell::new(initial_mode));
    let grid_scale = Rc::new(Cell::new(initial_scale));
    let sort_order = Rc::new(Cell::new(initial_sort));
    let fav_only = Rc::new(Cell::new(false));
    let filter_query = Rc::new(RefCell::new(String::new()));

    let stats_pill_box = GtkBox::new(Orientation::Horizontal, 6);
    stats_pill_box.add_css_class("stats-pill");
    stats_pill_box.set_valign(Align::Center);
    let stats_icon = Image::from_icon_name("applications-games-symbolic");
    stats_icon.set_pixel_size(15);
    let stats_lbl = Label::new(Some("0 jeu"));
    stats_pill_box.append(&stats_icon);
    stats_pill_box.append(&stats_lbl);
    let grid_cols = Rc::new(Cell::new(0usize));

    {
        let sc_resp = grid_scale.clone();
        let cols_cell = grid_cols.clone();
        grid_scroll.add_tick_callback(move |scroll, _| {
            let avail_w = scroll.width();
            if avail_w > 60 {
                let cols = compute_grid_cols(avail_w, sc_resp.get());
                if cols_cell.get() != cols {
                    cols_cell.set(cols);
                    VIEW_STATE.with(|slot| {
                        if let Some(vs) = slot.borrow().as_ref()
                            && vs.mode.get() == ViewMode::Grid
                        {
                            let cards = vs.grid_cards.borrow();
                            if !cards.is_empty() {
                                repack_grid_rows(&vs.grid_box, &cards, cols);
                            }
                        }
                    });
                }
            }
            gtk4::glib::ControlFlow::Continue
        });
    }

    VIEW_STATE.with(|slot| {
        *slot.borrow_mut() = Some(LibraryViewState {
            mode: view_mode.clone(),
            scale: grid_scale.clone(),
            sort: sort_order.clone(),
            fav_only: fav_only.clone(),
            filter: filter_query.clone(),
            stack: stack.clone(),
            grid_scroll: grid_scroll.clone(),
            grid_box: grid_box.clone(),
            grid_cards: Rc::new(RefCell::new(Vec::new())),
            grid_cols,
            stats_lbl,
            empty_title,
            empty_sub,
            empty_cta_row,
        });
    });

    let status = Label::default();
    status.set_wrap(true);
    status.set_xalign(0.0);
    status.set_margin_top(2);
    status.add_css_class("status-bar");
    status.set_visible(false);
    status.connect_label_notify(|lbl| {
        lbl.set_visible(!lbl.label().trim().is_empty());
    });

    let (def_w, def_h) = std::env::var("COPY_LAUNCHER_TEST_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?))
        })
        .unwrap_or((1040, 590));

    let win = ApplicationWindow::builder()
        .application(app)
        .title(format!("Copy Launcher {}", config::VERSION))
        .default_width(def_w)
        .default_height(def_h)
        .build();

    let ctx = UiCtx {
        root,
        games,
        list,
        status,
        rows,
        running,
    };

    bar.append(&title);
    bar.append(&add_btn);
    bar.append(&search_btn);
    bar.append(&deps_btn);
    bar.append(&data_btn);
    bar.append(&channel_pill);
    bar.append(&update_btn);

    // Synchronisation bidirectionnelle du switch `Main | Testing` barre <-> popup
    let syncing_toolbar_sw = Rc::new(Cell::new(false));
    let sync_from_popup: Rc<dyn Fn(UpdateChannel)> = {
        let sw = channel_switch.clone();
        let guard = syncing_toolbar_sw.clone();
        let style_fn = apply_channel_pill_style.clone();
        Rc::new(move |ch| {
            guard.set(true);
            sw.set_active(ch == UpdateChannel::Testing);
            style_fn(ch);
            guard.set(false);
        })
    };

    channel_switch.connect_state_set({
        let guard = syncing_toolbar_sw;
        let style_fn = apply_channel_pill_style;
        let w = win.clone();
        let st = ctx.status.clone();
        let co = cached_overview.clone();
        let sync_cb = sync_from_popup.clone();
        move |sw, is_testing| {
            sw.set_state(is_testing);
            let next_ch = if is_testing {
                UpdateChannel::Testing
            } else {
                UpdateChannel::Main
            };
            style_fn(next_ch);
            if !guard.get() {
                config::save_update_channel(next_ch);
                let _ = update_ui::open_channel_update_popup(
                    &w,
                    next_ch,
                    &st,
                    co.borrow().clone(),
                    Some(sync_cb.clone()),
                );
            }
            gtk4::glib::Propagation::Stop
        }
    });

    // Sous-barre bibliothèque : compteur + filtre favoris ★ + filtre Ctrl+F + 6 tris + S/M/L + Grille/Liste
    let subbar = GtkBox::new(Orientation::Horizontal, 7);
    subbar.add_css_class("subbar-box");

    let fav_filter_btn = Button::with_label("★");
    fav_filter_btn.add_css_class("fav-filter-btn");
    fav_filter_btn.set_tooltip_text(Some("Afficher uniquement vos jeux favoris (★)"));
    fav_filter_btn.connect_clicked({
        let fo = fav_only;
        let c = ctx.clone();
        move |btn| {
            let next = !fo.get();
            fo.set(next);
            if next {
                btn.add_css_class("fav-filter-active");
            } else {
                btn.remove_css_class("fav-filter-active");
            }
            c.refresh();
        }
    });

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);

    let sort_combo = DropDown::from_strings(&SortOrder::LABELS);
    sort_combo.set_selected(initial_sort.to_index());
    sort_combo.set_tooltip_text(Some("Trier l'affichage de votre bibliothèque"));
    sort_combo.connect_selected_notify({
        let so = sort_order;
        let c = ctx.clone();
        move |dd| {
            let next = SortOrder::from_index(dd.selected());
            if so.get() != next {
                so.set(next);
                config::save_sort_order(next);
                c.refresh();
            }
        }
    });

    let filter_entry = SearchEntry::new();
    filter_entry.set_placeholder_text(Some("Filtrer (Ctrl+F)…"));
    filter_entry.set_tooltip_text(Some(
        "Filtrer instantanément par titre ou exécutable (Ctrl+F pour cibler, Échap pour effacer)",
    ));
    filter_entry.set_width_chars(10);
    filter_entry.set_max_width_chars(24);
    filter_entry.add_css_class("filter-entry");
    filter_entry.connect_search_changed({
        let fq = filter_query;
        let c = ctx.clone();
        move |entry| {
            *fq.borrow_mut() = entry.text().trim().to_lowercase();
            c.refresh();
        }
    });
    filter_entry.connect_stop_search({
        let win_focus = win.clone();
        move |entry| {
            entry.set_text("");
            GtkWindowExt::set_focus(&win_focus, Option::<&gtk4::Widget>::None);
        }
    });

    {
        let key_ctrl = gtk4::EventControllerKey::new();
        let fe = filter_entry.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if mods.contains(gtk4::gdk::ModifierType::CONTROL_MASK)
                && (key == gtk4::gdk::Key::f || key == gtk4::gdk::Key::F)
            {
                fe.grab_focus();
                fe.select_region(0, -1);
                gtk4::glib::Propagation::Stop
            } else {
                gtk4::glib::Propagation::Proceed
            }
        });
        win.add_controller(key_ctrl);
    }

    let scale_box = GtkBox::new(Orientation::Horizontal, 2);
    scale_box.add_css_class("view-switcher");
    scale_box.set_visible(initial_mode == ViewMode::Grid);

    let btn_s = Button::with_label("S");
    let btn_m = Button::with_label("M");
    let btn_l = Button::with_label("L");
    btn_s.set_tooltip_text(Some("Petites jaquettes (140×210 — bibliothèque dense)"));
    btn_m.set_tooltip_text(Some("Jaquettes moyennes (168×252 — équilibré)"));
    btn_l.set_tooltip_text(Some("Grandes jaquettes (204×306 — mise en valeur)"));
    for b in [&btn_s, &btn_m, &btn_l] {
        b.add_css_class("scale-toggle-btn");
        scale_box.append(b);
    }

    let apply_scale_style = {
        let (bs, bm, bl) = (btn_s.clone(), btn_m.clone(), btn_l.clone());
        move |sc: GridScale| {
            bs.remove_css_class("scale-toggle-active");
            bm.remove_css_class("scale-toggle-active");
            bl.remove_css_class("scale-toggle-active");
            match sc {
                GridScale::Compact => bs.add_css_class("scale-toggle-active"),
                GridScale::Normal => bm.add_css_class("scale-toggle-active"),
                GridScale::Large => bl.add_css_class("scale-toggle-active"),
            }
        }
    };
    apply_scale_style(initial_scale);

    for (btn, target_sc) in [
        (&btn_s, GridScale::Compact),
        (&btn_m, GridScale::Normal),
        (&btn_l, GridScale::Large),
    ] {
        btn.connect_clicked({
            let gs = grid_scale.clone();
            let apply = apply_scale_style.clone();
            let c = ctx.clone();
            move |_| {
                if gs.get() != target_sc {
                    gs.set(target_sc);
                    config::save_grid_scale(target_sc);
                    apply(target_sc);
                    c.refresh();
                }
            }
        });
    }

    let switcher = GtkBox::new(Orientation::Horizontal, 3);
    switcher.add_css_class("view-switcher");

    let grid_toggle = Button::new();
    let gt_box = GtkBox::new(Orientation::Horizontal, 6);
    gt_box.append(&Image::from_icon_name("view-grid-symbolic"));
    gt_box.append(&Label::new(Some("Grille")));
    grid_toggle.set_child(Some(&gt_box));
    grid_toggle.add_css_class("view-toggle-btn");

    let list_toggle = Button::new();
    let lt_box = GtkBox::new(Orientation::Horizontal, 6);
    lt_box.append(&Image::from_icon_name("view-list-symbolic"));
    lt_box.append(&Label::new(Some("Liste")));
    list_toggle.set_child(Some(&lt_box));
    list_toggle.add_css_class("view-toggle-btn");

    let apply_toggle_style = {
        let gt = grid_toggle.clone();
        let lt = list_toggle.clone();
        let sb = scale_box.clone();
        move |m: ViewMode| {
            let is_grid = m == ViewMode::Grid;
            sb.set_visible(is_grid);
            if is_grid {
                gt.add_css_class("view-toggle-active");
                lt.remove_css_class("view-toggle-active");
            } else {
                lt.add_css_class("view-toggle-active");
                gt.remove_css_class("view-toggle-active");
            }
        }
    };
    apply_toggle_style(initial_mode);

    grid_toggle.connect_clicked({
        let vm = view_mode.clone();
        let apply = apply_toggle_style.clone();
        let c = ctx.clone();
        move |_| {
            if vm.get() != ViewMode::Grid {
                vm.set(ViewMode::Grid);
                config::save_view_mode(ViewMode::Grid);
                apply(ViewMode::Grid);
                c.refresh();
            }
        }
    });

    list_toggle.connect_clicked({
        let vm = view_mode;
        let apply = apply_toggle_style;
        let c = ctx.clone();
        move |_| {
            if vm.get() != ViewMode::List {
                vm.set(ViewMode::List);
                config::save_view_mode(ViewMode::List);
                apply(ViewMode::List);
                c.refresh();
            }
        }
    });

    switcher.append(&grid_toggle);
    switcher.append(&list_toggle);

    subbar.append(&stats_pill_box);
    subbar.append(&fav_filter_btn);
    subbar.append(&spacer);
    subbar.append(&filter_entry);
    subbar.append(&sort_combo);
    subbar.append(&scale_box);
    subbar.append(&switcher);

    content.append(&bar);
    content.append(&subbar);
    content.append(&stack);
    content.append(&ctx.status);

    ctx.refresh();

    // Surveillance périodique de fin de partie
    {
        let c_watch = ctx.clone();
        gtk4::glib::timeout_add_local(Duration::from_millis(2500), move || {
            let finished: Vec<(String, u64)> = {
                let rb = c_watch.running.borrow();
                rb.iter()
                    .filter_map(|(k, &(gpid, started))| {
                        let elapsed = started.elapsed();
                        if elapsed < Duration::from_secs(15) {
                            return None;
                        }
                        if gpid > 0 && std::path::Path::new(&format!("/proc/{gpid}")).exists() {
                            return None;
                        }
                        let exe = PathBuf::from(k);
                        let pfx = c_watch.root.game_prefix(&exe);
                        if crate::prefix::game_process_running(&pfx, &exe) {
                            None
                        } else {
                            Some((k.clone(), elapsed.as_secs()))
                        }
                    })
                    .collect()
            };
            if !finished.is_empty() {
                {
                    let mut rb = c_watch.running.borrow_mut();
                    for (k, _) in &finished {
                        rb.remove(k);
                    }
                }
                if let Ok(disk_gl) = GameList::load(&c_watch.root) {
                    *c_watch.games.borrow_mut() = disk_gl;
                }
                c_watch.refresh();
            }
            gtk4::glib::ControlFlow::Continue
        });
    }

    let trigger_add_file = {
        let c = ctx.clone();
        let w = win.clone();
        Rc::new(move || {
            let c2 = c.clone();
            let fdlg = FileDialog::new();
            fdlg.set_title("Sélectionner le fichier du jeu (.exe)");
            fdlg.set_default_filter(dialogs::exe_filter().as_ref());
            fdlg.open(
                Some(&w),
                Option::<&gtk4::gio::Cancellable>::None,
                move |res| {
                    if let Ok(file) = res
                        && let Some(exe) = file.path()
                    {
                        add_game_flow(&c2, exe);
                    }
                },
            );
        })
    };

    let trigger_search = {
        let w = win.clone();
        let c = ctx.clone();
        Rc::new(move || dialogs::open_search_window(&w, &c))
    };

    add_btn.connect_clicked({
        let f = trigger_add_file.clone();
        move |_| (f)()
    });
    cta_add_btn.connect_clicked({
        let f = trigger_add_file;
        move |_| (f)()
    });
    search_btn.connect_clicked({
        let f = trigger_search.clone();
        move |_| (f)()
    });
    cta_scan_btn.connect_clicked({
        let f = trigger_search;
        move |_| (f)()
    });

    deps_btn.connect_clicked({
        let w = win.clone();
        let c = ctx.clone();
        move |_| dialogs::open_deps_window(&w, &c.status)
    });

    data_btn.connect_clicked({
        let w = win.clone();
        let c = ctx.clone();
        move |_| dialogs::open_data_window(&w, &c.root, &c.status)
    });

    update_btn.connect_clicked({
        let w = win.clone();
        let st = ctx.status.clone();
        let co = cached_overview.clone();
        let sync_cb = sync_from_popup.clone();
        move |_| {
            let ch = config::load_update_channel();
            let _ = update_ui::open_channel_update_popup(
                &w,
                ch,
                &st,
                co.borrow().clone(),
                Some(sync_cb.clone()),
            );
        }
    });

    if std::env::var_os("COPY_LAUNCHER_SCREENSHOT").is_none() {
        let (tx, rx) = std::sync::mpsc::channel::<Option<crate::update::ChannelsOverview>>();
        std::thread::spawn(move || {
            let _ = tx.send(crate::update::fetch_channels_overview(config::VERSION).ok());
        });
        let rx = Rc::new(RefCell::new(rx));
        let ub = update_btn;
        let ul = update_lbl;
        let co = cached_overview.clone();
        let st = ctx.status.clone();
        let w = win.clone();
        let sync_cb = sync_from_popup.clone();
        gtk4::glib::timeout_add_local(Duration::from_millis(250), move || {
            use std::sync::mpsc::TryRecvError;
            match rx.borrow_mut().try_recv() {
                Ok(Some(overview)) => {
                    let ch = config::load_update_channel();
                    if let Some(u) = overview.candidate_for_channel(ch, false) {
                        ul.set_label(&format!("⬆ Mise à jour {}", u.latest));
                        ub.add_css_class("suggested-action");
                        st.set_label(&format!(
                            "Nouvelle version {} disponible sur le canal {} (actuelle : {}).",
                            u.latest,
                            ch.label(),
                            u.current
                        ));
                        let _ = update_ui::open_channel_update_popup(
                            &w,
                            ch,
                            &st,
                            Some(overview.clone()),
                            Some(sync_cb.clone()),
                        );
                    }
                    *co.borrow_mut() = Some(overview);
                    gtk4::glib::ControlFlow::Break
                }
                Ok(None) | Err(TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
                Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            }
        });
    }

    win.set_child(Some(&content));
    win.present();
    maybe_capture_test_screenshot(&win, &ctx, &sync_from_popup);
    win
}

fn add_game_flow(ctx: &UiCtx, exe: PathBuf) {
    let ext = exe.extension().map(|e| e.to_string_lossy().to_lowercase());
    if ext.as_deref() != Some("exe") {
        ctx.status.set_label(&format!(
            "« {} » n'a pas l'extension .exe — sélection ignorée.",
            exe.display()
        ));
        return;
    }
    let _ = crate::metadata::seed_covers_from_local_steam_cache(&ctx.root, &exe);
    if let Err(e) = ctx.games.borrow_mut().upsert(&exe, &ctx.root) {
        ctx.status
            .set_label(&format!("Erreur d'enregistrement : {e}"));
        return;
    }
    let name = exe
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    ctx.status.set_label(&format!(
        "« {name} » ajouté — récupération des métadonnées et détection des cheats…"
    ));
    ctx.refresh();

    let r_warm = ctx.root.clone();
    std::thread::spawn(move || {
        crate::cheats::warm_open_ct_index_quiet(&r_warm);
    });

    if let Some(added) = ctx
        .games
        .borrow()
        .games
        .iter()
        .find(|g| crate::library::same_exe_path(&g.exe, &exe))
        .cloned()
    {
        let c_meta = ctx.clone();
        metadata_win::ensure_game_metadata_async(ctx.root.clone(), added, move |res| {
            if res.is_ok() {
                c_meta.refresh();
            }
        });
    }
}

pub fn refresh_library(ctx: &UiCtx) {
    {
        let rb = ctx.rows.borrow();
        for w in rb.iter() {
            match w.parent() {
                Some(parent) => ctx.list.remove(&parent),
                None => ctx.list.remove(w),
            }
        }
    }
    ctx.rows.borrow_mut().clear();

    let (mode, scale, sort_ord, only_fav, query) = VIEW_STATE.with(|slot| {
        if let Some(vs) = slot.borrow().as_ref() {
            for card in vs.grid_cards.borrow().iter() {
                if let Some(parent_row) = card.parent().and_then(|p| p.downcast::<GtkBox>().ok()) {
                    parent_row.remove(card);
                }
            }
            while let Some(old_row) = vs.grid_box.first_child() {
                vs.grid_box.remove(&old_row);
            }
            vs.grid_cards.borrow_mut().clear();
            (
                vs.mode.get(),
                vs.scale.get(),
                vs.sort.get(),
                vs.fav_only.get(),
                vs.filter.borrow().clone(),
            )
        } else {
            (
                ViewMode::List,
                GridScale::Normal,
                SortOrder::Added,
                false,
                String::new(),
            )
        }
    });

    let g = ctx.games.borrow();
    let total_games = g.games.len();
    let mut filtered: Vec<Game> = g
        .games
        .iter()
        .filter(|gm| {
            if only_fav && !gm.favorite {
                return false;
            }
            if query.is_empty() {
                true
            } else {
                gm.name.to_lowercase().contains(&query)
                    || gm.exe.to_string_lossy().to_lowercase().contains(&query)
            }
        })
        .cloned()
        .collect();
    drop(g);

    for gm in &filtered {
        let _ = check_and_track_running(&ctx.root, gm, &ctx.running);
    }
    let active_count = ctx.running.borrow().len();

    match sort_ord {
        SortOrder::Added => {
            filtered.sort_by_key(|gm| !gm.favorite);
        }
        SortOrder::Alpha => {
            filtered.sort_by_key(|a| (!a.favorite, a.name.to_lowercase()));
        }
        SortOrder::Recent => {
            filtered.sort_by(|a, b| {
                b.last_played
                    .unwrap_or(0)
                    .cmp(&a.last_played.unwrap_or(0))
                    .then_with(|| b.favorite.cmp(&a.favorite))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        SortOrder::Playtime => {
            filtered.sort_by(|a, b| {
                b.playtime_secs
                    .cmp(&a.playtime_secs)
                    .then_with(|| b.favorite.cmp(&a.favorite))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        SortOrder::RunningFirst => {
            let rb = ctx.running.borrow();
            filtered.sort_by(|a, b| {
                let ra = rb.contains_key(&a.exe.to_string_lossy().into_owned());
                let rb_flag = rb.contains_key(&b.exe.to_string_lossy().into_owned());
                rb_flag
                    .cmp(&ra)
                    .then_with(|| b.favorite.cmp(&a.favorite))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        SortOrder::Metacritic => {
            filtered.sort_by(|a, b| {
                let sa = crate::metadata::load_cached(&ctx.root, &a.exe)
                    .and_then(|m| m.metacritic)
                    .unwrap_or(0);
                let sb = crate::metadata::load_cached(&ctx.root, &b.exe)
                    .and_then(|m| m.metacritic)
                    .unwrap_or(0);
                sb.cmp(&sa)
                    .then_with(|| b.favorite.cmp(&a.favorite))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
    }

    VIEW_STATE.with(|slot| {
        if let Some(vs) = slot.borrow().as_ref() {
            let plural = if total_games > 1 { "jeux" } else { "jeu" };
            if active_count > 0 {
                vs.stats_lbl
                    .set_label(&format!("{total_games} {plural}  •  ● {active_count} en cours"));
                if let Some(pill) = vs.stats_lbl.parent() {
                    pill.add_css_class("stats-pill-active");
                }
            } else {
                vs.stats_lbl.set_label(&format!("{total_games} {plural}"));
                if let Some(pill) = vs.stats_lbl.parent() {
                    pill.remove_css_class("stats-pill-active");
                }
            }

            if filtered.is_empty() {
                if total_games == 0 {
                    vs.empty_title
                        .set_label("Aucun jeu dans votre bibliothèque");
                    vs.empty_sub.set_label(
                        "Scannez automatiquement vos jeux Steam, Heroic, Lutris, Bottles et Faugus, ou sélectionnez un fichier Windows (.exe).",
                    );
                    vs.empty_cta_row.set_visible(true);
                } else if only_fav && query.is_empty() {
                    vs.empty_title.set_label("Aucun jeu épinglé en favori (★)");
                    vs.empty_sub.set_label(
                        "Épinglez vos jeux préférés avec l'étoile ★ ou désactivez le filtre favoris.",
                    );
                    vs.empty_cta_row.set_visible(false);
                } else {
                    vs.empty_title
                        .set_label(&format!("Aucun jeu ne correspond à « {query} »"));
                    vs.empty_sub.set_label(
                        "Effacez le champ de recherche (Échap) pour réafficher toute votre bibliothèque.",
                    );
                    vs.empty_cta_row.set_visible(false);
                }
                vs.stack.set_visible_child_name("empty");
                return;
            }

            match mode {
                ViewMode::Grid => {
                    let mut built = Vec::with_capacity(filtered.len());
                    for gm in &filtered {
                        let is_run = check_and_track_running(&ctx.root, gm, &ctx.running);
                        let actions = build_game_actions(ctx, gm);
                        built.push(grid_card::build_grid_card(
                            gm, &ctx.root, scale, is_run, actions,
                        ));
                    }
                    let cols = compute_grid_cols(vs.grid_scroll.width(), scale);
                    vs.grid_cols.set(cols);
                    repack_grid_rows(&vs.grid_box, &built, cols);
                    *vs.grid_cards.borrow_mut() = built;
                    vs.stack.set_visible_child_name("grid");
                }
                ViewMode::List => {
                    for gm in &filtered {
                        let row = list_row::build_list_row(ctx, gm);
                        ctx.list.append(&row);
                        ctx.rows.borrow_mut().push(row);
                    }
                    vs.stack.set_visible_child_name("list");
                }
            }
        }
    });
}

fn maybe_capture_test_screenshot(
    win: &ApplicationWindow,
    ctx: &UiCtx,
    sync_from_popup: &Rc<dyn Fn(UpdateChannel)>,
) {
    let Ok(out_path) = std::env::var("COPY_LAUNCHER_SCREENSHOT") else {
        return;
    };
    if out_path.trim().is_empty() {
        return;
    }

    let popup_mode = std::env::var("COPY_LAUNCHER_TEST_POPUP").unwrap_or_default();
    let target_win: Window = match popup_mode.as_str() {
        "channel" => update_ui::open_channel_update_popup(
            win,
            config::load_update_channel(),
            &ctx.status,
            None,
            Some(sync_from_popup.clone()),
        ),
        "cheats" => {
            if let Some(first) = ctx.games.borrow().games.first().cloned() {
                dialogs::open_cheats_window(ctx, &first)
            } else {
                win.clone().upcast::<Window>()
            }
        }
        _ => win.clone().upcast::<Window>(),
    };

    let main_w = win.clone();
    let delay_ms = if popup_mode == "channel" { 1300 } else { 650 };
    gtk4::glib::timeout_add_local(Duration::from_millis(delay_ms), move || {
        let width = target_win.width().max(1) as f32;
        let height = target_win.height().max(1) as f32;
        let paintable = gtk4::WidgetPaintable::new(Some(&target_win));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, width as f64, height as f64);
        if let Some(node) = snapshot.to_node()
            && let Some(renderer) = target_win.renderer()
        {
            let rect = gtk4::graphene::Rect::new(0.0, 0.0, width, height);
            let tex = renderer.render_texture(&node, Some(&rect));
            let _ = tex.save_to_png(&out_path);
        }
        if target_win != main_w.clone().upcast::<Window>() {
            target_win.close();
        }
        main_w.close();
        gtk4::glib::ControlFlow::Break
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_deterministic_grid_columns_for_all_scales() {
        assert_eq!(compute_grid_cols(0, GridScale::Normal), 5);
        assert_eq!(compute_grid_cols(1040, GridScale::Normal), 5);
        assert_eq!(compute_grid_cols(1040, GridScale::Large), 4);
        assert_eq!(compute_grid_cols(980, GridScale::Compact), 6);
        assert_eq!(compute_grid_cols(380, GridScale::Normal), 2);
        assert_eq!(compute_grid_cols(180, GridScale::Large), 1);
    }
}
