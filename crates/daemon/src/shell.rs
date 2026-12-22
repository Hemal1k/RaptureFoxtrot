//! The daemon's hidden window: display/lock notifications for the lights-off
//! rules (ADR-0010) and the notification-area (tray) icon (ADR-0011).
//!
//! The tray lives here and not in the GUI so that it costs a few hundred KiB
//! instead of a WebView; the GUI window is started only when opened.

use std::sync::Arc;

use crate::control::Control;

/// Start the shell thread. Failures are logged, not fatal: the daemon still
/// drives the keyboard without notifications or icon.
#[cfg(windows)]
pub fn start(control: Arc<Control>) {
    let spawned = std::thread::Builder::new()
        .name("shell".into())
        .spawn(move || {
            if let Err(e) = win::run(control) {
                tracing::warn!("shell window unavailable: {e}");
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("cannot start the shell thread: {e}");
    }
}

#[cfg(target_os = "linux")]
pub fn start(control: Arc<Control>) {
    crate::linux::start(control);
}

/// Show or hide the tray icon (from any thread).
#[cfg(windows)]
pub fn set_tray_visible(visible: bool) {
    win::post_tray(visible);
}

#[cfg(target_os = "linux")]
pub fn set_tray_visible(visible: bool) {
    crate::tray::set_visible(visible);
}

/// Switch between the app icon and the one-colour icon (from any thread).
#[cfg(windows)]
pub fn set_tray_mono(mono: bool) {
    win::post_mono(mono);
}

/// The icon looks at the settings itself (`crate::tray::check`).
#[cfg(target_os = "linux")]
pub fn set_tray_mono(_mono: bool) {}

/// Register or drop the backlight hotkey (from any thread).
#[cfg(windows)]
pub fn set_hotkey(on: bool) {
    win::post_hotkey(on);
}

#[cfg(target_os = "linux")]
pub use crate::linux::set_hotkey;

/// Remove the icon before the process exits (otherwise it lingers until
/// the mouse passes over it).
#[cfg(windows)]
pub fn remove_tray() {
    win::remove_tray();
}

#[cfg(target_os = "linux")]
pub fn remove_tray() {
    crate::tray::set_visible(false);
    crate::linux::stop();
}

/// Tray menu texts (the GUI's language, `Settings::language`).
pub struct Texts {
    pub open: &'static str,
    pub auto: &'static str,
    pub resend: &'static str,
    pub backlight_off: &'static str,
    /// Submenu with the profiles: "<profile>: <active>".
    pub profile: &'static str,
    pub hide: &'static str,
    pub quit: &'static str,
    /// Shown greyed at the top of the menu and in the tooltip.
    pub no_keyboard: &'static str,
    /// Tooltip: "<profile> · <mode>".
    pub tip_auto: &'static str,
    pub tip_pinned: &'static str,
}

pub fn texts(language: &str) -> Texts {
    match language {
        "cs" => Texts {
            open: "Otevřít Rapture Foxtrot",
            auto: "Přepínat profily podle aplikace",
            resend: "Obnovit podsvícení z aktivního profilu",
            backlight_off: "Vypnout podsvícení	Ctrl+Alt+F12",
            profile: "Profil",
            hide: "Skrýt tuto ikonu",
            quit: "Ukončit",
            no_keyboard: "Klávesnice není připojena",
            tip_auto: "podle aplikace",
            tip_pinned: "zvoleno ručně",
        },
        _ => Texts {
            open: "Open Rapture Foxtrot",
            auto: "Switch profiles by app",
            resend: "Restore lighting from the active profile",
            backlight_off: "Backlight off	Ctrl+Alt+F12",
            profile: "Profile",
            hide: "Hide this icon",
            quit: "Quit",
            no_keyboard: "Keyboard not connected",
            tip_auto: "by app",
            tip_pinned: "chosen by hand",
        },
    }
}

/// Tooltip of the tray icon: the app, then the active profile and how it was
/// chosen, or that the keyboard is missing.
pub fn tooltip(t: &Texts, connected: bool, active: Option<&str>, pinned: bool) -> String {
    const TITLE: &str = "Rapture Foxtrot";
    if !connected {
        return format!("{TITLE}\n{}", t.no_keyboard);
    }
    match active {
        Some(name) => {
            let how = if pinned { t.tip_pinned } else { t.tip_auto };
            format!("{TITLE}\n{name} · {how}")
        }
        None => TITLE.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_names_profile_and_mode() {
        let t = texts("cs");
        assert_eq!(
            tooltip(&t, true, Some("hry"), false),
            "Rapture Foxtrot\nhry · podle aplikace"
        );
        assert_eq!(
            tooltip(&t, false, Some("hry"), true),
            "Rapture Foxtrot\nKlávesnice není připojena"
        );
        assert_eq!(tooltip(&texts("en"), true, None, false), "Rapture Foxtrot");
    }
}

#[cfg(windows)]
mod win {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use foxtrot_core::ipc::Request;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LoadLibraryW,
    };
    use windows_sys::Win32::System::Power::{
        POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    };
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
    };
    use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_F12,
    };
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CheckMenuRadioItem, CreateIconFromResourceEx, CreatePopupMenu,
        CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyIcon, DestroyMenu,
        DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, HICON, HMENU, IsIconic, IsWindow,
        LR_DEFAULTCOLOR, MF_BYCOMMAND, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
        MSG, PBT_POWERSETTINGCHANGE, PostMessageW, RegisterClassW, RegisterWindowMessageW,
        SW_RESTORE, SetForegroundWindow, SetMenuDefaultItem, ShowWindow, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_HOTKEY, WM_LBUTTONUP, WM_MOUSEMOVE,
        WM_NULL, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_WTSSESSION_CHANGE,
        WNDCLASSW, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    };
    use windows_sys::core::GUID;

    use super::{texts, tooltip};
    use crate::control::Control;
    use crate::lights::{DISPLAY_OFF, LOCKED};

    /// Tray icon callback message.
    const WM_TRAY: u32 = WM_APP + 1;
    /// `wParam` 1 = show the icon, 0 = hide it.
    const WM_SET_TRAY: u32 = WM_APP + 2;
    const ID_OPEN: usize = 1;
    const ID_AUTO: usize = 2;
    const ID_QUIT: usize = 3;
    const ID_BACKLIGHT: usize = 4;
    const ID_RESEND: usize = 5;
    const ID_STATUS: usize = 6;
    const ID_HIDE: usize = 7;
    /// `wParam` 1 = register the hotkey, 0 = drop it.
    const WM_SET_HOTKEY: u32 = WM_APP + 3;
    /// `wParam` 1 = one-colour tray icon, 0 = the app icon.
    const WM_SET_MONO: u32 = WM_APP + 4;
    const HOTKEY_ID: i32 = 1;
    /// Profile `i` of the menu has id `ID_PROFILE + i`.
    const ID_PROFILE: usize = 100;
    /// Tooltip title without a profile.
    const GUI_TITLE: &str = "Rapture Foxtrot";
    /// Window class of the GUI (crates/gui/src/win.rs `CLASS`).
    const GUI_CLASS: &str = "RaptureFoxtrotWindow";
    const ICON_PNG: &[u8] = include_bytes!("../../../assets/icon-32.png");
    /// The app icon's shape in one colour, for dark and light taskbars.
    const ICON_WHITE_PNG: &[u8] = include_bytes!("../../../assets/tray-white-32.png");
    const ICON_BLACK_PNG: &[u8] = include_bytes!("../../../assets/tray-black-32.png");

    static CONTROL: OnceLock<Arc<Control>> = OnceLock::new();
    static HWND_MAIN: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
    static ICON: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
    /// The one-colour icon is shown (setting `tray_mono`).
    static MONO: AtomicBool = AtomicBool::new(false);
    /// Tooltip last given to the icon; refreshed when the mouse is over it.
    static TIP: Mutex<String> = Mutex::new(String::new());
    /// Sent to every top-level window when Explorer restarts.
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn post_tray(visible: bool) {
        let hwnd = HWND_MAIN.load(Ordering::Acquire);
        if !hwnd.is_null() {
            // SAFETY: posting a message to our own window; no pointers passed.
            unsafe { PostMessageW(hwnd, WM_SET_TRAY, usize::from(visible), 0) };
        }
    }

    pub fn post_mono(mono: bool) {
        let hwnd = HWND_MAIN.load(Ordering::Acquire);
        if !hwnd.is_null() {
            // SAFETY: posting a message to our own window; no pointers passed.
            unsafe { PostMessageW(hwnd, WM_SET_MONO, usize::from(mono), 0) };
        }
    }

    /// Windows "system mode" (taskbar, Start): `SystemUsesLightTheme` = 0 means dark.
    fn taskbar_dark() -> bool {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("SystemUsesLightTheme");
        let mut value: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: NUL-terminated locals; `value` is a live u32 of `size` bytes.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut value).cast(),
                &mut size,
            )
        };
        rc != 0 || value == 0
    }

    /// Load the icon for the current setting and taskbar mode, show it if the
    /// tray icon is there, and free the one it replaces.
    fn load_icon(hwnd: HWND, update: bool) {
        let png = if !MONO.load(Ordering::Relaxed) {
            ICON_PNG
        } else if taskbar_dark() {
            ICON_WHITE_PNG
        } else {
            ICON_BLACK_PNG
        };
        // SAFETY: `png` is static PNG data of the given length (PNG-compressed
        // icon data is accepted since Windows Vista); the old icon is no
        // longer used by the shell after NIM_MODIFY and is ours to destroy.
        unsafe {
            let icon = CreateIconFromResourceEx(
                png.as_ptr(),
                png.len() as u32,
                1,
                0x0003_0000,
                0,
                0,
                LR_DEFAULTCOLOR,
            );
            if icon.is_null() {
                tracing::warn!("cannot load the tray icon image");
                return;
            }
            let old = ICON.swap(icon, Ordering::Relaxed);
            if update {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = 1;
                nid.uFlags = NIF_ICON;
                nid.hIcon = icon as HICON;
                Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
            if !old.is_null() {
                DestroyIcon(old as HICON);
            }
        }
    }

    pub fn post_hotkey(on: bool) {
        let hwnd = HWND_MAIN.load(Ordering::Acquire);
        if !hwnd.is_null() {
            // SAFETY: posting a message to our own window; no pointers passed.
            unsafe { PostMessageW(hwnd, WM_SET_HOTKEY, usize::from(on), 0) };
        }
    }

    /// Hotkeys belong to the registering thread, so this runs on the shell
    /// thread only. Ctrl+Alt+F12: no AltGr character on Czech/Slovak
    /// layouts (Ctrl+Alt = AltGr there), unlike Ctrl+Alt+letter.
    fn hotkey(hwnd: HWND, on: bool) {
        // SAFETY: plain calls on our own window handle.
        unsafe {
            if on {
                if RegisterHotKey(
                    hwnd,
                    HOTKEY_ID,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    u32::from(VK_F12),
                ) == 0
                {
                    tracing::warn!("Ctrl+Alt+F12 is taken by another program");
                }
            } else {
                UnregisterHotKey(hwnd, HOTKEY_ID);
            }
        }
    }

    pub fn remove_tray() {
        let hwnd = HWND_MAIN.load(Ordering::Acquire);
        if !hwnd.is_null() {
            tray_icon(hwnd, false);
        }
    }

    /// A hidden top-level window (not message-only: those get no
    /// broadcasts) and its message loop. Returns only on failure.
    pub fn run(control: Arc<Control>) -> Result<(), String> {
        let tray = control.settings().tray_icon;
        let hot = control.settings().backlight_hotkey;
        MONO.store(control.settings().tray_mono, Ordering::Relaxed);
        let _ = CONTROL.set(control);
        let class = wide("FoxtrotdShell");
        // SAFETY: plain Win32 calls. `class` outlives the window (this
        // function never returns while the window exists), every pointer
        // refers to a live local, and `wndproc` has the WNDPROC signature.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            if RegisterClassW(&wc) == 0 {
                return Err("RegisterClassW failed".into());
            }
            // Style 0 and no ShowWindow: the window is never visible.
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err("CreateWindowExW failed".into());
            }
            HWND_MAIN.store(hwnd, Ordering::Release);
            let taskbar = wide("TaskbarCreated");
            TASKBAR_CREATED.store(RegisterWindowMessageW(taskbar.as_ptr()), Ordering::Relaxed);
            // Windows sends the current display state right after this.
            if RegisterPowerSettingNotification(
                hwnd,
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ) == 0
            {
                tracing::warn!("display state notifications unavailable");
            }
            if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
                tracing::warn!("lock notifications unavailable");
            }
            load_icon(hwnd, false);
            if tray {
                tray_icon(hwnd, true);
            }
            if hot {
                hotkey(hwnd, true);
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                DispatchMessageW(&msg);
            }
        }
        Err("message loop ended".into())
    }

    /// Add or remove the icon. Adding an existing icon fails harmlessly.
    fn tray_icon(hwnd: HWND, show: bool) {
        // SAFETY: NOTIFYICONDATAW is plain data; zeroed is its documented
        // initial state. `nid` is a live local for the call.
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            if show {
                nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
                nid.uCallbackMessage = WM_TRAY;
                nid.hIcon = ICON.load(Ordering::Relaxed) as HICON;
                set_tip(&mut nid, &current_tip());
                Shell_NotifyIconW(NIM_ADD, &nid);
            } else {
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
    }

    fn current_tip() -> String {
        let Some(c) = CONTROL.get() else {
            return GUI_TITLE.to_owned();
        };
        let (_, active, pinned) = c.menu_state();
        tooltip(
            &texts(&c.settings().language),
            c.connected(),
            active.as_deref(),
            pinned,
        )
    }

    /// Copy `tip` into the fixed tooltip buffer (cut to fit, NUL-terminated).
    fn set_tip(nid: &mut NOTIFYICONDATAW, tip: &str) {
        nid.szTip = [0; 128];
        let max = nid.szTip.len() - 1;
        for (d, s) in nid.szTip[..max].iter_mut().zip(tip.encode_utf16()) {
            *d = s;
        }
    }

    /// Called when the mouse moves over the icon: update the tooltip only
    /// when its text changed (cheap; no timer needed).
    fn refresh_tip(hwnd: HWND) {
        let tip = current_tip();
        let mut last = TIP.lock().unwrap_or_else(|p| p.into_inner());
        if *last == tip {
            return;
        }
        // SAFETY: as in `tray_icon`; `nid` is a live local for the call.
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_TIP;
            set_tip(&mut nid, &tip);
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
        *last = tip;
    }

    fn gui_window() -> HWND {
        let class = wide(GUI_CLASS);
        // SAFETY: NUL-terminated local; a null title matches any title.
        unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) }
    }

    /// Bring the GUI to the front, or start it from the daemon's folder.
    fn open_gui() {
        let hwnd = gui_window();
        if !hwnd.is_null() {
            // SAFETY: `hwnd` came from FindWindowW; a stale handle only makes
            // these calls fail.
            unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
            return;
        }
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("foxtrot-gui.exe")));
        match exe {
            Some(path) if path.is_file() => {
                if let Err(e) = std::process::Command::new(&path).spawn() {
                    tracing::warn!("cannot start {}: {e}", path.display());
                }
            }
            other => tracing::warn!("GUI not found: {:?}", other.map(PathBuf::into_os_string)),
        }
    }

    /// Close the GUI first (its close handler talks to the daemon and would
    /// otherwise start a new one), then stop the daemon.
    fn quit() {
        let spawned = std::thread::Builder::new().name("quit".into()).spawn(|| {
            let hwnd = gui_window();
            if !hwnd.is_null() {
                // SAFETY: posting WM_CLOSE to a window handle; no pointers.
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                let deadline = Instant::now() + Duration::from_secs(3);
                // SAFETY: IsWindow accepts any handle value.
                while unsafe { IsWindow(hwnd) } != 0 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            if let Some(c) = CONTROL.get() {
                c.handle(Request::Shutdown);
            }
        });
        if let Err(e) = spawned {
            tracing::warn!("cannot quit: {e}");
        }
    }

    /// Run `f` off the shell thread: it may wait for locks or the registry,
    /// and the window must keep pumping messages.
    fn in_background(f: fn(&Control)) {
        let spawned = std::thread::Builder::new()
            .name("tray-action".into())
            .spawn(move || {
                if let Some(c) = CONTROL.get() {
                    f(c);
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("cannot run the tray action: {e}");
        }
    }

    /// `uxtheme.dll` exports by ordinal only (undocumented, stable since
    /// Windows 10 1903; used the same way by Explorer-style apps):
    /// 135 `SetPreferredAppMode(mode)`, 136 `FlushMenuThemes()`.
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemes = unsafe extern "system" fn();
    static UXTHEME: OnceLock<Option<(SetPreferredAppMode, FlushMenuThemes)>> = OnceLock::new();

    /// Windows "app mode": `AppsUseLightTheme` = 0 means dark.
    fn apps_dark() -> bool {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("AppsUseLightTheme");
        let mut value: u32 = 1;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: NUL-terminated locals; `value` is a live u32 of `size` bytes.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut value).cast(),
                &mut size,
            )
        };
        rc == 0 && value == 0
    }

    /// Make popup menus follow the Windows light/dark app mode. Checked
    /// each time the menu opens, so a change of the mode applies at once.
    fn menu_theme() {
        let funcs = UXTHEME.get_or_init(|| {
            let dll = wide("uxtheme.dll");
            // SAFETY: loading a system DLL by name; ordinals are passed as
            // MAKEINTRESOURCE-style pointers, and the transmuted signatures
            // are those of the ordinals named above.
            unsafe {
                let lib = LoadLibraryW(dll.as_ptr());
                if lib.is_null() {
                    return None;
                }
                let set = GetProcAddress(lib, 135 as *const u8)?;
                let flush = GetProcAddress(lib, 136 as *const u8)?;
                Some((
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, SetPreferredAppMode>(set),
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, FlushMenuThemes>(flush),
                ))
            }
        });
        if let Some((set, flush)) = funcs {
            // 2 = ForceDark, 3 = ForceLight.
            let mode = if apps_dark() { 2 } else { 3 };
            // SAFETY: see UXTHEME; plain integer argument.
            unsafe {
                set(mode);
                flush();
            }
        }
    }

    fn show_menu(hwnd: HWND) {
        let Some(control) = CONTROL.get() else {
            return;
        };
        let t = texts(&control.settings().language);
        let (profiles, active, pinned) = control.menu_state();
        let connected = control.connected();
        // SAFETY: the menu is created, shown and destroyed within this
        // function; every string is a NUL-terminated local alive for its call.
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let add = |m: HMENU, flags, id: usize, text: &str| {
                let w = wide(text);
                AppendMenuW(m, flags, id, w.as_ptr());
            };
            let sep = || {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            };
            if !connected {
                add(menu, MF_STRING | MF_GRAYED, ID_STATUS, t.no_keyboard);
                sep();
            }
            add(menu, MF_STRING, ID_OPEN, t.open);
            SetMenuDefaultItem(menu, ID_OPEN as u32, 0);
            sep();
            // profiles in a submenu; the active one has a radio dot
            let sub = CreatePopupMenu();
            if !sub.is_null() {
                for (i, name) in profiles.iter().enumerate() {
                    add(sub, MF_STRING, ID_PROFILE + i, name);
                }
                if let Some(i) = profiles
                    .iter()
                    .position(|p| active.as_deref() == Some(p.as_str()))
                {
                    let last = (ID_PROFILE + profiles.len() - 1) as u32;
                    let id = (ID_PROFILE + i) as u32;
                    CheckMenuRadioItem(sub, ID_PROFILE as u32, last, id, MF_BYCOMMAND);
                }
                let label = match &active {
                    Some(a) => format!("{}: {a}", t.profile),
                    None => t.profile.to_owned(),
                };
                add(menu, MF_STRING | MF_POPUP, sub as usize, &label);
            }
            add(
                menu,
                MF_STRING | if pinned { 0 } else { MF_CHECKED },
                ID_AUTO,
                t.auto,
            );
            sep();
            let check = |on: bool| if on { MF_CHECKED } else { 0 };
            let off = control.backlight_off();
            add(
                menu,
                MF_STRING | if connected && !off { 0 } else { MF_GRAYED },
                ID_RESEND,
                t.resend,
            );
            add(menu, MF_STRING | check(off), ID_BACKLIGHT, t.backlight_off);
            sep();
            add(menu, MF_STRING, ID_HIDE, t.hide);
            add(menu, MF_STRING, ID_QUIT, t.quit);

            menu_theme();
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            // Required so the menu closes when clicking elsewhere (MS docs).
            SetForegroundWindow(hwnd);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            PostMessageW(hwnd, WM_NULL, 0, 0);
            // destroys the profile submenu too
            DestroyMenu(menu);
            match id {
                0 => {}
                ID_OPEN => open_gui(),
                ID_QUIT => quit(),
                // shown again from the app's Settings
                ID_HIDE => in_background(|c| {
                    let mut s = c.settings();
                    s.tray_icon = false;
                    c.handle(Request::SetSettings { settings: s });
                }),
                ID_BACKLIGHT => in_background(|c| c.toggle_backlight()),
                ID_RESEND => in_background(|c| {
                    c.handle(Request::Resend);
                }),
                ID_AUTO => {
                    let req = match (pinned, active) {
                        (true, _) => Some(Request::Auto),
                        (false, Some(name)) => Some(Request::Activate { name }),
                        (false, None) => None,
                    };
                    if let Some(req) = req {
                        control.handle(req);
                    }
                }
                n if n >= ID_PROFILE => {
                    if let Some(name) = profiles.get(n - ID_PROFILE) {
                        control.handle(Request::Activate { name: name.clone() });
                    }
                }
                _ => {}
            }
        }
    }

    /// `lParam` of WM_SETTINGCHANGE names "ImmersiveColorSet" (light / dark mode).
    fn is_color_set(lp: LPARAM) -> bool {
        if lp == 0 {
            return false;
        }
        let want: Vec<u16> = "ImmersiveColorSet".encode_utf16().collect();
        // SAFETY: a non-null lParam of WM_SETTINGCHANGE is a NUL-terminated
        // string valid for the call; at most want.len() + 1 units are read,
        // stopping at the first NUL.
        unsafe {
            let p = lp as *const u16;
            for (i, &w) in want.iter().enumerate() {
                if *p.add(i) != w {
                    return false;
                }
            }
            *p.add(want.len()) == 0
        }
    }

    /// `GUID` has no `PartialEq` in windows-sys.
    fn same_guid(a: &GUID, b: &GUID) -> bool {
        (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_POWERBROADCAST if wp == PBT_POWERSETTINGCHANGE as usize && lp != 0 => {
                // SAFETY: for PBT_POWERSETTINGCHANGE, lParam points to a
                // POWERBROADCAST_SETTING valid for the duration of the call.
                let s = unsafe { &*(lp as *const POWERBROADCAST_SETTING) };
                if same_guid(&s.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE) && s.DataLength >= 1 {
                    // 0 = off, 1 = on, 2 = dimmed (MS docs, GUID_CONSOLE_DISPLAY_STATE).
                    let off = s.Data[0] == 0;
                    tracing::info!(display_off = off, "display state");
                    DISPLAY_OFF.store(off, Ordering::Relaxed);
                }
                1
            }
            WM_WTSSESSION_CHANGE => {
                match wp as u32 {
                    WTS_SESSION_LOCK => LOCKED.store(true, Ordering::Relaxed),
                    WTS_SESSION_UNLOCK => LOCKED.store(false, Ordering::Relaxed),
                    _ => {}
                }
                0
            }
            WM_TRAY => {
                match lp as u32 {
                    WM_LBUTTONUP => open_gui(),
                    WM_RBUTTONUP => show_menu(hwnd),
                    WM_MOUSEMOVE => refresh_tip(hwnd),
                    _ => {}
                }
                0
            }
            WM_HOTKEY if wp == HOTKEY_ID as usize => {
                in_background(|c| c.toggle_backlight());
                0
            }
            WM_SET_HOTKEY => {
                hotkey(hwnd, wp != 0);
                0
            }
            WM_SET_MONO => {
                MONO.store(wp != 0, Ordering::Relaxed);
                load_icon(hwnd, true);
                0
            }
            // the light / dark mode of Windows changed: the one-colour icon follows the taskbar
            WM_SETTINGCHANGE if MONO.load(Ordering::Relaxed) && is_color_set(lp) => {
                load_icon(hwnd, true);
                0
            }
            WM_SET_TRAY => {
                tray_icon(hwnd, wp != 0);
                0
            }
            m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                if CONTROL.get().is_some_and(|c| c.settings().tray_icon) {
                    tray_icon(hwnd, true);
                }
                0
            }
            // SAFETY: forwarding the unchanged arguments of this call.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }
}
