//! The drawing commands the UI records for a frame, shared by both drawing
//! back ends (`gfx.rs`: Direct2D on Windows, `linux/gfx.rs`: Cairo).

use std::rc::Rc;

use crate::geom::Rect;
use crate::theme::Color;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Font {
    Text,
    Semibold,
    Bold,
    /// Segoe Fluent Icons (Windows; Linux draws the glyphs as lines).
    #[cfg_attr(not(windows), allow(dead_code))]
    Icons,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Align {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextStyle {
    pub font: Font,
    pub size: f32,
    pub align: Align,
    /// Wrap into lines of the rect's width (else one line).
    pub wrap: bool,
    /// One line cut with "…" at the rect's width.
    pub trim: bool,
    /// Centre vertically in the rect (else from the top).
    pub vcenter: bool,
}

impl TextStyle {
    pub const fn new(font: Font, size: f32) -> TextStyle {
        TextStyle {
            font,
            size,
            align: Align::Start,
            wrap: false,
            trim: false,
            vcenter: true,
        }
    }
    pub const fn align(mut self, a: Align) -> TextStyle {
        self.align = a;
        self
    }
    pub const fn wrapped(mut self) -> TextStyle {
        self.wrap = true;
        self.vcenter = false;
        self
    }
    pub const fn trimmed(mut self) -> TextStyle {
        self.trim = true;
        self
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Paint {
    Solid(Color),
    /// Linear gradient from `a` to `b` (UI units, or path units inside a
    /// transform).
    Linear {
        a: (f32, f32),
        b: (f32, f32),
        stops: Vec<(f32, Color)>,
    },
    Radial {
        c: (f32, f32),
        rx: f32,
        ry: f32,
        stops: Vec<(f32, Color)>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dash {
    None,
    /// Short dashes of the icons (2.2 / 1.6 at width 2).
    Icon,
    /// The selection lasso (4 / 3 at width 1).
    Lasso,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
    pub dash: Dash,
}

impl Stroke {
    pub const fn new(width: f32, color: Color) -> Stroke {
        Stroke {
            width,
            color,
            dash: Dash::None,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Cmd {
    Fill {
        r: Rect,
        radius: f32,
        paint: Paint,
    },
    Outline {
        r: Rect,
        radius: f32,
        stroke: Stroke,
    },
    Line {
        a: (f32, f32),
        b: (f32, f32),
        stroke: Stroke,
    },
    Circle {
        c: (f32, f32),
        r: f32,
        fill: Option<Paint>,
        stroke: Option<Stroke>,
    },
    Text {
        text: String,
        r: Rect,
        style: TextStyle,
        color: Color,
    },
    /// A Segoe Fluent Icons glyph centred in `r`.
    Glyph {
        ch: char,
        r: Rect,
        size: f32,
        color: Color,
    },
    /// SVG path data (static: geometries are cached by it).
    Path {
        d: &'static str,
        fill: Option<Paint>,
        stroke: Option<Stroke>,
        /// Paints the stroke instead of its colour (gradient outlines).
        stroke_paint: Option<Paint>,
    },
    /// Following commands are moved by (x, y) and scaled by `s`; None resets.
    Transform(Option<(f32, f32, f32)>),
    PushClip(Rect),
    PopClip,
    /// Rounded rectangles blurred together (light under the key caps).
    Glow {
        items: Vec<(Rect, f32, Color)>,
        sigma: f32,
    },
    /// Commands recorded once and replayed (static parts of the keyboard);
    /// recorded again when `cmds` is another `Rc`.
    Group {
        id: u64,
        cmds: Rc<Vec<Cmd>>,
    },
}

/// Size of laid-out text.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextSize {
    pub w: f32,
    pub h: f32,
}
