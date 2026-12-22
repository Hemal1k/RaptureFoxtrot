//! Tray icon on Linux (StatusNotifierItem, the KDE way; GNOME shows it with an
//! extension). The same menu as on Windows.

use std::sync::{Arc, Mutex};

use foxtrot_core::ipc::Request;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Icon, MenuItem, ToolTip};

use crate::control::Control;
use crate::shell::{Texts, texts, tooltip};

/// 32 × 32 icons as raw ARGB, made from `assets/` (see `argb`).
const COLOUR: &[u8] = include_bytes!("../../../assets/tray-colour-32.argb");
const WHITE: &[u8] = include_bytes!("../../../assets/tray-white-32.argb");
const BLACK: &[u8] = include_bytes!("../../../assets/tray-black-32.argb");

struct Tray {
    control: Arc<Control>,
}

static TRAY: Mutex<Option<Handle<Tray>>> = Mutex::new(None);
static CONTROL: Mutex<Option<Arc<Control>>> = Mutex::new(None);

impl Tray {
    fn texts(&self) -> Texts {
        let l = self.control.settings().language;
        texts(if l.is_empty() {
            crate::lang::os_language()
        } else {
            &l
        })
    }
}

fn open_window() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("foxtrot-gui")));
    let Some(exe) = exe else { return };
    match std::process::Command::new(&exe)
        .stdin(std::process::Stdio::null())
        .spawn()
    {
        // reaped when it ends, so no zombie stays behind
        Ok(mut child) => {
            let _ = std::thread::Builder::new()
                .name("window".into())
                .spawn(move || child.wait());
        }
        Err(e) => tracing::warn!("cannot open {}: {e}", exe.display()),
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "rapture-foxtrot".into()
    }
    fn title(&self) -> String {
        "Rapture Foxtrot".into()
    }
    fn icon_pixmap(&self) -> Vec<Icon> {
        let data = if self.control.settings().tray_mono {
            // the panel follows the desktop's dark/light setting
            if panel_is_light() { BLACK } else { WHITE }
        } else {
            COLOUR
        };
        vec![Icon {
            width: 32,
            height: 32,
            data: data.to_vec(),
        }]
    }
    fn tool_tip(&self) -> ToolTip {
        let (_, active, pinned) = self.control.menu_state();
        let text = tooltip(
            &self.texts(),
            self.control.connected(),
            active.as_deref(),
            pinned,
        );
        let (title, description) = text.split_once('\n').unwrap_or((&text, ""));
        ToolTip {
            title: title.into(),
            description: description.into(),
            ..ToolTip::default()
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        open_window();
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let t = self.texts();
        let (profiles, active, pinned) = self.control.menu_state();
        let connected = self.control.connected();
        let mut m: Vec<MenuItem<Self>> = Vec::new();
        if !connected {
            m.push(
                StandardItem {
                    label: t.no_keyboard.into(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            m.push(MenuItem::Separator);
        }
        m.push(
            StandardItem {
                label: t.open.into(),
                activate: Box::new(|_| open_window()),
                ..Default::default()
            }
            .into(),
        );
        m.push(MenuItem::Separator);
        let at = active
            .as_ref()
            .and_then(|a| profiles.iter().position(|p| p == a));
        let label = match &active {
            Some(a) => format!("{}: {}", t.profile, plain(a)),
            None => t.profile.into(),
        };
        let names = profiles.clone();
        m.push(
            SubMenu {
                label,
                submenu: vec![
                    RadioGroup {
                        selected: at.unwrap_or(usize::MAX),
                        select: Box::new(move |tray: &mut Self, i| {
                            if let Some(name) = names.get(i) {
                                tray.ask(Request::Activate { name: name.clone() });
                            }
                        }),
                        options: profiles
                            .iter()
                            .map(|p| RadioItem {
                                label: plain(p),
                                ..Default::default()
                            })
                            .collect(),
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
        );
        m.push(
            CheckmarkItem {
                label: t.auto.into(),
                checked: !pinned,
                activate: Box::new(move |tray: &mut Self| {
                    // off = keep the profile that is active now
                    let req = match tray.control.menu_state() {
                        (_, Some(name), false) => Request::Activate { name },
                        _ => Request::Auto,
                    };
                    tray.ask(req);
                }),
                ..Default::default()
            }
            .into(),
        );
        m.push(
            CheckmarkItem {
                label: t.backlight_off.split('\t').next().unwrap_or("").into(),
                checked: self.control.backlight_off(),
                activate: Box::new(|tray: &mut Self| tray.control.toggle_backlight()),
                ..Default::default()
            }
            .into(),
        );
        m.push(
            StandardItem {
                label: t.resend.into(),
                enabled: connected && active.is_some(),
                activate: Box::new(|tray: &mut Self| tray.ask(Request::Resend)),
                ..Default::default()
            }
            .into(),
        );
        m.push(MenuItem::Separator);
        m.push(
            StandardItem {
                label: t.hide.into(),
                activate: Box::new(|tray: &mut Self| {
                    let mut s = tray.control.settings();
                    s.tray_icon = false;
                    // from another thread: this one belongs to the icon that
                    // is about to go
                    let c = Arc::clone(&tray.control);
                    std::thread::spawn(move || c.handle(Request::SetSettings { settings: s }));
                }),
                ..Default::default()
            }
            .into(),
        );
        m.push(
            StandardItem {
                label: t.quit.into(),
                activate: Box::new(|tray: &mut Self| tray.ask(Request::Shutdown)),
                ..Default::default()
            }
            .into(),
        );
        m
    }
}

impl Tray {
    fn ask(&self, req: Request) {
        if let foxtrot_core::ipc::Response::Error { message } = self.control.handle(req) {
            tracing::warn!("tray: {message}");
        }
    }
}

/// Menus read "_x" as a shortcut mark; a doubled one is a plain underscore.
fn plain(name: &str) -> String {
    name.replace('_', "__")
}

/// The desktop's light setting (`org.freedesktop.appearance` color-scheme 2).
fn panel_is_light() -> bool {
    let ask = || -> zbus::Result<u32> {
        let bus = zbus::blocking::Connection::session()?;
        let p = zbus::blocking::Proxy::new(
            &bus,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )?;
        let v: zbus::zvariant::OwnedValue =
            p.call("ReadOne", &("org.freedesktop.appearance", "color-scheme"))?;
        Ok(u32::try_from(v).unwrap_or(0))
    };
    std::thread::spawn(ask)
        .join()
        .is_ok_and(|r| r.is_ok_and(|v| v == 2))
}

pub fn start(control: Arc<Control>) {
    let visible = control.settings().tray_icon;
    *CONTROL.lock().unwrap_or_else(|p| p.into_inner()) = Some(control);
    set_visible(visible);
}

/// Show or hide the icon (not from the icon's own menu).
pub fn set_visible(visible: bool) {
    let mut tray = TRAY.lock().unwrap_or_else(|p| p.into_inner());
    if !visible {
        if let Some(h) = tray.take() {
            h.shutdown().wait();
        }
        return;
    }
    if tray.is_some() {
        return;
    }
    let control = CONTROL.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let Some(control) = control else { return };
    // at login the panel may come up after this service
    match (Tray { control }).assume_sni_available(true).spawn() {
        Ok(h) => *tray = Some(h),
        Err(e) => tracing::warn!("no tray icon: {e}"),
    }
}

/// The desktop changed between dark and light: the one-colour icon follows.
pub fn recolour() {
    let tray = TRAY.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(t) = tray {
        t.update(|_| {});
    }
}

/// Redraws the icon, its tooltip and menu when something they show changed;
/// called about once a second.
pub fn check(control: &Control) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    static SHOWN: Mutex<u64> = Mutex::new(0);
    let settings = control.settings();
    let mut h = DefaultHasher::new();
    control.menu_state().hash(&mut h);
    (control.connected(), control.backlight_off()).hash(&mut h);
    (settings.language, settings.tray_mono).hash(&mut h);
    let now = h.finish();
    let mut shown = SHOWN.lock().unwrap_or_else(|p| p.into_inner());
    if *shown == now {
        return;
    }
    *shown = now;
    drop(shown);
    let tray = TRAY.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(t) = tray {
        t.update(|_| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_have_the_size_the_tray_is_told() {
        for i in [COLOUR, WHITE, BLACK] {
            assert_eq!(i.len(), 32 * 32 * 4);
        }
        assert_eq!(plain("my_game"), "my__game");
    }
}
