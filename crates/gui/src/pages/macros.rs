//! Macros (a card on the Profiles page): the list and the step editor.
//! Steps are recorded from the real keyboard (the window's key events while
//! recording) or added as mouse clicks; delays are editable. The macros are
//! written to the keyboard when the profile is saved; a key runs one through
//! a "macro" action on the Keys tab.

use std::time::Instant;

use foxtrot_core::packet::{
    KeyAction, MACRO_CAPACITY, MACRO_MIN_DELAY, MAX_MACROS, MacroEvent, MacroInput,
};
use foxtrot_core::profile::{Macro, Profile};

use super::settings::{PAD_Y, hint};
use crate::app::{App, Dialog, PromptThen, Tab, Then};
use crate::geom::Rect;
use crate::gfx::{Font, TextStyle};
use crate::hid;
use crate::i18n::{t, tf};
use crate::ui::{self, Btn, CursorKind, Ui, id};

/// Events the keyboard memory holds (vendor check: (macros + events) × 8).
const SLOTS: usize = MACRO_CAPACITY / 8;
const MAX_DELAY: u32 = 65_535;
const ROW_H: f32 = 36.0;

fn used(p: &Profile) -> usize {
    p.macros.len() + p.macros.iter().map(|m| m.steps.len()).sum::<usize>()
}

/// Index of the shown macro (kept inside the list).
fn shown(app: &App) -> Option<usize> {
    let n = app.draft.as_ref()?.macros.len();
    (n > 0).then(|| app.macro_sel.min(n - 1))
}

/// Adds a macro named `name` and shows it.
pub fn add(app: &mut App, name: String) {
    let Some(d) = app.draft.as_ref() else {
        return;
    };
    if d.macros.len() >= MAX_MACROS || used(d) >= SLOTS {
        return;
    }
    let at = d.macros.len();
    app.edit("", |p| {
        p.macros.push(Macro {
            name,
            steps: Vec::new(),
        });
    });
    app.macro_sel = at;
}

fn ask_new(app: &mut App) {
    let n = app.draft.as_ref().map_or(0, |d| d.macros.len());
    let name = tf("macros.newName", &[("n", &(n + 1).to_string())]);
    app.ask_macro_name(PromptThen::NewMacro, name);
}

/// Deletes macro `i`: keys that ran it go back to default and the indices
/// of later macros shift down (the keyboard numbers them by position).
pub fn delete(app: &mut App, i: usize) {
    app.recording = false;
    app.edit("", |p| {
        if i >= p.macros.len() {
            return;
        }
        p.macros.remove(i);
        for layer in [&mut p.keys.base, &mut p.keys.fn_layer] {
            layer.retain(
                |_, a| !matches!(a, KeyAction::Macro { index, .. } if usize::from(*index) == i),
            );
            for a in layer.values_mut() {
                if let KeyAction::Macro { index, .. } = a
                    && usize::from(*index) > i
                {
                    *index -= 1;
                }
            }
        }
    });
}

fn steps(app: &mut App, i: usize, key: &'static str, f: impl FnOnce(&mut Vec<MacroEvent>)) {
    app.edit(key, |p| {
        if let Some(m) = p.macros.get_mut(i) {
            f(&mut m.steps);
        }
    });
}

/// Records the window's key events into the shown macro; runs before the
/// shortcuts so Ctrl+S etc. are recorded too.
pub fn record(app: &mut App, ui: &mut Ui) {
    if !app.recording {
        return;
    }
    let Some(i) = shown(app) else {
        app.recording = false;
        return;
    };
    let keys = std::mem::take(&mut ui.inp.keys);
    ui.inp.chars.clear();
    for k in keys {
        if k.repeat {
            continue;
        }
        let Some(code) = hid::usage_of_scan(k.scan, k.ext) else {
            continue;
        };
        if app.draft.as_ref().is_none_or(|d| used(d) >= SLOTS) {
            app.recording = false;
            break;
        }
        let now = Instant::now();
        let gap = app.rec_last.map_or(u32::from(MACRO_MIN_DELAY), |at| {
            (now - at).as_millis() as u32
        });
        app.rec_last = Some(now);
        let gap = gap.clamp(u32::from(MACRO_MIN_DELAY), MAX_DELAY) as u16;
        // the delay belongs to the previous step (wait after it)
        steps(app, i, "record", |s| {
            if let Some(prev) = s.last_mut() {
                prev.delay = gap;
            }
            s.push(MacroEvent {
                kind: MacroInput::Key,
                code,
                down: !k.up,
                delay: MACRO_MIN_DELAY,
            });
        });
    }
    ui.repaint = true;
}

/// The macros card on the Profiles page: header with "+ New" and the
/// keyboard memory, then the list (left) and the shown macro (right).
pub fn card(app: &mut App, ui: &mut Ui, x: f32, y: f32, w: f32, bottom: f32) -> f32 {
    let p = ui.pal;
    let Some(d) = app.draft.clone() else {
        return y;
    };
    let total = used(&d);
    let label = format!("+ {}", t("macros.add"));
    let bw = ui.button_w(&label, true);
    let can_add = d.macros.len() < MAX_MACROS && total < SLOTS;
    if ui.button(
        id("macro.add"),
        Rect::new(x + w - bw, y - 6.0, bw, 28.0),
        &label,
        Btn::Primary,
        can_add,
    ) {
        ask_new(app);
    }
    ui.heading(Rect::new(x, y, w - bw - 8.0, 16.0), t("macros.title"));
    let mut y = y + 16.0 + 12.0;

    // keyboard memory
    let text = format!(
        "{}: {}",
        t("macros.capTitle"),
        tf(
            "macros.capacity",
            &[("used", &total.to_string()), ("max", &SLOTS.to_string())],
        )
    );
    let st = TextStyle::new(Font::Text, 12.0);
    let tw = ui.measure(&text, st);
    let tr = Rect::new(x + w - tw, y, tw + 1.0, 20.0);
    ui.text(tr, &text, st, p.muted);
    let cid = id("macro.capacity");
    ui.interact(cid, tr, true);
    ui.tooltip(
        cid,
        tr,
        &tf("macros.capacityNote", &[("max", &SLOTS.to_string())]),
    );
    let bar = Rect::new(x, y + 7.0, (w - tw - 12.0).max(20.0), 6.0);
    let c = if total >= SLOTS { p.bad } else { p.accent };
    ui.progress(bar, total as f32 / SLOTS as f32, c);
    y += 20.0 + 6.0;
    y += ui.para(x, y, w, t("macros.hint"), hint(), p.muted) + 14.0;

    if d.macros.is_empty() {
        return y + ui.para(x, y, w, t("macros.empty"), ui::body(), p.muted);
    }
    // list | editor
    let lw = (w * 0.3).clamp(140.0, 220.0);
    let list_end = list(app, ui, x, y, lw);
    let sx = x + lw + 12.0;
    let ex = sx + 13.0;
    let edit_end = editor(app, ui, ex, y, x + w - ex);
    let end = list_end.max(edit_end);
    ui.line(
        (sx + 0.5, y),
        (sx + 0.5, end.max(bottom - PAD_Y)),
        1.0,
        p.line,
    );
    end
}

fn list(app: &mut App, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
    let p = ui.pal;
    let Some(d) = app.draft.clone() else {
        return y;
    };
    let sel = shown(app);
    for (i, m) in d.macros.iter().enumerate() {
        let rr = Rect::new(x, y, w, ROW_H);
        let resp = ui.interact(id(("macro.row", i)), rr, true);
        let on = sel == Some(i);
        if on {
            ui.fill(rr, 6.0, p.accent.fade(0.14));
            ui.outline(rr, 6.0, 1.0, p.accent);
        } else if resp.hovered {
            ui.fill(rr, 6.0, p.button_hover);
        }
        if resp.hovered {
            ui.cursor = CursorKind::Hand;
        }
        let count = m.steps.len().to_string();
        let st = TextStyle::new(Font::Text, 13.0);
        let cw = ui.measure(&count, st);
        ui.text(
            Rect::new(rr.x + 11.0, rr.y, rr.w - 30.0 - cw, rr.h),
            &m.name,
            TextStyle::new(Font::Semibold, 14.0).trimmed(),
            p.text,
        );
        ui.text(
            Rect::new(rr.right() - 11.0 - cw, rr.y, cw + 1.0, rr.h),
            &count,
            st,
            p.muted,
        );
        if resp.clicked {
            app.recording = false;
            app.macro_sel = i;
        }
        y += ROW_H + 4.0;
    }
    y - 4.0
}

fn step_name(s: &MacroEvent) -> String {
    match s.kind {
        MacroInput::Key => hid::usage_name(s.code),
        MacroInput::Mouse => t(match s.code {
            1 => "mouse.left",
            2 => "mouse.right",
            4 => "mouse.middle",
            _ => "keys.mouse",
        })
        .to_owned(),
    }
}

fn editor(app: &mut App, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
    let p = ui.pal;
    let Some(d) = app.draft.clone() else {
        return y;
    };
    let Some(i) = shown(app) else {
        return y;
    };
    let m = &d.macros[i];
    let total = used(&d);
    let full = total >= SLOTS;

    // head: name, rename, delete; assign on the right
    let asg = t("macros.assign");
    let aw = ui.button_w(asg, false);
    if ui.button(
        id("macro.assign"),
        Rect::new(x + w - aw, y - 4.0, aw, 30.0),
        asg,
        Btn::Normal,
        true,
    ) {
        app.recording = false;
        app.assign_macro = Some(i);
        app.key_pick = None;
        app.tab = Tab::Keys;
    }
    let name_st = TextStyle::new(Font::Semibold, 17.0);
    let room = (w - aw - 10.0 - 2.0 * 34.0).max(0.0);
    let nw = ui.measure(&m.name, name_st).min(room);
    ui.text(
        Rect::new(x, y - 4.0, nw + 1.0, 30.0),
        &m.name,
        name_st.trimmed(),
        p.text,
    );
    let ir = Rect::new(x + nw + 8.0, y - 3.0, 28.0, 28.0);
    if ui.icon_button(
        id("macro.rename"),
        ir,
        '\u{E8AC}',
        true,
        false,
        t("macros.rename"),
    ) {
        app.ask_macro_name(PromptThen::RenameMacro(i), m.name.clone());
    }
    if ui.icon_button(
        id("macro.delete"),
        ir.offset(32.0, 0.0),
        '\u{E74D}',
        true,
        false,
        t("macros.delete"),
    ) {
        app.recording = false;
        app.dialog = Some(Dialog::Confirm {
            title: t("macros.delete").to_owned(),
            message: tf("macros.confirmDelete", &[("name", &m.name)]),
            danger: true,
            then: Then::DeleteMacro(i),
        });
    }
    let mut y = y + 26.0 + 14.0;

    // tools
    let mut tx = x;
    if app.recording {
        let stop = format!("■ {}", t("macros.stop"));
        let sw = ui.button_w(&stop, true);
        if ui.button(
            id("macro.stop"),
            Rect::new(tx, y, sw, 32.0),
            &stop,
            Btn::DangerFill,
            true,
        ) {
            app.recording = false;
        }
        tx += sw + 10.0;
        ui.text(
            Rect::new(tx, y, (x + w - tx).max(0.0), 32.0),
            t("macros.recording"),
            hint().trimmed(),
            p.muted,
        );
    } else {
        let rec = format!("● {}", t("macros.record"));
        let rw = ui.button_w(&rec, true);
        if ui.button(
            id("macro.record"),
            Rect::new(tx, y, rw, 32.0),
            &rec,
            Btn::Primary,
            !full,
        ) {
            app.recording = true;
            app.rec_last = None;
        }
        tx += rw + 6.0;
        let room = total + 2 <= SLOTS;
        for (code, key) in [(1u8, "mouse.left"), (2, "mouse.right"), (4, "mouse.middle")] {
            let label = format!("+ {}", t(key));
            let bw = ui.button_w(&label, false);
            if tx > x && tx + bw > x + w {
                tx = x;
                y += 38.0;
            }
            if ui.button(
                id(("macro.click", code)),
                Rect::new(tx, y, bw, 32.0),
                &label,
                Btn::Normal,
                room,
            ) {
                steps(app, i, "", |s| {
                    for down in [true, false] {
                        s.push(MacroEvent {
                            kind: MacroInput::Mouse,
                            code,
                            down,
                            delay: 50,
                        });
                    }
                });
            }
            tx += bw + 6.0;
        }
        let clear = t("macros.clear");
        let cw = ui.button_w(clear, false);
        if tx > x && tx + cw > x + w {
            tx = x;
            y += 38.0;
        }
        if ui.button(
            id("macro.clear"),
            Rect::new(tx, y, cw, 32.0),
            clear,
            Btn::Ghost,
            !m.steps.is_empty(),
        ) {
            steps(app, i, "", Vec::clear);
        }
    }
    y += 32.0 + 14.0;

    if m.steps.is_empty() {
        return y + ui.para(x, y, w, t("macros.noSteps"), hint(), p.muted);
    }
    // steps table: #, action, delay, delete
    let c_num = 40.0;
    let c_del = 34.0;
    let c_delay = 150.0f32.min(w * 0.4);
    let c_act = w - c_num - c_del - c_delay;
    let head = TextStyle::new(Font::Text, 12.5);
    ui.text(Rect::new(x + 6.0, y, c_num, 22.0), "#", head, p.muted);
    ui.text(
        Rect::new(x + c_num, y, c_act, 22.0),
        t("macros.action"),
        head.trimmed(),
        p.muted,
    );
    ui.text(
        Rect::new(x + c_num + c_act, y, c_delay, 22.0),
        t("macros.delay"),
        head.trimmed(),
        p.muted,
    );
    y += 24.0;
    let mut remove = None;
    let mut set_delay = None;
    for (j, s) in m.steps.iter().enumerate() {
        ui.line((x, y + 0.5), (x + w, y + 0.5), 1.0, p.line);
        let ry = y + 3.0;
        ui.text(
            Rect::new(x + 6.0, ry, c_num - 6.0, 30.0),
            &(j + 1).to_string(),
            TextStyle::new(Font::Text, 13.0),
            p.muted,
        );
        let (arrow, ac) = if s.down {
            ("↓", p.accent)
        } else {
            ("↑", p.muted)
        };
        ui.text(Rect::new(x + c_num, ry, 16.0, 30.0), arrow, ui::body(), ac);
        ui.text(
            Rect::new(x + c_num + 18.0, ry, c_act - 22.0, 30.0),
            &step_name(s),
            ui::body().trimmed(),
            p.text,
        );
        let fr = Rect::new(x + c_num + c_act, ry, (c_delay - 34.0).max(60.0), 30.0);
        if let Some(v) = ui.num_field(
            id(("macro.delay", j)),
            fr,
            u32::from(s.delay),
            u32::from(MACRO_MIN_DELAY),
            MAX_DELAY,
            !app.recording,
        ) {
            set_delay = Some((j, v as u16));
        }
        ui.text(
            Rect::new(fr.right() + 6.0, ry, 26.0, 30.0),
            "ms",
            TextStyle::new(Font::Text, 12.5),
            p.muted,
        );
        let xr = Rect::new(x + w - c_del + 4.0, ry + 1.0, 28.0, 28.0);
        if ui.icon_button(
            id(("macro.step.del", j)),
            xr,
            '\u{E711}',
            !app.recording,
            false,
            t("macros.deleteStep"),
        ) {
            remove = Some(j);
        }
        y += 36.0;
    }
    if let Some((j, v)) = set_delay {
        steps(app, i, "delay", |s| {
            if let Some(e) = s.get_mut(j) {
                e.delay = v;
            }
        });
    }
    if let Some(j) = remove {
        steps(app, i, "", |s| {
            if j < s.len() {
                s.remove(j);
            }
        });
    }
    y
}
