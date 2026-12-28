// ============================================================================
// ui/dialogs/edit.rs — modification d'un jeu (titre / .exe avec renommage auto)
//   et confirmation de retrait avec option de suppression du préfixe sur disque.
// ============================================================================

use std::path::Path;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, Entry, FileDialog, Label, Orientation, Window,
};

use super::exe_filter;
use crate::config::{self, Game};
use crate::ui::actions::UiCtx;
use crate::ui::tex_cache::invalidate_textures;

pub fn open_remove_game_dialog(ctx: &UiCtx, game: &Game) {
    let pfx_bytes = ctx.root.prefix_size_bytes(&game.exe);
    let has_trainers = !crate::trainer::list_trainers(&ctx.root, &game.exe).is_empty();

    let dlg = Window::new();
    dlg.set_title(Some(&format!("Retirer — {}", game.name)));
    dlg.set_default_size(520, -1);
    dlg.set_modal(true);
    dlg.set_resizable(false);

    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content.set_margin_top(16);
    content.set_margin_bottom(16);

    let head = Label::new(Some(&format!(
        "Retirer « {} » de Copy Launcher ?",
        game.name
    )));
    head.set_xalign(0.0);
    head.add_css_class("title-3");
    content.append(&head);

    let note = Label::new(Some(
        "L'installation d'origine du jeu (dans Steam, Heroic, Lutris, Bottles…) n'est jamais touchée.",
    ));
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("dim-label");
    content.append(&note);

    let disk_label = if pfx_bytes > 0 {
        format!(
            "Supprimer aussi le préfixe Proton isolé ({}) et les trainers/logs associés",
            config::format_bytes_fr(pfx_bytes)
        )
    } else if has_trainers {
        "Supprimer aussi les trainers FLiNG, jaquettes et logs associés".to_string()
    } else {
        "Supprimer aussi le cache de jaquette et les journaux associés".to_string()
    };
    let purge_chk = CheckButton::with_label(&disk_label);
    purge_chk.set_active(false);
    content.append(&purge_chk);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(Align::End);
    let cancel_btn = Button::with_label("Annuler");
    cancel_btn.connect_clicked({
        let d = dlg.clone();
        move |_| d.close()
    });

    let confirm_btn = Button::with_label("🗑 Retirer");
    confirm_btn.add_css_class("destructive-action");
    confirm_btn.connect_clicked({
        let c = ctx.clone();
        let g0 = game.clone();
        let d = dlg.clone();
        move |_| {
            let wipe_disk = purge_chk.is_active();
            let key = g0.exe.to_string_lossy().into_owned();
            let pfx = c.root.game_prefix(&g0.exe);
            if let Some((gpid, tpid, _)) = c.running.borrow_mut().remove(&key) {
                crate::prefix::stop_prefix(&pfx, g0.proton.as_deref().map(Path::new));
                if gpid > 0 {
                    crate::prefix::stop(gpid);
                }
                if let Some(tp) = tpid {
                    crate::prefix::stop(tp);
                }
            }
            {
                let mut gb = c.games.borrow_mut();
                if let Some(pos) = (0..gb.games.len())
                    .rev()
                    .find(|i| gb.games[*i].exe == g0.exe)
                {
                    let _ = gb.remove(pos);
                    let _ = gb.save(&c.root);
                }
            }
            if wipe_disk {
                let _ = c.root.remove_single_game_artifacts(&g0.exe);
                invalidate_textures(None);
                c.status.set_label(&format!(
                    "« {} » retiré (préfixe et fichiers associés supprimés).",
                    g0.name
                ));
            } else {
                c.status
                    .set_label(&format!("« {} » retiré de la bibliothèque.", g0.name));
            }
            c.refresh();
            d.close();
        }
    });

    hbar.append(&cancel_btn);
    hbar.append(&confirm_btn);
    content.append(&hbar);

    dlg.set_child(Some(&content));
    dlg.present();
}

pub fn open_edit_game_window(ctx: &UiCtx, game: &Game) {
    let win = Window::new();
    win.set_title(Some(&format!("Modifier le jeu — {}", game.name)));
    win.set_default_size(620, -1);
    win.set_modal(true);

    let content = GtkBox::new(Orientation::Vertical, 10);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_margin_top(14);
    content.set_margin_bottom(14);

    let name_lbl = Label::new(Some("Titre affiché du jeu"));
    name_lbl.set_xalign(0.0);
    name_lbl.add_css_class("heading");
    let name_entry = Entry::new();
    name_entry.set_text(&game.name);
    name_entry.set_hexpand(true);
    content.append(&name_lbl);
    content.append(&name_entry);

    let exe_lbl = Label::new(Some("Chemin de l'exécutable Windows (.exe)"));
    exe_lbl.set_xalign(0.0);
    exe_lbl.add_css_class("heading");
    let exe_row = GtkBox::new(Orientation::Horizontal, 8);
    let exe_entry = Entry::new();
    exe_entry.set_text(&game.exe.display().to_string());
    exe_entry.set_hexpand(true);
    let browse_btn = Button::with_label("Parcourir…");
    exe_row.append(&exe_entry);
    exe_row.append(&browse_btn);
    content.append(&exe_lbl);
    content.append(&exe_row);

    browse_btn.connect_clicked({
        let e2 = exe_entry.clone();
        move |_| {
            let e3 = e2.clone();
            let fdlg = FileDialog::new();
            fdlg.set_title("Sélectionner le fichier du jeu (.exe)");
            fdlg.set_default_filter(exe_filter().as_ref());
            fdlg.open(
                Option::<&Window>::None,
                Option::<&gtk4::gio::Cancellable>::None,
                move |res| {
                    if let Ok(file) = res
                        && let Some(p) = file.path()
                    {
                        e3.set_text(&p.display().to_string());
                    }
                },
            );
        }
    });

    let info = Label::new(Some(
        "Changer d'exécutable renomme automatiquement le préfixe, les trainers, les jaquettes et le log.",
    ));
    info.set_wrap(true);
    info.set_xalign(0.0);
    info.add_css_class("dim-label");
    content.append(&info);

    let result = Label::default();
    result.set_wrap(true);
    result.set_xalign(0.0);
    content.append(&result);

    let hbar = GtkBox::new(Orientation::Horizontal, 8);
    hbar.set_halign(Align::End);
    let close_btn = Button::with_label("Annuler");
    let save_btn = Button::with_label("💾 Enregistrer");
    save_btn.add_css_class("suggested-action");
    hbar.append(&close_btn);
    hbar.append(&save_btn);
    content.append(&hbar);

    close_btn.connect_clicked({
        let w = win.clone();
        move |_| w.close()
    });

    save_btn.connect_clicked({
        let c = ctx.clone();
        let old_exe = game.exe.clone();
        let w = win.clone();
        move |_| {
            let new_name = name_entry.text().trim().to_string();
            if new_name.is_empty() {
                result.set_label("Le titre ne peut pas être vide.");
                return;
            }
            let typed = exe_entry.text();
            if typed.trim().is_empty() {
                result.set_label("Le chemin de l'exécutable ne peut pas être vide.");
                return;
            }
            let new_exe = crate::expand_tilde(typed.trim());
            let ext_ok = new_exe
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .as_deref()
                == Some("exe");
            if !ext_ok {
                result.set_label("Le chemin doit pointer vers un fichier .exe.");
                return;
            }
            if !new_exe.is_file() {
                result.set_label(&format!("Fichier introuvable : {}", new_exe.display()));
                return;
            }
            let new_exe = new_exe.canonicalize().unwrap_or(new_exe);
            let mut msg;
            {
                let mut gb = c.games.borrow_mut();
                let Some(pos) = gb.games.iter().position(|x| x.exe == old_exe) else {
                    result.set_label("Ce jeu n'est plus dans la liste.");
                    return;
                };
                if new_exe != old_exe
                    && let Some(other) = gb
                        .games
                        .iter()
                        .enumerate()
                        .find(|(i, x)| *i != pos && crate::library::same_exe_path(&x.exe, &new_exe))
                        .map(|(_, x)| x)
                {
                    result.set_label(&format!(
                        "Un autre jeu utilise déjà cet exécutable (« {} »).",
                        other.name
                    ));
                    return;
                }
                let prev_name = gb.games[pos].name.clone();
                gb.games[pos].name = new_name.clone();
                gb.games[pos].exe = new_exe.clone();
                if let Err(e) = gb.save(&c.root) {
                    gb.games[pos].name = prev_name;
                    gb.games[pos].exe = old_exe.clone();
                    result.set_label(&format!("Erreur d'enregistrement : {e}"));
                    return;
                }
                msg = format!("Jeu modifié : « {new_name} » — {}", new_exe.display());
                if new_exe != old_exe {
                    for m in c.root.rename_game_data(&old_exe, &new_exe) {
                        msg.push_str(&format!(" — {m}"));
                    }
                    invalidate_textures(None);
                }
            }
            c.status.set_label(&msg);
            c.refresh();
            w.close();
        }
    });

    win.set_child(Some(&content));
    win.present();
}
