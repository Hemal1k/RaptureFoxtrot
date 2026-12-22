//! The Linux desktop's side of the service: which program is in front, the
//! screen lock, monitor power, idle time, the backlight shortcut and the tray
//! icon. All of it over D-Bus or files the kernel offers; what a desktop does
//! not have is only logged, the keyboard keeps working.
//!
//! * Program in front: Wayland tells no program about other windows. KWin
//!   runs small scripts of the user, so one reports the active window here;
//!   X11, Hyprland and Sway are followed by `crate::wm`.
//! * Shortcut: KDE's KGlobalAccel (shown and changeable in System Settings),
//!   elsewhere the desktop portal's GlobalShortcuts (`crate::portal`).
//! * Idle time: the `ext-idle-notify-v1` protocol (`crate::idle`), else X11 or
//!   GNOME's Mutter (`crate::wm`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use foxtrot_core::Rgb;
use zbus::blocking::{Connection, Proxy, connection};
use zbus::interface;

use crate::control::Control;
use crate::lights;

const BUS_NAME: &str = "io.github.hemal1k.RaptureFoxtrot.Daemon";
const BUS_PATH: &str = "/io/github/hemal1k/RaptureFoxtrot/Daemon";
const APP: &str = "io.github.hemal1k.RaptureFoxtrot";
const TITLE: &str = "Rapture Foxtrot";

// ---- windows, told by the KWin script ----------------------------------

#[derive(Default)]
struct Windows {
    active: Option<String>,
    /// Window id → program.
    open: BTreeMap<String, String>,
}

static WINDOWS: Mutex<Windows> = Mutex::new(Windows {
    active: None,
    open: BTreeMap::new(),
});

fn windows() -> std::sync::MutexGuard<'static, Windows> {
    WINDOWS.lock().unwrap_or_else(|p| p.into_inner())
}

/// File name of the program in front.
pub fn foreground_exe() -> Option<String> {
    windows().active.clone()
}

/// Programs with a window, sorted, without duplicates, without this app.
pub fn window_apps() -> Vec<String> {
    const SKIP: [&str; 4] = ["foxtrot-gui", "foxtrotd", "plasmashell", "kwin_wayland"];
    let mut names: Vec<String> = windows()
        .open
        .values()
        .filter(|n| !SKIP.contains(&n.as_str()))
        .cloned()
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Program name of process `pid`: its executable; for a Windows game under
/// Wine or Proton the game's `.exe`, for a script the script.
fn program_of(pid: i32) -> Option<String> {
    let proc = PathBuf::from(format!("/proc/{pid}"));
    let exe = std::fs::read_link(proc.join("exe")).ok();
    let chromium = exe.as_ref().is_some_and(|e| e.ends_with("electron"));
    let args = std::fs::read(proc.join("cmdline")).unwrap_or_default();
    let args: Vec<String> = args
        // Chromium rewrites its command line with spaces between the arguments
        .split(|b| *b == 0 || (chromium && *b == b' '))
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    program_name(exe.as_deref(), &args)
}

fn program_name(exe: Option<&Path>, args: &[String]) -> Option<String> {
    let last = |s: &str| {
        s.rsplit(['/', '\\'])
            .next()
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
    };
    let name = exe
        .and_then(|e| e.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        // the file was replaced by an update while the program runs
        .map(|n| n.strip_suffix(" (deleted)").unwrap_or(&n).to_owned());
    let n = name.as_deref().unwrap_or_default();
    if name.is_none() || n.starts_with("wine") {
        if let Some(game) = args
            .iter()
            .find(|a| a.to_ascii_lowercase().ends_with(".exe"))
        {
            return last(game);
        }
        return name.or_else(|| args.first().and_then(|a| last(a)));
    }
    let interpreter = ["python", "bash", "perl", "ruby", "gjs", "electron"]
        .iter()
        .any(|i| n.starts_with(i))
        || n == "sh";
    if interpreter
        && let Some(script) = args.iter().skip(1).find(|a| !a.starts_with('-'))
        && script.contains('/')
    {
        // Electron apps start as `electron /usr/lib/<app>/<some file>`
        if n.starts_with("electron")
            && let Some(app) = script
                .strip_prefix("/usr/lib/")
                .and_then(|r| r.split('/').next())
        {
            return last(app);
        }
        return last(script);
    }
    name
}

/// A window came to the front (pid 0 = none).
pub fn report_active(pid: i32) {
    windows().active = if pid > 0 { program_of(pid) } else { None };
}

pub fn report_opened(id: String, pid: i32) {
    if let Some(name) = program_of(pid) {
        windows().open.insert(id, name);
    }
}

pub fn report_closed(id: &str) {
    windows().open.remove(id);
}

/// All windows at once (window id, process).
pub fn report_all(all: Vec<(String, i32)>) {
    let open: BTreeMap<String, String> = all
        .into_iter()
        .filter_map(|(id, pid)| Some((id, program_of(pid)?)))
        .collect();
    windows().open = open;
}

/// What the KWin script calls.
struct Reports;

#[interface(name = "io.github.hemal1k.RaptureFoxtrot.Daemon")]
impl Reports {
    fn activated(&self, pid: i32) {
        report_active(pid);
    }
    fn opened(&self, id: String, pid: i32) {
        report_opened(id, pid);
    }
    fn closed(&self, id: String) {
        report_closed(&id);
    }
}

/// Runs in KWin; `callDBus` is all it does.
const KWIN_SCRIPT: &str = r#"
const S = "io.github.hemal1k.RaptureFoxtrot.Daemon";
const P = "/io/github/hemal1k/RaptureFoxtrot/Daemon";
function opened(w) {
    if (w && w.normalWindow) callDBus(S, P, S, "Opened", String(w.internalId), w.pid);
}
function activated(w) {
    callDBus(S, P, S, "Activated", w ? w.pid : 0);
}
workspace.windowList().forEach(opened);
workspace.windowAdded.connect(opened);
workspace.windowRemoved.connect(w => callDBus(S, P, S, "Closed", String(w.internalId)));
workspace.windowActivated.connect(activated);
activated(workspace.activeWindow);
"#;
const KWIN_PLUGIN: &str = "rapture-foxtrot";

fn load_kwin_script(bus: &Connection) -> Result<()> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").context("no XDG_RUNTIME_DIR")?;
    let file = PathBuf::from(dir).join("foxtrot-kwin.js");
    std::fs::write(&file, KWIN_SCRIPT)?;
    let p = Proxy::new(bus, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")?;
    let _: bool = p.call("unloadScript", &(KWIN_PLUGIN,))?;
    let path = file.to_string_lossy().into_owned();
    let id: i32 = p.call("loadScript", &(path, KWIN_PLUGIN))?;
    anyhow::ensure!(id >= 0, "KWin refused the script");
    let script = Proxy::new(
        bus,
        "org.kde.KWin",
        format!("/Scripting/Script{id}"),
        "org.kde.kwin.Script",
    )?;
    script.call::<_, _, ()>("run", &())?;
    Ok(())
}

// ---- lock and monitors ---------------------------------------------------

/// The screen lock: `org.freedesktop.ScreenSaver` (KDE and most desktops),
/// GNOME's own `org.gnome.ScreenSaver` where the first is missing.
fn watch_lock(bus: &Connection) -> Result<()> {
    let freedesktop = Proxy::new(
        bus,
        "org.freedesktop.ScreenSaver",
        "/ScreenSaver",
        "org.freedesktop.ScreenSaver",
    )?;
    let p = if freedesktop.call::<_, _, bool>("GetActive", &()).is_ok() {
        freedesktop
    } else {
        Proxy::new(
            bus,
            "org.gnome.ScreenSaver",
            "/org/gnome/ScreenSaver",
            "org.gnome.ScreenSaver",
        )?
    };
    let signals = p.receive_signal("ActiveChanged")?;
    let now: bool = p.call("GetActive", &())?;
    lights::LOCKED.store(now, Ordering::Relaxed);
    for s in signals {
        if let Ok(locked) = s.body().deserialize::<bool>() {
            lights::LOCKED.store(locked, Ordering::Relaxed);
        }
    }
    Ok(())
}

/// All connected monitors are switched off (the kernel's `dpms` state). False
/// when there is none to ask.
pub fn displays_off() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    let read = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    let mut any = false;
    for e in dir.flatten() {
        if read(e.path().join("status")).trim() == "connected" {
            if read(e.path().join("dpms")).trim() != "Off" {
                return false;
            }
            any = true;
        }
    }
    any
}

/// Accent colour from the portal: red, green and blue as 0–1; outside = none.
fn accent_of(v: &zbus::zvariant::Value) -> Option<Rgb> {
    let v = match v {
        zbus::zvariant::Value::Value(inner) => inner,
        v => v,
    };
    let (r, g, b) = <(f64, f64, f64)>::try_from(v.try_clone().ok()?).ok()?;
    let byte = |c: f64| (0.0..=1.0).contains(&c).then(|| (c * 255.0).round() as u8);
    Some(Rgb::new(byte(r)?, byte(g)?, byte(b)?))
}

/// Follows the desktop's accent colour and dark/light setting.
fn watch_theme(bus: &Connection, control: &Control) -> Result<()> {
    let p = Proxy::new(
        bus,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )?;
    let signals = p.receive_signal("SettingChanged")?;
    let now: zbus::Result<zbus::zvariant::OwnedValue> =
        p.call("ReadOne", &("org.freedesktop.appearance", "accent-color"));
    match now {
        Ok(v) => control.set_accent(accent_of(&v)),
        Err(e) => tracing::debug!("no accent colour: {e}"),
    }
    for s in signals {
        let body = s.body();
        let Ok((space, key, value)) = body.deserialize::<(String, String, zbus::zvariant::Value)>()
        else {
            continue;
        };
        match (space.as_str(), key.as_str()) {
            ("org.freedesktop.appearance", "color-scheme") => crate::tray::recolour(),
            ("org.freedesktop.appearance", "accent-color") => {
                control.set_accent(accent_of(&value));
            }
            _ => {}
        }
    }
    Ok(())
}

// ---- notifications -------------------------------------------------------

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
/// Many notifications at once blink once.
const FLASH_GAP: Duration = Duration::from_secs(3);

static CONTROL: OnceLock<Arc<Control>> = OnceLock::new();
/// The connection that sees notifications; only while the setting is on.
static MONITOR: Mutex<Option<Connection>> = Mutex::new(None);

/// Starts or stops blinking on notifications. Only that one arrived is used;
/// its text is neither kept nor logged.
pub fn set_notifications(on: bool) {
    let mut slot = MONITOR.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(old) = slot.take() {
        let _ = old.close();
    }
    if !on {
        return;
    }
    match Connection::session() {
        Ok(c) => {
            *slot = Some(c.clone());
            thread("notifications", move || watch_notifications(&c));
        }
        Err(e) => tracing::warn!("notifications: {e}"),
    }
}

fn watch_notifications(monitor: &Connection) -> Result<()> {
    let messages = zbus::blocking::MessageIterator::from(monitor.clone());
    let rule = format!("type='method_call',interface='{NOTIFICATIONS}',member='Notify'");
    Proxy::new(
        monitor,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus.Monitoring",
    )?
    .call::<_, _, ()>("BecomeMonitor", &(vec![rule], 0u32))?;
    let mut last: Option<Instant> = None;
    for m in messages {
        let Ok(m) = m else { break };
        if m.header().member().map(|m| m.as_str()) != Some("Notify") {
            continue;
        }
        // an update of one that is already shown (progress) does not count
        if replaces(&m) || last.is_some_and(|t| t.elapsed() < FLASH_GAP) || do_not_disturb() {
            continue;
        }
        last = Some(Instant::now());
        if let Some(c) = CONTROL.get() {
            c.flash(None)?;
        }
    }
    Ok(())
}

fn replaces(m: &zbus::Message) -> bool {
    type Notify<'a> = (
        &'a str,
        u32,
        &'a str,
        &'a str,
        &'a str,
        Vec<&'a str>,
        std::collections::HashMap<&'a str, zbus::zvariant::Value<'a>>,
        i32,
    );
    m.body()
        .deserialize::<Notify>()
        .is_ok_and(|(_, id, ..)| id != 0)
}

fn do_not_disturb() -> bool {
    BUS.get()
        .and_then(|b| {
            Proxy::new(
                b,
                NOTIFICATIONS,
                "/org/freedesktop/Notifications",
                NOTIFICATIONS,
            )
            .ok()
        })
        .and_then(|p| p.get_property::<bool>("Inhibited").ok())
        .unwrap_or(false)
}

/// Logout or `kill`: ends as with Quit, so the keyboard is not left dark.
fn watch_signals(control: &Control) -> Result<()> {
    use signal_hook::consts::{SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGTERM, SIGINT])?;
    if signals.forever().next().is_some() {
        control.handle(foxtrot_core::ipc::Request::Shutdown);
    }
    Ok(())
}

// ---- shortcut ------------------------------------------------------------

/// Meta+F12 as a Qt key code. Ctrl+Alt+F12 of Windows cannot be used: Linux
/// switches to another console with it.
const HOTKEY: i32 = 0x1000_0000 | 0x0100_003B;

static HOTKEY_ON: AtomicBool = AtomicBool::new(false);
static BUS: OnceLock<Connection> = OnceLock::new();

/// The session bus of the service, once it is connected.
pub fn bus() -> Option<&'static Connection> {
    BUS.get()
}

fn action() -> Vec<&'static str> {
    vec![APP, "backlight", TITLE, "Keyboard backlight on / off"]
}

fn accel(bus: &Connection) -> Result<Proxy<'_>> {
    Ok(Proxy::new(
        bus,
        "org.kde.kglobalaccel",
        "/kglobalaccel",
        "org.kde.KGlobalAccel",
    )?)
}

/// Turns the shortcut on or off (from any thread).
pub fn set_hotkey(on: bool) {
    HOTKEY_ON.store(on, Ordering::Relaxed);
    let Some(bus) = BUS.get() else { return };
    let done = accel(bus).and_then(|p| {
        if on {
            p.call::<_, _, ()>("doRegister", &(action(),))?;
            // 2 = SetPresent: keeps a key the user picked in System Settings
            let _: Vec<i32> = p.call("setShortcut", &(action(), vec![HOTKEY], 2u32))?;
        } else {
            p.call::<_, _, ()>("setInactive", &(action(),))?;
        }
        Ok(())
    });
    if let Err(e) = done {
        tracing::warn!("backlight shortcut: {e:#}");
    }
}

fn watch_hotkey(bus: &Connection, control: &Control) -> Result<()> {
    let p = accel(bus)?;
    p.call::<_, _, ()>("doRegister", &(action(),))?;
    let path: zbus::zvariant::OwnedObjectPath = p.call("getComponent", &(APP,))?;
    let component = Proxy::new(
        bus,
        "org.kde.kglobalaccel",
        path,
        "org.kde.kglobalaccel.Component",
    )?;
    let signals = component.receive_signal("globalShortcutPressed")?;
    set_hotkey(control.settings().backlight_hotkey);
    for s in signals {
        let body = s.body();
        if let Ok((_, name, _)) = body.deserialize::<(String, String, i64)>()
            && name == "backlight"
            && HOTKEY_ON.load(Ordering::Relaxed)
        {
            control.toggle_backlight();
        }
    }
    Ok(())
}

// ---- start -----------------------------------------------------------------

fn thread(name: &str, f: impl FnOnce() -> Result<()> + Send + 'static) {
    let label = name.to_owned();
    let made = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            if let Err(e) = f() {
                tracing::warn!("{label} unavailable: {e:#}");
            }
        });
    if let Err(e) = made {
        tracing::warn!("cannot start the {name} thread: {e}");
    }
}

/// Starts everything above; returns at once.
pub fn start(control: Arc<Control>) {
    crate::tray::start(Arc::clone(&control));
    let c = Arc::clone(&control);
    thread("signals", move || watch_signals(&c));
    thread("idle", crate::idle::run);
    let bus = connection::Builder::session()
        .and_then(|b| b.name(BUS_NAME))
        .and_then(|b| b.serve_at(BUS_PATH, Reports))
        .and_then(|b| b.build());
    let bus = match bus {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("no session bus: {e}");
            return;
        }
    };
    let _ = BUS.set(bus.clone());
    match crate::wm::desktop() {
        Some(desktop) => thread("window list", move || crate::wm::run(desktop)),
        None => {
            let b = bus.clone();
            thread("window list", move || load_kwin_script(&b));
        }
    }
    let b = bus.clone();
    thread("screen lock", move || watch_lock(&b));
    let b = bus.clone();
    let c = Arc::clone(&control);
    thread("theme", move || watch_theme(&b, &c));
    let _ = CONTROL.set(Arc::clone(&control));
    set_notifications(control.settings().flash_notifications);
    thread("shortcut", move || {
        watch_hotkey(&bus, &control).or_else(|kde| {
            tracing::info!("no KGlobalAccel ({kde:#}); trying the desktop portal");
            crate::portal::run(&bus, action()[3], || {
                if HOTKEY_ON.load(Ordering::Relaxed) {
                    control.toggle_backlight();
                }
            })
        })
    });
}

/// Before the process ends: KWin forgets the script.
pub fn stop() {
    if let Some(bus) = BUS.get()
        && let Ok(p) = Proxy::new(bus, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")
    {
        let _: zbus::Result<bool> = p.call("unloadScript", &(KWIN_PLUGIN,));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_colour_values() {
        use zbus::zvariant::Value;
        assert_eq!(
            accent_of(&Value::new((1.0f64, 0.5f64, 0.0f64))),
            Some(Rgb::new(255, 128, 0))
        );
        assert_eq!(accent_of(&Value::new((-1.0f64, 0.0f64, 0.0f64))), None);
        assert_eq!(accent_of(&Value::new(3u32)), None);
    }

    #[test]
    fn program_names() {
        let name = |exe: Option<&str>, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            program_name(exe.map(Path::new), &args)
        };
        assert_eq!(
            name(Some("/usr/bin/kate"), &["kate"]).as_deref(),
            Some("kate")
        );
        assert_eq!(
            name(Some("/opt/x/app (deleted)"), &["app"]).as_deref(),
            Some("app")
        );
        assert_eq!(
            name(
                Some("/opt/proton/wine64-preloader"),
                &[r"Z:\games\Doom\Doom.exe", "-dx12"]
            )
            .as_deref(),
            Some("Doom.exe")
        );
        assert_eq!(
            name(Some("/usr/bin/python3.14"), &["python3", "/usr/bin/lutris"]).as_deref(),
            Some("lutris")
        );
        assert_eq!(
            name(None, &["/usr/lib/firefox/firefox"]).as_deref(),
            Some("firefox")
        );
        assert_eq!(
            name(
                Some("/usr/lib/electron39/electron"),
                &["/usr/lib/electron39/electron", "/usr/lib/code/code.mjs"]
            )
            .as_deref(),
            Some("code")
        );
        assert_eq!(name(None, &[]), None);
    }
}
