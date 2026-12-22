//! Drawing on Linux: Cairo for shapes, Pango for text, into an image the
//! window shows as a texture. Plays the same `Cmd`s as the Direct2D back end
//! (`src/gfx.rs`); everything is in UI units.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

use gtk4::cairo::{
    self, Antialias, Context, Extend, FillRule, Format, ImageSurface, LineCap, LineJoin, Matrix,
};
use gtk4::pango;

pub use crate::cmd::*;
use crate::geom::Rect;
use crate::svgpath::{self, Seg};
use crate::theme::Color;

#[derive(Clone, PartialEq, Eq, Hash)]
struct LayoutKey {
    text: String,
    font: Font,
    size: u32,
    width: u32,
    wrap: bool,
    trim: bool,
    align: Align,
}

#[derive(Clone)]
struct Laid {
    layout: pango::Layout,
    size: TextSize,
}

/// A group drawn once: replayed as an image while its commands and place stay.
struct Cached {
    cmds: Rc<Vec<Cmd>>,
    at: (f32, f32, f32),
    image: ImageSurface,
}

/// The large round gradient behind the keyboard: slow to compute, never
/// changes, so it is drawn once.
struct Backdrop {
    r: Rect,
    paint: Paint,
    at: (f32, f32, f32),
    image: ImageSurface,
}

/// A finished glow, kept while the next frames ask for the same one.
struct Glow {
    items: Vec<(Rect, f32, Color)>,
    sigma: f32,
    at: (f32, f32, f32),
    /// Left, top (pixels) and pixels per image pixel.
    place: (f32, f32, f32),
    image: ImageSurface,
    used: u64,
}

pub struct Gfx {
    pango: pango::Context,
    family: String,
    layouts: RefCell<HashMap<LayoutKey, (Laid, u64)>>,
    paths: RefCell<HashMap<&'static str, Option<Rc<Vec<Seg>>>>>,
    groups: RefCell<HashMap<u64, Cached>>,
    glows: RefCell<Vec<Glow>>,
    backdrop: RefCell<Option<Backdrop>>,
    target: Option<ImageSurface>,
    frame: Cell<u64>,
    /// Image size in pixels.
    px: (u32, u32),
    /// Pixels per UI unit (monitor scale × zoom).
    scale: f32,
}

/// The layouts are made for Segoe UI; the usual Linux fonts are this much wider.
const FONT_FIT: f64 = 0.95;

fn d(v: f32) -> f64 {
    f64::from(v)
}

fn set_color(cr: &Context, c: Color) {
    let f = |v: u8| f64::from(v) / 255.0;
    cr.set_source_rgba(f(c.r()), f(c.g()), f(c.b()), f(c.a()));
}

fn rounded(cr: &Context, r: &Rect, radius: f32) {
    let (x, y, w, h) = (d(r.x), d(r.y), d(r.w), d(r.h));
    let q = d(radius).min(w / 2.0).min(h / 2.0);
    cr.new_path();
    if q <= 0.0 {
        cr.rectangle(x, y, w, h);
        return;
    }
    cr.arc(x + w - q, y + q, q, -PI / 2.0, 0.0);
    cr.arc(x + w - q, y + h - q, q, 0.0, PI / 2.0);
    cr.arc(x + q, y + h - q, q, PI / 2.0, PI);
    cr.arc(x + q, y + q, q, PI, PI * 1.5);
    cr.close_path();
}

/// Dash lengths are multiples of the line width, as in Direct2D.
fn set_stroke(cr: &Context, s: &Stroke) {
    let w = d(s.width);
    cr.set_line_width(w);
    cr.set_line_join(LineJoin::Round);
    let dash: &[f64] = match s.dash {
        Dash::None => &[],
        Dash::Icon => &[1.1, 0.8],
        Dash::Lasso => &[4.0, 3.0],
    };
    cr.set_line_cap(if dash.is_empty() {
        LineCap::Round
    } else {
        LineCap::Butt
    });
    cr.set_dash(&dash.iter().map(|v| v * w).collect::<Vec<_>>(), 0.0);
}

fn set_paint(cr: &Context, p: &Paint) {
    let add = |g: &cairo::Gradient, stops: &[(f32, Color)]| {
        for (at, c) in stops {
            let f = |v: u8| f64::from(v) / 255.0;
            g.add_color_stop_rgba(d(*at), f(c.r()), f(c.g()), f(c.b()), f(c.a()));
        }
        g.set_extend(Extend::Pad);
    };
    match p {
        Paint::Solid(c) => set_color(cr, *c),
        Paint::Linear { a, b, stops } => {
            let g = cairo::LinearGradient::new(d(a.0), d(a.1), d(b.0), d(b.1));
            add(&g, stops);
            let _ = cr.set_source(&g);
        }
        Paint::Radial { c, rx, ry, stops } => {
            // a unit circle stretched to the ellipse
            let g = cairo::RadialGradient::new(0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
            add(&g, stops);
            let (rx, ry) = (d(rx.max(1e-3)), d(ry.max(1e-3)));
            g.set_matrix(Matrix::new(
                1.0 / rx,
                0.0,
                0.0,
                1.0 / ry,
                -d(c.0) / rx,
                -d(c.1) / ry,
            ));
            let _ = cr.set_source(&g);
        }
    }
}

/// SVG elliptical arc from the current point (SVG 1.1, F.6.5).
#[allow(clippy::many_single_char_names)]
fn arc(cr: &Context, from: (f64, f64), seg: (f64, f64, f64, bool, bool, f64, f64)) {
    let (mut rx, mut ry, rot, large, sweep, x, y) = seg;
    rx = rx.abs();
    ry = ry.abs();
    if rx < 1e-6 || ry < 1e-6 || (from.0 - x).hypot(from.1 - y) < 1e-9 {
        cr.line_to(x, y);
        return;
    }
    let (sin, cos) = rot.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - x) / 2.0, (from.1 - y) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let grow = (x1 / rx).powi(2) + (y1 / ry).powi(2);
    if grow > 1.0 {
        rx *= grow.sqrt();
        ry *= grow.sqrt();
    }
    let den = (rx * y1).powi(2) + (ry * x1).powi(2);
    let k =
        (((rx * ry).powi(2) - den) / den).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let cx = cos * cx1 - sin * cy1 + (from.0 + x) / 2.0;
    let cy = sin * cx1 + cos * cy1 + (from.1 + y) / 2.0;
    let a0 = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
    let a1 = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
    let m = cr.matrix();
    cr.translate(cx, cy);
    cr.rotate(rot.to_radians());
    cr.scale(rx, ry);
    if sweep {
        cr.arc(0.0, 0.0, 1.0, a0, a1);
    } else {
        cr.arc_negative(0.0, 0.0, 1.0, a0, a1);
    }
    cr.set_matrix(m);
}

fn trace(cr: &Context, segs: &[Seg]) {
    cr.new_path();
    let mut at = (0.0, 0.0);
    let mut start = at;
    for s in segs {
        match *s {
            Seg::Move(x, y) => {
                at = (d(x), d(y));
                start = at;
                cr.move_to(at.0, at.1);
            }
            Seg::Line(x, y) => {
                at = (d(x), d(y));
                cr.line_to(at.0, at.1);
            }
            Seg::Cubic(x1, y1, x2, y2, x, y) => {
                at = (d(x), d(y));
                cr.curve_to(d(x1), d(y1), d(x2), d(y2), at.0, at.1);
            }
            Seg::Arc {
                rx,
                ry,
                rot,
                large,
                sweep,
                x,
                y,
            } => {
                let to = (d(x), d(y));
                arc(cr, at, (d(rx), d(ry), d(rot), large, sweep, to.0, to.1));
                at = to;
            }
            Seg::Close => {
                cr.close_path();
                at = start;
            }
        }
    }
}

/// The few Segoe Fluent Icons glyphs the UI uses, drawn as lines in a
/// 16 × 16 box (that font exists on Windows only).
fn glyph_path(ch: char) -> Option<&'static str> {
    Some(match ch {
        // settings: a gear
        '\u{E713}' => {
            "M6.76 2.95L6.95 1.08L9.05 1.08L9.24 2.95L10.70 3.55L12.15 2.37L13.63 3.85L12.45 5.30L13.05 6.76L14.92 6.95L14.92 9.05L13.05 9.24L12.45 10.70L13.63 12.15L12.15 13.63L10.70 12.45L9.24 13.05L9.05 14.92L6.95 14.92L6.76 13.05L5.30 12.45L3.85 13.63L2.37 12.15L3.55 10.70L2.95 9.24L1.08 9.05L1.08 6.95L2.95 6.76L3.55 5.30L2.37 3.85L3.85 2.37L5.30 3.55ZM10.3 8A2.3 2.3 0 1 1 5.7 8A2.3 2.3 0 1 1 10.3 8Z"
        }
        // redo, undo
        '\u{E7A6}' => "M10.5 2.5L14 6L10.5 9.5M14 6H6A4 4 0 0 0 6 14H9",
        '\u{E7A7}' => "M5.5 2.5L2 6L5.5 9.5M2 6H10A4 4 0 0 1 10 14H7",
        // close
        '\u{E711}' => "M3 3L13 13M13 3L3 13",
        // refresh
        '\u{E72C}' => "M13.5 8A5.5 5.5 0 1 1 11.9 4.1L13.5 5.7M13.5 2.2V5.7H10",
        // check mark, chevron down
        '\u{E73E}' => "M2.5 8.5L6.2 12.2L13.5 4.5",
        '\u{E70D}' => "M2.5 5.5L8 11L13.5 5.5",
        // rename: pencil
        '\u{E8AC}' => "M2.5 13.5L3.4 10L11 2.4A1.6 1.6 0 0 1 13.6 5L6 12.6ZM9.6 3.8L12.2 6.4",
        // delete: bin
        '\u{E74D}' => "M2 4H14M6 4V2.5H10V4M3.5 4L4.3 14H11.7L12.5 4M6.5 6.8V11.3M9.5 6.8V11.3",
        _ => return None,
    })
}

/// Three box blurs ≈ a Gaussian; premultiplied 32-bit pixels. Every pass goes
/// row by row (also the vertical one), so it stays in the CPU cache.
fn blur(data: &mut [u8], w: usize, h: usize, stride: usize, sigma: f32) {
    let r = ((sigma * sigma * 4.0 + 1.0).sqrt() / 2.0).round().max(1.0) as usize;
    let row = w * 4;
    let len = 2 * r as u32 + 1;
    // division by `len` as a multiplication (sums stay below 2^16)
    let mul = (1u32 << 16) / len + 1;
    let div = |s: u32| ((s * mul) >> 16).min(255) as u8;
    let mut src = vec![0u8; row * h];
    for _ in 0..3 {
        // across: a running sum of the four channels, zeros outside
        let mut line = vec![0u8; row + (2 * r + 1) * 4];
        for y in 0..h {
            let px = &mut data[y * stride..][..row];
            line[r * 4 + 4..][..row].copy_from_slice(px);
            let mut sum = [len / 2; 4];
            for p in line[4..][..2 * r * 4].as_chunks::<4>().0 {
                for c in 0..4 {
                    sum[c] += u32::from(p[c]);
                }
            }
            let (old, new) = (&line[..row], &line[(2 * r + 1) * 4..][..row]);
            for ((out, o), n) in px
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(old.as_chunks::<4>().0)
                .zip(new.as_chunks::<4>().0)
            {
                for c in 0..4 {
                    sum[c] = sum[c] + u32::from(n[c]) - u32::from(o[c]);
                    out[c] = div(sum[c]);
                }
            }
        }
        // down: one running sum per column
        for y in 0..h {
            src[y * row..][..row].copy_from_slice(&data[y * stride..][..row]);
        }
        let mut sums = vec![len / 2; row];
        for y in 0..r.min(h) {
            for (s, v) in sums.iter_mut().zip(&src[y * row..][..row]) {
                *s += u32::from(*v);
            }
        }
        for y in 0..h {
            if y + r < h {
                for (s, v) in sums.iter_mut().zip(&src[(y + r) * row..][..row]) {
                    *s += u32::from(*v);
                }
            }
            if y > r {
                for (s, v) in sums.iter_mut().zip(&src[(y - r - 1) * row..][..row]) {
                    *s -= u32::from(*v);
                }
            }
            for (out, s) in data[y * stride..][..row].iter_mut().zip(&sums) {
                *out = div(*s);
            }
        }
    }
}

impl Gfx {
    /// `family`: the desktop's font for windows.
    pub fn new(pango: pango::Context, family: String) -> Gfx {
        let mut opts = cairo::FontOptions::new();
        if let Ok(o) = opts.as_mut() {
            o.set_antialias(Antialias::Gray);
            o.set_hint_style(cairo::HintStyle::None);
            o.set_hint_metrics(cairo::HintMetrics::Off);
        }
        if let Ok(o) = &opts {
            pangocairo::functions::context_set_font_options(&pango, Some(o));
        }
        pangocairo::functions::context_set_resolution(&pango, 96.0);
        pango.set_round_glyph_positions(false);
        Gfx {
            pango,
            family,
            layouts: RefCell::default(),
            paths: RefCell::default(),
            groups: RefCell::default(),
            glows: RefCell::default(),
            backdrop: RefCell::default(),
            target: None,
            frame: Cell::new(0),
            px: (0, 0),
            scale: 1.0,
        }
    }

    /// New image size (pixels) and pixels per UI unit.
    pub fn resize(&mut self, w: u32, h: u32, scale: f32) {
        let px = (w.max(1), h.max(1));
        if px != self.px || (scale - self.scale).abs() > 1e-6 {
            self.px = px;
            self.scale = scale;
            self.target = None;
            self.groups.borrow_mut().clear();
            self.glows.borrow_mut().clear();
            *self.backdrop.borrow_mut() = None;
        }
    }

    // ---- text ---------------------------------------------------------

    /// The layout of `text` for a box `width` wide (kept for some frames).
    fn layout(&self, text: &str, style: &TextStyle, width: f32) -> Laid {
        let boxed = style.wrap || style.trim;
        let width = if boxed { width.max(1.0) } else { 0.0 };
        let key = LayoutKey {
            text: text.to_owned(),
            font: style.font,
            size: style.size.to_bits(),
            width: width.to_bits(),
            wrap: style.wrap,
            trim: style.trim,
            align: style.align,
        };
        let frame = self.frame.get();
        if let Some((l, used)) = self.layouts.borrow_mut().get_mut(&key) {
            *used = frame;
            return l.clone();
        }
        let scale = f64::from(pango::SCALE);
        let mut font = pango::FontDescription::new();
        font.set_family(&self.family);
        font.set_weight(match style.font {
            Font::Text | Font::Icons => pango::Weight::Normal,
            Font::Semibold => pango::Weight::Semibold,
            Font::Bold => pango::Weight::Bold,
        });
        font.set_absolute_size(d(style.size) * FONT_FIT * scale);
        let l = pango::Layout::new(&self.pango);
        l.set_font_description(Some(&font));
        l.set_text(text);
        if boxed {
            l.set_width((d(width) * scale) as i32);
            l.set_alignment(match style.align {
                Align::Start => pango::Alignment::Left,
                Align::Middle => pango::Alignment::Center,
                Align::End => pango::Alignment::Right,
            });
            if style.wrap {
                l.set_wrap(pango::WrapMode::WordChar);
            } else {
                l.set_height(-1);
                l.set_ellipsize(pango::EllipsizeMode::End);
            }
        }
        let (w, h) = l.size();
        let laid = Laid {
            layout: l,
            size: TextSize {
                w: (f64::from(w) / scale) as f32,
                h: (f64::from(h) / scale) as f32,
            },
        };
        self.layouts.borrow_mut().insert(key, (laid.clone(), frame));
        laid
    }

    /// Size of `text` laid out `width` wide (one line: its natural width).
    pub fn measure(&self, text: &str, style: TextStyle, width: f32) -> TextSize {
        let s = self.layout(text, &style, width).size;
        TextSize {
            w: s.w.ceil(),
            h: s.h.ceil(),
        }
    }

    /// Position (UI units from the layout's left) of every caret stop in a
    /// one-line text: index i = before the i-th UTF-16 unit.
    pub fn caret_stops(&self, text: &str, style: TextStyle) -> Vec<f32> {
        let style = TextStyle {
            align: Align::Start,
            wrap: false,
            trim: false,
            ..style
        };
        let l = self.layout(text, &style, 0.0).layout;
        let x = |byte: usize| l.index_to_pos(byte as i32).x() as f32 / pango::SCALE as f32;
        let mut out = Vec::with_capacity(text.len() + 1);
        for (i, c) in text.char_indices() {
            for _ in 0..c.len_utf16() {
                out.push(x(i));
            }
        }
        out.push(x(text.len()));
        out
    }

    // ---- frame --------------------------------------------------------

    /// Plays a frame into the image. False when it could not be drawn.
    pub fn render(&mut self, clear: Color, cmds: &[Cmd]) -> bool {
        self.frame.set(self.frame.get() + 1);
        if self.target.is_none() {
            self.target =
                ImageSurface::create(Format::ARgb32, self.px.0 as i32, self.px.1 as i32).ok();
        }
        let Some(target) = &self.target else {
            return false;
        };
        let Ok(cr) = Context::new(target) else {
            return false;
        };
        set_color(&cr, clear);
        cr.set_operator(cairo::Operator::Source);
        let _ = cr.paint();
        cr.set_operator(cairo::Operator::Over);
        self.play(&cr, cmds);
        let ok = cr.status().is_ok();
        drop(cr);
        // drop text layouts not used for a while
        let frame = self.frame.get();
        self.layouts
            .borrow_mut()
            .retain(|_, (_, used)| frame.saturating_sub(*used) < 90);
        self.glows.borrow_mut().retain(|g| g.used == frame);
        ok
    }

    /// Size, stride and pixels (premultiplied BGRA) of the last frame.
    pub fn pixels<R>(&mut self, f: impl FnOnce(u32, u32, usize, &[u8]) -> R) -> Option<R> {
        let (w, h) = self.px;
        let s = self.target.as_mut()?;
        s.flush();
        let stride = s.stride() as usize;
        let data = s.data().ok()?;
        Some(f(w, h, stride, &data))
    }

    fn matrix(&self, t: (f32, f32, f32)) -> Matrix {
        let k = d(self.scale);
        Matrix::new(d(t.2) * k, 0.0, 0.0, d(t.2) * k, d(t.0) * k, d(t.1) * k)
    }

    fn play(&self, cr: &Context, cmds: &[Cmd]) {
        const NONE: (f32, f32, f32) = (0.0, 0.0, 1.0);
        let mut at = NONE;
        let mut clips = 0usize;
        cr.set_matrix(self.matrix(at));
        for c in cmds {
            match c {
                Cmd::Fill { r, radius, paint }
                    if *radius <= 0.0
                        && r.w * r.h > 100_000.0
                        && matches!(paint, Paint::Radial { .. }) =>
                {
                    self.backdrop(cr, r, paint, at);
                    cr.set_matrix(self.matrix(at));
                }
                Cmd::Fill { r, radius, paint } => {
                    set_paint(cr, paint);
                    rounded(cr, r, *radius);
                    let _ = cr.fill();
                }
                Cmd::Outline { r, radius, stroke } => {
                    set_color(cr, stroke.color);
                    set_stroke(cr, stroke);
                    let half = stroke.width / 2.0;
                    rounded(cr, &r.inset(half), (*radius - half).max(0.0));
                    let _ = cr.stroke();
                }
                Cmd::Line { a, b, stroke } => {
                    set_color(cr, stroke.color);
                    set_stroke(cr, stroke);
                    cr.new_path();
                    cr.move_to(d(a.0), d(a.1));
                    cr.line_to(d(b.0), d(b.1));
                    let _ = cr.stroke();
                }
                Cmd::Circle { c, r, fill, stroke } => {
                    cr.new_path();
                    cr.arc(d(c.0), d(c.1), d(*r), 0.0, TAU);
                    cr.close_path();
                    if let Some(p) = fill {
                        set_paint(cr, p);
                        let _ = cr.fill_preserve();
                    }
                    if let Some(s) = stroke {
                        set_color(cr, s.color);
                        set_stroke(cr, s);
                        let _ = cr.stroke_preserve();
                    }
                    cr.new_path();
                }
                Cmd::Text {
                    text,
                    r,
                    style,
                    color,
                } => {
                    let l = self.layout(text, style, r.w);
                    let free = if style.wrap || style.trim {
                        0.0 // aligned inside the layout
                    } else {
                        match style.align {
                            Align::Start => 0.0,
                            Align::Middle => (r.w - l.size.w) / 2.0,
                            Align::End => r.w - l.size.w,
                        }
                    };
                    let y = if style.vcenter {
                        r.y + (r.h - l.size.h) / 2.0
                    } else {
                        r.y
                    };
                    set_color(cr, *color);
                    cr.move_to(d(r.x + free), d(y));
                    pangocairo::functions::show_layout(cr, &l.layout);
                    cr.new_path();
                }
                Cmd::Glyph { ch, r, size, color } => {
                    if let Some(p) = glyph_path(*ch).and_then(|p| self.path(p)) {
                        let k = d(*size) / 16.0;
                        cr.translate(d(r.cx() - size / 2.0), d(r.cy() - size / 2.0));
                        cr.scale(k, k);
                        trace(cr, &p);
                        set_color(cr, *color);
                        // about one UI unit wide at every size
                        set_stroke(cr, &Stroke::new((1.15 / k as f32).max(0.9), *color));
                        let _ = cr.stroke();
                        cr.set_matrix(self.matrix(at));
                    }
                }
                Cmd::Path {
                    d: data,
                    fill,
                    stroke,
                    stroke_paint,
                } => {
                    if let Some(p) = self.path(data) {
                        trace(cr, &p);
                        if let Some(f) = fill {
                            set_paint(cr, f);
                            cr.set_fill_rule(FillRule::EvenOdd); // Direct2D's default
                            let _ = cr.fill_preserve();
                            cr.set_fill_rule(FillRule::Winding);
                        }
                        if let Some(s) = stroke {
                            match stroke_paint {
                                Some(p) => set_paint(cr, p),
                                None => set_color(cr, s.color),
                            }
                            set_stroke(cr, s);
                            let _ = cr.stroke_preserve();
                        }
                        cr.new_path();
                    }
                }
                Cmd::Transform(t) => {
                    at = t.unwrap_or(NONE);
                    cr.set_matrix(self.matrix(at));
                }
                Cmd::PushClip(r) => {
                    let _ = cr.save();
                    cr.set_antialias(Antialias::None);
                    cr.new_path();
                    cr.rectangle(d(r.x), d(r.y), d(r.w), d(r.h));
                    cr.clip();
                    cr.set_antialias(Antialias::Default);
                    clips += 1;
                }
                Cmd::PopClip => {
                    if clips > 0 {
                        let _ = cr.restore();
                        cr.set_matrix(self.matrix(at));
                        clips -= 1;
                    }
                }
                Cmd::Glow { items, sigma } => {
                    self.glow(cr, items, *sigma, at);
                    cr.set_matrix(self.matrix(at));
                }
                Cmd::Group { id, cmds } => {
                    self.group(cr, *id, cmds, at);
                    cr.set_matrix(self.matrix(at));
                }
            }
        }
        while clips > 0 {
            let _ = cr.restore();
            clips -= 1;
        }
    }

    fn backdrop(&self, cr: &Context, r: &Rect, paint: &Paint, at: (f32, f32, f32)) {
        let mut slot = self.backdrop.borrow_mut();
        if !slot
            .as_ref()
            .is_some_and(|b| b.r == *r && b.at == at && b.paint == *paint)
        {
            *slot = ImageSurface::create(Format::ARgb32, self.px.0 as i32, self.px.1 as i32)
                .ok()
                .map(|image| {
                    if let Ok(g) = Context::new(&image) {
                        g.set_matrix(self.matrix(at));
                        set_paint(&g, paint);
                        rounded(&g, r, 0.0);
                        let _ = g.fill();
                    }
                    Backdrop {
                        r: *r,
                        paint: paint.clone(),
                        at,
                        image,
                    }
                });
        }
        if let Some(b) = slot.as_ref() {
            rounded(cr, r, 0.0);
            cr.identity_matrix();
            if cr.set_source_surface(&b.image, 0.0, 0.0).is_ok() {
                let _ = cr.fill();
            }
        }
    }

    /// Draws a group from its image; draws the image first when the group is
    /// new, changed or moved.
    fn group(&self, cr: &Context, id: u64, cmds: &Rc<Vec<Cmd>>, at: (f32, f32, f32)) {
        let fresh = self
            .groups
            .borrow()
            .get(&id)
            .is_some_and(|c| Rc::ptr_eq(&c.cmds, cmds) && c.at == at);
        if !fresh {
            let Ok(image) =
                ImageSurface::create(Format::ARgb32, self.px.0 as i32, self.px.1 as i32)
            else {
                return;
            };
            if let Ok(g) = Context::new(&image) {
                // the commands start from no transform of their own: move them
                // to the group's place
                let placed: Vec<Cmd> = std::iter::once(Cmd::Transform(Some(at)))
                    .chain(cmds.iter().cloned())
                    .collect();
                self.play(&g, &placed);
            }
            self.groups.borrow_mut().insert(
                id,
                Cached {
                    cmds: cmds.clone(),
                    at,
                    image,
                },
            );
        }
        if let Some(c) = self.groups.borrow().get(&id) {
            cr.identity_matrix();
            if cr.set_source_surface(&c.image, 0.0, 0.0).is_ok() {
                let _ = cr.paint();
            }
        }
    }

    /// Rounded rectangles blurred together. A wide blur is made on a smaller
    /// image: it looks the same and costs far less.
    fn glow(&self, cr: &Context, items: &[(Rect, f32, Color)], sigma: f32, at: (f32, f32, f32)) {
        if items.is_empty() {
            return;
        }
        let mut glows = self.glows.borrow_mut();
        let known = glows
            .iter()
            .position(|g| g.sigma == sigma && g.at == at && g.items == items);
        let i = match known {
            Some(i) => i,
            None => match self.make_glow(items, sigma, at) {
                Some(g) => {
                    glows.push(g);
                    glows.len() - 1
                }
                None => return,
            },
        };
        let g = &mut glows[i];
        g.used = self.frame.get();
        let (x, y, small) = g.place;
        cr.identity_matrix();
        cr.translate(d(x), d(y));
        cr.scale(d(small), d(small));
        if cr.set_source_surface(&g.image, 0.0, 0.0).is_ok() {
            cr.source().set_filter(cairo::Filter::Bilinear);
            let _ = cr.paint();
        }
    }

    fn make_glow(
        &self,
        items: &[(Rect, f32, Color)],
        sigma: f32,
        at: (f32, f32, f32),
    ) -> Option<Glow> {
        let k = self.scale * at.2;
        let sig = sigma * k;
        let small = (sig / 1.5).floor().clamp(1.0, 8.0);
        let pad = 3.0 * sig + 2.0 * small;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (r, _, _) in items {
            x0 = x0.min(r.x * k);
            y0 = y0.min(r.y * k);
            x1 = x1.max(r.right() * k);
            y1 = y1.max(r.bottom() * k);
        }
        let (ox, oy) = (at.0 * self.scale, at.1 * self.scale);
        let (bx, by) = ((x0 + ox - pad).floor(), (y0 + oy - pad).floor());
        let w = ((x1 + ox + pad - bx) / small).ceil().max(1.0) as i32;
        let h = ((y1 + oy + pad - by) / small).ceil().max(1.0) as i32;
        let mut img = ImageSurface::create(Format::ARgb32, w, h).ok()?;
        {
            let g = Context::new(&img).ok()?;
            g.scale(1.0 / d(small), 1.0 / d(small));
            g.translate(d(ox - bx), d(oy - by));
            g.scale(d(k), d(k));
            for (r, radius, c) in items {
                set_color(&g, *c);
                rounded(&g, r, *radius);
                let _ = g.fill();
            }
        }
        img.flush();
        let stride = img.stride() as usize;
        if let Ok(mut data) = img.data() {
            blur(&mut data, w as usize, h as usize, stride, sig / small);
        }
        Some(Glow {
            items: items.to_vec(),
            sigma,
            at,
            place: (bx, by, small),
            image: img,
            used: 0,
        })
    }

    /// The segments of SVG path data (parsed once per string).
    fn path(&self, data: &'static str) -> Option<Rc<Vec<Seg>>> {
        self.paths
            .borrow_mut()
            .entry(data)
            .or_insert_with(|| svgpath::parse(data).map(Rc::new))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_used_by_the_ui_have_paths() {
        for ch in [
            '\u{E713}', '\u{E7A6}', '\u{E7A7}', '\u{E711}', '\u{E72C}', '\u{E73E}', '\u{E70D}',
            '\u{E8AC}', '\u{E74D}',
        ] {
            let p = glyph_path(ch).expect("a path");
            assert!(svgpath::parse(p).is_some(), "{p}");
        }
    }

    #[test]
    fn blur_keeps_the_light_and_spreads_it() {
        let (w, h) = (41usize, 41usize);
        let mut px = vec![0u8; w * h * 4];
        for y in 15..26 {
            for x in 15..26 {
                px[(y * w + x) * 4 + 3] = 255;
            }
        }
        let sum = |p: &[u8]| p.iter().map(|v| u64::from(*v)).sum::<u64>() as f64;
        let before = sum(&px);
        blur(&mut px, w, h, w * 4, 3.0);
        assert!((sum(&px) / before - 1.0).abs() < 0.03);
        let at = |x: usize, y: usize| px[(y * w + x) * 4 + 3];
        assert!(at(20, 20) < 255 && at(20, 20) > at(14, 20) && at(12, 20) > 0);
        assert_eq!(at(14, 20), at(26, 20));
    }
}
