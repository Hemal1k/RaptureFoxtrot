//! Settings and info: language, background service, lights off, hardware
//! and software info.

use crate::app::App;
use crate::data::{self, IDLE_CHOICES};
use crate::geom::Rect;
use crate::gfx::{Font, TextStyle};
use crate::i18n::{t, tf};
use crate::ui::{self, Ui, id};

pub(super) const GAP: f32 = 14.0;
pub(super) const PAD_X: f32 = 16.0;
pub(super) const PAD_Y: f32 = 14.0;

pub(super) fn hint() -> TextStyle {
    TextStyle::new(Font::Text, 12.0)
}

/// A column of cards drawn top to bottom; the last card can grow to the
/// column's bottom.
pub(super) struct Col {
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

impl Col {
    /// Draws a card whose content `f` lays out from (x, y) in width w and
    /// returns its bottom. `grow_to`: stretch the card to this bottom.
    pub(super) fn card(
        &mut self,
        ui: &mut Ui,
        grow_to: Option<f32>,
        f: impl FnOnce(&mut Ui, f32, f32, f32) -> f32,
    ) {
        let mark = ui.mark();
        let bottom = f(ui, self.x + PAD_X, self.y + PAD_Y, self.w - 2.0 * PAD_X);
        let mut h = bottom + PAD_Y - self.y;
        if let Some(g) = grow_to {
            h = h.max(g - self.y);
        }
        ui.card_behind(mark, Rect::new(self.x, self.y, self.w, h));
        self.y += h + GAP;
    }
}

pub(super) fn heading(ui: &mut Ui, x: f32, y: f32, w: f32, s: &str) -> f32 {
    ui.heading(Rect::new(x, y, w, 16.0), s);
    y + 16.0 + 8.0
}

/// Definition list: names (muted) in a column as wide as the widest one.
fn dl(ui: &mut Ui, x: f32, mut y: f32, w: f32, rows: &[(String, String)]) -> f32 {
    let p = ui.pal;
    let dt_w = rows
        .iter()
        .map(|(k, _)| ui.measure(k, ui::body()))
        .fold(0.0, f32::max)
        .min(w * 0.5);
    let dd_x = x + dt_w + 16.0;
    let dd_w = (x + w - dd_x).max(20.0);
    for (k, v) in rows {
        let hk = ui.para(x, y, dt_w + 1.0, k, ui::body(), p.muted);
        let hv = ui.para(dd_x, y, dd_w, v, ui::body(), p.text);
        y += hk.max(hv) + 6.0;
    }
    y - 6.0
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let sid = id("settings.scroll");
    let off = ui.begin_scroll(sid, r);
    let inner = Rect::new(r.x + 16.0, r.y + 16.0 + off, r.w - 32.0, 0.0);
    let col_w = (inner.w - 2.0 * GAP) / 3.0;
    // columns fill the page height when it is tall enough
    let page_bottom = r.bottom() - 16.0 + off;
    let mut bottoms = [0.0f32; 3];

    // ---- column 1: language, background; column 2: lights off
    let mut c = Col {
        x: inner.x,
        y: inner.y,
        w: col_w,
    };
    c.card(ui, None, |ui, x, y, w| {
        let y = heading(ui, x, y, w, t("info.language"));
        let cs = crate::i18n::czech();
        let seg = Rect::new(x, y, 220.0f32.min(w), 32.0);
        match ui.seg(
            id("lang"),
            seg,
            &["English", "Čeština"],
            Some(usize::from(cs)),
            true,
        ) {
            Some(0) => app.set_language(false),
            Some(_) => app.set_language(true),
            None => {}
        }
        seg.bottom()
    });
    if let Some(s) = app.shown_settings().cloned() {
        c.card(ui, Some(page_bottom), |ui, x, y, w| {
            let mut y = heading(ui, x, y, w, t("bg.title"));
            // the one-colour icon is offered while the icon is shown, indented under it
            let checks: [(&str, bool, u8, f32); 4] = [
                ("bg.tray", s.tray_icon, 0, 0.0),
                ("bg.trayMono", s.tray_mono, 2, 28.0),
                ("bg.autostart", s.start_at_login, 1, 0.0),
                ("bg.flash", s.flash_notifications, 3, 0.0),
            ];
            for (key, value, which, indent) in checks {
                if which == 2 && !s.tray_icon {
                    continue;
                }
                // the service sees notifications on Linux only
                if which == 3 && cfg!(windows) {
                    continue;
                }
                let (hit, h) =
                    ui.check_wrapped(id(("bg", which)), x + indent, y, w - indent, t(key), value);
                if let Some(v) = hit {
                    app.change_settings(|s| match which {
                        0 => s.tray_icon = v,
                        2 => s.tray_mono = v,
                        3 => s.flash_notifications = v,
                        _ => s.start_at_login = v,
                    });
                }
                y += h + 8.0;
            }
            let p = ui.pal;
            y + 2.0 + ui.para(x, y + 2.0, w, t("bg.note"), hint(), p.muted)
        });
        bottoms[0] = c.y;
        c = Col {
            x: inner.x + col_w + GAP,
            y: inner.y,
            w: col_w,
        };
        let lights = s.lights_off;
        c.card(ui, Some(page_bottom), |ui, x, y, w| {
            let mut y = heading(ui, x, y, w, t("lights.title"));
            let checks: [(&str, bool, u8); 2] = [
                ("lights.displayOff", lights.display_off, 0),
                ("lights.locked", lights.locked, 1),
            ];
            for (key, value, which) in checks {
                let (hit, h) = ui.check_wrapped(id(("lights", which)), x, y, w, t(key), value);
                if let Some(v) = hit {
                    app.change_settings(|s| match which {
                        0 => s.lights_off.display_off = v,
                        _ => s.lights_off.locked = v,
                    });
                }
                y += h + 8.0;
            }
            // idle minutes
            let p = ui.pal;
            let label = t("lights.idle");
            let lw = ui.measure(label, ui::body());
            ui.text(Rect::new(x, y, lw, 32.0), label, ui::body(), p.text);
            let mut choices: Vec<u32> = IDLE_CHOICES.to_vec();
            if !choices.contains(&lights.idle_minutes) {
                choices.push(lights.idle_minutes);
                choices.sort_unstable();
            }
            let names: Vec<String> = choices
                .iter()
                .map(|&m| {
                    if m == 0 {
                        t("lights.never").to_owned()
                    } else {
                        tf("lights.minutes", &[("n", &m.to_string())])
                    }
                })
                .collect();
            let sel = choices.iter().position(|&m| m == lights.idle_minutes);
            let sr = Rect::new(
                x + lw + 10.0,
                y,
                120.0f32.min(w - lw - 10.0).max(60.0),
                32.0,
            );
            if let Some(i) = ui.select(id("idle"), sr, &names, sel, true) {
                let m = choices[i];
                app.change_settings(|s| s.lights_off.idle_minutes = m);
            }
            y + 32.0
        });
    }
    if let Some(e) = app.settings_error.clone() {
        let p = ui.pal;
        let h = ui.para(c.x, c.y, c.w, &e, hint(), p.bad);
        c.y += h + GAP;
    }
    bottoms[1] = c.y;

    // ---- column 3: hardware, software
    let mut c = Col {
        x: inner.x + 2.0 * (col_w + GAP),
        y: inner.y,
        w: col_w,
    };
    let connection = app.connection().to_owned();
    c.card(ui, None, |ui, x, y, w| {
        let y = heading(ui, x, y, w, t("info.hardware"));
        let rows = [
            (
                t("info.model").to_owned(),
                "Rapture FOXTROT Wired".to_owned(),
            ),
            (
                t("info.layout").to_owned(),
                t("info.layoutValue").to_owned(),
            ),
            (t("info.usb").to_owned(), "0C45:8005".to_owned()),
            (
                t("info.interface").to_owned(),
                "HID MI_02, usage page 0xFF13".to_owned(),
            ),
            (t("info.connection").to_owned(), connection),
        ];
        dl(ui, x, y, w, &rows)
    });
    let status = app.status.clone();
    // the untouched default: by hand, on the default profile
    let untouched = status.as_ref().is_some_and(|s| {
        s.pinned && s.active_profile.as_deref() == Some(crate::data::DEFAULT_PROFILE)
    });
    c.card(ui, None, |ui, x, y, w| {
        let y = heading(ui, x, y, w, t("info.software"));
        let dash = "—".to_owned();
        let rows = [
            (
                t("info.app").to_owned(),
                format!(
                    "Rapture Foxtrot {}",
                    data::short_version(env!("CARGO_PKG_VERSION"))
                ),
            ),
            (t("info.author").to_owned(), "Hemalik".to_owned()),
            (
                t("info.service").to_owned(),
                match &status {
                    Some(s) => format!("foxtrotd {}", data::short_version(&s.version)),
                    None => format!("foxtrotd {dash}"),
                },
            ),
            (
                t("info.activeProfile").to_owned(),
                status
                    .as_ref()
                    .and_then(|s| s.active_profile.clone())
                    .unwrap_or_else(|| dash.clone()),
            ),
            (
                t("info.switching").to_owned(),
                match &status {
                    Some(_) if untouched => t("system.default").to_owned(),
                    Some(s) if s.pinned => t("info.switchManual").to_owned(),
                    Some(_) => t("info.switchAuto").to_owned(),
                    None => dash.clone(),
                },
            ),
        ];
        dl(ui, x, y, w, &rows)
    });
    c.card(ui, Some(page_bottom), |ui, x, y, w| {
        let y = heading(ui, x, y, w, t("links.title"));
        links(ui, x, y, w)
    });
    bottoms[2] = c.y;

    let bottom = bottoms.iter().copied().fold(0.0, f32::max) - GAP + 16.0;
    ui.end_scroll(sid, r, bottom);
}

/// The project on GitHub (links in Settings).
const REPO: &str = "https://github.com/Hemal1k/RaptureFoxtrot";

/// GitHub, what's new, report a problem, license: one row, or two when
/// narrow; returns the bottom.
fn links(ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
    let items = [
        (t("links.github"), String::from(REPO)),
        (t("links.news"), format!("{REPO}/releases")),
        (t("links.issue"), format!("{REPO}/issues")),
        (t("links.license"), format!("{REPO}/blob/main/LICENSE")),
    ];
    // four in a row only when every label fits whole (Czech labels are longer)
    let widest = items
        .iter()
        .map(|(label, _)| ui.button_w(label, false))
        .fold(0.0, f32::max);
    let per_row = if w >= 4.0 * widest + 3.0 * 8.0 { 4 } else { 2 };
    let bw = (w - (per_row - 1) as f32 * 8.0) / per_row as f32;
    let mut bottom = y;
    for (i, (label, url)) in items.iter().enumerate() {
        let r = Rect::new(
            x + (i % per_row) as f32 * (bw + 8.0),
            y + (i / per_row) as f32 * 40.0,
            bw,
            32.0,
        );
        if ui.button(id(("link", i)), r, label, crate::ui::Btn::Normal, true) {
            crate::win::open_url(url);
        }
        bottom = r.bottom();
    }
    bottom
}
