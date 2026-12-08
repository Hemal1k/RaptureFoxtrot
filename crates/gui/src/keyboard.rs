//! Drawing of the FOXTROT from the layout data (port of 1.3's
//! Keyboard.svelte): case, recessed wells around the key blocks, black caps
//! with a top face and shine-through legends, and each key's light glowing
//! in the gap around its cap. Same 800×300 canvas as layout.toml.
//!
//! The case, wells and caps never change: they are recorded once (gfx
//! groups) and replayed; per frame only the light, legends and marks are
//! drawn.
//!
//! Selection: click selects one key, drag draws a lasso; Shift adds, Ctrl
//! toggles.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

use foxtrot_core::catalog::KeyView;

use crate::geom::Rect;
use crate::gfx::{Align, Cmd, Dash, Font, Paint, Stroke, TextStyle};
use crate::hid;
use crate::simulate::{KeyPos, led_colour};
use crate::theme::Color;
use crate::ui::{CursorKind, Ui, id};

const W: f32 = 800.0;
const H: f32 = 300.0;
/// Well margin around each cap; adjacent wells merge into one block.
const WELL: f32 = 5.0;

/// Legend of a cap (read off the vendor's top-view picture, CZ layout).
#[derive(Clone, Copy, Debug, Default)]
pub struct Legend {
    pub main: Option<&'static str>,
    /// Word legends (SHIFT, CTRL …) are drawn smaller.
    pub word: bool,
    /// Second, smaller line under `main`.
    pub sub: Option<&'static str>,
    /// Corners: US shifted, CZ shifted, US, CZ (top-left, top-right,
    /// bottom-left, bottom-right).
    pub corners: Option<[&'static str; 4]>,
}

const fn word(main: &'static str) -> Legend {
    Legend {
        main: Some(main),
        word: true,
        sub: None,
        corners: None,
    }
}
const fn word2(main: &'static str, sub: &'static str) -> Legend {
    Legend {
        main: Some(main),
        word: true,
        sub: Some(sub),
        corners: None,
    }
}
const fn num(main: &'static str, sub: &'static str) -> Legend {
    Legend {
        main: Some(main),
        word: false,
        sub: Some(sub),
        corners: None,
    }
}
const fn big(main: &'static str) -> Legend {
    Legend {
        main: Some(main),
        word: false,
        sub: None,
        corners: None,
    }
}
const fn corners(tl: &'static str, tr: &'static str, bl: &'static str, br: &'static str) -> Legend {
    Legend {
        main: None,
        word: false,
        sub: None,
        corners: Some([tl, tr, bl, br]),
    }
}

pub fn legend(name: &str) -> Legend {
    match name {
        "Esc" => word("Esc"),
        "del" => word("DEL"),
        "home" => word("HOME"),
        "end" => word("END"),
        "pgup" => word("PG-UP"),
        "PgDn" => word("PG-DN"),
        "~`" => corners("~", "°", "`", ";"),
        "!1" => corners("!", "1", "", "+"),
        "@2" => corners("@", "2", "", "ě"),
        "#3" => corners("#", "3", "", "š"),
        "$4" => corners("$", "4", "", "č"),
        "%5" => corners("%", "5", "", "ř"),
        "^6" => corners("^", "6", "", "ž"),
        "&7" => corners("&", "7", "", "ý"),
        "*8" => corners("*", "8", "", "á"),
        "(9" => corners("(", "9", "", "í"),
        ")0" => corners(")", "0", "", "é"),
        "_-" => corners("_", "%", "-", "="),
        "+=" => corners("+", "ˇ", "=", "´"),
        "Backspace" => big("⟵"),
        "Tab" => big("⇥"),
        "Y" => num("Z", "Y"),
        "Z" => num("Y", "Z"),
        "{[" => corners("{", "/", "[", "ú"),
        "}}" => corners("}", "(", "]", ")"),
        "|\\" => corners("|", "'", "\\", "¨"),
        "CapsLock" => word2("CAPS", "LOCK"),
        ":;" => corners(":", "\"", ";", "ů"),
        "\"'" => corners("\"", "!", "'", "§"),
        "Enter" | "Num_Enter" => big("↵"),
        "Shift_L" | "Shift_R" => word("⇧ SHIFT"),
        ",<" => corners("<", "?", ",", ","),
        ".>" => corners(">", ":", ".", "."),
        "/?" => corners("?", "_", "/", "-"),
        "Ctrl_L" | "Ctrl_R" => word("CTRL"),
        "Win_L" => big("⊞"),
        "Alt_L" | "Alt_R" => word("ALT"),
        "Fn" => word("FN"),
        "Space" => Legend::default(),
        "Num" => word2("NUM", "LOCK"),
        "//" => big("/"),
        "7" => num("7", "HOME"),
        "8" => num("8", "▲"),
        "9" => num("9", "PGUP"),
        "4" => num("4", "◀"),
        "6" => num("6", "▶"),
        "1" => num("1", "END"),
        "2" => num("2", "▼"),
        "3" => num("3", "PGDN"),
        "0" => num("0", "INS"),
        "." => num(".", "DEL"),
        "↑" => big("▲"),
        "↓" => big("▼"),
        "←" => big("◀"),
        "→" => big("▶"),
        _ => Legend::default(),
    }
}

pub struct Cap {
    pub name: String,
    /// HID usage the key sends by default.
    pub code: u8,
    /// Cap outline on the canvas.
    pub r: Rect,
    pub legend: Legend,
    /// Legend text of plain keys (the key name).
    pub plain: Option<String>,
}

/// The keyboard's fixed parts, built once from the catalog.
pub struct Board {
    pub caps: Vec<Cap>,
    pub pos: Vec<KeyPos>,
    by_code: HashMap<u8, usize>,
    base: Rc<Vec<Cmd>>,
    tops: Rc<Vec<Cmd>>,
}

/// Interaction state of the drawing.
#[derive(Default)]
pub struct KbState {
    drag: Option<Drag>,
    /// Keys held down on the real keyboard; Some = flash until then (keys
    /// Windows swallows send only the release).
    pressed: HashMap<usize, Option<Instant>>,
}

#[derive(Clone, Copy)]
struct Drag {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    moved: bool,
    add: bool,
    toggle: bool,
}

fn lin(a: (f32, f32), b: (f32, f32), stops: &[(f32, u32)]) -> Paint {
    Paint::Linear {
        a,
        b,
        stops: stops.iter().map(|(at, c)| (*at, Color::rgb(*c))).collect(),
    }
}

impl Board {
    pub fn new(keys: &[KeyView]) -> Board {
        let caps: Vec<Cap> = keys
            .iter()
            .map(|k| {
                let [x, y, w, h] = k.rect.map(f32::from);
                let lg = legend(&k.name);
                let plain = (lg.main.is_none() && lg.corners.is_none() && k.name != "Space")
                    .then(|| k.name.clone());
                Cap {
                    name: k.name.clone(),
                    code: k.code,
                    r: Rect::new(x - 2.0, y - 1.0, w + 5.0, h + 4.0),
                    legend: lg,
                    plain,
                }
            })
            .collect();
        let pos = keys
            .iter()
            .map(|k| {
                let [x, y, w, h] = k.rect.map(f32::from);
                KeyPos {
                    cx: x + w / 2.0,
                    cy: y + h / 2.0,
                    light_index: k.light_index,
                }
            })
            .collect();
        let by_code = keys.iter().enumerate().map(|(i, k)| (k.code, i)).collect();

        let mut base = vec![
            Cmd::Fill {
                r: Rect::new(5.0, 7.0, W - 10.0, H - 11.0),
                radius: 14.0,
                paint: Paint::Solid(Color::rgb(0x08090B)),
            },
            Cmd::Fill {
                r: Rect::new(6.0, 8.0, W - 12.0, H - 14.0),
                radius: 13.0,
                paint: lin(
                    (0.0, 8.0),
                    (0.0, H - 6.0),
                    &[(0.0, 0x2A2C32), (0.08, 0x1E2025), (1.0, 0x141519)],
                ),
            },
            Cmd::Outline {
                r: Rect::new(5.5, 7.5, W - 11.0, H - 13.0),
                radius: 13.5,
                stroke: Stroke::new(1.0, Color::rgb(0x34373F)),
            },
            Cmd::Line {
                a: (20.0, 9.0),
                b: (W - 20.0, 9.0),
                stroke: Stroke::new(1.0, Color::WHITE.fade(0.08)),
            },
        ];
        // wells: rims first, fills on top, so merged blocks keep one rim
        for c in &caps {
            base.push(Cmd::Fill {
                r: c.r.grow(WELL + 1.0),
                radius: 5.0,
                paint: Paint::Solid(Color::rgb(0x2D3038)),
            });
        }
        for c in &caps {
            base.push(Cmd::Fill {
                r: c.r.grow(WELL),
                radius: 4.0,
                paint: Paint::Solid(Color::rgb(0x0A0B0D)),
            });
        }

        let mut tops = Vec::new();
        for c in &caps {
            let r = c.r;
            tops.push(Cmd::Fill {
                r,
                radius: 3.5,
                paint: lin(
                    (0.0, r.y),
                    (0.0, r.bottom()),
                    &[(0.0, 0x16171B), (1.0, 0x060708)],
                ),
            });
            tops.push(Cmd::Outline {
                r: r.grow(0.3),
                radius: 3.8,
                stroke: Stroke::new(0.6, Color::BLACK),
            });
            let t = top_face(r);
            tops.push(Cmd::Fill {
                r: t,
                radius: 2.6,
                paint: lin(
                    (0.0, t.y),
                    (0.0, t.bottom()),
                    &[(0.0, 0x25272D), (1.0, 0x17181C)],
                ),
            });
            tops.push(Cmd::Line {
                a: (t.x + 2.0, t.y + 0.4),
                b: (t.right() - 2.0, t.y + 0.4),
                stroke: Stroke::new(0.8, Color::WHITE.fade(0.07)),
            });
        }
        // lock indicators between Backspace and the numpad (their state is
        // not readable, so they are drawn unlit)
        for (y, label) in [(70.0, "1"), (84.0, "A"), (98.0, "⊞")] {
            tops.push(Cmd::Circle {
                c: (613.0, y),
                r: 1.6,
                fill: Some(Paint::Solid(Color::rgb(0x2B2E35))),
                stroke: Some(Stroke::new(0.4, Color::BLACK)),
            });
            tops.push(text_cmd(
                label,
                613.0,
                y + 7.2,
                4.6,
                Align::Middle,
                Color::rgb(0x5D616B),
            ));
        }
        Board {
            caps,
            pos,
            by_code,
            base: Rc::new(base),
            tops: Rc::new(tops),
        }
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.caps.iter().position(|c| c.name == name)
    }
}

fn top_face(r: Rect) -> Rect {
    Rect::new(r.x + 2.5, r.y + 1.2, r.w - 5.0, r.h - 6.0)
}

/// Text placed like SVG text: `x` per alignment, `baseline` y.
fn text_cmd(s: &str, x: f32, baseline: f32, size: f32, align: Align, color: Color) -> Cmd {
    let h = size * 1.6;
    let box_w = 60.0;
    let bx = match align {
        Align::Start => x,
        Align::Middle => x - box_w / 2.0,
        Align::End => x - box_w,
    };
    // visual centre of the glyphs ≈ 0.35 em above the baseline
    let cy = baseline - 0.35 * size;
    Cmd::Text {
        text: s.to_owned(),
        r: Rect::new(bx, cy - h / 2.0, box_w, h),
        style: TextStyle::new(Font::Semibold, size).align(align),
        color,
    }
}

/// What the drawing reports.
#[derive(Default)]
pub struct KbOut {
    /// New selection after a click or lasso.
    pub selection: Option<BTreeSet<usize>>,
}

pub struct KbView<'a> {
    /// Written colours per key (catalog order).
    pub colours: &'a [Color],
    pub selected: &'a BTreeSet<usize>,
    /// Dot in a key's top-right corner (Keys tab: changed keys).
    pub marks: Option<&'a [Option<Color>]>,
    pub interactive: bool,
    /// Where a click or lasso starts (default: the board); a click that
    /// hits no key clears the selection.
    pub zone: Option<Rect>,
}

impl KbState {
    /// Follows key presses and releases of this frame.
    pub fn track_keys(&mut self, ui: &Ui, board: &Board) {
        if ui.inp.blur {
            self.pressed.clear();
        }
        for k in &ui.inp.keys {
            let Some(usage) = hid::usage_of_scan(k.scan, k.ext) else {
                continue;
            };
            let Some(&i) = board.by_code.get(&usage) else {
                continue;
            };
            if !k.up {
                self.pressed.insert(i, None);
            } else if self.pressed.remove(&i).is_none() {
                self.pressed
                    .insert(i, Some(Instant::now() + Duration::from_millis(150)));
            }
        }
        let now = Instant::now();
        self.pressed
            .retain(|_, until| until.is_none_or(|t| t > now));
    }
}

pub fn draw(ui: &mut Ui, board: &Board, st: &mut KbState, area: Rect, view: KbView) -> KbOut {
    let mut out = KbOut::default();
    if st.pressed.values().any(Option::is_some) {
        ui.wake_in(Duration::from_millis(60));
    }
    // fit 800×300 into the area
    let s = (area.w / W).min(area.h / H).max(0.05);
    let (bw, bh) = (W * s, H * s);
    let (x, y) = (area.cx() - bw / 2.0, area.cy() - bh / 2.0);
    let screen = Rect::new(x, y, bw, bh);
    let to_kb = |px: f32, py: f32| ((px - x) / s, (py - y) / s);

    // interaction
    if view.interactive {
        let kid = id("keyboard");
        let resp = ui.interact(kid, view.zone.unwrap_or(screen), true);
        if resp.hovered || st.drag.is_some() {
            ui.cursor = CursorKind::Cross;
        }
        let (mx, my) = ui.inp.mouse;
        let (kx, ky) = to_kb(mx, my);
        if resp.pressed {
            st.drag = Some(Drag {
                x0: kx,
                y0: ky,
                x1: kx,
                y1: ky,
                moved: false,
                add: ui.inp.shift,
                toggle: ui.inp.ctrl,
            });
        }
        if let Some(d) = st.drag.as_mut() {
            if ui.inp.down {
                d.x1 = kx;
                d.y1 = ky;
                if (d.x1 - d.x0).abs() + (d.y1 - d.y0).abs() > 4.0 {
                    d.moved = true;
                }
                ui.repaint = true;
            }
            if ui.inp.released {
                let d = *d;
                st.drag = None;
                let (x0, x1) = (d.x0.min(d.x1), d.x0.max(d.x1));
                let (y0, y1) = (d.y0.min(d.y1), d.y0.max(d.y1));
                let hit = |c: &Cap, ax: f32, ay: f32, bx: f32, by: f32| {
                    c.r.x < bx && c.r.right() > ax && c.r.y < by && c.r.bottom() > ay
                };
                let picked: Vec<usize> = board
                    .caps
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| {
                        if d.moved {
                            hit(c, x0, y0, x1, y1)
                        } else {
                            hit(c, d.x0, d.y0, d.x0 + 0.01, d.y0 + 0.01)
                        }
                    })
                    .map(|(i, _)| i)
                    .collect();
                let mut next = if d.toggle || d.add {
                    view.selected.clone()
                } else {
                    BTreeSet::new()
                };
                for i in picked {
                    if d.toggle && next.contains(&i) {
                        next.remove(&i);
                    } else {
                        next.insert(i);
                    }
                }
                out.selection = Some(next);
            }
        }
    } else {
        st.drag = None;
    }

    // drop shadow under the board
    ui.push(Cmd::Glow {
        items: vec![(
            Rect::new(
                x + 6.0 * s,
                y + 18.0 + 8.0 * s,
                bw - 12.0 * s,
                bh - 14.0 * s,
            ),
            13.0 * s,
            Color::BLACK.fade(0.8),
        )],
        sigma: 15.0,
    });
    ui.push(Cmd::Transform(Some((x, y, s))));
    ui.push(Cmd::Group {
        id: 1,
        cmds: board.base.clone(),
    });
    let shown: Vec<Color> = (0..board.caps.len())
        .map(|i| led_colour(view.colours.get(i).copied().unwrap_or(Color::BLACK)))
        .collect();
    ui.push(Cmd::Glow {
        items: board
            .caps
            .iter()
            .zip(&shown)
            .map(|(c, col)| {
                (
                    Rect::new(c.r.x - 3.0, c.r.y - 2.5, c.r.w + 6.0, c.r.h + 6.0),
                    5.0,
                    *col,
                )
            })
            .collect(),
        sigma: 2.6,
    });
    ui.push(Cmd::Group {
        id: 2,
        cmds: board.tops.clone(),
    });
    for (c, col) in board.caps.iter().zip(&shown) {
        legends(ui, c, col.mix(Color::WHITE, 0.28));
    }
    if let Some(marks) = view.marks {
        for (c, m) in board.caps.iter().zip(marks) {
            if let Some(m) = m {
                ui.push(Cmd::Circle {
                    c: (c.r.right() - 4.2, c.r.y + 4.2),
                    r: 2.6,
                    fill: Some(Paint::Solid(*m)),
                    stroke: Some(Stroke::new(0.7, Color::BLACK)),
                });
            }
        }
    }
    for i in st.pressed.keys() {
        if let Some(c) = board.caps.get(*i) {
            ui.push(Cmd::Fill {
                r: c.r.inset(0.5),
                radius: 3.2,
                paint: Paint::Solid(Color::WHITE.fade(0.28)),
            });
            ui.push(Cmd::Outline {
                r: c.r.inset(0.5).grow(0.6),
                radius: 3.8,
                stroke: Stroke::new(1.2, Color::WHITE),
            });
        }
    }
    let accent = ui.pal.accent;
    for i in view.selected {
        if let Some(c) = board.caps.get(*i) {
            ui.push(Cmd::Outline {
                r: c.r.grow(1.2 + 0.9),
                radius: 4.5 + 0.9,
                stroke: Stroke::new(1.8, accent),
            });
        }
    }
    if let Some(d) = st.drag.filter(|d| d.moved) {
        let r = Rect::new(
            d.x0.min(d.x1),
            d.y0.min(d.y1),
            (d.x1 - d.x0).abs(),
            (d.y1 - d.y0).abs(),
        );
        ui.push(Cmd::Fill {
            r,
            radius: 0.0,
            paint: Paint::Solid(accent.fade(0.14)),
        });
        ui.push(Cmd::Outline {
            r,
            radius: 0.0,
            stroke: Stroke {
                width: 1.0 / s.max(0.5),
                color: accent,
                dash: Dash::Lasso,
            },
        });
    }
    ui.push(Cmd::Transform(None));
    out
}

fn legends(ui: &mut Ui, c: &Cap, fill: Color) {
    let t = top_face(c.r);
    let lg = c.legend;
    if let Some([tl, tr, bl, br]) = lg.corners {
        for (s, x, base, al) in [
            (tl, t.x + 3.5, t.y + 8.5, Align::Start),
            (tr, t.right() - 3.5, t.y + 8.5, Align::End),
            (bl, t.x + 3.5, t.bottom() - 3.0, Align::Start),
            (br, t.right() - 3.5, t.bottom() - 3.0, Align::End),
        ] {
            if !s.is_empty() {
                ui.push(text_cmd(s, x, base, 6.6, al, fill));
            }
        }
    } else if c.name == "Space" {
        ui.push(Cmd::Fill {
            r: Rect::new(t.cx() - 22.0, t.y + 5.0, 44.0, 1.6),
            radius: 0.8,
            paint: Paint::Solid(fill),
        });
    } else {
        let main = lg.main.or(c.plain.as_deref());
        if let Some(m) = main {
            let two = lg.sub.is_some();
            let dy = if two {
                -1.5
            } else if lg.word {
                2.2
            } else {
                3.0
            };
            let size = if lg.word { 6.2 } else { 9.0 };
            ui.push(text_cmd(m, t.cx(), t.cy() + dy, size, Align::Middle, fill));
            if let Some(sub) = lg.sub {
                ui.push(text_cmd(
                    sub,
                    t.cx(),
                    t.cy() + 7.0,
                    5.2,
                    Align::Middle,
                    fill.fade(0.85),
                ));
            }
        }
    }
}
