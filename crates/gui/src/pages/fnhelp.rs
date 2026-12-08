//! The keyboard's built-in Fn shortcuts in columns under the keyboard
//! (Lighting and Keys tabs). On the Keys tab a row opens that key on the Fn
//! layer; shortcuts replaced in the profile are crossed out.

use crate::app::App;
use crate::data::{FN_BUILTIN, FN_RESERVED, cap_name};
use crate::geom::Rect;
use crate::gfx::{Font, TextStyle};
use crate::i18n::t;
use crate::pages::keys::Layer;
use crate::ui::{CursorKind, Ui, id};

const ROW: f32 = 21.0;
const COL_MIN: f32 = 230.0;

fn columns(w: f32) -> usize {
    ((w / COL_MIN) as usize).clamp(2, 4)
}

/// Height the help needs in width `w` (the note is shown on Keys only).
pub fn height(w: f32, keys_tab: bool) -> f32 {
    let rows = FN_BUILTIN.len().div_ceil(columns(w));
    let note = if keys_tab { 6.0 + 16.0 } else { 0.0 };
    16.0 + 8.0 + rows as f32 * ROW + note
}

/// Draws the help into `r`; `keys_tab` makes the rows clickable.
pub fn draw(app: &mut App, ui: &mut Ui, r: Rect, keys_tab: bool) {
    let p = ui.pal;
    ui.heading(Rect::new(r.x, r.y, r.w, 16.0), t("shortcuts.title"));
    let cols = columns(r.w);
    let rows = FN_BUILTIN.len().div_ceil(cols);
    let gap = 18.0;
    let cw = (r.w - gap * (cols - 1) as f32) / cols as f32;
    let y0 = r.y + 16.0 + 8.0;
    let key_st = TextStyle::new(Font::Semibold, 12.5);
    let txt_st = TextStyle::new(Font::Text, 12.5);
    let key_w = FN_BUILTIN
        .iter()
        .map(|(k, _, _)| ui.measure(&format!("Fn + {}", cap_name(k)), key_st))
        .fold(0.0, f32::max)
        + 10.0;
    let changed = |k: &str| {
        app.draft
            .as_ref()
            .is_some_and(|d| d.keys.fn_layer.contains_key(k))
    };
    let mut open = None;
    for (i, (k, label, hold)) in FN_BUILTIN.iter().enumerate() {
        let (c, row) = (i / rows, i % rows);
        let rr = Rect::new(r.x + c as f32 * (cw + gap), y0 + row as f32 * ROW, cw, ROW);
        let mut text = t(label).to_owned();
        if *hold {
            text.push_str(&format!(" ({})", t("fnb.hold")));
        }
        let crossed = changed(k);
        let clickable = keys_tab && *k != FN_RESERVED;
        let mut hot = false;
        if clickable {
            let resp = ui.interact(id(("fnhelp", i)), rr, true);
            hot = resp.hovered;
            if hot {
                ui.cursor = CursorKind::Hand;
                ui.fill(rr.inset_xy(-4.0, 0.0), 4.0, p.button_hover);
            }
            if resp.clicked {
                open = Some(*k);
            }
        }
        let on = keys_tab
            && app.key_layer == Layer::Fn
            && app.key_pick.is_some()
            && app
                .key_pick
                .and_then(|ki| app.board.as_ref()?.caps.get(ki))
                .is_some_and(|cap| cap.name == *k);
        let key_c = if on || hot { p.accent } else { p.muted };
        ui.text(
            Rect::new(rr.x, rr.y, key_w, rr.h),
            &format!("Fn + {}", cap_name(k)),
            key_st.trimmed(),
            key_c,
        );
        let tc = if crossed { p.muted } else { p.text };
        let tr = Rect::new(rr.x + key_w, rr.y, cw - key_w, rr.h);
        ui.text(tr, &text, txt_st.trimmed(), tc);
        if crossed {
            let tw = ui.measure(&text, txt_st).min(tr.w);
            ui.line((tr.x, tr.cy()), (tr.x + tw, tr.cy()), 1.0, p.muted);
        }
    }
    if keys_tab {
        ui.text(
            Rect::new(r.x, y0 + rows as f32 * ROW + 6.0, r.w, 16.0),
            t("shortcuts.noteKeys"),
            TextStyle::new(Font::Text, 12.0).trimmed(),
            p.muted,
        );
    }
    if let Some(k) = open {
        app.key_layer = Layer::Fn;
        app.capturing = false;
        app.key_pick = app.board.as_ref().and_then(|b| b.index(k));
    }
}
