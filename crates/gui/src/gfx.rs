//! Drawing: a D3D11 device (hardware, else WARP = software), a DXGI swap
//! chain with alpha shown through DirectComposition (so Mica shows behind
//! translucent pixels), Direct2D for shapes and DirectWrite for text.
//!
//! The UI records `Cmd`s for a frame; `Gfx::render` plays them. Everything
//! is in UI units: the device context's DPI is 96 × monitor scale × zoom, so
//! one unit is one pixel at 96 DPI and zoom 1.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{BOOL, HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::geom::Rect;
use crate::svgpath::{self, Seg};
use crate::theme::Color;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Font {
    Text,
    Semibold,
    Bold,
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

/// Size of laid-out text.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextSize {
    pub w: f32,
    pub h: f32,
}

/// Objects tied to the D3D device; rebuilt when the device is lost.
struct Device {
    ctx: ID2D1DeviceContext,
    swap: IDXGISwapChain1,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    back: Option<ID2D1Bitmap1>,
    brush: ID2D1SolidColorBrush,
    blur: ID2D1Effect,
    /// Recorded groups: id → (commands' address, list).
    groups: RefCell<HashMap<u64, (usize, ID2D1CommandList)>>,
    /// Gradient brushes by their stops.
    gradients: RefCell<HashMap<Vec<u32>, ID2D1Brush>>,
    /// Offscreen bitmap for glows (pixels wide, high).
    glow_bmp: RefCell<Option<(ID2D1Bitmap1, u32, u32)>>,
}

pub struct Gfx {
    hwnd: HWND,
    factory: ID2D1Factory1,
    write: IDWriteFactory,
    text_family: HSTRING,
    icon_family: HSTRING,
    round: ID2D1StrokeStyle,
    dash_icon: ID2D1StrokeStyle,
    dash_lasso: ID2D1StrokeStyle,
    dev: Option<Device>,
    formats: RefCell<HashMap<(Font, u32), IDWriteTextFormat>>,
    layouts: RefCell<HashMap<LayoutKey, (IDWriteTextLayout, u64)>>,
    paths: RefCell<HashMap<&'static str, Option<ID2D1PathGeometry>>>,
    frame: Cell<u64>,
    /// Back buffer size in pixels.
    px: (u32, u32),
    /// Pixels per UI unit (monitor scale × zoom).
    scale: f32,
}

fn color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(c.r()) / 255.0,
        g: f32::from(c.g()) / 255.0,
        b: f32::from(c.b()) / 255.0,
        a: f32::from(c.a()) / 255.0,
    }
}

fn rect_f(r: &Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn d2pt(x: f32, y: f32) -> Vector2 {
    pt(x, y)
}

impl Gfx {
    /// Device-independent parts; the device is made by `resize`.
    pub fn new(hwnd: HWND) -> Result<Gfx> {
        // SAFETY: plain factory creation and COM calls on live objects;
        // strings and arrays outlive the calls.
        unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts: Option<IDWriteFontCollection> = None;
            write.GetSystemFontCollection(&mut fonts, false)?;
            let has = |name: &str| {
                let name = HSTRING::from(name);
                let (mut at, mut found) = (0, BOOL(0));
                fonts.as_ref().is_some_and(|c| {
                    c.FindFamilyName(&name, &mut at, &mut found).is_ok() && found.as_bool()
                })
            };
            // Windows 11 first, then what Windows 10 has
            let first = |a: &str, b: &str| HSTRING::from(if has(a) { a } else { b });
            let props = |dash: D2D1_DASH_STYLE| D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_FLAT,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: dash,
                dashOffset: 0.0,
            };
            let round =
                ID2D1Factory::CreateStrokeStyle(&factory, &props(D2D1_DASH_STYLE_SOLID), None)?;
            let flat = |p: D2D1_STROKE_STYLE_PROPERTIES| D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_FLAT,
                endCap: D2D1_CAP_STYLE_FLAT,
                ..p
            };
            let dash_icon = ID2D1Factory::CreateStrokeStyle(
                &factory,
                &flat(props(D2D1_DASH_STYLE_CUSTOM)),
                Some(&[1.1, 0.8]),
            )?;
            let dash_lasso = ID2D1Factory::CreateStrokeStyle(
                &factory,
                &flat(props(D2D1_DASH_STYLE_CUSTOM)),
                Some(&[4.0, 3.0]),
            )?;
            Ok(Gfx {
                hwnd,
                text_family: first("Segoe UI Variable Text", "Segoe UI"),
                icon_family: first("Segoe Fluent Icons", "Segoe MDL2 Assets"),
                factory,
                write,
                round,
                dash_icon,
                dash_lasso,
                dev: None,
                formats: RefCell::default(),
                layouts: RefCell::default(),
                paths: RefCell::default(),
                frame: Cell::new(0),
                px: (0, 0),
                scale: 1.0,
            })
        }
    }

    fn make_device(&self) -> Result<Device> {
        let mut d3d: Option<ID3D11Device> = None;
        for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            // SAFETY: plain creation into a local.
            let made = unsafe {
                D3D11CreateDevice(
                    None,
                    kind,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    None,
                )
            };
            if made.is_ok() && d3d.is_some() {
                break;
            }
            d3d = None;
        }
        let d3d = d3d.ok_or_else(windows::core::Error::from_thread)?;
        // SAFETY: COM calls on live objects; the descriptions are locals.
        unsafe {
            let dxgi: IDXGIDevice = d3d.cast()?;
            let device = self.factory.CreateDevice(&dxgi)?;
            let ctx = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: self.px.0.max(1),
                Height: self.px.1.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = dxgi_factory.CreateSwapChainForComposition(&d3d, &desc, None)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = dcomp.CreateTargetForHwnd(self.hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;
            let brush = ctx.CreateSolidColorBrush(&color(Color::WHITE), None)?;
            let blur = ctx.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Device {
                ctx,
                swap,
                _dcomp: dcomp,
                _target: target,
                _visual: visual,
                back: None,
                brush,
                blur,
                groups: RefCell::default(),
                gradients: RefCell::default(),
                glow_bmp: RefCell::default(),
            })
        }
    }

    /// New back buffer size (pixels) and pixels per UI unit.
    pub fn resize(&mut self, w: u32, h: u32, scale: f32) {
        let changed = (w, h) != self.px;
        self.px = (w.max(1), h.max(1));
        self.scale = scale;
        if let Some(dev) = self.dev.as_mut()
            && changed
        {
            // SAFETY: the target bitmap is released before the buffers
            // are resized (DXGI requires no outstanding references).
            let ok = unsafe {
                dev.ctx.SetTarget(None);
                dev.back = None;
                dev.swap
                    .ResizeBuffers(
                        0,
                        self.px.0,
                        self.px.1,
                        DXGI_FORMAT_UNKNOWN,
                        DXGI_SWAP_CHAIN_FLAG(0),
                    )
                    .is_ok()
            };
            if !ok {
                self.dev = None;
            }
        }
    }

    fn ensure_target(&mut self) -> Result<()> {
        if self.dev.is_none() {
            self.dev = Some(self.make_device()?);
        }
        let dpi = 96.0 * self.scale;
        let Some(dev) = self.dev.as_mut() else {
            return Ok(());
        };
        if dev.back.is_none() {
            // SAFETY: COM calls on live objects; the properties are a local.
            unsafe {
                let surface: IDXGISurface = dev.swap.GetBuffer(0)?;
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                };
                let bmp = dev
                    .ctx
                    .CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
                dev.ctx.SetTarget(&bmp);
                dev.back = Some(bmp);
            }
        }
        // SAFETY: plain setter on a live context.
        unsafe { dev.ctx.SetDpi(dpi, dpi) };
        Ok(())
    }

    // ---- text ---------------------------------------------------------

    fn format(&self, font: Font, size: f32) -> Result<IDWriteTextFormat> {
        let key = (font, size.to_bits());
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        let (family, weight) = match font {
            Font::Text => (&self.text_family, DWRITE_FONT_WEIGHT_NORMAL),
            Font::Semibold => (&self.text_family, DWRITE_FONT_WEIGHT_SEMI_BOLD),
            Font::Bold => (&self.text_family, DWRITE_FONT_WEIGHT_BOLD),
            Font::Icons => (&self.icon_family, DWRITE_FONT_WEIGHT_NORMAL),
        };
        // SAFETY: COM calls on live objects; the strings outlive them.
        let f = unsafe {
            self.write.CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?
        };
        self.formats.borrow_mut().insert(key, f.clone());
        Ok(f)
    }

    /// The layout of `text` for a box `width` wide (cached per frame).
    fn layout(&self, text: &str, style: &TextStyle, width: f32) -> Option<IDWriteTextLayout> {
        let one_line_free = !style.wrap && !style.trim && style.align == Align::Start;
        let width = if one_line_free {
            100_000.0
        } else {
            width.max(1.0)
        };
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
            return Some(l.clone());
        }
        let format = self.format(style.font, style.size).ok()?;
        let utf16: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: COM calls on live objects; `utf16` outlives the call.
        let l = unsafe {
            let l = self
                .write
                .CreateTextLayout(&utf16, &format, width, 100_000.0)
                .ok()?;
            let _ = l.SetWordWrapping(if style.wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            let _ = l.SetTextAlignment(match style.align {
                Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Middle => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            if style.trim
                && !style.wrap
                && let Ok(sign) = self.write.CreateEllipsisTrimmingSign(&format)
            {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = l.SetTrimming(&trimming, &sign);
            }
            l
        };
        self.layouts.borrow_mut().insert(key, (l.clone(), frame));
        Some(l)
    }

    /// Size of `text` laid out `width` wide (one line: its natural width).
    pub fn measure(&self, text: &str, style: TextStyle, width: f32) -> TextSize {
        let Some(l) = self.layout(text, &style, width) else {
            return TextSize::default();
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: a COM call into a local.
        if unsafe { l.GetMetrics(&mut m) }.is_err() {
            return TextSize::default();
        }
        TextSize {
            w: m.widthIncludingTrailingWhitespace.ceil(),
            h: m.height.ceil(),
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
        let Some(l) = self.layout(text, &style, 100_000.0) else {
            return vec![0.0];
        };
        let n = text.encode_utf16().count();
        let mut out = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let (mut x, mut y) = (0.0f32, 0.0f32);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            // SAFETY: a COM call into locals.
            let _ = unsafe { l.HitTestTextPosition(i as u32, false, &mut x, &mut y, &mut m) };
            out.push(x);
        }
        out
    }

    // ---- frame --------------------------------------------------------

    /// Plays a frame. Returns false when the device was lost (it is rebuilt
    /// on the next frame; the caller should draw again).
    pub fn render(&mut self, clear: Color, cmds: &[Cmd]) -> bool {
        self.frame.set(self.frame.get() + 1);
        if self.ensure_target().is_err() {
            self.dev = None;
            return false;
        }
        let ok = match self.dev.as_ref() {
            // SAFETY: drawing on a live context between BeginDraw/EndDraw.
            Some(dev) => unsafe { self.play(dev, clear, cmds) },
            None => false,
        };
        if !ok {
            self.dev = None;
        }
        // drop text layouts not used for a while
        let frame = self.frame.get();
        self.layouts
            .borrow_mut()
            .retain(|_, (_, used)| frame.saturating_sub(*used) < 90);
        ok
    }

    unsafe fn play(&self, dev: &Device, clear: Color, cmds: &[Cmd]) -> bool {
        let ctx = &dev.ctx;
        // SAFETY: COM calls on live objects owned by `dev`.
        unsafe {
            ctx.BeginDraw();
            ctx.SetTransform(&Matrix3x2::identity());
            ctx.Clear(Some(&color(clear)));
            self.draw_cmds(dev, cmds);
            if ctx.EndDraw(None, None).is_err() {
                return false;
            }
            let hr = dev.swap.Present(1, DXGI_PRESENT(0));
            !(hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET)
        }
    }

    /// Plays commands on the current target (between BeginDraw/EndDraw).
    unsafe fn draw_cmds(&self, dev: &Device, cmds: &[Cmd]) {
        let ctx = &dev.ctx;
        // SAFETY (whole fn): COM calls on live objects owned by `dev` and
        // `self`; every struct passed is a local alive for its call.
        unsafe {
            let mut clips = 0usize;
            for c in cmds {
                match c {
                    Cmd::Fill { r, radius, paint } => {
                        if let Some(b) = self.brush(dev, paint) {
                            if *radius > 0.0 {
                                ctx.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: rect_f(r),
                                        radiusX: *radius,
                                        radiusY: *radius,
                                    },
                                    &b,
                                );
                            } else {
                                ctx.FillRectangle(&rect_f(r), &b);
                            }
                        }
                    }
                    Cmd::Outline { r, radius, stroke } => {
                        dev.brush.SetColor(&color(stroke.color));
                        let rr = D2D1_ROUNDED_RECT {
                            rect: rect_f(&r.inset(stroke.width / 2.0)),
                            radiusX: (*radius - stroke.width / 2.0).max(0.0),
                            radiusY: (*radius - stroke.width / 2.0).max(0.0),
                        };
                        ctx.DrawRoundedRectangle(
                            &rr,
                            &dev.brush,
                            stroke.width,
                            self.style(stroke.dash),
                        );
                    }
                    Cmd::Line { a, b, stroke } => {
                        dev.brush.SetColor(&color(stroke.color));
                        ctx.DrawLine(
                            pt(a.0, a.1),
                            pt(b.0, b.1),
                            &dev.brush,
                            stroke.width,
                            self.style(stroke.dash),
                        );
                    }
                    Cmd::Circle { c, r, fill, stroke } => {
                        let e = D2D1_ELLIPSE {
                            point: d2pt(c.0, c.1),
                            radiusX: *r,
                            radiusY: *r,
                        };
                        if let Some(p) = fill
                            && let Some(b) = self.brush(dev, p)
                        {
                            ctx.FillEllipse(&e, &b);
                        }
                        if let Some(s) = stroke {
                            dev.brush.SetColor(&color(s.color));
                            ctx.DrawEllipse(&e, &dev.brush, s.width, self.style(s.dash));
                        }
                    }
                    Cmd::Text {
                        text,
                        r,
                        style,
                        color: c,
                    } => {
                        if let Some(l) = self.layout(text, style, r.w) {
                            let mut y = r.y;
                            if style.vcenter {
                                let mut m = DWRITE_TEXT_METRICS::default();
                                if l.GetMetrics(&mut m).is_ok() {
                                    y = r.y + (r.h - m.height) / 2.0;
                                }
                            }
                            dev.brush.SetColor(&color(*c));
                            ctx.DrawTextLayout(
                                pt(r.x, y),
                                &l,
                                &dev.brush,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }
                    Cmd::Glyph {
                        ch,
                        r,
                        size,
                        color: c,
                    } => {
                        let style = TextStyle::new(Font::Icons, *size).align(Align::Middle);
                        let s = ch.to_string();
                        if let Some(l) = self.layout(&s, &style, r.w) {
                            let mut m = DWRITE_TEXT_METRICS::default();
                            let _ = l.GetMetrics(&mut m);
                            dev.brush.SetColor(&color(*c));
                            ctx.DrawTextLayout(
                                pt(r.x, r.y + (r.h - m.height) / 2.0),
                                &l,
                                &dev.brush,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }
                    }
                    Cmd::Path {
                        d,
                        fill,
                        stroke,
                        stroke_paint,
                    } => {
                        if let Some(g) = self.path(d) {
                            if let Some(p) = fill
                                && let Some(b) = self.brush(dev, p)
                            {
                                ctx.FillGeometry(&g, &b, None);
                            }
                            if let Some(s) = stroke {
                                let paint = stroke_paint.clone().unwrap_or(Paint::Solid(s.color));
                                if let Some(b) = self.brush(dev, &paint) {
                                    ctx.DrawGeometry(&g, &b, s.width, self.style(s.dash));
                                }
                            }
                        }
                    }
                    Cmd::Transform(t) => {
                        let m = match t {
                            Some((x, y, s)) => Matrix3x2 {
                                M11: *s,
                                M12: 0.0,
                                M21: 0.0,
                                M22: *s,
                                M31: *x,
                                M32: *y,
                            },
                            None => Matrix3x2::identity(),
                        };
                        ctx.SetTransform(&m);
                    }
                    Cmd::PushClip(r) => {
                        ctx.PushAxisAlignedClip(&rect_f(r), D2D1_ANTIALIAS_MODE_ALIASED);
                        clips += 1;
                    }
                    Cmd::PopClip => {
                        if clips > 0 {
                            ctx.PopAxisAlignedClip();
                            clips -= 1;
                        }
                    }
                    Cmd::Glow { items, sigma } => self.glow(dev, items, *sigma),
                    Cmd::Group { id, cmds } => self.group(dev, *id, cmds),
                }
            }
            while clips > 0 {
                ctx.PopAxisAlignedClip();
                clips -= 1;
            }
        }
    }

    /// Draws a group from its recorded command list; records it first when
    /// the group is new or its commands changed.
    unsafe fn group(&self, dev: &Device, id: u64, cmds: &Rc<Vec<Cmd>>) {
        let ctx = &dev.ctx;
        // SAFETY: COM calls on live objects; the target is switched to a
        // command list and back to the back buffer within this call.
        unsafe {
            let key = Rc::as_ptr(cmds) as usize;
            let cached = dev
                .groups
                .borrow()
                .get(&id)
                .filter(|(k, _)| *k == key)
                .map(|(_, l)| l.clone());
            let list = match cached {
                Some(l) => l,
                None => {
                    let Some(back) = dev.back.as_ref() else {
                        return;
                    };
                    let Ok(list) = ctx.CreateCommandList() else {
                        return;
                    };
                    let mut m = Matrix3x2::default();
                    ctx.GetTransform(&mut m);
                    ctx.SetTarget(&list);
                    ctx.SetTransform(&Matrix3x2::identity());
                    self.draw_cmds(dev, cmds);
                    let closed = list.Close().is_ok();
                    ctx.SetTarget(back);
                    ctx.SetTransform(&m);
                    if !closed {
                        return;
                    }
                    dev.groups.borrow_mut().insert(id, (key, list.clone()));
                    list
                }
            };
            ctx.DrawImage(
                &list,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
        }
    }

    fn style(&self, dash: Dash) -> &ID2D1StrokeStyle {
        match dash {
            Dash::None => &self.round,
            Dash::Icon => &self.dash_icon,
            Dash::Lasso => &self.dash_lasso,
        }
    }

    /// A brush for `p`: the shared solid brush, or a cached gradient brush
    /// (by its stops) moved to the paint's points. Gradient brushes made
    /// anew every frame made the process grow (measured 2026-12-08).
    fn brush(&self, dev: &Device, p: &Paint) -> Option<ID2D1Brush> {
        let key = |kind: u32, stops: &[(f32, Color)]| -> Vec<u32> {
            std::iter::once(kind)
                .chain(stops.iter().flat_map(|(at, c)| [at.to_bits(), c.0]))
                .collect()
        };
        // SAFETY: COM calls on live objects; the stop array is a local.
        unsafe {
            let make_stops = |s: &[(f32, Color)]| -> Option<ID2D1GradientStopCollection> {
                let v: Vec<D2D1_GRADIENT_STOP> = s
                    .iter()
                    .map(|(at, c)| D2D1_GRADIENT_STOP {
                        position: *at,
                        color: color(*c),
                    })
                    .collect();
                ID2D1RenderTarget::CreateGradientStopCollection(
                    &dev.ctx,
                    &v,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )
                .ok()
            };
            let mut cache = dev.gradients.borrow_mut();
            if cache.len() > 256 {
                cache.clear();
            }
            match p {
                Paint::Solid(c) => {
                    dev.brush.SetColor(&color(*c));
                    dev.brush.cast().ok()
                }
                Paint::Linear { a, b, stops } => {
                    let k = key(1, stops);
                    if !cache.contains_key(&k) {
                        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: d2pt(a.0, a.1),
                            endPoint: d2pt(b.0, b.1),
                        };
                        let br = dev
                            .ctx
                            .CreateLinearGradientBrush(&props, None, &make_stops(stops)?)
                            .ok()?;
                        cache.insert(k.clone(), br.cast().ok()?);
                    }
                    let br = cache.get(&k)?;
                    let lin: ID2D1LinearGradientBrush = br.cast().ok()?;
                    lin.SetStartPoint(d2pt(a.0, a.1));
                    lin.SetEndPoint(d2pt(b.0, b.1));
                    Some(br.clone())
                }
                Paint::Radial { c, rx, ry, stops } => {
                    let k = key(2, stops);
                    if !cache.contains_key(&k) {
                        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                            center: d2pt(c.0, c.1),
                            gradientOriginOffset: d2pt(0.0, 0.0),
                            radiusX: *rx,
                            radiusY: *ry,
                        };
                        let br = dev
                            .ctx
                            .CreateRadialGradientBrush(&props, None, &make_stops(stops)?)
                            .ok()?;
                        cache.insert(k.clone(), br.cast().ok()?);
                    }
                    let br = cache.get(&k)?;
                    let rad: ID2D1RadialGradientBrush = br.cast().ok()?;
                    rad.SetCenter(d2pt(c.0, c.1));
                    rad.SetRadiusX(*rx);
                    rad.SetRadiusY(*ry);
                    Some(br.clone())
                }
            }
        }
    }

    /// The geometry of SVG path data (made once per string).
    fn path(&self, d: &'static str) -> Option<ID2D1PathGeometry> {
        if let Some(g) = self.paths.borrow().get(d) {
            return g.clone();
        }
        let g = svgpath::parse(d).and_then(|segs| self.build(&segs).ok());
        self.paths.borrow_mut().insert(d, g.clone());
        g
    }

    fn build(&self, segs: &[Seg]) -> Result<ID2D1PathGeometry> {
        // SAFETY: COM calls on live objects; the segment structs are locals.
        unsafe {
            let g = ID2D1Factory::CreatePathGeometry(&self.factory)?;
            let sink = g.Open()?;
            let mut open = false;
            for s in segs {
                match *s {
                    Seg::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(d2pt(x, y), D2D1_FIGURE_BEGIN_FILLED);
                        open = true;
                    }
                    Seg::Line(x, y) => sink.AddLine(d2pt(x, y)),
                    Seg::Cubic(x1, y1, x2, y2, x, y) => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: d2pt(x1, y1),
                        point2: d2pt(x2, y2),
                        point3: d2pt(x, y),
                    }),
                    Seg::Arc {
                        rx,
                        ry,
                        rot,
                        large,
                        sweep,
                        x,
                        y,
                    } => sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: d2pt(x, y),
                        size: D2D_SIZE_F {
                            width: rx,
                            height: ry,
                        },
                        rotationAngle: rot,
                        sweepDirection: if sweep {
                            D2D1_SWEEP_DIRECTION_CLOCKWISE
                        } else {
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                        },
                        arcSize: if large {
                            D2D1_ARC_SIZE_LARGE
                        } else {
                            D2D1_ARC_SIZE_SMALL
                        },
                    }),
                    Seg::Close => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                    }
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            Ok(g)
        }
    }

    /// Rounded rectangles drawn into a reused offscreen bitmap, blurred on
    /// the GPU and drawn back (the keyboard's light around its caps, the
    /// board's shadow). Transforms are scale + offset only.
    unsafe fn glow(&self, dev: &Device, items: &[(Rect, f32, Color)], sigma: f32) {
        let ctx = &dev.ctx;
        if items.is_empty() {
            return;
        }
        // SAFETY: COM calls on live objects; the target is switched to the
        // offscreen bitmap and back to the back buffer within this call.
        unsafe {
            let Some(back) = dev.back.as_ref() else {
                return;
            };
            let mut m = Matrix3x2::default();
            ctx.GetTransform(&mut m);
            let s = m.M11.abs().max(1e-3);
            let sig = sigma * s;
            let pad = 3.0 * sig + 2.0;
            // bounding box in DIPs
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for (r, _, _) in items {
                x0 = x0.min(r.x * s + m.M31);
                y0 = y0.min(r.y * s + m.M32);
                x1 = x1.max(r.right() * s + m.M31);
                y1 = y1.max(r.bottom() * s + m.M32);
            }
            let (bx, by) = ((x0 - pad).floor(), (y0 - pad).floor());
            let (bw, bh) = (x1 + pad - bx, y1 + pad - by);
            let px = |v: f32| (v * self.scale).ceil().max(1.0) as u32;
            let (need_w, need_h) = (px(bw), px(bh));
            let mut slot = dev.glow_bmp.borrow_mut();
            let fits = slot
                .as_ref()
                .is_some_and(|(_, w, h)| *w >= need_w && *h >= need_h);
            if !fits {
                let (w, h) = slot.as_ref().map_or((0, 0), |(_, w, h)| (*w, *h));
                let (w, h) = (w.max(need_w), h.max(need_h));
                let dpi = 96.0 * self.scale;
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    ..Default::default()
                };
                let Ok(bmp) = ctx.CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    None,
                    0,
                    &props,
                ) else {
                    return;
                };
                *slot = Some((bmp, w, h));
            }
            let Some((bmp, _, _)) = slot.as_ref() else {
                return;
            };
            ctx.SetTarget(bmp);
            ctx.Clear(Some(&color(Color::TRANSPARENT)));
            ctx.SetTransform(&Matrix3x2 {
                M31: m.M31 - bx,
                M32: m.M32 - by,
                ..m
            });
            for (r, radius, c) in items {
                dev.brush.SetColor(&color(*c));
                ctx.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect_f(r),
                        radiusX: *radius,
                        radiusY: *radius,
                    },
                    &dev.brush,
                );
            }
            ctx.SetTarget(back);
            ctx.SetTransform(&Matrix3x2::identity());
            dev.blur.SetInput(0, bmp, true);
            let _ = dev.blur.SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sig.to_le_bytes(),
            );
            if let Ok(out) = dev.blur.GetOutput() {
                ctx.DrawImage(
                    &out,
                    Some(&d2pt(bx, by)),
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
            }
            ctx.SetTransform(&m);
        }
    }
}
