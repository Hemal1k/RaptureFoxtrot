//! The window on Linux: a GTK 4 window with one drawing surface, input →
//! `ui::Input`, timers, the desktop's dark/light setting.
//!
//! Frames are drawn only when something happened: input, a backend reply, a
//! timer (status poll, animation at 30 fps while visible, one-shot wakes).

use std::cell::RefCell;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gio, glib, graphene};

use crate::app::App;
use crate::backend::Backend;
use crate::geom::Rect;
use crate::gfx::Gfx;
use crate::theme::Palette;
use crate::ui::{CursorKind, Input, Key, Ui, UiState};
use crate::{clip, filedlg};

/// Also the name of the .desktop file (the desktop finds the icon by it).
pub const APP_ID: &str = "io.github.hemal1k.RaptureFoxtrot";
const TITLE: &str = "Rapture Foxtrot";

const ANIM: Duration = Duration::from_millis(33);
const POLL: Duration = Duration::from_millis(1500);

/// Smallest window (UI units at zoom 1, as on Windows).
const MIN_W: i32 = 960;
const MIN_H: i32 = 620;

struct Win {
    window: gtk4::ApplicationWindow,
    canvas: Canvas,
    gfx: Gfx,
    app: App,
    input: Input,
    st: UiState,
    dark: bool,
    /// Size of the canvas in GTK units.
    size: (f32, f32),
    /// Pixels per GTK unit.
    dpi_scale: f32,
    cursor: CursorKind,
    anim: Option<glib::SourceId>,
    wake: Option<(Instant, glib::SourceId)>,
    held: HashSet<u32>,
    /// The desktop's own shortcuts come to the window (while keys are recorded).
    grabbed: bool,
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

// ---- the drawing surface ----------------------------------------------

mod canvas {
    use super::*;

    #[derive(Default)]
    pub struct Canvas;

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "FoxtrotCanvas";
        type Type = super::Canvas;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Canvas {}

    impl WidgetImpl for Canvas {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let w = self.obj();
            let size = (w.width() as f32, w.height() as f32);
            let Some(Some(texture)) = with(|win| win.paint(size)) else {
                return;
            };
            // the texture has whole pixels, so its size in GTK units may be a
            // fraction of a pixel off the widget's
            let scale = with(|win| win.dpi_scale).unwrap_or(1.0);
            let r = graphene::Rect::new(
                0.0,
                0.0,
                texture.width() as f32 / scale,
                texture.height() as f32 / scale,
            );
            snapshot.append_texture(&texture, &r);
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<canvas::Canvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

// ---- the window's state -----------------------------------------------

impl Win {
    /// GTK units per UI unit: the zoom (the 1.3 CSS clamp: the root font is
    /// clamp(11, min(1.15vw, 1.8vh), 19) px, 14 = zoom 1).
    fn zoom(&self) -> f32 {
        let (w, h) = self.size;
        (0.0115 * w).min(0.018 * h).clamp(11.0, 19.0) / 14.0
    }

    fn invalidate(&self) {
        // from an idle call: a redraw asked for while drawing would be lost
        let c = self.canvas.clone();
        glib::idle_add_local_once(move || c.queue_draw());
    }

    fn mouse(&mut self, x: f64, y: f64) {
        let z = self.zoom();
        self.input.mouse = (x as f32 / z, y as f32 / z);
        self.input.inside = true;
    }

    fn mods(&mut self) {
        let m = WidgetExt::display(&self.window)
            .default_seat()
            .and_then(|s| s.keyboard())
            .map_or(gdk::ModifierType::empty(), |k| k.modifier_state());
        self.input.ctrl = m.contains(gdk::ModifierType::CONTROL_MASK);
        self.input.shift = m.contains(gdk::ModifierType::SHIFT_MASK);
        self.input.alt = m.contains(gdk::ModifierType::ALT_MASK);
        self.input.win = m.contains(gdk::ModifierType::SUPER_MASK);
    }

    fn paint(&mut self, size: (f32, f32)) -> Option<gdk::Texture> {
        if size.0 < 1.0 || size.1 < 1.0 {
            return None;
        }
        self.size = size;
        self.dpi_scale = self
            .window
            .surface()
            .map_or(1.0, |s| s.scale() as f32)
            .max(0.5);
        self.mods();
        let zoom = self.zoom();
        let px = |v: f32| (v * self.dpi_scale).round().max(1.0) as u32;
        self.gfx
            .resize(px(size.0), px(size.1), self.dpi_scale * zoom);
        let view = Rect::new(0.0, 0.0, size.0 / zoom, size.1 / zoom);
        let pal = Palette::new(self.dark, false);
        let frame = {
            let mut ui = Ui::new(&self.gfx, pal, &mut self.input, &mut self.st, view);
            self.app.frame(&mut ui);
            ui.finish()
        };
        self.input.consumed();
        let drawn = self.gfx.render(pal.bg, &frame.cmds);
        if frame.repaint {
            self.invalidate();
        }
        if frame.cursor != self.cursor {
            self.cursor = frame.cursor;
            self.canvas.set_cursor_from_name(Some(match self.cursor {
                CursorKind::Arrow => "default",
                CursorKind::Hand => "pointer",
                CursorKind::Text => "text",
                CursorKind::Cross => "crosshair",
            }));
        }
        // one-shot wake: tooltip delay, app deadlines (preview debounce)
        let now = Instant::now();
        let mut wake = frame.wake.map(|d| now + d);
        if let Some(d) = self.app.deadline() {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        self.set_wake(wake, now);
        self.grab_shortcuts();
        self.update_anim();
        if self.app.file_req.is_some() {
            glib::idle_add_local_once(file_dialog);
        }
        if !drawn {
            return None;
        }
        self.gfx.pixels(|w, h, stride, data| {
            gdk::MemoryTexture::new(
                w as i32,
                h as i32,
                gdk::MemoryFormat::B8g8r8a8Premultiplied,
                &glib::Bytes::from(data),
                stride,
            )
            .upcast()
        })
    }

    fn set_wake(&mut self, at: Option<Instant>, now: Instant) {
        if self.wake.as_ref().map(|(t, _)| *t) == at {
            return;
        }
        if let Some((_, id)) = self.wake.take() {
            id.remove();
        }
        if let Some(t) = at {
            let wait = t
                .saturating_duration_since(now)
                .clamp(Duration::from_millis(1), Duration::from_secs(60));
            let id = glib::timeout_add_local_once(wait, || {
                with(|w| {
                    w.wake = None;
                    w.app.tick();
                    w.invalidate();
                });
            });
            self.wake = Some((t, id));
        }
    }

    /// While a macro or a key is recorded, Alt+Tab, the Win key and the like
    /// are recorded too instead of acting on the desktop.
    fn grab_shortcuts(&mut self) {
        let want = self.app.recording || self.app.capturing;
        if want == self.grabbed {
            return;
        }
        self.grabbed = want;
        if let Some(t) = self.window.surface().and_downcast::<gdk::Toplevel>() {
            if want {
                t.inhibit_system_shortcuts(None::<&gdk::Event>);
            } else {
                t.restore_system_shortcuts();
            }
        }
    }

    /// The 30 fps timer runs only while an effect is shown and the window can
    /// be seen.
    fn update_anim(&mut self) {
        let want = self.app.animating() && !self.window.is_suspended();
        if want == self.anim.is_some() {
            return;
        }
        if let Some(id) = self.anim.take() {
            id.remove();
        } else {
            self.anim = Some(glib::timeout_add_local(ANIM, || {
                with(|w| {
                    w.app.tick();
                    w.canvas.queue_draw();
                });
                glib::ControlFlow::Continue
            }));
        }
    }

    fn key(&mut self, keyval: gdk::Key, code: u32, up: bool) {
        let evdev = code.saturating_sub(8);
        let (scan, ext) = scan_of_evdev(evdev).unwrap_or((0, false));
        let repeat = if up {
            self.held.remove(&code);
            false
        } else {
            !self.held.insert(code)
        };
        self.input.keys.push(Key {
            vk: vk_of(keyval, scan, ext),
            ext,
            scan,
            up,
            repeat,
        });
        self.invalidate();
    }
}

// ---- keys --------------------------------------------------------------

/// Linux key code → PC scan code (set 1) and extended flag, which the shared
/// code uses. The main block has the same numbers in both.
fn scan_of_evdev(code: u32) -> Option<(u16, bool)> {
    Some(match code {
        69 => (0x45, true), // Num Lock
        1..=83 | 86..=88 => (code as u16, false),
        96 => (0x1C, true),   // numpad Enter
        97 => (0x1D, true),   // right Ctrl
        98 => (0x35, true),   // numpad /
        99 => (0x37, true),   // Print Screen
        100 => (0x38, true),  // right Alt
        102 => (0x47, true),  // Home
        103 => (0x48, true),  // up
        104 => (0x49, true),  // Page Up
        105 => (0x4B, true),  // left
        106 => (0x4D, true),  // right
        107 => (0x4F, true),  // End
        108 => (0x50, true),  // down
        109 => (0x51, true),  // Page Down
        110 => (0x52, true),  // Insert
        111 => (0x53, true),  // Delete
        119 => (0x45, false), // Pause
        125 => (0x5B, true),  // left Win
        126 => (0x5C, true),  // right Win
        127 => (0x5D, true),  // Menu
        _ => return None,
    })
}

/// The Windows virtual key the shared code compares with: letters by the
/// keyboard layout (Ctrl+Z on QWERTZ), digits by position (Czech digits need
/// Shift), the rest by meaning. 0 = a key the UI does not ask for.
fn vk_of(key: gdk::Key, scan: u16, ext: bool) -> u16 {
    use gdk::Key as K;
    match key {
        K::Escape => return 0x1B,
        K::Return | K::KP_Enter => return 0x0D,
        K::BackSpace => return 0x08,
        K::Tab | K::ISO_Left_Tab => return 0x09,
        K::Delete | K::KP_Delete => return 0x2E,
        K::Left | K::KP_Left => return 0x25,
        K::Up | K::KP_Up => return 0x26,
        K::Right | K::KP_Right => return 0x27,
        K::Down | K::KP_Down => return 0x28,
        K::Home | K::KP_Home => return 0x24,
        K::End | K::KP_End => return 0x23,
        _ => {}
    }
    if let Some(c) = key.to_unicode() {
        let c = c.to_ascii_uppercase();
        if c.is_ascii_uppercase() {
            return c as u16;
        }
    }
    match scan {
        0x02..=0x0A if !ext => 0x31 + (scan - 0x02),
        0x0B if !ext => 0x30,
        _ => 0,
    }
}

// ---- the desktop -------------------------------------------------------

/// Opens a web address in the default browser.
pub fn open_url(url: &str) {
    let _ = gio::AppInfo::launch_default_for_uri(url, gio::AppLaunchContext::NONE);
}

const APPEARANCE: &str = "org.freedesktop.appearance";
const SCHEME: &str = "color-scheme";

/// The desktop's dark/light setting now, and `changed` on every change.
fn watch_dark(changed: impl Fn(bool) + 'static) -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    let (dest, path, iface) = (
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    );
    let now = bus
        .call_sync(
            Some(dest),
            path,
            iface,
            "ReadOne",
            Some(&(APPEARANCE, SCHEME).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .ok()
        .and_then(|r| r.child_value(0).as_variant())
        .and_then(|v| v.get::<u32>())
        == Some(1);
    let sub = bus.subscribe_to_signal(
        Some(dest),
        Some(iface),
        Some("SettingChanged"),
        Some(path),
        Some(APPEARANCE),
        gio::DBusSignalFlags::NONE,
        move |s| {
            if s.parameters.child_value(1).str() == Some(SCHEME)
                && let Some(v) = s.parameters.child_value(2).as_variant()
            {
                changed(v.get::<u32>() == Some(1));
            }
        },
    );
    // for the life of the program
    std::mem::forget(sub);
    now
}

/// Shows the file dialog the app asked for (outside a frame).
fn file_dialog() {
    let Some(Some((req, owner))) = with(|w| w.app.file_req.take().map(|r| (r, w.window.clone())))
    else {
        return;
    };
    let asked = req.clone();
    filedlg::show(owner.upcast_ref(), &asked, move |path| {
        with(|w| {
            w.input.blur = true;
            w.app.file_done(req, path);
            w.invalidate();
        });
    });
}

// ---- start -------------------------------------------------------------

/// Runs the app until its window is closed. A second start only brings the
/// open window to the front (GApplication does that over D-Bus).
pub fn run() {
    // SAFETY: before GTK starts and before any other thread exists.
    unsafe {
        // the window is one ready-made image: the plain renderer shows it with
        // far less memory than a GPU one
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
        // the desktop's own file dialog instead of GTK's
        if std::env::var_os("GDK_DEBUG").is_none() {
            std::env::set_var("GDK_DEBUG", "portals");
        }
    }
    let app = gtk4::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| match app.active_window() {
        Some(w) => w.present(),
        None => build(app),
    });
    app.run_with_args::<&str>(&[]);
}

fn build(app: &gtk4::Application) {
    let window = gtk4::ApplicationWindow::new(app);
    window.set_title(Some(TITLE));
    window.set_icon_name(Some(APP_ID));
    let canvas: Canvas = glib::Object::new();
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);
    canvas.set_focusable(true);
    canvas.set_size_request(MIN_W, MIN_H);
    window.set_child(Some(&canvas));

    let family = gtk4::Settings::default()
        .and_then(|s| s.gtk_font_name())
        .and_then(|n| gtk4::pango::FontDescription::from_string(&n).family())
        .map_or_else(|| "sans-serif".to_owned(), |f| f.to_string());
    let gfx = Gfx::new(canvas.create_pango_context(), family);

    let dark = watch_dark(|dark| {
        with(|w| {
            w.dark = dark;
            frame_theme(dark);
            w.invalidate();
        });
    });
    frame_theme(dark);
    let backend = Backend::start(|| {
        glib::idle_add_once(|| {
            with(|w| {
                if w.app.on_backend() {
                    w.invalidate();
                }
            });
        });
    });
    WIN.with(|w| {
        *w.borrow_mut() = Some(Win {
            window: window.clone(),
            canvas: canvas.clone(),
            gfx,
            app: App::new(backend),
            input: Input::default(),
            st: UiState::default(),
            dark,
            size: (0.0, 0.0),
            dpi_scale: 1.0,
            cursor: CursorKind::Arrow,
            anim: None,
            wake: None,
            held: HashSet::new(),
            grabbed: false,
        });
    });

    pointer(&canvas);
    keyboard(&window, &canvas);
    window.connect_suspended_notify(|_| {
        with(|w| {
            w.update_anim();
            w.invalidate();
        });
    });
    window.connect_is_active_notify(|win| {
        if !win.is_active() {
            with(|w| {
                w.held.clear();
                w.input.blur = true;
                w.input.down = false;
                w.invalidate();
            });
        }
    });
    window.connect_close_request(|win| {
        save_placement(win);
        with(|w| w.app.on_close());
        WIN.with(|w| {
            if let Ok(mut g) = w.try_borrow_mut()
                && let Some(w) = g.take()
            {
                if let Some(id) = w.anim {
                    id.remove();
                }
                if let Some((_, id)) = w.wake {
                    id.remove();
                }
            }
        });
        glib::Propagation::Proceed
    });
    glib::timeout_add_local(POLL, || match with(|w| w.app.poll()) {
        Some(()) => glib::ControlFlow::Continue,
        // busy (drawing) is not possible from a timer: the window is gone
        None => glib::ControlFlow::Break,
    });

    let (w, h, maximized) = placement();
    window.set_default_size(w, h);
    if maximized {
        window.maximize();
    }
    window.present();
    canvas.grab_focus();
}

/// GTK draws the title bar on desktops that leave it to the program.
fn frame_theme(dark: bool) {
    if let Some(s) = gtk4::Settings::default() {
        // since GTK 4.20; the older setting is deprecated there
        let name = "gtk-interface-color-scheme";
        let scheme = s
            .find_property(name)
            .and_then(|p| glib::EnumClass::with_type(p.value_type()))
            .and_then(|c| c.to_value_by_nick(if dark { "dark" } else { "light" }));
        if let Some(v) = scheme {
            s.set_property_from_value(name, &v);
        } else {
            s.set_gtk_application_prefer_dark_theme(dark);
        }
    }
}

fn pointer(canvas: &Canvas) {
    let motion = gtk4::EventControllerMotion::new();
    let moved = |x: f64, y: f64| {
        with(|w| {
            w.mouse(x, y);
            w.invalidate();
        });
    };
    motion.connect_enter(move |_, x, y| moved(x, y));
    motion.connect_motion(move |_, x, y| moved(x, y));
    motion.connect_leave(|_| {
        with(|w| {
            if !w.input.down {
                w.input.inside = false;
            }
            w.invalidate();
        });
    });
    canvas.add_controller(motion);

    // a drag keeps the pointer: it goes on outside the window
    let drag = gtk4::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    drag.connect_drag_update(|g, dx, dy| {
        if let Some((x, y)) = g.start_point() {
            with(|w| {
                w.mouse(x + dx, y + dy);
                w.invalidate();
            });
        }
    });
    drag.connect_drag_end(|g, dx, dy| {
        if let Some((x, y)) = g.start_point() {
            with(|w| {
                w.mouse(x + dx, y + dy);
                w.input.down = false;
                w.input.released = true;
                w.invalidate();
            });
        }
    });
    let click = gtk4::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.connect_pressed(|g, n, x, y| {
        if let Some(c) = g.widget() {
            c.grab_focus();
        }
        with(|w| {
            w.mouse(x, y);
            w.input.down = true;
            w.input.pressed = true;
            w.input.double = n % 2 == 0;
            w.invalidate();
        });
    });
    canvas.add_controller(click);
    canvas.add_controller(drag);

    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    scroll.connect_scroll(|c, _, dy| {
        // a wheel counts notches, a touchpad moves by pixels
        let k = if c.unit() == gdk::ScrollUnit::Wheel {
            1.0
        } else {
            1.0 / 40.0
        };
        with(|w| {
            w.input.wheel -= (dy * k) as f32;
            w.invalidate();
        });
        glib::Propagation::Stop
    });
    canvas.add_controller(scroll);
}

fn keyboard(window: &gtk4::ApplicationWindow, canvas: &Canvas) {
    // typed text, with the layout's dead keys and input methods
    let im = gtk4::IMMulticontext::new();
    im.set_client_widget(Some(canvas));
    im.set_use_preedit(false);
    im.connect_commit(|_, s| {
        with(|w| {
            w.input.chars.extend(s.chars());
            w.invalidate();
        });
    });
    let focus = gtk4::EventControllerFocus::new();
    let (a, b) = (im.clone(), im.clone());
    focus.connect_enter(move |_| a.focus_in());
    focus.connect_leave(move |_| b.focus_out());
    canvas.add_controller(focus);

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let typed = im.clone();
    keys.connect_key_pressed(move |c, key, code, state| {
        if let Some(e) = c.current_event() {
            typed.filter_keypress(&e);
        }
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        // recorded keys keep their order: no waiting for the clipboard
        let recording = with(|w| w.grabbed).unwrap_or(false);
        if ctrl && !recording && matches!(key, gdk::Key::v | gdk::Key::V) {
            clip::fetch(move || {
                with(|w| w.key(key, code, false));
            });
        } else {
            with(|w| w.key(key, code, false));
        }
        glib::Propagation::Stop
    });
    keys.connect_key_released(move |c, key, code, _| {
        if let Some(e) = c.current_event() {
            im.filter_keypress(&e);
        }
        with(|w| w.key(key, code, true));
    });
    window.add_controller(keys);
}

// ---- size between runs ---------------------------------------------------

fn placement_file() -> Option<std::path::PathBuf> {
    let root = foxtrot_core::paths::data_root(foxtrot_core::paths::exe_dir().as_deref())?;
    Some(foxtrot_core::paths::config_dir(&root).join("window.txt"))
}

/// "left top right bottom maximized" as on Windows; Wayland does not tell
/// programs where their windows are, so left and top are 0.
fn save_placement(win: &gtk4::ApplicationWindow) {
    let (w, h) = win.default_size();
    let max = u8::from(win.is_maximized());
    if let Some(f) = placement_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(&f));
        let _ = std::fs::write(f, format!("0 0 {w} {h} {max}"));
    }
}

/// Width, height, maximized: as last time, else 70 % of the smallest monitor.
fn placement() -> (i32, i32, bool) {
    if let Some(text) = placement_file().and_then(|f| std::fs::read_to_string(f).ok()) {
        let v: Vec<i32> = text
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect();
        if let [l, t, r, b, max] = v[..]
            && r - l >= MIN_W
            && b - t >= MIN_H
        {
            return (r - l, b - t, max == 1);
        }
    }
    let mut size = (1400, 880);
    if let Some(d) = gdk::Display::default() {
        for m in d.monitors().iter::<gdk::Monitor>().flatten() {
            let g = m.geometry();
            size.0 = size.0.min(g.width() * 7 / 10);
            size.1 = size.1.min(g.height() * 7 / 10);
        }
    }
    (size.0.max(MIN_W), size.1.max(MIN_H), false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hid::usage_of_scan;

    #[test]
    fn evdev_codes_reach_the_right_usages() {
        let usage = |c| scan_of_evdev(c).and_then(|(s, e)| usage_of_scan(s, e));
        assert_eq!(usage(30), Some(0x04)); // A
        assert_eq!(usage(44), Some(0x1D)); // Z (physical)
        assert_eq!(usage(88), Some(0x45)); // F12
        assert_eq!(usage(69), Some(0x53)); // Num Lock
        assert_eq!(usage(119), Some(0x48)); // Pause
        assert_eq!(usage(96), Some(0x58)); // numpad Enter
        assert_eq!(usage(125), Some(0xE3)); // left Win
        assert_eq!(usage(111), Some(0x4C)); // Delete
        assert_eq!(usage(200), None);
    }

    #[test]
    fn virtual_keys_follow_layout_for_letters_and_position_for_digits() {
        assert_eq!(vk_of(gdk::Key::z, 0x15, false), 0x5A); // QWERTZ
        assert_eq!(vk_of(gdk::Key::plus, 0x02, false), 0x31); // Czech "1"
        assert_eq!(vk_of(gdk::Key::Escape, 0x01, false), 0x1B);
        assert_eq!(vk_of(gdk::Key::Shift_L, 0x2A, false), 0);
    }

    /// Draws the pages into PPM images without a window, to look at them.
    /// Needs a running foxtrotd: `FOXTROT_SHOTS=<dir> cargo test -p
    /// foxtrot-gui -- --ignored pages_to_images`.
    #[test]
    #[ignore = "writes pictures; needs a running foxtrotd"]
    fn pages_to_images() {
        let dir = std::path::PathBuf::from(std::env::var("FOXTROT_SHOTS").expect("a folder"));
        let ctx = pangocairo::FontMap::default().create_context();
        let mut gfx = Gfx::new(ctx, "Noto Sans".into());
        let (w, h, scale) = (1400u32, 880u32, 1.0f32);
        gfx.resize(w, h, scale);
        let view = Rect::new(0.0, 0.0, w as f32 / scale, h as f32 / scale);
        let mut app = App::new(Backend::start(|| {}));
        let (mut input, mut st) = (Input::default(), UiState::default());
        for (name, digit, dark) in [
            ("light", 0x31, false),
            ("lighting", 0x31, true),
            ("keys", 0x32, true),
            ("profiles", 0x33, true),
        ] {
            let (mut slowest, mut last) = (Duration::ZERO, Duration::ZERO);
            for n in 0..25 {
                std::thread::sleep(Duration::from_millis(20));
                app.on_backend();
                app.tick();
                input.ctrl = n == 0;
                if n == 0 {
                    input.keys.push(Key {
                        vk: digit,
                        ext: false,
                        scan: 0,
                        up: false,
                        repeat: false,
                    });
                }
                let start = Instant::now();
                let pal = Palette::new(dark, false);
                let frame = {
                    let mut ui = Ui::new(&gfx, pal, &mut input, &mut st, view);
                    app.frame(&mut ui);
                    ui.finish()
                };
                input.consumed();
                assert!(gfx.render(pal.bg, &frame.cmds));
                last = start.elapsed();
                if n > 2 {
                    slowest = slowest.max(start.elapsed());
                }
            }
            println!("{name}: slowest frame {slowest:?}, last {last:?}");
            let mut out = format!("P6 {w} {h} 255\n").into_bytes();
            gfx.pixels(|w, h, stride, px| {
                for y in 0..h as usize {
                    for p in px[y * stride..][..w as usize * 4].chunks(4) {
                        out.extend([p[2], p[1], p[0]]);
                    }
                }
            });
            std::fs::write(dir.join(format!("{name}.ppm")), out).expect("written");
        }
    }
}
