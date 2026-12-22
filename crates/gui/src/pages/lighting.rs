//! Lighting tab: the keyboard on its stage and the side panel (effects with
//! colour, brightness, speed and direction, or the per-key editor).

use std::collections::BTreeSet;

use foxtrot_core::effects::{Caps, Direction};
use foxtrot_core::ipc::Request;
use foxtrot_core::packet::{MAX_BRIGHTNESS, MAX_SPEED, Rgb};
use foxtrot_core::profile::LightingCfg;

use crate::app::App;
use crate::backend::Tag;
use crate::data::{COLORS, ZONES};
use crate::geom::Rect;
use crate::gfx::{Align, Cmd, Font, Paint, TextStyle};
use crate::i18n::{effect_name, t};
use crate::icons::effect_icon;
use crate::keyboard::{self, KbView};
use crate::simulate::{self, color_rgb, rgb_color, scale};
use crate::theme::Color;
use crate::ui::{self, Btn, Ui, id};

pub const PANEL_W: f32 = 378.0;
const PAD_X: f32 = 16.0;
const TILE_GAP: f32 = 6.0;

pub fn default_effect(brightness: u8) -> LightingCfg {
    LightingCfg::Effect {
        effect: "static".into(),
        colour: Rgb::new(0x00, 0x64, 0xFF),
        colourful: false,
        brightness,
        speed: 3,
        direction: None,
    }
}

fn directions_for(caps: Caps) -> Vec<Direction> {
    let mut out = Vec::new();
    if caps.has(Caps::HORIZONTAL) {
        out.extend([Direction::Left, Direction::Right]);
    }
    if caps.has(Caps::VERTICAL) {
        out.extend([Direction::Up, Direction::Down]);
    }
    out
}

fn dir_key(d: Direction) -> (&'static str, &'static str) {
    match d {
        Direction::Left => ("←", "dir.left"),
        Direction::Right => ("→", "dir.right"),
        Direction::Up => ("↑", "dir.up"),
        Direction::Down => ("↓", "dir.down"),
    }
}

/// Caps of the effect being edited (0 for per-key).
pub fn current_caps(app: &App) -> u8 {
    match app.draft.as_ref().map(|d| &d.lighting) {
        Some(LightingCfg::Effect { effect, .. }) => app
            .catalog
            .as_ref()
            .and_then(|c| c.effects.iter().find(|e| e.id == effect))
            .map_or(0, |e| e.caps),
        _ => 0,
    }
}

fn min_bright(app: &App) -> u8 {
    app.catalog.as_ref().map_or(2, |c| c.min_visible_brightness)
}

/// Written colours of all keys right now (simulated for effects).
pub fn key_colours(app: &App) -> Vec<Color> {
    let (Some(board), Some(d)) = (app.board.as_ref(), app.draft.as_ref()) else {
        return Vec::new();
    };
    let mb = min_bright(app);
    match &d.lighting {
        LightingCfg::PerKey {
            brightness,
            base,
            keys,
        } => board
            .caps
            .iter()
            .map(|c| scale(*keys.get(&c.name).unwrap_or(base), *brightness, mb))
            .collect(),
        l @ LightingCfg::Effect { .. } => simulate::simulate(
            &in_system_colour(app, l),
            current_caps(app),
            &board.pos,
            app.now_ms(),
            mb,
        ),
    }
}

pub fn animated(app: &App) -> bool {
    matches!(
        app.draft.as_ref().map(|d| &d.lighting),
        Some(LightingCfg::Effect { effect, .. }) if simulate::is_animated(effect)
    )
}

/// Effect / per-key switch at the top of the panel (where the Keys tab has
/// its layer switch).
fn kind_switch(app: &mut App, ui: &mut Ui, r: Rect) {
    let labels = [t("editor.kind.effect"), t("editor.kind.per_key")];
    let lighting = app.draft.as_ref().map(|d| d.lighting.clone());
    let sel = match &lighting {
        Some(LightingCfg::Effect { .. }) => Some(0),
        Some(LightingCfg::PerKey { .. }) => Some(1),
        None => None,
    };
    if let Some(i) = ui.seg(id("kind"), r, &labels, sel, lighting.is_some())
        && Some(i) != sel
        && let Some(l) = lighting
    {
        let (brightness, base) = match l {
            LightingCfg::Effect {
                brightness, colour, ..
            } => (brightness, colour),
            LightingCfg::PerKey { brightness, .. } => (brightness, Rgb::BLACK),
        };
        app.edit("", |p| {
            p.lighting = if i == 0 {
                default_effect(brightness)
            } else {
                LightingCfg::PerKey {
                    brightness,
                    base,
                    keys: Default::default(),
                }
            };
        });
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let (panel, stage) = r.split_right(PANEL_W, 0.0);
    draw_stage(app, ui, stage, true);
    draw_panel(app, ui, panel);
}

/// The desktop's accent colour while the service lights in it.
fn system_colour(app: &App) -> Option<foxtrot_core::Rgb> {
    let on = app.shown_settings().is_some_and(|s| s.system_colour);
    app.status.as_ref().and_then(|s| s.accent).filter(|_| on)
}

fn in_system_colour(app: &App, l: &LightingCfg) -> LightingCfg {
    system_colour(app).map_or_else(|| l.clone(), |c| l.with_colour(c))
}

/// The keyboard on its stage; `lighting_tab` makes it selectable in the
/// per-key editor (the Keys tab picks keys instead).
pub fn draw_stage(app: &mut App, ui: &mut Ui, stage: Rect, lighting_tab: bool) {
    let p = ui.pal;
    ui.push(Cmd::Fill {
        r: stage,
        radius: 0.0,
        paint: Paint::Radial {
            c: (stage.cx(), stage.y + stage.h * 0.55),
            rx: stage.w * 0.7,
            ry: stage.h * 0.7,
            stops: vec![(0.0, p.stage), (1.0, p.stage.with_alpha(0))],
        },
    });
    if app.board.is_none() || app.draft.is_none() {
        if app.daemon_down {
            ui.text(
                stage,
                t("status.daemonDown"),
                ui::body().align(Align::Middle),
                p.muted,
            );
        }
        return;
    }
    let colours = key_colours(app);
    let inner = stage.inset_xy(28.0, 18.0);
    // the built-in Fn shortcuts under the keyboard
    let w = inner.w.min(1400.0);
    let help_h = crate::pages::fnhelp::height(w, !lighting_tab);
    let help = Rect::new(inner.cx() - w / 2.0, inner.bottom() - help_h, w, help_h);
    crate::pages::fnhelp::draw(app, ui, help, !lighting_tab);
    let area = Rect::new(
        inner.cx() - w / 2.0,
        inner.y,
        w,
        (help.y - 16.0 - inner.y).max(60.0),
    );
    let per_key = matches!(
        app.draft.as_ref().map(|d| &d.lighting),
        Some(LightingCfg::PerKey { .. })
    );
    if lighting_tab {
        let selected = app.selected.clone();
        let (Some(board), kb) = (app.board.as_ref(), &mut app.kb) else {
            return;
        };
        let out = keyboard::draw(
            ui,
            board,
            kb,
            area,
            KbView {
                colours: &colours,
                selected: &selected,
                marks: None,
                interactive: per_key,
                // the lasso can start anywhere above the shortcuts
                zone: Some(Rect::new(stage.x, stage.y, stage.w, help.y - 8.0 - stage.y)),
            },
        );
        if let Some(s) = out.selection {
            app.selected = s;
        }
    } else {
        crate::pages::keys::draw_board(app, ui, area, &colours);
    }
}

fn level_row(
    ui: &mut Ui,
    x: f32,
    y: f32,
    w: f32,
    label: &str,
    wid: u64,
    value: u32,
    max: u32,
    shown: &str,
) -> Option<u32> {
    let p = ui.pal;
    let lw = 90.0;
    ui.text(
        Rect::new(x, y, lw, 32.0),
        &label.to_uppercase(),
        TextStyle::new(Font::Bold, 12.0).trimmed(),
        p.muted,
    );
    let nw = 36.0;
    let sr = Rect::new(x + lw + 8.0, y, w - lw - nw - 16.0, 32.0);
    let out = ui.slider(id(wid), sr, value, max, true);
    ui.text(
        Rect::new(x + w - nw, y, nw, 32.0),
        shown,
        TextStyle::new(Font::Text, 15.0).align(Align::End),
        p.text,
    );
    out
}

fn brightness_row(app: &mut App, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
    let Some(hw) = app.draft.as_ref().map(|d| match &d.lighting {
        LightingCfg::Effect { brightness, .. } | LightingCfg::PerKey { brightness, .. } => {
            *brightness
        }
    }) else {
        return y;
    };
    let mb = min_bright(app);
    let max = u32::from(MAX_BRIGHTNESS - mb + 1);
    let to_ui = |hw: u8| if hw < mb { 0 } else { u32::from(hw - mb + 1) };
    let ui_v = to_ui(hw);
    let shown = if ui_v == 0 {
        t("editor.off").to_owned()
    } else {
        ui_v.to_string()
    };
    if let Some(v) = level_row(
        ui,
        x,
        y,
        w,
        t("editor.brightness"),
        0xB817,
        ui_v,
        max,
        &shown,
    ) {
        let hw = if v == 0 { 0 } else { (v as u8) + mb - 1 };
        app.edit("brightness", |p| match &mut p.lighting {
            LightingCfg::Effect { brightness, .. } | LightingCfg::PerKey { brightness, .. } => {
                *brightness = hw
            }
        });
    }
    y + 32.0
}

/// Colour picker + swatches on one row; the colour picked.
fn palette(
    ui: &mut Ui,
    pid: &str,
    x: f32,
    y: f32,
    w: f32,
    value: Color,
    enabled: bool,
    with_black: bool,
) -> (Option<Color>, f32) {
    let mut colors: Vec<Color> = COLORS.to_vec();
    if with_black {
        colors.push(Color::BLACK);
    }
    let n = colors.len() as f32;
    let gap = 4.2;
    // 2.2 fr for the picker, 1 fr per swatch
    let unit = (w - gap * n) / (n + 2.2);
    let size = unit.min(30.0);
    let h = size.max(22.0);
    let mut out = None;
    let pick = Rect::new(x, y, unit * 2.2, h);
    if let Some(c) = ui.colour_button(id((pid, "pick")), pick, value, enabled) {
        out = Some(c);
    }
    let mut sx = pick.right() + gap;
    for (i, c) in colors.iter().enumerate() {
        let r = Rect::new(sx, y + (h - size) / 2.0, unit, size.min(unit));
        if ui.swatch(id((pid, i)), r, *c, value == *c, enabled) {
            out = Some(*c);
        }
        ui.tooltip(id((pid, i)), r, &c.to_hex());
        sx += unit + gap;
    }
    (out, h)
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

fn draw_panel(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.pal;
    ui.fill(r, 0.0, p.panel);
    ui.line((r.x + 0.5, r.y), (r.x + 0.5, r.bottom()), 1.0, p.line);
    let sid = id("lighting.panel");
    let off = ui.begin_scroll(sid, r);
    let x = r.x + PAD_X;
    let w = r.w - 2.0 * PAD_X;
    let top = r.y + 13.0 + off;
    let mut y = top;
    if app.draft.is_some() {
        kind_switch(app, ui, Rect::new(x, y, w, 32.0));
        y += 32.0 + 14.0;
    }
    let mut tiles_h = 0.0;
    let lighting = app.draft.as_ref().map(|d| d.lighting.clone());
    match lighting {
        Some(LightingCfg::Effect {
            effect,
            colour,
            colourful,
            speed,
            direction,
            ..
        }) => {
            let system = system_colour(app);
            let colour = system.unwrap_or(colour);
            y = heading(ui, x, y, w, t("editor.effect"));
            // tiles share what the rest of the panel leaves free (measured
            // on the previous frame), so the panel fits without scrolling
            let n = app.catalog.as_ref().map_or(0, |c| c.effects.len());
            let rows = n.div_ceil(2).max(1) as f32;
            let free = r.h - app.panel_rest - (rows - 1.0) * TILE_GAP;
            let th = (free / rows).clamp(24.0, 40.0);
            let start = y;
            y = effect_tiles(app, ui, x, y, w, th, &effect, rgb_color(colour), colourful);
            tiles_h = y - start;
            let caps = Caps(current_caps(app));
            if caps.has(Caps::COLOUR) {
                y = heading(ui, x, y + 14.0, w, t("editor.color"));
                let (pick, h) = palette(ui, "fx", x, y, w, rgb_color(colour), !colourful, false);
                if let Some(c) = pick {
                    let rgb = color_rgb(c);
                    // a colour picked by hand ends following the desktop
                    if system.is_some() {
                        app.change_settings(|s| s.system_colour = false);
                    }
                    app.edit("colour", |p| {
                        if let LightingCfg::Effect { colour, .. } = &mut p.lighting {
                            *colour = rgb;
                        }
                    });
                }
                y += h + 10.0;
                // only where the desktop has an accent colour (Linux)
                if app.status.as_ref().is_some_and(|s| s.accent.is_some()) {
                    if let Some(v) = ui.check(
                        id("systemColour"),
                        Rect::new(x, y, w, 22.0),
                        t("editor.systemColour"),
                        system.is_some(),
                        !colourful,
                    ) {
                        app.change_settings(|s| s.system_colour = v);
                    }
                    y += 22.0 + 6.0;
                }
                if let Some(v) = ui.check(
                    id("colourful"),
                    Rect::new(x, y, w, 22.0),
                    t("editor.colorful"),
                    colourful,
                    true,
                ) {
                    app.edit("", |p| {
                        if let LightingCfg::Effect { colourful, .. } = &mut p.lighting {
                            *colourful = v;
                        }
                    });
                }
                y += 22.0;
            }
            if caps.has(Caps::BRIGHTNESS) {
                y = brightness_row(app, ui, x, y + 10.0, w);
            }
            if caps.has(Caps::SPEED) {
                let s = u32::from(speed);
                if let Some(v) = level_row(
                    ui,
                    x,
                    y + 10.0,
                    w,
                    t("editor.speed"),
                    0x5EED,
                    s,
                    u32::from(MAX_SPEED),
                    &s.to_string(),
                ) {
                    app.edit("speed", |p| {
                        if let LightingCfg::Effect { speed, .. } = &mut p.lighting {
                            *speed = v as u8;
                        }
                    });
                }
                y += 42.0;
            }
            let dirs = directions_for(caps);
            if !dirs.is_empty() {
                let current = direction.unwrap_or(if caps.has(Caps::VERTICAL) {
                    Direction::Down
                } else {
                    Direction::Right
                });
                y += 10.0;
                ui.text(
                    Rect::new(x, y, 90.0, 32.0),
                    &t("editor.direction").to_uppercase(),
                    TextStyle::new(Font::Bold, 12.0).trimmed(),
                    p.muted,
                );
                let labels: Vec<String> = dirs
                    .iter()
                    .map(|d| {
                        let (arrow, key) = dir_key(*d);
                        format!("{arrow} {}", t(key))
                    })
                    .collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                let sel = dirs.iter().position(|d| *d == current);
                let sr = Rect::new(x + 98.0, y, w - 98.0, 32.0);
                if let Some(i) = ui.seg(id("dirs"), sr, &refs, sel, true) {
                    let d = dirs[i];
                    app.edit("", |p| {
                        if let LightingCfg::Effect { direction, .. } = &mut p.lighting {
                            *direction = Some(d);
                        }
                    });
                }
                y += 32.0;
            }
        }
        Some(LightingCfg::PerKey { base, .. }) => {
            y += ui.para(
                x,
                y,
                w,
                t("editor.hint"),
                TextStyle::new(Font::Text, 12.0),
                p.muted,
            ) + 4.0;
            y = brightness_row(app, ui, x, y + 6.0, w);
            y = heading(ui, x, y + 14.0, w, t("editor.zones"));
            let mut items: Vec<(&str, bool, bool)> = ZONES
                .iter()
                .map(|(_, label, _)| (t(label), false, true))
                .collect();
            items.push((t("editor.selectAll"), false, true));
            items.push((t("editor.selectNone"), false, !app.selected.is_empty()));
            let (hit, h) = ui.chips(id("zones"), x, y, w, &items);
            if let Some(i) = hit {
                pick_zone(app, ui, i);
            }
            y += h;
            y = heading(ui, x, y + 14.0, w, t("editor.brush"));
            let (pick, h) = palette(ui, "brush", x, y, w, app.brush, true, true);
            if let Some(c) = pick {
                app.brush = c;
            }
            y += h + 9.0;
            let n = app.selected.len();
            let apply = format!("{} ({n})", t("editor.applyColor"));
            let a = Rect::new(x, y, w, 32.0);
            if ui.button(id("apply"), a, &apply, Btn::Primary, n > 0) {
                paint_selected(app, Some(color_rgb(app.brush)));
            }
            y = heading(ui, x, y + 32.0 + 14.0, w, t("editor.base"));
            let cr = Rect::new(x, y, 50.0, 36.0);
            if let Some(c) = ui.colour_button(id("base"), cr, rgb_color(base), true) {
                let rgb = color_rgb(c);
                app.edit("base", |p| {
                    if let LightingCfg::PerKey { base, .. } = &mut p.lighting {
                        *base = rgb;
                    }
                });
            }
            let hint_x = cr.right() + 10.0;
            let hh = ui.para_height(
                w - 60.0,
                t("editor.baseHint"),
                TextStyle::new(Font::Text, 12.0),
            );
            ui.para(
                hint_x,
                y + (36.0 - hh).max(0.0) / 2.0,
                w - 60.0,
                t("editor.baseHint"),
                TextStyle::new(Font::Text, 12.0),
                p.muted,
            );
            y += 36.0f32.max(hh) + 12.0;
            let rr = Rect::new(x, y, w, 32.0);
            if ui.button(id("readkb"), rr, t("editor.readKeyboard"), Btn::Ghost, true) {
                app.backend.send(Tag::ReadColours, Request::ReadColours);
            }
            ui.tooltip(id("readkb"), rr, t("editor.readKeyboardNote"));
            y += 32.0;
        }
        None => {}
    }
    if app.draft.is_some() {
        y += 16.0;
        ui.line((x, y + 0.5), (x + w, y + 0.5), 1.0, p.line);
        y += 13.0;
        // Ctrl+Alt+F12 (a setting of the service, shown here where it acts)
        if let Some(on) = app.shown_settings().map(|s| s.backlight_hotkey) {
            if let Some(v) = ui.check(
                id("hotkey"),
                Rect::new(x, y, w, 22.0),
                t("bg.hotkey"),
                on,
                true,
            ) {
                app.change_settings(|s| s.backlight_hotkey = v);
            }
            y += 22.0 + 12.0;
        }
        // resend: the keyboard's own Fn shortcuts change the lighting behind
        // the service's back
        let active = app.status.as_ref().and_then(|s| s.active_profile.clone());
        if active.is_some() {
            let connected = app.status.as_ref().is_some_and(|s| s.connected);
            let label = t("resend.button");
            let br = Rect::new(x, y, w, 32.0);
            if ui.button(
                id("resend"),
                br,
                label,
                Btn::Normal,
                connected && app.busy == 0,
            ) {
                app.backend.send(Tag::Resend, Request::Resend);
            }
            ui.tooltip(id("resend"), br, t("resend.note"));
            y += 32.0;
        }
    }
    let bottom = y + 16.0;
    if tiles_h > 0.0 {
        let rest = bottom - top + 13.0 - tiles_h;
        if (rest - app.panel_rest).abs() > 0.5 {
            app.panel_rest = rest;
            ui.repaint = true;
        }
    }
    ui.end_scroll(sid, r, bottom);
}

fn effect_tiles(
    app: &mut App,
    ui: &mut Ui,
    x: f32,
    y: f32,
    w: f32,
    th: f32,
    current: &str,
    colour: Color,
    colourful: bool,
) -> f32 {
    let Some(effects) = app
        .catalog
        .as_ref()
        .map(|c| c.effects.iter().map(|e| (e.id, e.caps)).collect::<Vec<_>>())
    else {
        return y;
    };
    let p = ui.pal;
    let gap = TILE_GAP;
    let tw = (w - gap) / 2.0;
    let mut pick = None;
    for (i, (eid, caps)) in effects.iter().enumerate() {
        let r = Rect::new(
            x + (i % 2) as f32 * (tw + gap),
            y + (i / 2) as f32 * (th + gap),
            tw,
            th,
        );
        let tid = id(("tile", *eid));
        let resp = ui.interact(tid, r, true);
        if resp.hovered {
            ui.cursor = crate::ui::CursorKind::Hand;
        }
        let on = *eid == current;
        let bg = if on {
            p.accent.fade(0.14).mix(p.button, 0.0)
        } else if resp.hovered {
            p.button_hover
        } else {
            p.button
        };
        ui.fill(r, 4.0, p.button);
        if on {
            ui.fill(r, 4.0, bg);
        } else if resp.hovered {
            ui.fill(r, 4.0, p.button_hover);
        }
        let line = if on {
            p.accent
        } else if resp.hovered {
            p.button_line_hover
        } else {
            p.line
        };
        ui.outline(r, 4.0, 1.0, line);
        // effect colour, or multicolour
        let icon_colour = if Caps(*caps).has(Caps::COLOUR) && !colourful {
            Some(colour)
        } else {
            None
        };
        let is = (th - 10.0).clamp(14.0, 24.0);
        let ir = Rect::new(r.x + 10.0, r.cy() - is / 2.0, is, is);
        effect_icon(
            ui,
            eid,
            ir,
            icon_colour,
            if on || resp.hovered { 1.0 } else { 0.85 },
        );
        let name = effect_name(eid);
        ui.text(
            Rect::new(ir.right() + 9.0, r.y, r.right() - ir.right() - 15.0, r.h),
            &name,
            ui::body().trimmed(),
            p.text,
        );
        ui.tooltip(tid, r, &name);
        if resp.clicked {
            pick = Some(*eid);
        }
    }
    if let Some(eid) = pick {
        let caps = Caps(effects.iter().find(|(e, _)| *e == eid).map_or(0, |e| e.1));
        let allowed = directions_for(caps);
        app.edit("", |p| {
            if let LightingCfg::Effect {
                effect, direction, ..
            } = &mut p.lighting
            {
                *effect = eid.to_owned();
                if direction.is_some_and(|d| !allowed.contains(&d)) {
                    *direction = None;
                }
            }
        });
    }
    let rows = effects.len().div_ceil(2) as f32;
    y + rows * th + (rows - 1.0).max(0.0) * gap
}

fn pick_zone(app: &mut App, ui: &Ui, i: usize) {
    let Some(board) = app.board.as_ref() else {
        return;
    };
    if i < ZONES.len() {
        let keys: BTreeSet<usize> = ZONES[i].2.iter().filter_map(|n| board.index(n)).collect();
        if ui.inp.shift {
            app.selected.extend(keys);
        } else {
            app.selected = keys;
        }
    } else if i == ZONES.len() {
        app.selected = (0..board.caps.len()).collect();
    } else {
        app.selected.clear();
    }
}

fn paint_selected(app: &mut App, colour: Option<Rgb>) {
    let Some(board) = app.board.as_ref() else {
        return;
    };
    let names: Vec<String> = app
        .selected
        .iter()
        .filter_map(|i| board.caps.get(*i).map(|c| c.name.clone()))
        .collect();
    if names.is_empty() {
        return;
    }
    app.edit("", |p| {
        if let LightingCfg::PerKey { keys, .. } = &mut p.lighting {
            for n in names {
                match colour {
                    Some(c) => {
                        keys.insert(n, c);
                    }
                    None => {
                        keys.remove(&n);
                    }
                }
            }
        }
    });
}

/// Per-key colours read back from the keyboard (a one-time read).
pub fn read_back(app: &mut App, colours: &[(u8, Rgb)]) {
    let Some(cat) = app.catalog.as_ref() else {
        return;
    };
    let pairs: Vec<(String, Rgb)> = cat
        .keys
        .iter()
        .filter_map(|k| {
            colours
                .iter()
                .find(|(i, _)| *i == k.light_index)
                .map(|(_, c)| (k.name.clone(), *c))
        })
        .collect();
    app.edit("", |p| {
        if let LightingCfg::PerKey { keys, base, .. } = &mut p.lighting {
            keys.clear();
            for (n, c) in pairs {
                if c != *base {
                    keys.insert(n, c);
                }
            }
        }
    });
}
