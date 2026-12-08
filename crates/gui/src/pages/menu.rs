//! Profile picker in the top bar (1.3's ProfileMenu): the list of profiles
//! (pick = open and activate) and a way to the Profiles tab.

use crate::app::{App, Tab};
use crate::geom::Rect;
use crate::gfx::{Cmd, Font, Paint, TextStyle};
use crate::i18n::t;
use crate::ui::{self, CursorKind, Ui, id};

const ROW: f32 = 34.0;

pub fn profile_menu(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.pal;
    let mid = id("profile.menu");
    let resp = ui.interact(mid, r, !app.profiles.is_empty());
    let open = ui.popup_open(mid);
    if resp.hovered {
        ui.cursor = CursorKind::Hand;
    }
    ui.fill(r, 6.0, p.field);
    let line = if open {
        p.accent
    } else if resp.hovered {
        p.button_line_hover
    } else {
        p.line
    };
    ui.outline(r, 6.0, 1.0, line);

    // PROFILES  name ●  ⌄
    let label = t("profiles.title").to_uppercase();
    let lst = TextStyle::new(Font::Bold, 10.5);
    let lw = ui.measure(&label, lst);
    ui.text(
        Rect::new(r.x + 11.0, r.y, lw + 1.0, r.h),
        &label,
        lst,
        p.muted,
    );
    let active = app.status.as_ref().and_then(|s| s.active_profile.clone());
    let name = app.name.clone().unwrap_or_else(|| "—".to_owned());
    let nst = TextStyle::new(Font::Semibold, 14.0);
    let nx = r.x + 11.0 + lw + 9.0;
    let dot = app.name.is_some() && app.name == active;
    let room = r.right() - 28.0 - nx - if dot { 14.0 } else { 0.0 };
    let nw = ui.measure(&name, nst).min(room.max(0.0));
    ui.text(
        Rect::new(nx, r.y, nw + 1.0, r.h),
        &name,
        nst.trimmed(),
        p.text,
    );
    if dot {
        let c = (nx + nw + 9.0, r.cy());
        ui.push(Cmd::Glow {
            items: vec![(Rect::new(c.0 - 3.5, c.1 - 3.5, 7.0, 7.0), 3.5, p.ok)],
            sigma: 2.5,
        });
        ui.push(Cmd::Circle {
            c,
            r: 3.5,
            fill: Some(Paint::Solid(p.ok)),
            stroke: None,
        });
        ui.tooltip(mid, r, t("profiles.active"));
    }
    ui.glyph(
        Rect::new(r.right() - 24.0, r.y, 16.0, r.h),
        '\u{E70D}',
        10.0,
        p.muted,
    );
    if resp.clicked {
        if open {
            ui.close_popup();
        } else {
            ui.open_popup(mid);
        }
    }
    if !ui.popup_open(mid) {
        return;
    }

    // the menu
    let names = app.profiles.clone();
    let list_h = (ROW * names.len() as f32).min(ROW * 8.0);
    let w = 322.0f32.min(ui.view.w - 16.0);
    let h = 8.0 + list_h + 9.0 + ROW + 8.0;
    let menu = Rect::new(r.x, r.bottom() + 5.0, w, h);
    let mut pick = None;
    let mut manage = false;
    ui.in_popup(menu, r, |ui| {
        ui.fill(menu.offset(0.0, 4.0), 9.0, p.shadow.fade(0.55));
        ui.fill(menu, 8.0, p.panel.with_alpha(0xFF));
        ui.outline(menu, 8.0, 1.0, p.line);
        let area = Rect::new(menu.x + 7.0, menu.y + 8.0, menu.w - 14.0, list_h);
        let sid = id("profile.menu.list");
        let off = ui.begin_scroll(sid, area);
        let mut y = area.y + off;
        for (i, n) in names.iter().enumerate() {
            let rr = Rect::new(area.x, y, area.w, ROW);
            let resp = ui.interact(id(("profile.menu.item", i)), rr, true);
            let on = app.name.as_deref() == Some(n.as_str());
            if on {
                ui.fill(rr, 5.0, p.accent.fade(0.16));
            } else if resp.hovered {
                ui.fill(rr, 5.0, p.button_hover);
            }
            if resp.hovered {
                ui.cursor = CursorKind::Hand;
            }
            let pw = ui.measure(n, nst).min(rr.w * 0.6);
            ui.text(
                Rect::new(rr.x + 9.0, rr.y, pw + 1.0, rr.h),
                n,
                nst.trimmed(),
                p.text,
            );
            let mut right = rr.right() - 9.0;
            if active.as_deref() == Some(n.as_str()) {
                let tag = t("profiles.active");
                let st = TextStyle::new(Font::Text, 11.5);
                let tw = ui.measure(tag, st);
                ui.text(Rect::new(right - tw, rr.y, tw + 1.0, rr.h), tag, st, p.ok);
                right -= tw + 9.0;
            }
            if let Some(apps) = app.apps_of.get(n).filter(|a| !a.is_empty()) {
                let ax = rr.x + 9.0 + pw + 9.0;
                ui.text(
                    Rect::new(ax, rr.y, (right - ax).max(0.0), rr.h),
                    &apps.join(", "),
                    TextStyle::new(Font::Text, 12.0).trimmed(),
                    p.muted,
                );
            }
            if resp.clicked {
                pick = Some(n.clone());
            }
            y += ROW;
        }
        ui.end_scroll(sid, area, y);
        let sy = area.bottom() + 4.5;
        ui.line((menu.x + 7.0, sy), (menu.right() - 7.0, sy), 1.0, p.line);
        let mr = Rect::new(area.x, sy + 4.5, area.w, ROW);
        let resp = ui.interact(id("profile.menu.manage"), mr, true);
        if resp.hovered {
            ui.cursor = CursorKind::Hand;
            ui.fill(mr, 5.0, p.button_hover);
        }
        ui.text(
            mr.inset_xy(9.0, 0.0),
            t("profiles.manage"),
            ui::body().trimmed(),
            p.muted,
        );
        manage = resp.clicked;
    });
    if pick.is_some() || manage || ui.inp.take_key(0x1B) {
        ui.close_popup();
    }
    if let Some(n) = pick
        && app.name.as_deref() != Some(n.as_str())
    {
        app.open(&n, true);
    }
    if manage {
        app.tab = Tab::Profiles;
    }
}
