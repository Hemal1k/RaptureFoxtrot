//! Plain-text clipboard (text fields: Ctrl+C / X / V).
//!
//! GTK hands clipboard text over later, the UI wants it at once: the window
//! fetches it when Ctrl+V is pressed and passes the key on when it is here.

use std::cell::RefCell;

use gtk4::gdk;
use gtk4::prelude::*;

thread_local! {
    static PASTED: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn clipboard() -> Option<gdk::Clipboard> {
    gdk::Display::default().map(|d| d.clipboard())
}

pub fn copy(text: &str) {
    if let Some(c) = clipboard() {
        c.set_text(text);
    }
}

/// Fetches the text, then calls `ready` (`paste` returns it from then on).
pub fn fetch(ready: impl FnOnce() + 'static) {
    let Some(c) = clipboard() else {
        return;
    };
    c.read_text_async(gtk4::gio::Cancellable::NONE, move |r| {
        let text = r.ok().flatten().map(|s| s.to_string());
        PASTED.with(|p| *p.borrow_mut() = text);
        ready();
    });
}

pub fn paste() -> Option<String> {
    PASTED.with(|p| p.borrow_mut().take())
}
