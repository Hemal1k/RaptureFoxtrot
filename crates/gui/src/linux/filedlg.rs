//! File dialogs of the desktop (through the portal, so KDE shows its own).

use std::path::PathBuf;

use gtk4::prelude::*;
use gtk4::{FileDialog, FileFilter, gio};

pub use crate::data::FileReq;
use crate::i18n::t;

/// Shows the dialog for `req`; `done` gets the chosen path, None if cancelled.
pub fn show(owner: &gtk4::Window, req: &FileReq, done: impl FnOnce(Option<PathBuf>) + 'static) {
    let dialog = FileDialog::new();
    if !matches!(req, FileReq::Exe) {
        let filter = FileFilter::new();
        filter.set_name(Some(t("profiles.fileFilter")));
        filter.add_pattern("*.toml");
        let list = gio::ListStore::new::<FileFilter>();
        list.append(&filter);
        dialog.set_filters(Some(&list));
    }
    let finish = move |r: Result<gio::File, gtk4::glib::Error>, ext: Option<&str>| {
        let path = r.ok().and_then(|f| f.path()).map(|p| match ext {
            Some(e) if p.extension().is_none() => p.with_extension(e),
            _ => p,
        });
        done(path);
    };
    match req {
        FileReq::Export(name) => {
            dialog.set_initial_name(Some(&format!("{name}.toml")));
            dialog.save(Some(owner), gio::Cancellable::NONE, move |r| {
                finish(r, Some("toml"));
            });
        }
        FileReq::Import => dialog.open(Some(owner), gio::Cancellable::NONE, move |r| {
            finish(r, None);
        }),
        FileReq::Exe => {
            dialog.set_initial_folder(Some(&gio::File::for_path("/usr/bin")));
            dialog.open(Some(owner), gio::Cancellable::NONE, move |r| {
                finish(r, None)
            });
        }
    }
}
