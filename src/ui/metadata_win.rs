// ============================================================================
// ui/metadata_win.rs — vignettes cachées en mémoire, récupération asynchrone
//   dédupliquée et fiche détaillée « ℹ Infos » (synopsis FR, temps de jeu,
//   espace disque du préfixe isolé et réinitialisation rapide du préfixe).
// ============================================================================

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, ContentFit, Image, Label, Orientation, Overflow, Picture,
    ScrolledWindow, Separator, Window,
};

use super::grid_card::{monogram_gradient_class, monogram_initials};
use super::tex_cache::{invalidate_textures, load_cover_fill_texture};
use crate::config::{self, AppRoot, Game};
use crate::metadata::{self, GameMetadata};

thread_local! {
    static IN_FLIGHT: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static POSTER_TRIED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Vignette fixe `124×58` (ratio `460:215` des capsules Steam) strictement non-extensible,
/// avec fallback monogramme dégradé lorsqu'un jeu n'a pas encore de jaquette en cache.
pub fn cover_widget(root: &AppRoot, game: &Game) -> GtkBox {
    let _ = metadata::seed_covers_from_local_steam_cache(root, &game.exe);
    build_cover_box(root, &game.exe, &game.name, 124, 58, 18)
}

fn build_cover_box(
    root: &AppRoot,
    exe: &Path,
    title: &str,
    w: i32,
    h: i32,
    icon_px: i32,
) -> GtkBox {
    let outer = GtkBox::new(Orientation::Horizontal, 0);
    outer.set_size_request(w, h);
    outer.set_hexpand(false);
    outer.set_vexpand(false);
    outer.set_halign(Align::Start);
    outer.set_valign(Align::Center);
    outer.set_overflow(Overflow::Hidden);
    outer.add_css_class("list-cover-wrap");
    populate_cover_box(&outer, root, exe, title, w, h, icon_px);
    outer
}

fn populate_cover_box(
    outer: &GtkBox,
    root: &AppRoot,
    exe: &Path,
    title: &str,
    w: i32,
    h: i32,
    icon_px: i32,
) {
    while let Some(child) = outer.first_child() {
        outer.remove(&child);
    }
    let hero = metadata::hero_path(root, exe);
    let cover = metadata::cover_path(root, exe);
    let poster = metadata::poster_path(root, exe);
    let img_path = if w >= 400 && hero.is_file() {
        Some(hero)
    } else if cover.is_file() {
        Some(cover)
    } else if poster.is_file() {
        Some(poster)
    } else {
        None
    };
    if let Some(ref path) = img_path
        && let Some(tex) = load_cover_fill_texture(path, w, h)
    {
        let pic = Picture::for_paintable(&tex);
        pic.set_content_fit(ContentFit::Cover);
        pic.set_can_shrink(false);
        pic.set_hexpand(false);
        pic.set_vexpand(false);
        pic.set_halign(Align::Start);
        pic.set_valign(Align::Center);
        outer.append(&pic);
        return;
    }

    let mono = GtkBox::new(Orientation::Vertical, 0);
    mono.set_size_request(w, h);
    mono.set_hexpand(false);
    mono.set_vexpand(false);
    mono.set_halign(Align::Start);
    mono.set_valign(Align::Center);
    mono.add_css_class(monogram_gradient_class(title));

    let center = GtkBox::new(Orientation::Horizontal, 6);
    center.set_halign(Align::Center);
    center.set_valign(Align::Center);
    center.set_vexpand(true);

    let icon = Image::from_icon_name("applications-games-symbolic");
    icon.set_pixel_size(icon_px);
    icon.set_opacity(0.68);
    let initials = Label::new(Some(&monogram_initials(title)));
    initials.add_css_class("list-monogram-letters");

    center.append(&icon);
    center.append(&initials);
    mono.append(&center);
    outer.append(&mono);
}

/// Formate une ligne éditoriale synthétique (`"2024  •  Pugstorm  •  Aventure, RPG"`).
pub fn editorial_subtitle(meta: &GameMetadata) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(date) = short_year_or_date(&meta.release_date) {
        parts.push(date);
    }
    let studios = if !meta.developers.is_empty() {
        &meta.developers
    } else {
        &meta.publishers
    };
    let studio = studios
        .iter()
        .take(2)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if !studio.trim().is_empty() {
        parts.push(studio);
    }
    let genres: Vec<&str> = meta
        .genres
        .iter()
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .take(2)
        .collect();
    if !genres.is_empty() {
        parts.push(genres.join(", "));
    }
    (!parts.is_empty()).then(|| parts.join("  •  "))
}

pub fn short_year_or_date(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .split(|c: char| !c.is_ascii_digit())
        .find(|tok| tok.len() == 4 && (tok.starts_with("19") || tok.starts_with("20")))
        .map(str::to_string)
        .or_else(|| Some(trimmed.to_string()))
}

pub fn ensure_game_metadata_async(
    root: AppRoot,
    game: Game,
    on_done: impl Fn(Result<GameMetadata, String>) + 'static,
) {
    if metadata::metadata_path(&root, &game.exe).is_file() {
        return;
    }
    let key = root.resolve_game_key(&game.exe);
    if IN_FLIGHT.with(|set| !set.borrow_mut().insert(key.clone())) {
        return;
    }
    let meta_dir = metadata::metadata_dir(&root);
    let (tx, rx) = std::sync::mpsc::channel::<Result<GameMetadata, String>>();
    std::thread::spawn(move || {
        let _ = tx.send(metadata::fetch_for_game(&root, &game).map_err(|e| format!("{e:#}")));
    });
    let rx = Rc::new(RefCell::new(rx));
    gtk4::glib::timeout_add_local(Duration::from_millis(200), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(res) => {
                IN_FLIGHT.with(|set| {
                    set.borrow_mut().remove(&key);
                });
                if res.is_ok() {
                    invalidate_textures(Some(&meta_dir));
                }
                on_done(res);
                gtk4::glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(TryRecvError::Disconnected) => {
                IN_FLIGHT.with(|set| {
                    set.borrow_mut().remove(&key);
                });
                gtk4::glib::ControlFlow::Break
            }
        }
    });
}

pub fn ensure_game_poster_async(root: AppRoot, game: Game, on_fetched: impl Fn() + 'static) {
    if metadata::poster_path(&root, &game.exe).is_file() {
        return;
    }
    let key = root.resolve_game_key(&game.exe);
    if POSTER_TRIED.with(|set| !set.borrow_mut().insert(key)) {
        return;
    }
    let poster_file = metadata::poster_path(&root, &game.exe);
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    std::thread::spawn(move || {
        let ok = metadata::fetch_poster_if_missing(&root, &game);
        let _ = tx.send(ok);
    });
    let rx = Rc::new(RefCell::new(rx));
    gtk4::glib::timeout_add_local(Duration::from_millis(200), move || {
        use std::sync::mpsc::TryRecvError;
        match rx.borrow_mut().try_recv() {
            Ok(true) => {
                invalidate_textures(Some(&poster_file));
                on_fetched();
                gtk4::glib::ControlFlow::Break
            }
            Ok(false) | Err(TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
            Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
        }
    });
}

/// Ouvre la fiche détaillée « ℹ Infos — <nom> » avec jaquette, synopsis FR,
/// temps de jeu, taille disque du préfixe Proton et bouton de réinitialisation du préfixe.
pub fn open_info_window(root: &AppRoot, game: &Game, on_refreshed: impl Fn() + 'static) {
    let win = Window::new();
    win.set_title(Some(&format!("ℹ Infos — {}", game.name)));
    win.set_modal(true);
    win.set_default_size(700, 540);

    let content = GtkBox::new(Orientation::Vertical, 11);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let header = GtkBox::new(Orientation::Horizontal, 16);
    let cover_box = build_cover_box(root, &game.exe, &game.name, 320, 150, 36);
    let details_box = GtkBox::new(Orientation::Vertical, 4);
    details_box.set_hexpand(true);
    details_box.set_valign(Align::Start);

    let title_lbl = info_label(Some(&game.name));
    title_lbl.add_css_class("title-2");
    let studio_lbl = info_label(None);
    let date_lbl = info_label(None);
    let genres_lbl = info_label(None);
    let score_lbl = info_label(None);

    let playtime_txt = match (
        config::format_playtime_fr(game.playtime_secs),
        game.last_played,
    ) {
        (Some(pt), Some(lp)) => format!(
            "Activité : ⏱ {pt}  •  Dernière session : {}",
            config::format_last_played_fr(lp)
        ),
        (None, Some(lp)) => format!(
            "Activité : Dernière session : {}",
            config::format_last_played_fr(lp)
        ),
        _ => "Activité : Aucune session enregistrée".to_string(),
    };
    let activity_lbl = info_label(Some(&playtime_txt));
    activity_lbl.add_css_class("dim-label");

    for w in [
        &title_lbl,
        &studio_lbl,
        &date_lbl,
        &genres_lbl,
        &score_lbl,
        &activity_lbl,
    ] {
        details_box.append(w);
    }
    header.append(&cover_box);
    header.append(&details_box);
    content.append(&header);
    content.append(&Separator::new(Orientation::Horizontal));

    let syn_head = Label::new(Some("Synopsis"));
    syn_head.add_css_class("heading");
    syn_head.set_xalign(0.0);
    let syn_lbl = info_label(None);
    syn_lbl.set_yalign(0.0);
    let syn_scroll = ScrolledWindow::new();
    syn_scroll.set_vexpand(true);
    syn_scroll.set_min_content_height(115);
    syn_scroll.set_child(Some(&syn_lbl));
    content.append(&syn_head);
    content.append(&syn_scroll);

    // Carte Stockage & Préfixe isolé
    let storage_card = GtkBox::new(Orientation::Horizontal, 10);
    storage_card.add_css_class("deps-card");
    let storage_col = GtkBox::new(Orientation::Vertical, 2);
    storage_col.set_hexpand(true);
    let exe_lbl = info_label(Some(&format!("Exécutable : {}", game.exe.display())));
    exe_lbl.add_css_class("dim-label");
    exe_lbl.add_css_class("monospace");
    let pfx_bytes = root.prefix_size_bytes(&game.exe);
    let pfx_lbl = info_label(Some(&format!(
        "Préfixe isolé ({}) : {}",
        root.game_prefix(&game.exe).display(),
        if pfx_bytes == 0 {
            "non initialisé (0 o)".to_string()
        } else {
            config::format_bytes_fr(pfx_bytes)
        }
    )));
    pfx_lbl.add_css_class("dim-label");
    storage_col.append(&exe_lbl);
    storage_col.append(&pfx_lbl);

    let reset_pfx_btn = Button::with_label("🧹 Réinitialiser le préfixe");
    reset_pfx_btn.set_valign(Align::Center);
    reset_pfx_btn.set_sensitive(
        pfx_bytes > 0
            && !crate::prefix::game_process_running(&root.game_prefix(&game.exe), &game.exe),
    );
    reset_pfx_btn.set_tooltip_text(Some(
        "Sauvegarde les saves détectées dans backups/ puis supprime ce préfixe Proton pour repartir à neuf",
    ));
    storage_card.append(&storage_col);
    storage_card.append(&reset_pfx_btn);
    content.append(&storage_card);

    let status_lbl = info_label(None);
    status_lbl.add_css_class("dim-label");
    content.append(&status_lbl);

    reset_pfx_btn.connect_clicked({
        let r_c = root.clone();
        let g_c = game.clone();
        let pl = pfx_lbl.clone();
        let sl = status_lbl.clone();
        move |btn| {
            btn.set_sensitive(false);
            match r_c.backup_and_reset_prefix(&g_c) {
                Ok(Some(bdir)) => {
                    pl.set_label("Préfixe isolé : réinitialisé (0 o)");
                    sl.set_label(&format!(
                        "✓ Préfixe nettoyé (sauvegardes copiées dans {}).",
                        bdir.display()
                    ));
                }
                Ok(None) => {
                    pl.set_label("Préfixe isolé : réinitialisé (0 o)");
                    sl.set_label(
                        "✓ Préfixe nettoyé — il sera recréé proprement au prochain lancement.",
                    );
                }
                Err(e) => {
                    btn.set_sensitive(true);
                    sl.set_label(&format!("⚠ Échec du nettoyage : {e:#}"));
                }
            }
        }
    });

    let actions = GtkBox::new(Orientation::Horizontal, 8);
    let refresh_btn = Button::with_label("🔄 Actualiser les métadonnées");
    refresh_btn.add_css_class("suggested-action");
    let spacer = Label::default();
    spacer.set_hexpand(true);
    let close_btn = Button::with_label("Fermer");
    actions.append(&refresh_btn);
    actions.append(&spacer);
    actions.append(&close_btn);
    content.append(&actions);

    let apply_meta = {
        let (cover_box, root_c, exe_c, name_c) =
            (cover_box, root.clone(), game.exe.clone(), game.name.clone());
        let (st, dt, gn, sc, sy) = (studio_lbl, date_lbl, genres_lbl, score_lbl, syn_lbl);
        Rc::new(move |meta: Option<&GameMetadata>| {
            populate_cover_box(&cover_box, &root_c, &exe_c, &name_c, 320, 150, 36);
            fill_info_labels(meta, &st, &dt, &gn, &sc, &sy);
        })
    };
    apply_meta(metadata::load_cached(root, &game.exe).as_ref());

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });
    let on_refreshed = Rc::new(on_refreshed);
    refresh_btn.connect_clicked({
        let (root_c, game_c, btn, st, apply, on_ref) = (
            root.clone(),
            game.clone(),
            refresh_btn.clone(),
            status_lbl,
            apply_meta,
            on_refreshed,
        );
        move |_| {
            btn.set_sensitive(false);
            st.set_label("Récupération des métadonnées et des jaquettes en cours…");
            let meta_dir = metadata::metadata_dir(&root_c);
            let (tx, rx) = std::sync::mpsc::channel::<Result<GameMetadata, String>>();
            let (r_t, g_t) = (root_c.clone(), game_c.clone());
            std::thread::spawn(move || {
                let _ = tx.send(metadata::fetch_for_game(&r_t, &g_t).map_err(|e| format!("{e:#}")));
            });
            let rx = Rc::new(RefCell::new(rx));
            let (btn2, st2, apply2, on_ref2) =
                (btn.clone(), st.clone(), apply.clone(), on_ref.clone());
            gtk4::glib::timeout_add_local(Duration::from_millis(200), move || {
                use std::sync::mpsc::TryRecvError;
                match rx.borrow_mut().try_recv() {
                    Ok(Ok(meta)) => {
                        invalidate_textures(Some(&meta_dir));
                        apply2(Some(&meta));
                        st2.set_label(&format!(
                            "Métadonnées mises à jour (source : {}).",
                            meta.source
                        ));
                        btn2.set_sensitive(true);
                        on_ref2();
                        gtk4::glib::ControlFlow::Break
                    }
                    Ok(Err(e)) => {
                        st2.set_label(&format!("Échec : {e}"));
                        btn2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(TryRecvError::Disconnected) => {
                        btn2.set_sensitive(true);
                        gtk4::glib::ControlFlow::Break
                    }
                }
            });
        }
    });

    win.set_child(Some(&content));
    win.present();
}

fn info_label(text: Option<&str>) -> Label {
    let l = Label::new(text);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_selectable(true);
    l
}

fn fill_info_labels(
    meta: Option<&GameMetadata>,
    studio: &Label,
    date: &Label,
    genres: &Label,
    score: &Label,
    syn: &Label,
) {
    let Some(m) = meta else {
        studio.set_label("Studio / Éditeur : —");
        date.set_label("Date de sortie : —");
        genres.set_label("Genres : —");
        score.set_label("Source : non récupérée");
        syn.set_label(
            "Aucune métadonnée en cache pour ce jeu.\nClique sur « 🔄 Actualiser les métadonnées » pour interroger Steam / GOG.",
        );
        return;
    };
    let devs = if m.developers.is_empty() {
        "—".to_string()
    } else {
        m.developers.join(", ")
    };
    let pubs = m.publishers.join(", ");
    studio.set_label(&if pubs.is_empty() || pubs == devs {
        format!("Studio : {devs}")
    } else {
        format!("Studio : {devs}  •  Éditeur : {pubs}")
    });
    date.set_label(&format!(
        "Date de sortie : {}",
        if m.release_date.trim().is_empty() {
            "—"
        } else {
            m.release_date.trim()
        }
    ));
    genres.set_label(&format!(
        "Genres : {}",
        if m.genres.is_empty() {
            "—".into()
        } else {
            m.genres.join(", ")
        }
    ));
    let mut src = vec![format!("Source : {}", m.source)];
    if let Some(id) = m.steam_appid.as_deref() {
        src.push(format!("AppID {id}"));
    }
    if let Some(sc) = m.metacritic {
        src.push(format!("Metacritic : {sc}/100"));
    }
    score.set_label(&src.join("  •  "));
    syn.set_label(if m.short_description.trim().is_empty() {
        "(Aucun synopsis en français disponible sur cette fiche.)"
    } else {
        &m.short_description
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_subtitle_summary_with_year_first() {
        let meta = GameMetadata {
            source: "Steam".into(),
            developers: vec!["Pugstorm".into()],
            genres: vec!["Aventure".into(), "RPG".into(), "Bac à sable".into()],
            release_date: "27 août 2024".into(),
            metacritic: Some(85),
            ..Default::default()
        };
        assert_eq!(
            editorial_subtitle(&meta).as_deref(),
            Some("2024  •  Pugstorm  •  Aventure, RPG")
        );
        assert_eq!(editorial_subtitle(&GameMetadata::default()), None);
    }
}
