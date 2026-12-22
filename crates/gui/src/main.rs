//! Rapture Foxtrot app window (2.0): native Win32 + Direct2D client of
//! `foxtrotd` (ADR-0019). It never opens the keyboard itself; closing it
//! leaves only the small background service running.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Pages of the later steps use the rest of the toolkit (plan step 7 removes this).
// Widgets take position and size as plain numbers (x, y, w …).
#![allow(clippy::too_many_arguments)]

#[cfg(not(any(windows, target_os = "linux")))]
compile_error!("foxtrot-gui runs on Windows and Linux");

mod app;
mod backend;
#[cfg_attr(target_os = "linux", path = "linux/clip.rs")]
mod clip;
mod cmd;
mod data;
#[cfg_attr(target_os = "linux", path = "linux/filedlg.rs")]
mod filedlg;
mod geom;
#[cfg_attr(target_os = "linux", path = "linux/gfx.rs")]
mod gfx;
mod hid;
mod i18n;
mod icons;
mod keyboard;
mod msgs;
mod pages;
mod simulate;
mod svgpath;
mod theme;
mod ui;
#[cfg_attr(target_os = "linux", path = "linux/win.rs")]
mod win;

#[cfg(windows)]
fn main() {
    // one window: a second start brings the open one to the front
    if win::focus_existing() {
        return;
    }
    // SAFETY: COM for this thread (DirectWrite and the file dialogs).
    unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if let Err(e) = win::run() {
        // no console in release builds; a message box says what failed
        let text: Vec<u16> = format!("Rapture Foxtrot could not start:\n{e}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: a NUL-terminated local string.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
            MessageBoxW(
                None,
                windows::core::PCWSTR(text.as_ptr()),
                win::TITLE,
                MB_ICONERROR,
            );
        }
        std::process::exit(1);
    }
}

#[cfg(target_os = "linux")]
fn main() {
    win::run();
}
