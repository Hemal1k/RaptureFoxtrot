//! Small pictogram per built-in effect (1.3's EffectIcon.svelte), drawn in
//! the effect colour or in a rainbow gradient when the effect is
//! multicoloured. 24×24 units, kept as SVG path data.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::geom::Rect;
use crate::gfx::{Cmd, Dash, Paint, Stroke};
use crate::theme::Color;
use crate::ui::Ui;

#[derive(Clone, Copy)]
enum Kind {
    Fill,
    Stroke,
    /// Dashed outline (single off).
    Dashed,
}

#[derive(Clone, Copy)]
struct Elem {
    d: &'static str,
    kind: Kind,
    dim: bool,
    /// Fixed colour (the colourful grid).
    own: Option<Color>,
}

const HUES: [u32; 9] = [
    0xFF3B3B, 0xFFB020, 0xF5F53B, 0x3BFF6A, 0x3BD8FF, 0x4A6BFF, 0xC23BFF, 0xFF3BB5, 0xFFFFFF,
];
const RAINBOW: [(f32, u32); 5] = [
    (0.0, 0xFF3B3B),
    (0.25, 0xFFD23B),
    (0.5, 0x3BFF8A),
    (0.75, 0x3B9DFF),
    (1.0, 0xD13BFF),
];

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Rounded rectangle as path data.
fn rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> &'static str {
    leak(format!(
        "M{} {}h{}a{r} {r} 0 0 1 {r} {r}v{}a{r} {r} 0 0 1 -{r} {r}h-{}a{r} {r} 0 0 1 -{r} -{r}v-{}a{r} {r} 0 0 1 {r} -{r}z",
        x + r,
        y,
        w - 2.0 * r,
        h - 2.0 * r,
        w - 2.0 * r,
        h - 2.0 * r,
    ))
}

fn circle(cx: f32, cy: f32, r: f32) -> &'static str {
    leak(format!(
        "M{} {cy}a{r} {r} 0 1 1 -{} 0a{r} {r} 0 1 1 {} 0z",
        cx + r,
        2.0 * r,
        2.0 * r
    ))
}

fn f(d: &'static str) -> Elem {
    Elem {
        d,
        kind: Kind::Fill,
        dim: false,
        own: None,
    }
}
fn fd(d: &'static str) -> Elem {
    Elem { dim: true, ..f(d) }
}
fn s(d: &'static str) -> Elem {
    Elem {
        kind: Kind::Stroke,
        ..f(d)
    }
}
fn sd(d: &'static str) -> Elem {
    Elem { dim: true, ..s(d) }
}

fn table() -> &'static HashMap<&'static str, Vec<Elem>> {
    static T: OnceLock<HashMap<&'static str, Vec<Elem>>> = OnceLock::new();
    T.get_or_init(|| {
        let grid = |colourful: bool| -> Vec<Elem> {
            (0..9)
                .map(|i| {
                    let (r, c) = ((i / 3) as f32, (i % 3) as f32);
                    Elem {
                        own: colourful.then(|| Color::rgb(HUES[i])),
                        ..f(rect(3.0 + c * 6.5, 3.0 + r * 6.5, 5.0, 5.0, 1.0))
                    }
                })
                .collect()
        };
        let mut m: HashMap<&'static str, Vec<Elem>> = HashMap::new();
        m.insert("static", grid(false));
        m.insert("colourful", grid(true));
        m.insert(
            "single_on",
            vec![
                f(rect(7.0, 9.0, 10.0, 10.0, 2.0)),
                s("M12 2.5v3M5 5.5l2 2M19 5.5l-2 2M2.5 13h2.5M19 13h2.5"),
            ],
        );
        m.insert(
            "single_off",
            vec![
                Elem {
                    kind: Kind::Dashed,
                    ..f(rect(7.0, 9.0, 10.0, 10.0, 2.0))
                },
                sd("M12 2.5v3M5 5.5l2 2M19 5.5l-2 2"),
            ],
        );
        m.insert(
            "glittering",
            vec![
                f("M9 3l1.6 4.4L15 9l-4.4 1.6L9 15l-1.6-4.4L3 9l4.4-1.6z"),
                f("M17 13l.9 2.6 2.6.9-2.6.9-.9 2.6-.9-2.6-2.6-.9 2.6-.9z"),
            ],
        );
        m.insert(
            "fluttering",
            vec![
                f(circle(5.0, 6.0, 2.0)),
                fd(circle(13.0, 4.5, 1.3)),
                f(circle(19.0, 9.0, 2.3)),
                fd(circle(9.0, 13.0, 1.5)),
                f(circle(16.0, 17.0, 1.8)),
                fd(circle(5.0, 19.0, 1.2)),
            ],
        );
        m.insert(
            "breath",
            vec![s("M2 17c4 0 5-11 10-11s6 11 10 11"), sd("M2 21h20")],
        );
        m.insert("spectrum", vec![s(circle(12.0, 12.0, 8.0))]);
        m.insert(
            "outward",
            vec![
                f(circle(12.0, 12.0, 2.2)),
                s(circle(12.0, 12.0, 6.0)),
                sd(circle(12.0, 12.0, 10.0)),
            ],
        );
        m.insert(
            "scrolling",
            vec![s("M3 6h12M3 12h15M3 18h12"), s("M18 3l3 3-3 3M18 15l3 3-3 3")],
        );
        m.insert(
            "rolling",
            vec![
                s("M2 12c2.5-5 5-5 7.5 0s5 5 7.5 0 3.5-5 5-3"),
                sd("M2 18c2.5-5 5-5 7.5 0s5 5 7.5 0"),
            ],
        );
        m.insert(
            "rotating",
            vec![s("M19.5 12a7.5 7.5 0 1 1-2.2-5.3"), s("M18 2.5v4.5h-4.5")],
        );
        m.insert(
            "explode",
            vec![
                f(circle(12.0, 12.0, 2.5)),
                s("M12 2v4M12 18v4M2 12h4M18 12h4M5 5l2.8 2.8M16.2 16.2L19 19M19 5l-2.8 2.8M7.8 16.2L5 19"),
            ],
        );
        m.insert(
            "launch",
            vec![s("M12 21V4M7 9l5-5 5 5"), sd("M7 21v-5M17 21v-5")],
        );
        m.insert(
            "ripples",
            vec![
                f(circle(8.0, 16.0, 2.0)),
                s("M4 10.5a7 7 0 0 1 9.5 9.5M3 5.5a12 12 0 0 1 15.5 15.5"),
            ],
        );
        m.insert(
            "flowing",
            vec![s("M3 9c4-4 7 2 11-2s5-3 7-2M3 15c4-4 7 2 11-2s5-3 7-2M3 21c4-4 7 2 11-2")],
        );
        m.insert("pulsating", vec![s("M2 13h5l2-5 3 10 2.5-7 1.5 2h6")]);
        m.insert("tilt", vec![s("M4 20L10 4M10 20L16 4M16 20L20 9")]);
        m.insert(
            "shuttle",
            vec![
                s("M3 12h18M6 8.5L2.5 12 6 15.5M18 8.5l3.5 3.5-3.5 3.5"),
                f(circle(12.0, 12.0, 2.4)),
            ],
        );
        m.insert("off", vec![s("M12 3v8"), s("M7 6.5a7.5 7.5 0 1 0 10 0")]);
        m
    })
}

/// Draws the icon of `effect` into the square `r`; `colour` None =
/// rainbow; `opacity` for the whole icon.
pub fn effect_icon(ui: &mut Ui, effect: &str, r: Rect, colour: Option<Color>, opacity: f32) {
    // unknown ids: a plain square (built once, the path data is leaked)
    static FALLBACK: OnceLock<[Elem; 1]> = OnceLock::new();
    let fallback = FALLBACK.get_or_init(|| [f(rect(4.0, 4.0, 16.0, 16.0, 3.0))]);
    let elems: &[Elem] = table().get(effect).map_or(&fallback[..], |v| v.as_slice());
    let s = r.w.min(r.h) / 24.0;
    let paint_for = |dim: bool| -> Paint {
        let a = opacity * if dim { 0.45 } else { 1.0 };
        if effect == "off" {
            return Paint::Solid(Color::rgb(0x7D828E).fade(a));
        }
        match colour {
            Some(c) => Paint::Solid(c.fade(a)),
            None => Paint::Linear {
                a: (0.0, 0.0),
                b: (24.0, 24.0),
                stops: RAINBOW
                    .iter()
                    .map(|(at, c)| (*at, Color::rgb(*c).fade(a)))
                    .collect(),
            },
        }
    };
    ui.push(Cmd::Transform(Some((r.x, r.y, s))));
    for e in elems {
        let paint = match e.own {
            Some(c) => Paint::Solid(c.fade(opacity)),
            None => paint_for(e.dim),
        };
        let solid = match &paint {
            Paint::Solid(c) => *c,
            _ => Color::WHITE,
        };
        let (fill, stroke, stroke_paint) = match e.kind {
            Kind::Fill => (Some(paint), None, None),
            Kind::Stroke | Kind::Dashed => {
                let dash = if matches!(e.kind, Kind::Dashed) {
                    Dash::Icon
                } else {
                    Dash::None
                };
                let width = if effect == "spectrum" { 4.0 } else { 2.0 };
                (
                    None,
                    Some(Stroke {
                        width,
                        color: solid,
                        dash,
                    }),
                    Some(paint),
                )
            }
        };
        ui.push(Cmd::Path {
            d: e.d,
            fill,
            stroke,
            stroke_paint,
        });
    }
    ui.push(Cmd::Transform(None));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svgpath;

    #[test]
    fn all_icon_paths_parse() {
        for (id, elems) in table() {
            for e in elems {
                assert!(svgpath::parse(e.d).is_some(), "{id}: {}", e.d);
            }
        }
        assert_eq!(table().len(), 20);
    }
}
