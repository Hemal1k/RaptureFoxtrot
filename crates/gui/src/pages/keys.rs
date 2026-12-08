//! Keys tab (1.3's KeysPanel): what the picked key does on the base or Fn
//! layer, the list of changed keys, and the profile's keyboard settings
//! (locks, Fn switch, key response). Written to the keyboard on save.

use std::collections::BTreeSet;

use foxtrot_core::packet::{KeyAction, Settings as System, macro_mode};
use foxtrot_core::profile::Profile;

use crate::app::{App, Tab};
use crate::data::{FN_RESERVED, fn_builtin};
use crate::geom::Rect;
use crate::gfx::{Font, TextStyle};
use crate::hid;
use crate::i18n::{t, tf};
use crate::keyboard::{self, KbView};
use crate::pages::lighting::{PANEL_W, draw_stage};
use crate::theme::Color;
use crate::ui::{self, Btn, CursorKind, Ui, id};

const REMAPPED: Color = Color::rgb(0xFF7A00);
const PAD_X: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Layer {
    #[default]
    Base,
    Fn,
}

/// Windows shortcuts offered as plain keyboard actions: mods, usage, text.
const SHORTCUTS: [(u8, u8, &str); 5] = [
    (0x08, 0x07, "win.desktop"),
    (0x08, 0x08, "win.explorer"),
    (0x08, 0x0F, "win.lock"),
    (0x04, 0x3D, "win.close"),
    (0x04, 0x2B, "win.switch"),
];
/// Mouse actions (`01 kind value`), docs/protocol.md §6.
const MOUSE: [(u8, u8, &str); 7] = [
    (1, 1, "mouse.left"),
    (1, 2, "mouse.right"),
    (1, 4, "mouse.middle"),
    (1, 8, "mouse.back"),
    (1, 16, "mouse.forward"),
    (3, 1, "mouse.wheelUp"),
    (3, 0xFF, "mouse.wheelDown"),
];
/// Consumer (media) usages the vendor tool writes.
const MEDIA: [(u16, &str); 7] = [
    (0xCD, "media.play"),
    (0xB7, "media.stop"),
    (0xB6, "media.prev"),
    (0xB5, "media.next"),
    (0xE9, "media.volUp"),
    (0xEA, "media.volDown"),
    (0xE2, "media.mute"),
];
const MODS: [(u8, &str); 4] = [
    (0x01, "Ctrl"),
    (0x02, "Shift"),
    (0x04, "Alt"),
    (0x08, "Win"),
];

pub fn combo_name(mods: u8, usage: u8) -> String {
    let mut parts: Vec<String> = MODS
        .iter()
        .filter(|(b, _)| mods & b != 0)
        .map(|(_, n)| (*n).to_owned())
        .collect();
    if usage != 0 {
        parts.push(hid::usage_name(usage));
    }
    if parts.is_empty() {
        "—".to_owned()
    } else {
        parts.join("+")
    }
}

pub fn action_name(a: &KeyAction, p: &Profile) -> String {
    match a {
        KeyAction::Default => t("keys.default").to_owned(),
        KeyAction::Disabled => t("keys.disabled").to_owned(),
        KeyAction::Keyboard { mods, usage } => combo_name(*mods, *usage),
        KeyAction::Mouse { kind, value } => t(MOUSE
            .iter()
            .find(|m| m.0 == *kind && m.1 == *value)
            .map_or("keys.mouse", |m| m.2))
        .to_owned(),
        KeyAction::Consumer { usage } => t(MEDIA
            .iter()
            .find(|m| m.0 == *usage)
            .map_or("keys.media", |m| m.1))
        .to_owned(),
        KeyAction::Macro { index, .. } => format!("{}: {}", t("keys.macro"), macro_name(p, *index)),
        KeyAction::Extra { func } => format!("extra {func}"),
        KeyAction::Combo { .. } => "combo".to_owned(),
    }
}

fn macro_name(p: &Profile, i: u8) -> String {
    p.macros
        .get(usize::from(i))
        .map_or_else(|| format!("#{}", u16::from(i) + 1), |m| m.name.clone())
}

fn layer_map(p: &Profile, l: Layer) -> &std::collections::BTreeMap<String, KeyAction> {
    match l {
        Layer::Base => &p.keys.base,
        Layer::Fn => &p.keys.fn_layer,
    }
}

/// Sets (or with Default removes) the action of `key` on `layer`.
fn set_action(app: &mut App, layer: Layer, key: &str, a: KeyAction) {
    let own = app
        .board
        .as_ref()
        .and_then(|b| b.index(key).map(|i| b.caps[i].code));
    // the key's own action on the base layer is no change
    let a = if layer == Layer::Base
        && own.is_some_and(|c| a == KeyAction::Keyboard { mods: 0, usage: c })
    {
        KeyAction::Default
    } else {
        a
    };
    let key = key.to_owned();
    app.edit("", move |p| {
        let m = match layer {
            Layer::Base => &mut p.keys.base,
            Layer::Fn => &mut p.keys.fn_layer,
        };
        if a == KeyAction::Default {
            m.remove(&key);
        } else {
            m.insert(key, a);
        }
    });
}

fn set_system(app: &mut App, f: impl FnOnce(&mut System)) {
    app.edit("", |p| f(&mut p.system));
}

/// The key picked on the board, by name.
fn picked_name(app: &App) -> Option<String> {
    let i = app.key_pick?;
    app.board.as_ref()?.caps.get(i).map(|c| c.name.clone())
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let (panel, stage) = r.split_right(PANEL_W, 0.0);
    draw_stage(app, ui, stage, false);
    draw_panel(app, ui, panel);
}

/// The board on the Keys tab: click picks one key; dots mark changed keys.
pub fn draw_board(app: &mut App, ui: &mut Ui, area: Rect, colours: &[Color]) {
    let selected: BTreeSet<usize> = app.key_pick.into_iter().collect();
    let marks: Vec<Option<Color>> = match (app.board.as_ref(), app.draft.as_ref()) {
        (Some(b), Some(d)) => {
            let m = layer_map(d, app.key_layer);
            b.caps
                .iter()
                .map(|c| m.contains_key(&c.name).then_some(REMAPPED))
                .collect()
        }
        _ => Vec::new(),
    };
    let (Some(board), kb) = (app.board.as_ref(), &mut app.kb) else {
        return;
    };
    let out = keyboard::draw(
        ui,
        board,
        kb,
        area,
        KbView {
            colours,
            selected: &selected,
            marks: Some(&marks),
            interactive: true,
            zone: None,
        },
    );
    if let Some(s) = out.selection {
        // the newly clicked key (a click on the picked key keeps it)
        app.key_pick = s
            .iter()
            .copied()
            .find(|i| Some(*i) != app.key_pick)
            .or_else(|| s.iter().next().copied());
        app.capturing = false;
        assign_picked(app);
    }
}

/// "Assign to a key" from the Macros tab: the next picked key gets it.
fn assign_picked(app: &mut App) {
    let (Some(index), Some(k)) = (app.assign_macro, picked_name(app)) else {
        return;
    };
    if k == "Fn" || (app.key_layer == Layer::Fn && k == FN_RESERVED) {
        return;
    }
    app.assign_macro = None;
    let layer = app.key_layer;
    set_action(
        app,
        layer,
        &k,
        KeyAction::Macro {
            index: index as u8,
            mode: macro_mode::ONCE,
            repeat: 0,
        },
    );
}

/// "Press a key" capture for keyboard actions; runs before shortcuts.
pub fn capture(app: &mut App, ui: &mut Ui) {
    if !app.capturing || app.tab != Tab::Keys {
        app.capturing = false;
        return;
    }
    let keys = std::mem::take(&mut ui.inp.keys);
    ui.inp.chars.clear();
    let Some(name) = picked_name(app) else {
        app.capturing = false;
        return;
    };
    let layer = app.key_layer;
    let current = app
        .draft
        .as_ref()
        .and_then(|d| layer_map(d, layer).get(&name).copied());
    for k in keys {
        if k.up || k.repeat {
            continue;
        }
        if k.vk == 0x1B && !ui.inp.ctrl && !ui.inp.shift && !ui.inp.alt {
            app.capturing = false;
            break;
        }
        let Some(usage) = hid::usage_of_scan(k.scan, k.ext) else {
            continue;
        };
        if usage >= 0xE0 {
            // wait for the main key; modifiers are check boxes too
            continue;
        }
        let held = u8::from(ui.inp.ctrl)
            | (u8::from(ui.inp.shift) << 1)
            | (u8::from(ui.inp.alt) << 2)
            | (u8::from(ui.inp.win) << 3);
        let mods = if held != 0 {
            held
        } else if let Some(KeyAction::Keyboard { mods, .. }) = current {
            mods
        } else {
            0
        };
        set_action(app, layer, &name, KeyAction::Keyboard { mods, usage });
        app.capturing = false;
        break;
    }
    ui.repaint = true;
}

fn heading(ui: &mut Ui, x: f32, y: f32, w: f32, s: &str) -> f32 {
    let p = ui.pal;
    ui.text(
        Rect::new(x, y, w, 16.0),
        &s.to_uppercase(),
        TextStyle::new(Font::Bold, 12.0).trimmed(),
        p.muted,
    );
    y + 16.0 + 7.0
}

fn hint(ui: &mut Ui, x: f32, y: f32, w: f32, s: &str) -> f32 {
    let p = ui.pal;
    y + ui.para(x, y, w, s, TextStyle::new(Font::Text, 12.0), p.muted)
}

/// Label on the left, a drop-down on the right; the index picked.
fn field(
    ui: &mut Ui,
    fid: u64,
    x: f32,
    y: f32,
    w: f32,
    label: &str,
    items: &[String],
    sel: Option<usize>,
) -> Option<usize> {
    let p = ui.pal;
    ui.text(
        Rect::new(x, y, 96.0, 32.0),
        label,
        ui::body().trimmed(),
        p.muted,
    );
    ui.select(
        id(fid),
        Rect::new(x + 104.0, y, w - 104.0, 32.0),
        items,
        sel,
        true,
    )
}

/// A list row button (built-ins, changed keys): bold name, then text.
fn row_button(
    ui: &mut Ui,
    rid: u64,
    r: Rect,
    bold: &str,
    text: &str,
    on: bool,
    color: Color,
) -> bool {
    let p = ui.pal;
    let resp = ui.interact(id(rid), r, true);
    if resp.hovered {
        ui.cursor = CursorKind::Hand;
        ui.fill(r, 4.0, p.button_hover);
    }
    if on {
        ui.fill(r, 4.0, p.accent.fade(0.16));
        ui.outline(r, 4.0, 1.0, p.accent);
    }
    let st = TextStyle::new(Font::Semibold, 13.0);
    let bw = ui.measure(bold, st);
    ui.text(Rect::new(r.x + 8.0, r.y, bw + 1.0, r.h), bold, st, color);
    ui.text(
        Rect::new(r.x + 8.0 + bw + 6.0, r.y, (r.w - bw - 22.0).max(0.0), r.h),
        text,
        TextStyle::new(Font::Text, 13.0).trimmed(),
        color,
    );
    resp.clicked
}

fn draw_panel(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.pal;
    ui.fill(r, 0.0, p.panel);
    ui.line((r.x + 0.5, r.y), (r.x + 0.5, r.bottom()), 1.0, p.line);
    let Some(draft) = app.draft.clone() else {
        return;
    };
    let sid = id("keys.panel");
    let off = ui.begin_scroll(sid, r);
    let x = r.x + PAD_X;
    let w = r.w - 2.0 * PAD_X;
    let mut y = r.y + 13.0 + off;

    // assign-macro banner
    if let Some(index) = app.assign_macro {
        let name = draft
            .macros
            .get(index)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let text = tf("keys.assigning", &[("name", &name)]);
        let tw = w - 100.0;
        let th = ui.para_height(tw, &text, ui::body());
        let br = Rect::new(x, y, w, th.max(28.0) + 14.0);
        ui.fill(br, 6.0, p.accent.fade(0.14));
        ui.outline(br, 6.0, 1.0, p.accent);
        ui.para(x + 10.0, y + 7.0, tw, &text, ui::body(), p.text);
        let cl = t("dialog.cancel");
        let cw = ui.button_w(cl, false);
        if ui.button(
            id("assign.cancel"),
            Rect::new(br.right() - cw - 8.0, br.cy() - 14.0, cw, 28.0),
            cl,
            Btn::Ghost,
            true,
        ) {
            app.assign_macro = None;
        }
        y = br.bottom() + 10.0;
    }

    // layers + legend
    let layers = [t("keys.layerBase"), t("keys.layerFn")];
    let sel = usize::from(app.key_layer == Layer::Fn);
    if let Some(i) = ui.seg(
        id("layers"),
        Rect::new(x, y, w, 32.0),
        &layers,
        Some(sel),
        true,
    ) {
        app.key_layer = if i == 0 { Layer::Base } else { Layer::Fn };
        app.capturing = false;
    }
    y += 32.0 + 8.0;
    // legend only when this layer has changed keys
    if !layer_map(&draft, app.key_layer).is_empty() {
        let small = TextStyle::new(Font::Text, 11.5);
        ui.push(crate::gfx::Cmd::Circle {
            c: (x + 4.0, y + 8.0),
            r: 4.0,
            fill: Some(crate::gfx::Paint::Solid(REMAPPED)),
            stroke: Some(crate::gfx::Stroke::new(1.0, Color::BLACK)),
        });
        let label = t("keys.legendChanged");
        ui.text(
            Rect::new(x + 12.0, y, w - 12.0, 16.0),
            label,
            small.trimmed(),
            p.muted,
        );
        y += 16.0;
    }
    y += 12.0;

    let layer = app.key_layer;
    let map = layer_map(&draft, layer).clone();
    let name = picked_name(app);
    match name.as_deref() {
        None => y = hint(ui, x, y, w, t("keys.pick")),
        Some("Fn") => y = hint(ui, x, y, w, t("keys.fnLocked")),
        Some(k) if layer == Layer::Fn && k == FN_RESERVED => {
            y = heading(ui, x, y, w, &format!("Fn + {k}"));
            y = hint(ui, x, y, w, t("keys.fnEscLocked"));
        }
        Some(k) => {
            let title = if layer == Layer::Fn {
                format!("Fn + {k}")
            } else {
                k.to_owned()
            };
            y = heading(ui, x, y, w, &title);
            if layer == Layer::Fn
                && let Some((label, hold)) = fn_builtin(k)
            {
                // the built-in function this key replaces
                let mut s = format!("{}: {}", t("fnb.builtin"), t(label));
                if hold {
                    s.push_str(&format!(" ({})", t("fnb.hold")));
                }
                y += ui.para(x, y, w, &s, ui::body(), p.info) + 8.0;
            }
            y = action_editor(app, ui, &draft, layer, k, map.get(k).copied(), x, y, w);
        }
    }

    // all changed keys
    let remapped: Vec<(Layer, String, KeyAction)> = [Layer::Base, Layer::Fn]
        .iter()
        .flat_map(|l| {
            layer_map(&draft, *l)
                .iter()
                .map(move |(k, a)| (*l, k.clone(), *a))
        })
        .collect();
    if !remapped.is_empty() {
        y = heading(ui, x, y + 18.0, w, t("keys.remapped"));
        for (i, (l, k, a)) in remapped.iter().enumerate() {
            let bold = if *l == Layer::Fn {
                format!("Fn + {k}")
            } else {
                k.clone()
            };
            let text = format!("→ {}", action_name(a, &draft));
            let on = name.as_deref() == Some(k.as_str()) && *l == layer;
            if row_button(
                ui,
                0xBE_0000 + i as u64,
                Rect::new(x, y, w, 26.0),
                &bold,
                &text,
                on,
                p.text,
            ) {
                app.key_layer = *l;
                app.key_pick = app.board.as_ref().and_then(|b| b.index(k));
                app.capturing = false;
            }
            y += 27.0;
        }
    }

    // keyboard settings
    let sys = draft.system;
    y = heading(ui, x, y + 18.0, w, t("system.title"));
    let checks: [(&str, bool, u8); 4] = [
        ("system.lockWin", sys.lock_win, 0),
        ("system.lockAltTab", sys.lock_alt_tab, 1),
        ("system.lockAltF4", sys.lock_alt_f4, 2),
        ("system.fnSwitch", sys.fn_switch, 3),
    ];
    for (key, value, which) in checks {
        let (hit, h) = ui.check_wrapped(id(("sys", which)), x, y, w, t(key), value);
        if which == 3 {
            ui.tooltip(
                id(("sys", which)),
                Rect::new(x, y, w, h),
                t("system.fnSwitchNote"),
            );
        }
        if let Some(v) = hit {
            set_system(app, |s| match which {
                0 => s.lock_win = v,
                1 => s.lock_alt_tab = v,
                2 => s.lock_alt_f4 = v,
                _ => s.fn_switch = v,
            });
        }
        y += h + 8.0;
    }
    // wired delays from the vendor tool (language file, texts 600–624)
    const DELAYS: [&str; 5] = ["2–3", "5–6", "8–9", "13–14", "17–18"];
    let items: Vec<String> = DELAYS
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let s = format!("{} · ≈ {d} ms", i + 1);
            if i == 1 {
                format!("{s} ({})", t("system.default"))
            } else {
                s
            }
        })
        .collect();
    let sel = usize::from(sys.response.clamp(1, 5) - 1);
    if let Some(i) = field(ui, 0x5E5, x, y, w, t("system.response"), &items, Some(sel)) {
        set_system(app, |s| s.response = i as u8 + 1);
    }
    y += 32.0;
    ui.end_scroll(sid, r, y + 16.0);
}

/// Type select and the editor of one action; returns the bottom.
fn action_editor(
    app: &mut App,
    ui: &mut Ui,
    draft: &Profile,
    layer: Layer,
    key: &str,
    current: Option<KeyAction>,
    x: f32,
    mut y: f32,
    w: f32,
) -> f32 {
    let a = current.unwrap_or(KeyAction::Default);
    let p = ui.pal;
    let types = [
        "keys.default",
        "keys.disabled",
        "keys.keyboard",
        "keys.mouse",
        "keys.media",
        "keys.macro",
    ];
    let has_macros = !draft.macros.is_empty();
    let items: Vec<String> = types.iter().map(|k| t(k).to_owned()).collect();
    let sel = match a {
        KeyAction::Default => Some(0),
        KeyAction::Disabled => Some(1),
        KeyAction::Keyboard { .. } => Some(2),
        KeyAction::Mouse { .. } => Some(3),
        KeyAction::Consumer { .. } => Some(4),
        KeyAction::Macro { .. } => Some(5),
        _ => None,
    };
    if let Some(i) = field(ui, 0x7E9, x, y, w, t("keys.type"), &items, sel)
        && Some(i) != sel
        && (i != 5 || has_macros)
    {
        let na = match i {
            0 => KeyAction::Default,
            1 => KeyAction::Disabled,
            2 => KeyAction::Keyboard {
                mods: 0,
                usage: 0x04,
            },
            3 => KeyAction::Mouse { kind: 1, value: 1 },
            4 => KeyAction::Consumer { usage: 0xCD },
            _ => KeyAction::Macro {
                index: 0,
                mode: macro_mode::ONCE,
                repeat: 0,
            },
        };
        set_action(app, layer, key, na);
        app.capturing = false;
    }
    y += 32.0 + 10.0;
    match a {
        KeyAction::Keyboard { mods, usage } => {
            let cw = (w - 3.0 * 8.0) / 4.0;
            for (i, (bit, label)) in MODS.iter().enumerate() {
                let r = Rect::new(x + i as f32 * (cw + 8.0), y, cw, 22.0);
                if let Some(v) = ui.check(id(("mod", i)), r, label, mods & bit != 0, true) {
                    let m = if v { mods | bit } else { mods & !bit };
                    set_action(app, layer, key, KeyAction::Keyboard { mods: m, usage });
                }
            }
            y += 22.0 + 10.0;
            let label = if app.capturing {
                t("keys.pressNow")
            } else {
                t("keys.capture")
            };
            let bw = ui.button_w(label, app.capturing).max(130.0);
            let (btn, combo) = Rect::new(x, y, w, 32.0).split_right(bw, 8.0);
            ui.text(
                combo.inset_xy(2.0, 0.0),
                &combo_name(mods, usage),
                TextStyle::new(Font::Semibold, 15.0).trimmed(),
                p.text,
            );
            let kind = if app.capturing {
                Btn::Primary
            } else {
                Btn::Normal
            };
            if ui.button(id("capture"), btn, label, kind, true) {
                app.capturing = !app.capturing;
            }
            y = heading(ui, x, y + 32.0 + 14.0, w, t("keys.shortcuts"));
            let chips: Vec<(&str, bool, bool)> = SHORTCUTS
                .iter()
                .map(|(m, u, l)| (t(l), *m == mods && *u == usage, true))
                .collect();
            let (hit, h) = ui.chips(id("shortcuts"), x, y, w, &chips);
            if let Some(i) = hit {
                let (m, u, _) = SHORTCUTS[i];
                set_action(app, layer, key, KeyAction::Keyboard { mods: m, usage: u });
            }
            y += h;
        }
        KeyAction::Mouse { kind, value } => {
            let chips: Vec<(&str, bool, bool)> = MOUSE
                .iter()
                .map(|(k, v, l)| (t(l), *k == kind && *v == value, true))
                .collect();
            let (hit, h) = ui.chips(id("mouse"), x, y, w, &chips);
            if let Some(i) = hit {
                let (k, v, _) = MOUSE[i];
                set_action(app, layer, key, KeyAction::Mouse { kind: k, value: v });
            }
            y += h;
        }
        KeyAction::Consumer { usage } => {
            let chips: Vec<(&str, bool, bool)> = MEDIA
                .iter()
                .map(|(u, l)| (t(l), *u == usage, true))
                .collect();
            let (hit, h) = ui.chips(id("media"), x, y, w, &chips);
            if let Some(i) = hit {
                set_action(app, layer, key, KeyAction::Consumer { usage: MEDIA[i].0 });
            }
            y += h;
        }
        KeyAction::Macro {
            index,
            mode,
            repeat,
        } => {
            let names: Vec<String> = draft.macros.iter().map(|m| m.name.clone()).collect();
            if let Some(i) = field(
                ui,
                0x3AC,
                x,
                y,
                w,
                t("keys.macro"),
                &names,
                Some(usize::from(index)),
            ) {
                set_action(
                    app,
                    layer,
                    key,
                    KeyAction::Macro {
                        index: i as u8,
                        mode,
                        repeat,
                    },
                );
            }
            y += 32.0 + 8.0;
            let modes = [
                (macro_mode::ONCE, "macro.once"),
                (macro_mode::TIMES, "macro.times"),
                (macro_mode::UNTIL_PRESSED, "macro.untilPressed"),
                (macro_mode::WHILE_HELD, "macro.whileHeld"),
                (macro_mode::CLICK, "macro.click"),
            ];
            let items: Vec<String> = modes.iter().map(|(_, k)| t(k).to_owned()).collect();
            let sel = modes.iter().position(|(m, _)| *m == mode);
            if let Some(i) = field(ui, 0x30DE, x, y, w, t("macro.mode"), &items, sel) {
                let m = modes[i].0;
                let r = if m == macro_mode::TIMES {
                    repeat.max(1)
                } else {
                    0
                };
                set_action(
                    app,
                    layer,
                    key,
                    KeyAction::Macro {
                        index,
                        mode: m,
                        repeat: r,
                    },
                );
            }
            y += 32.0;
            if mode == macro_mode::TIMES {
                y += 8.0;
                ui.text(
                    Rect::new(x, y, 96.0, 32.0),
                    t("macro.count"),
                    ui::body(),
                    p.muted,
                );
                let r = Rect::new(x + 104.0, y, 90.0, 32.0);
                if let Some(v) = ui.num_field(id("macro.count"), r, u32::from(repeat), 1, 255, true)
                {
                    set_action(
                        app,
                        layer,
                        key,
                        KeyAction::Macro {
                            index,
                            mode,
                            repeat: v as u8,
                        },
                    );
                }
                y += 32.0;
            }
        }
        _ => {}
    }
    if a != KeyAction::Default {
        y += 12.0;
        if ui.button(
            id("key.reset"),
            Rect::new(x, y, w, 32.0),
            t("keys.reset"),
            Btn::Ghost,
            true,
        ) {
            set_action(app, layer, key, KeyAction::Default);
            app.capturing = false;
        }
        y += 32.0;
    }
    y
}
