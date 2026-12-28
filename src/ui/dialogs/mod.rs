// ============================================================================
// ui/dialogs/mod.rs — composants partagés et dialogues spécialisés GTK4
// ============================================================================

mod deps_data;
mod edit;
mod launch_opts;
mod search;
mod sync;
mod trainer;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, FileFilter, Label, Orientation, ProgressBar, Spinner, Window};

pub use deps_data::{open_data_window, open_deps_window, open_log_window};
pub use edit::{open_edit_game_window, open_remove_game_dialog};
pub use launch_opts::open_launch_options_window;
pub use search::open_search_window;
pub use sync::{open_sync_conflict_dialog, open_sync_window};
pub use trainer::open_trainer_search_window;

pub fn copy_to_clipboard(text: &str) -> bool {
    if let Some(display) = gtk4::gdk::Display::default() {
        display.clipboard().set_text(text);
        true
    } else {
        false
    }
}

pub fn exe_filter() -> Option<FileFilter> {
    let f = FileFilter::new();
    f.set_name(Some("Fichiers .exe"));
    f.add_pattern("*.exe");
    Some(f)
}

pub fn open_folder_in_file_manager(dir: &Path, status: &Label) {
    let target = if dir.exists() {
        dir.to_path_buf()
    } else if let Some(parent) = dir.parent().filter(|p| p.exists()) {
        parent.to_path_buf()
    } else {
        status.set_label(&format!("Dossier introuvable : {}", dir.display()));
        return;
    };
    match std::process::Command::new("xdg-open")
        .arg(&target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            status.set_label(&format!("Dossier ouvert : {}", target.display()));
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => status.set_label(&format!("Impossible d'ouvrir {} : {e}", target.display())),
    }
}

pub struct BusyWin {
    win: Window,
    done: Rc<RefCell<bool>>,
}

impl BusyWin {
    pub fn show(title: &str, message: &str) -> BusyWin {
        let win = Window::new();
        win.set_title(Some(title));
        win.set_default_size(500, -1);
        win.set_resizable(false);

        let content = GtkBox::new(Orientation::Vertical, 14);
        content.set_margin_start(20);
        content.set_margin_end(20);
        content.set_margin_top(18);
        content.set_margin_bottom(18);

        let lbl = Label::new(Some(message));
        lbl.set_wrap(true);
        lbl.set_xalign(0.0);

        let row = GtkBox::new(Orientation::Horizontal, 10);
        let spinner = Spinner::new();
        spinner.set_size_request(24, 24);
        spinner.start();
        let pb = ProgressBar::new();
        pb.set_show_text(false);
        pb.set_pulse_step(0.08);
        pb.set_hexpand(true);
        pb.set_valign(gtk4::Align::Center);
        row.append(&spinner);
        row.append(&pb);

        content.append(&lbl);
        content.append(&row);
        win.set_child(Some(&content));
        win.present();

        let done = Rc::new(RefCell::new(false));
        let done2 = done.clone();
        let pb2 = pb;
        let sp2 = spinner;
        gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
            if *done2.borrow() {
                sp2.stop();
                gtk4::glib::ControlFlow::Break
            } else {
                pb2.pulse();
                gtk4::glib::ControlFlow::Continue
            }
        });
        BusyWin { win, done }
    }

    pub fn close(&self) {
        *self.done.borrow_mut() = true;
        self.win.close();
    }
}
