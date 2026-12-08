//! Profiles and macros page: the profiles with their actions, the open
//! profile's apps, switching by app, and the open profile's macros. Picking
//! a profile opens it and shows it on the keyboard, like the top bar menu.

use std::collections::HashMap;

use super::settings::{Col, GAP, PAD_Y, heading, hint};
use crate::app::{App, ProfileAction};
use crate::data::DEFAULT_PROFILE;
use crate::filedlg::FileReq;
use crate::geom::Rect;
use crate::gfx::{Align, Font, TextStyle};
use crate::i18n::{t, tf};
use crate::theme::Color;
use crate::ui::{Btn, CursorKind, Ui, id};

const ROW_H: f32 = 40.0;

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    // the running programs of the open profile's machine, once per profile
    if app.name.is_some() && app.running_for != app.name {
        app.refresh_running();
    }
    let sid = id("profiles.scroll");
    let off = ui.begin_scroll(sid, r);
    let x0 = r.x + 16.0;
    let y0 = r.y + 16.0 + off;
    let page_bottom = (r.bottom() - 16.0 + off).max(y0 + 420.0);
    let free = r.w - 32.0 - 2.0 * GAP;
    let w1 = free * 0.25;
    let w2 = free * 0.27;
    let w3 = free - w1 - w2;

    let mut c1 = Col {
        x: x0,
        y: y0,
        w: w1,
    };
    c1.card(ui, Some(page_bottom), |ui, x, y, w| {
        list_card(app, ui, x, y, w, page_bottom)
    });
    let mut c2 = Col {
        x: x0 + w1 + GAP,
        y: y0,
        w: w2,
    };
    c2.card(ui, None, |ui, x, y, w| apps_card(app, ui, x, y, w));
    c2.card(ui, Some(page_bottom), |ui, x, y, w| {
        auto_card(app, ui, x, y, w)
    });
    let mut c3 = Col {
        x: x0 + w1 + w2 + 2.0 * GAP,
        y: y0,
        w: w3,
    };
    c3.card(ui, Some(page_bottom), |ui, x, y, w| {
        super::macros::card(app, ui, x, y, w, page_bottom)
    });
    let bottom = c1.y.max(c2.y).max(c3.y);
    ui.end_scroll(sid, r, bottom);
}

fn small() -> TextStyle {
    TextStyle::new(Font::Text, 12.0)
}

/// Heading on the left, a small button on the right; true when clicked.
fn head_with_button(
    ui: &mut Ui,
    x: f32,
    y: f32,
    w: f32,
    title: &str,
    label: &str,
    bid: u64,
) -> (f32, bool) {
    let bw = ui.button_w(label, true);
    let clicked = ui.button(
        id(bid),
        Rect::new(x + w - bw, y - 6.0, bw, 28.0),
        label,
        Btn::Primary,
        true,
    );
    ui.heading(Rect::new(x, y, w - bw - 8.0, 16.0), title);
    (y + 16.0 + 12.0, clicked)
}

fn list_card(app: &mut App, ui: &mut Ui, x: f32, y: f32, w: f32, page_bottom: f32) -> f32 {
    let p = ui.pal;
    let label = format!("+ {}", t("profiles.newShort"));
    let (mut y, new) = head_with_button(ui, x, y, w, t("profiles.title"), &label, 0x9E_0001);
    if new {
        app.profile_action(ProfileAction::New);
    }
    let active = app.status.as_ref().and_then(|s| s.active_profile.clone());
    let names = app.profiles.clone();
    for (i, n) in names.iter().enumerate() {
        let rr = Rect::new(x, y, w, ROW_H);
        let resp = ui.interact(id(("profile.row", i)), rr, true);
        let on = app.name.as_deref() == Some(n.as_str());
        if on {
            ui.fill(rr, 6.0, p.accent.fade(0.14));
            ui.outline(rr, 6.0, 1.0, p.accent);
        } else if resp.hovered {
            ui.fill(rr, 6.0, p.button_hover);
        }
        if resp.hovered {
            ui.cursor = CursorKind::Hand;
        }
        let name_st = TextStyle::new(Font::Semibold, 14.0);
        let nw = ui.measure(n, name_st).min(w * 0.6);
        ui.text(
            Rect::new(rr.x + 11.0, rr.y, nw + 1.0, rr.h),
            n,
            name_st.trimmed(),
            p.text,
        );
        let mut right = rr.right() - 10.0;
        if active.as_deref() == Some(n.as_str()) {
            let tag = t("profiles.active");
            let st = TextStyle::new(Font::Text, 11.5);
            let tw = ui.measure(tag, st);
            ui.text(Rect::new(right - tw, rr.y, tw + 1.0, rr.h), tag, st, p.ok);
            right -= tw + 10.0;
        }
        if let Some(apps) = app.apps_of.get(n).filter(|a| !a.is_empty()) {
            let ax = rr.x + 11.0 + nw + 10.0;
            ui.text(
                Rect::new(ax, rr.y, (right - ax).max(0.0), rr.h),
                &apps.join(", "),
                small().trimmed(),
                p.muted,
            );
        }
        if resp.clicked && !on {
            app.open(n, true);
        }
        y += ROW_H + 4.0;
    }
    // actions on the open profile (2 × 2) and import, at the bottom
    let locked = app.name.as_deref().is_none_or(|n| n == DEFAULT_PROFILE);
    let open = app.name.is_some();
    let buttons: [(ProfileAction, &str, Btn, bool); 4] = [
        (
            ProfileAction::Duplicate,
            t("profiles.duplicate"),
            Btn::Normal,
            open,
        ),
        (
            ProfileAction::Rename,
            t("profiles.rename"),
            Btn::Normal,
            !locked,
        ),
        (
            ProfileAction::Export,
            t("profiles.export"),
            Btn::Normal,
            open,
        ),
        (
            ProfileAction::Delete,
            t("profiles.delete"),
            Btn::Danger,
            !locked,
        ),
    ];
    let block = 3.0 * 32.0 + 2.0 * 8.0;
    let top = (y + 14.0).max(page_bottom - PAD_Y - block);
    ui.line((x, top - 10.5), (x + w, top - 10.5), 1.0, p.line);
    let bw = (w - 8.0) / 2.0;
    for (i, (action, label, kind, enabled)) in buttons.into_iter().enumerate() {
        let br = Rect::new(
            x + (i % 2) as f32 * (bw + 8.0),
            top + (i / 2) as f32 * 40.0,
            bw,
            32.0,
        );
        let bid = id(("profile.action", i));
        if ui.button(bid, br, label, kind, enabled) {
            app.profile_action(action);
        }
        if open && !enabled {
            ui.tooltip(bid, br, t("profiles.defaultLocked"));
        }
    }
    let by = top + 80.0;
    if ui.button(
        id("profiles.import"),
        Rect::new(x, by, w, 32.0),
        t("profiles.import"),
        Btn::Normal,
        true,
    ) {
        app.profile_action(ProfileAction::Import);
    }
    by + 32.0
}

/// app (lower case) → the first profile that lists it.
fn owners(app: &App) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for p in &app.profiles {
        for a in app.apps_of.get(p).into_iter().flatten() {
            m.entry(a.to_lowercase()).or_insert_with(|| p.clone());
        }
    }
    m
}

fn apps_card(app: &mut App, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
    let p = ui.pal;
    let name = app.name.clone();
    let title = tf(
        "profiles.appsFor",
        &[("name", name.as_deref().unwrap_or("—"))],
    );
    let mut y = heading(ui, x, y, w, &title);
    let Some(name) = name else {
        return y;
    };
    let note = if name == DEFAULT_PROFILE {
        tf("profiles.defaultApps", &[("name", &name)])
    } else {
        t("profiles.appsHint2").to_owned()
    };
    y += ui.para(x, y, w, &note, hint(), p.muted) + 10.0;

    // chips
    let mine = app.apps().to_vec();
    let owner = owners(app);
    if mine.is_empty() {
        y += ui.para(x, y, w, t("profiles.noAppsYet"), hint(), p.muted) + 10.0;
    } else {
        let st = TextStyle::new(Font::Text, 13.0);
        let mut cx = x;
        let mut remove = None;
        for (i, a) in mine.iter().enumerate() {
            let cw = (ui.measure(a, st) + 12.0 + 26.0).min(w);
            if cx > x && cx + cw > x + w {
                cx = x;
                y += 28.0 + 6.0;
            }
            let cr = Rect::new(cx, y, cw, 28.0);
            let other = owner.get(&a.to_lowercase()).filter(|o| **o != name);
            ui.fill(cr, 14.0, p.button);
            ui.outline(cr, 14.0, 1.0, if other.is_some() { p.warn } else { p.line });
            ui.text(
                Rect::new(cr.x + 12.0, cr.y, cw - 38.0, cr.h),
                a,
                st.trimmed(),
                p.text,
            );
            if let Some(o) = other {
                let cid = id(("app.chip", i));
                ui.interact(cid, Rect::new(cr.x, cr.y, cw - 26.0, cr.h), true);
                ui.tooltip(cid, cr, &tf("profiles.clash", &[("name", o)]));
            }
            let xr = Rect::new(cr.right() - 26.0, cr.y + 2.0, 24.0, 24.0);
            let xid = id(("app.remove", i));
            let resp = ui.interact(xid, xr, true);
            if resp.hovered {
                ui.cursor = CursorKind::Hand;
            }
            ui.glyph(
                xr,
                '\u{E711}',
                9.0,
                if resp.hovered { p.bad } else { p.muted },
            );
            ui.tooltip(xid, xr, t("profiles.removeApp"));
            if resp.clicked {
                remove = Some(a.clone());
            }
            cx += cw + 6.0;
        }
        y += 28.0 + 12.0;
        if let Some(a) = remove {
            app.remove_app(&a);
        }
    }

    // add: running programs or a program file (last item), refresh
    let mut offered: Vec<String> = app
        .running
        .iter()
        .filter(|a| !mine.iter().any(|m| m.eq_ignore_ascii_case(a)))
        .cloned()
        .collect();
    let running = offered.len();
    offered.push(t("profiles.browse").to_owned());
    let hint_text = if app.running_busy {
        "…"
    } else {
        t("profiles.addApp")
    };
    let sel_r = Rect::new(x, y, (w - 32.0 - 6.0).max(80.0), 32.0);
    if let Some(i) = ui.select_with_hint(id("app.running"), sel_r, &offered, None, true, hint_text)
    {
        if i < running {
            let a = offered[i].clone();
            app.add_app(&a);
        } else {
            app.file_req = Some(FileReq::Exe);
        }
    }
    let rr = Rect::new(sel_r.right() + 6.0, y, 32.0, 32.0);
    if ui.icon_button(
        id("app.refresh"),
        rr,
        '\u{E72C}',
        !app.running_busy,
        false,
        t("profiles.refresh"),
    ) {
        app.refresh_running();
    }
    y += 32.0;
    if let Some(e) = app.pick_error.clone() {
        y += 8.0 + ui.para(x, y + 8.0, w, &e, hint(), p.bad);
    }
    y
}

fn auto_card(app: &mut App, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
    let p = ui.pal;
    let mut y = heading(ui, x, y, w, t("profiles.auto"));
    let auto = app.auto();
    let (hit, h) = ui.check_wrapped(id("auto.on"), x, y, w, t("profiles.autoOn"), auto);
    if let Some(v) = hit {
        app.set_auto(v);
    }
    y += h + 8.0;
    y += ui.para(x, y, w, t("profiles.autoHint"), hint(), p.muted) + 12.0;

    let owner = owners(app);
    let fg = app.status.as_ref().and_then(|s| s.foreground_app.clone());
    if auto && let Some(f) = &fg {
        let target = owner
            .get(&f.to_lowercase())
            .cloned()
            .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
        let text = tf("profiles.now", &[("app", f), ("name", &target)]);
        let th = ui.para_height(w - 20.0, &text, small());
        let br = Rect::new(x, y, w, th + 14.0);
        ui.fill(br, 5.0, p.ok.fade(0.12));
        ui.para(x + 10.0, y + 7.0, w - 20.0, &text, small(), p.text);
        y = br.bottom() + 12.0;
    }

    // app → profile table
    let mappings: Vec<(String, String)> = app
        .profiles
        .iter()
        .flat_map(|pn| {
            app.apps_of
                .get(pn)
                .into_iter()
                .flatten()
                .map(move |a| (a.clone(), pn.clone()))
        })
        .collect();
    if mappings.is_empty() {
        return y + ui.para(x, y, w, t("profiles.noMappings"), hint(), p.muted);
    }
    let st = TextStyle::new(Font::Text, 13.0);
    let link_st = TextStyle::new(Font::Semibold, 13.0);
    let col = w * 0.55;
    let mut open = None;
    for (i, (a, pn)) in mappings.iter().enumerate() {
        ui.line((x, y + 0.5), (x + w, y + 0.5), 1.0, p.line);
        let hit = fg.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(a));
        let c = if hit { p.ok } else { p.text };
        ui.text(Rect::new(x + 2.0, y, col - 26.0, 30.0), a, st.trimmed(), c);
        ui.text(
            Rect::new(x + col - 24.0, y, 20.0, 30.0),
            "→",
            st.align(Align::Middle),
            p.muted,
        );
        let lw = ui.measure(pn, link_st).min(w - col);
        let lr = Rect::new(x + col, y + 4.0, lw + 2.0, 22.0);
        let lid = id(("map.link", i));
        let resp = ui.interact(lid, lr, true);
        if resp.hovered {
            ui.cursor = CursorKind::Hand;
        }
        let lc: Color = if resp.hovered { p.accent } else { c };
        ui.text(
            Rect::new(lr.x, y, lw + 2.0, 30.0),
            pn,
            link_st.trimmed(),
            lc,
        );
        // dotted underline as in 1.3
        let mut ux = lr.x;
        while ux < lr.x + lw {
            ui.line(
                (ux, y + 22.5),
                ((ux + 2.0).min(lr.x + lw), y + 22.5),
                1.0,
                lc.fade(0.7),
            );
            ux += 4.0;
        }
        if resp.clicked {
            open = Some(pn.clone());
        }
        y += 30.0;
    }
    if let Some(n) = open
        && app.name.as_deref() != Some(n.as_str())
    {
        app.open(&n, true);
    }
    y
}
