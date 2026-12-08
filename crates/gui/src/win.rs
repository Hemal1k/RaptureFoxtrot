//! The window: Win32 class and message loop, Mica and the title bar colour,
//! DPI and zoom, input → `ui::Input`, timers, drawing on WM_PAINT.
//!
//! Frames are drawn only when something happened: input, a backend reply, a
//! timer (status poll, animation at 30 fps while visible, one-shot wakes).

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, Result, w};

use crate::app::App;
use crate::backend::{Backend, WM_BACKEND};
use crate::filedlg::{self, FileReq};
use crate::geom::Rect;
use crate::gfx::Gfx;
use crate::theme::{Palette, windows_dark};
use crate::ui::{CursorKind, Input, Key, Ui, UiState};

pub const CLASS: PCWSTR = w!("RaptureFoxtrotWindow");
pub const TITLE: PCWSTR = w!("Rapture Foxtrot");

/// Show the file dialog the app asked for (outside a frame).
const WM_FILEDLG: u32 = 0x8000 + 2;

const TIMER_ANIM: usize = 1;
const TIMER_POLL: usize = 2;
const TIMER_WAKE: usize = 3;
const ANIM_MS: u32 = 33;
const WM_MOUSELEAVE: u32 = 0x02A3;
const POLL_MS: u32 = 1500;

/// Smallest window (UI units at zoom 1, as 1.3).
const MIN_W: f32 = 960.0;
const MIN_H: f32 = 620.0;

struct Win {
    hwnd: HWND,
    gfx: Gfx,
    app: App,
    input: Input,
    st: UiState,
    dark: bool,
    mica: bool,
    /// Monitor scale (DPI / 96).
    dpi_scale: f32,
    /// Size of the client area in pixels.
    px: (u32, u32),
    cursor: CursorKind,
    tracking: bool,
    anim: bool,
    wake_at: Option<Instant>,
    /// High surrogate waiting for its pair (WM_CHAR).
    surrogate: Option<u16>,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

/// Runs `f` on the window state; None while it is busy (re-entered from a
/// call made during a frame) or not made yet.
fn with<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    WIN.with(|w| match w.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

fn loword(l: LPARAM) -> i16 {
    (l.0 & 0xFFFF) as u16 as i16
}
fn hiword(l: LPARAM) -> i16 {
    ((l.0 >> 16) & 0xFFFF) as u16 as i16
}

impl Win {
    /// Pixels per UI unit: monitor scale × zoom (the 1.3 CSS clamp: the
    /// root font is clamp(11, min(1.15vw, 1.8vh), 19) px, 14 = zoom 1).
    fn ui_scale(&self) -> f32 {
        let w = self.px.0 as f32 / self.dpi_scale;
        let h = self.px.1 as f32 / self.dpi_scale;
        let font = (0.0115 * w).min(0.018 * h).clamp(11.0, 19.0);
        self.dpi_scale * font / 14.0
    }

    fn palette(&self) -> Palette {
        Palette::new(self.dark, self.mica)
    }

    fn invalidate(&self) {
        // SAFETY: a plain call on our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn resized(&mut self) {
        let s = self.ui_scale();
        self.gfx.resize(self.px.0, self.px.1, s);
        self.invalidate();
    }

    fn mouse(&mut self, l: LPARAM) {
        let s = self.ui_scale();
        self.input.mouse = (f32::from(loword(l)) / s, f32::from(hiword(l)) / s);
        self.input.inside = true;
    }

    fn mods(&mut self) {
        // SAFETY: plain state queries.
        unsafe {
            self.input.ctrl = GetKeyState(i32::from(VK_CONTROL.0)) < 0;
            self.input.shift = GetKeyState(i32::from(VK_SHIFT.0)) < 0;
            self.input.alt = GetKeyState(i32::from(VK_MENU.0)) < 0;
            self.input.win =
                GetKeyState(i32::from(VK_LWIN.0)) < 0 || GetKeyState(i32::from(VK_RWIN.0)) < 0;
        }
    }

    fn paint(&mut self) {
        if self.px.0 == 0 || self.px.1 == 0 {
            return;
        }
        self.mods();
        let s = self.ui_scale();
        let view = Rect::new(0.0, 0.0, self.px.0 as f32 / s, self.px.1 as f32 / s);
        let pal = self.palette();
        let frame = {
            let mut ui = Ui::new(&self.gfx, pal, &mut self.input, &mut self.st, view);
            self.app.frame(&mut ui);
            ui.finish()
        };
        self.input.consumed();
        let drawn = self.gfx.render(pal.bg, &frame.cmds);
        if frame.repaint || !drawn {
            self.invalidate();
        }
        self.cursor = frame.cursor;
        self.set_cursor();
        // one-shot wake: tooltip delay, app deadlines (preview debounce)
        let now = Instant::now();
        let mut wake = frame.wake.map(|d| now + d);
        if let Some(d) = self.app.deadline() {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if wake != self.wake_at {
            self.wake_at = wake;
            // SAFETY: timers on our own window.
            unsafe {
                match wake {
                    Some(t) => {
                        let ms = t
                            .saturating_duration_since(now)
                            .as_millis()
                            .clamp(1, 60_000);
                        SetTimer(Some(self.hwnd), TIMER_WAKE, ms as u32, None);
                    }
                    None => {
                        let _ = KillTimer(Some(self.hwnd), TIMER_WAKE);
                    }
                }
            }
        }
        self.update_anim();
        if self.app.file_req.is_some() {
            // SAFETY: posting to our own window.
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_FILEDLG, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// The 30 fps timer runs only while an effect is shown and the window
    /// is not minimised.
    fn update_anim(&mut self) {
        // SAFETY: plain calls on our own window.
        let want = self.app.animating() && unsafe { !IsIconic(self.hwnd).as_bool() };
        if want != self.anim {
            self.anim = want;
            // SAFETY: timers on our own window.
            unsafe {
                if want {
                    SetTimer(Some(self.hwnd), TIMER_ANIM, ANIM_MS, None);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_ANIM);
                }
            }
        }
    }

    fn set_cursor(&self) {
        let id = match self.cursor {
            CursorKind::Arrow => IDC_ARROW,
            CursorKind::Hand => IDC_HAND,
            CursorKind::Text => IDC_IBEAM,
            CursorKind::Cross => IDC_CROSS,
        };
        // SAFETY: system cursors are shared and never freed.
        unsafe {
            if self.input.inside
                && let Ok(c) = LoadCursorW(None, id)
            {
                SetCursor(Some(c));
            }
        }
    }

    fn key(&mut self, w: WPARAM, l: LPARAM, up: bool) {
        let flags = (l.0 >> 16) as u32;
        self.input.keys.push(Key {
            vk: w.0 as u16,
            ext: flags & 0x100 != 0,
            scan: (flags & 0xFF) as u16,
            up,
            repeat: !up && flags & 0x4000 != 0,
        });
        self.mods();
        self.invalidate();
    }
}

/// Title bar dark/light and the Mica backdrop. Returns whether Mica is on.
fn apply_frame(hwnd: HWND, dark: bool) -> bool {
    // SAFETY: attributes of our own window; the values are locals of the
    // documented sizes.
    unsafe {
        let on = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const on).cast(),
            size_of::<BOOL>() as u32,
        );
        let kind = DWMSBT_MAINWINDOW;
        let mica = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw const kind).cast(),
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok()
            && windows_build() >= 22621;
        if mica {
            let m = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
        }
        mica
    }
}

/// Windows build number (Mica needs 22621+, Windows 11 22H2).
fn windows_build() -> u32 {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: constant strings; `buf` is a live buffer of `size` bytes.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if rc.is_err() {
        return 0;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
        .trim()
        .parse()
        .unwrap_or(0)
}

/// Opens a web address in the default browser.
pub fn open_url(url: &str) {
    let url = windows::core::HSTRING::from(url);
    // SAFETY: plain shell call with live, NUL-terminated strings.
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL);
    }
}

/// Brings an already open window to the front. True if there was one.
pub fn focus_existing() -> bool {
    // SAFETY: plain window queries and activation of a found window.
    unsafe {
        match FindWindowW(CLASS, None) {
            Ok(h) if !h.is_invalid() => {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                } else {
                    let _ = ShowWindow(h, SW_SHOW);
                }
                let _ = SetForegroundWindow(h);
                true
            }
            _ => false,
        }
    }
}

/// Creates the window and runs the message loop until it is closed.
pub fn run() -> Result<()> {
    // SAFETY: standard Win32 window set-up; all strings are static and the
    // structures are locals alive for their calls.
    unsafe {
        let module = GetModuleHandleW(None)?;
        let hinst = HINSTANCE(module.0);
        // icon resource 1 (build.rs, winresource)
        let icon_id = PCWSTR(std::ptr::without_provenance::<u16>(1)); // MAKEINTRESOURCE(1)
        let big = LoadImageW(
            Some(hinst),
            icon_id,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default();
        let small = LoadImageW(
            Some(hinst),
            icon_id,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hIcon: big,
            hIconSm: small,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            TITLE,
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1220,
            780,
            None,
            None,
            Some(hinst),
            None,
        )?;
        let dark = windows_dark();
        let mica = apply_frame(hwnd, dark);
        let dpi_scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let gfx = Gfx::new(hwnd)?;
        let raw = hwnd.0 as isize;
        let backend = Backend::start(move || {
            // SAFETY: posting to a window handle is allowed from any
            // thread; a closed window just drops the message.
            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_BACKEND, WPARAM(0), LPARAM(0));
        });
        let app = App::new(backend);
        WIN.with(|w| {
            *w.borrow_mut() = Some(Win {
                hwnd,
                gfx,
                app,
                input: Input::default(),
                st: UiState::default(),
                dark,
                mica,
                dpi_scale,
                px: (0, 0),
                cursor: CursorKind::Arrow,
                tracking: false,
                anim: false,
                wake_at: None,
                surrogate: None,
            });
        });
        fit_to_screen(hwnd, dpi_scale);
        let maximized = restore_placement(hwnd);
        SetTimer(Some(hwnd), TIMER_POLL, POLL_MS, None);
        let _ = ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        WIN.with(|w| w.borrow_mut().take());
        Ok(())
    }
}

/// Where the window's size and position are kept between runs.
fn placement_file() -> Option<std::path::PathBuf> {
    let root = foxtrot_core::paths::data_root(foxtrot_core::paths::exe_dir().as_deref())?;
    Some(foxtrot_core::paths::config_dir(&root).join("window.txt"))
}

/// Saves the normal (not maximized) rectangle and whether it is maximized:
/// "left top right bottom maximized".
fn save_placement(hwnd: HWND) {
    let mut wp = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: plain query on our own window into a local.
    if unsafe { GetWindowPlacement(hwnd, &mut wp) }.is_err() {
        return;
    }
    let r = wp.rcNormalPosition;
    let max = u8::from(wp.showCmd == SW_SHOWMAXIMIZED.0 as u32);
    if let Some(f) = placement_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(&f));
        let _ = std::fs::write(
            f,
            format!("{} {} {} {} {max}", r.left, r.top, r.right, r.bottom),
        );
    }
}

/// Puts the window where it was last time, if that is still on a monitor;
/// returns whether it was maximized.
fn restore_placement(hwnd: HWND) -> bool {
    let Some(text) = placement_file().and_then(|f| std::fs::read_to_string(f).ok()) else {
        return false;
    };
    let v: Vec<i32> = text
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    let [left, top, right, bottom, max] = v[..] else {
        return false;
    };
    let r = RECT {
        left,
        top,
        right,
        bottom,
    };
    if right - left < 200 || bottom - top < 150 {
        return false;
    }
    // SAFETY: plain monitor query and placement of our own window.
    unsafe {
        if MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() {
            return false;
        }
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut wp).is_err() {
            return false;
        }
        wp.rcNormalPosition = r;
        wp.showCmd = SW_HIDE.0 as u32;
        let _ = SetWindowPlacement(hwnd, &wp);
    }
    max == 1
}

/// 70 % of the monitor's work area, centred (as 1.3), at least the minimum.
fn fit_to_screen(hwnd: HWND, scale: f32) {
    // SAFETY: plain queries and a move of our own window.
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return;
        }
        let wa = mi.rcWork;
        let aw = (wa.right - wa.left) as f32 / scale;
        let ah = (wa.bottom - wa.top) as f32 / scale;
        let w = ((aw * 0.7).clamp(MIN_W, 1400.0) * scale).min((wa.right - wa.left) as f32) as i32;
        let h = ((ah * 0.7).clamp(MIN_H, 880.0) * scale).min((wa.bottom - wa.top) as f32) as i32;
        // the outer size: add the frame
        let mut r = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let _ = AdjustWindowRectEx(
            &mut r,
            WS_OVERLAPPEDWINDOW,
            false,
            WS_EX_NOREDIRECTIONBITMAP,
        );
        let (ow, oh) = (r.right - r.left, r.bottom - r.top);
        let x = wa.left + ((wa.right - wa.left) - ow).max(0) / 2;
        let y = wa.top + ((wa.bottom - wa.top) - oh).max(0) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: called by Windows with valid arguments for our window.
    let def = || unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: matched Begin/EndPaint on our window.
            unsafe {
                BeginPaint(hwnd, &mut ps);
            }
            with(|w| w.paint());
            // SAFETY: as above.
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let (w, h) = (loword(lp) as u16 as u32, hiword(lp) as u16 as u32);
            with(|win| {
                if w > 0 && h > 0 {
                    win.px = (w, h);
                    win.resized();
                }
                win.update_anim();
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wp.0 & 0xFFFF) as f32;
            with(|w| {
                w.dpi_scale = dpi.max(96.0) / 96.0;
                w.resized();
            });
            // SAFETY: Windows passes the suggested window rect in lParam.
            unsafe {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            // SAFETY: plain query on our own window.
            let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: (MIN_W * scale) as i32,
                bottom: (MIN_H * scale) as i32,
            };
            // SAFETY: lParam points to the MINMAXINFO for this message.
            unsafe {
                let _ = AdjustWindowRectEx(
                    &mut r,
                    WS_OVERLAPPEDWINDOW,
                    false,
                    WS_EX_NOREDIRECTIONBITMAP,
                );
                let mmi = &mut *(lp.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize = POINT {
                    x: r.right - r.left,
                    y: r.bottom - r.top,
                };
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            with(|w| {
                w.mouse(lp);
                if !w.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: a local structure for our own window.
                    w.tracking = unsafe { TrackMouseEvent(&mut tme) }.is_ok();
                }
                w.invalidate();
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|w| {
                w.tracking = false;
                if !w.input.down {
                    w.input.inside = false;
                }
                w.invalidate();
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            with(|w| {
                w.mouse(lp);
                w.input.down = true;
                w.input.pressed = true;
                w.input.double = msg == WM_LBUTTONDBLCLK;
                w.mods();
                w.invalidate();
            });
            // SAFETY: capture for our own window (drags outside it).
            unsafe {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with(|w| {
                w.mouse(lp);
                w.input.down = false;
                w.input.released = true;
                w.invalidate();
            });
            // SAFETY: releases our own capture.
            unsafe {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = f32::from(hiword(LPARAM(wp.0 as isize))) / 120.0;
            with(|w| {
                w.input.wheel += delta;
                w.invalidate();
            });
            LRESULT(0)
        }
        WM_KEYDOWN | WM_KEYUP => {
            with(|w| w.key(wp, lp, msg == WM_KEYUP));
            LRESULT(0)
        }
        WM_SYSKEYDOWN | WM_SYSKEYUP => {
            // recorded (macro capture) and passed on (Alt+F4, Alt+Space)
            with(|w| w.key(wp, lp, msg == WM_SYSKEYUP));
            // only Alt+F4 goes on; a lone Alt would enter menu mode and eat
            // the next key (Alt+Space comes as WM_SYSCHAR)
            if wp.0 == usize::from(VK_F4.0) {
                def()
            } else {
                LRESULT(0)
            }
        }
        WM_SYSCHAR => {
            if wp.0 == usize::from(b' ') {
                def()
            } else {
                LRESULT(0)
            }
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            with(|w| {
                if (0xD800..0xDC00).contains(&unit) {
                    w.surrogate = Some(unit);
                    return;
                }
                let s = match w.surrogate.take() {
                    Some(hi) => String::from_utf16_lossy(&[hi, unit]),
                    None => String::from_utf16_lossy(&[unit]),
                };
                w.input.chars.extend(s.chars());
                w.invalidate();
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lp.0 & 0xFFFF) as u32 == HTCLIENT && with(|w| w.set_cursor()).is_some() {
                return LRESULT(1);
            }
            def()
        }
        WM_TIMER => {
            with(|w| match wp.0 {
                TIMER_ANIM => {
                    w.app.tick();
                    w.invalidate();
                }
                TIMER_POLL => w.app.poll(),
                TIMER_WAKE => {
                    // SAFETY: our own timer.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_WAKE);
                    }
                    w.wake_at = None;
                    w.app.tick();
                    w.invalidate();
                }
                _ => {}
            });
            LRESULT(0)
        }
        WM_FILEDLG => {
            // the dialog runs its own message loop: the window state is not
            // borrowed meanwhile, so it keeps drawing
            if let Some(Some((req, owner))) = with(|w| w.app.file_req.take().map(|r| (r, w.hwnd))) {
                let profiles = crate::i18n::t("profiles.fileFilter");
                let path = match &req {
                    FileReq::Import => filedlg::open(owner, profiles, "toml"),
                    FileReq::Export(n) => filedlg::save(owner, profiles, "toml", n),
                    FileReq::Exe => {
                        filedlg::open(owner, crate::i18n::t("profiles.programs"), "exe")
                    }
                };
                with(|w| {
                    w.input.blur = true;
                    w.app.file_done(req, path);
                    w.invalidate();
                });
            }
            LRESULT(0)
        }
        WM_BACKEND => {
            with(|w| {
                if w.app.on_backend() {
                    w.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            with(|w| {
                let dark = windows_dark();
                if dark != w.dark {
                    w.dark = dark;
                    w.mica = apply_frame(hwnd, dark);
                    w.invalidate();
                }
            });
            def()
        }
        WM_KILLFOCUS => {
            with(|w| {
                w.input.blur = true;
                w.input.down = false;
                w.invalidate();
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            save_placement(hwnd);
            with(|w| w.app.on_close());
            // SAFETY: destroys our own window.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => def(),
    }
}
