//! Windows file dialogs (IFileOpenDialog / IFileSaveDialog). They run their
//! own modal loop, so the window calls them outside a frame (`WM_FILEDLG`).

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FileOpenDialog, FileSaveDialog,
    IFileDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Interface, PCWSTR};

/// What the app asked to pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileReq {
    /// A profile file to import.
    Import,
    /// Where to export the named profile.
    Export(String),
    /// A program for the open profile's app list.
    Exe,
}

/// `filter`: shown name of the file type; `ext`: extension without the dot.
pub fn open(owner: HWND, filter: &str, ext: &str) -> Option<PathBuf> {
    // SAFETY: COM is initialised on this thread (main); all pointers passed
    // live until the calls return.
    unsafe {
        let d: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        setup(&d.cast().ok()?, filter, ext, FOS_PATHMUSTEXIST).ok()?;
        d.Show(Some(owner)).ok()?;
        result(&d.cast().ok()?)
    }
}

/// `name`: suggested file name (without extension).
pub fn save(owner: HWND, filter: &str, ext: &str, name: &str) -> Option<PathBuf> {
    // SAFETY: as in `open`.
    unsafe {
        let d: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        setup(&d.cast().ok()?, filter, ext, FOS_OVERWRITEPROMPT).ok()?;
        d.SetFileName(&HSTRING::from(name)).ok()?;
        d.SetDefaultExtension(&HSTRING::from(ext)).ok()?;
        d.Show(Some(owner)).ok()?;
        result(&d.cast().ok()?)
    }
}

/// # Safety
/// `d` is a live file dialog.
unsafe fn setup(
    d: &IFileDialog,
    filter: &str,
    ext: &str,
    more: windows::Win32::UI::Shell::FILEOPENDIALOGOPTIONS,
) -> windows::core::Result<()> {
    let name = HSTRING::from(filter);
    let spec = HSTRING::from(format!("*.{ext}"));
    let types = [COMDLG_FILTERSPEC {
        pszName: PCWSTR(name.as_ptr()),
        pszSpec: PCWSTR(spec.as_ptr()),
    }];
    // SAFETY: the strings outlive the calls (the dialog copies them).
    unsafe {
        d.SetFileTypes(&types)?;
        let opts = d.GetOptions()?;
        d.SetOptions(opts | FOS_FORCEFILESYSTEM | more)
    }
}

/// # Safety
/// `d` is a dialog whose `Show` succeeded.
unsafe fn result(d: &IFileDialog) -> Option<PathBuf> {
    // SAFETY: the returned string is freed with CoTaskMemFree once copied.
    unsafe {
        let item = d.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}
