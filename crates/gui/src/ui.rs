//! A small immediate-mode toolkit on top of `gfx`: every frame the pages
//! describe the UI again; widgets draw themselves into `Cmd` layers and
//! report what happened to them. Nothing is redrawn without a reason
//! (input, a timer, a reply from the service).
//!
//! Layers: 0 page, 1 popups (lists, colour picker), 2 modal dialog,
//! 3 tooltip. Input goes to the topmost layer under the mouse (a modal
//! dialog takes all input).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use crate::geom::Rect;
use crate::gfx::{Align, Cmd, Font, Gfx, Paint, Stroke, TextStyle};
use crate::theme::{Color, Palette};

pub type Id = u64;

pub fn id(h: impl Hash) -> Id {
    let mut s = DefaultHasher::new();
    h.hash(&mut s);
    s.finish()
}

pub const LAYER_PAGE: usize = 0;
pub const LAYER_POPUP: usize = 1;
pub const LAYER_MODAL: usize = 2;
pub const LAYER_TIP: usize = 3;

/// One key event of the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub vk: u16,
    /// Extended-key flag (right Ctrl/Alt, numpad Enter, navigation block).
    pub ext: bool,
    pub scan: u16,
    pub up: bool,
    pub repeat: bool,
}

/// Input gathered since the last frame (UI units).
#[derive(Default, Debug)]
pub struct Input {
    pub mouse: (f32, f32),
    pub inside: bool,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub double: bool,
    pub wheel: f32,
    pub keys: Vec<Key>,
    pub chars: Vec<char>,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    /// The window lost the keyboard focus (forget held keys).
    pub blur: bool,
}

impl Input {
    /// Forget the one-shot events after a frame used them.
    pub fn consumed(&mut self) {
        self.pressed = false;
        self.released = false;
        self.double = false;
        self.wheel = 0.0;
        self.keys.clear();
        self.chars.clear();
        self.blur = false;
    }
    /// A key-down of `vk` this frame (taken, so nobody else sees it).
    pub fn take_key(&mut self, vk: u16) -> bool {
        match self.keys.iter().position(|k| k.vk == vk && !k.up) {
            Some(i) => {
                self.keys.remove(i);
                true
            }
            None => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CursorKind {
    #[default]
    Arrow,
    Hand,
    Text,
    Cross,
}

/// A text field being edited.
#[derive(Clone, Debug, Default)]
struct Edit {
    id: Id,
    /// UTF-16 positions.
    caret: usize,
    anchor: usize,
    scroll: f32,
}

/// State kept between frames.
#[derive(Default)]
pub struct UiState {
    pub active: Option<Id>,
    pub focus: Option<Id>,
    /// Focus left this field in the last frame (commit its value).
    blurred: Option<Id>,
    popup: Option<Id>,
    popup_rect: Rect,
    popup_opener: Rect,
    modal: bool,
    scroll: HashMap<Id, f32>,
    content: HashMap<Id, f32>,
    /// Scrollbar thumb drag: (area, grab offset).
    thumb: Option<(Id, f32)>,
    edit: Option<Edit>,
    /// Text of fields that are being edited (number fields).
    buffers: HashMap<Id, String>,
    hover: Option<(Id, Instant)>,
    /// Colour picker drag target: 0 square, 1 hue bar.
    pick_drag: u8,
    /// Hue of the open colour picker (kept while S or V is 0).
    pick_hue: f32,
}

pub struct Ui<'a> {
    pub gfx: &'a Gfx,
    pub pal: Palette,
    pub inp: &'a mut Input,
    pub st: &'a mut UiState,
    pub view: Rect,
    layers: [Vec<Cmd>; 4],
    pub layer: usize,
    clips: Vec<Rect>,
    input_layer: usize,
    pub cursor: CursorKind,
    /// Something changed: draw another frame.
    pub repaint: bool,
    /// Wants the next frame after this long (animation, tooltip delay).
    pub wake: Option<Duration>,
    next_popup: Option<(Rect, Rect)>,
    next_modal: bool,
    focus_claimed: bool,
    tip: Option<(String, Rect)>,
    hovered_id: Option<Id>,
}

// sizes (1 rem = 14 units, as 1.3)
pub const REM: f32 = 14.0;
pub const RADIUS: f32 = 4.0;

pub fn body() -> TextStyle {
    TextStyle::new(Font::Text, REM)
}
pub fn small() -> TextStyle {
    TextStyle::new(Font::Text, 12.0)
}
pub fn semibold() -> TextStyle {
    TextStyle::new(Font::Semibold, REM)
}
pub fn heading_style() -> TextStyle {
    TextStyle::new(Font::Bold, 11.0)
}

/// A finished frame.
pub struct Frame {
    pub cmds: Vec<Cmd>,
    pub repaint: bool,
    pub wake: Option<Duration>,
    pub cursor: CursorKind,
}

/// What a widget saw this frame.
#[derive(Clone, Copy, Default, Debug)]
pub struct Resp {
    pub hovered: bool,
    pub pressed: bool,
    pub held: bool,
    pub clicked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    Normal,
    Primary,
    Ghost,
    /// Red on hover (delete).
    Danger,
    /// Filled red (confirming a destructive action).
    DangerFill,
}

impl<'a> Ui<'a> {
    pub fn new(
        gfx: &'a Gfx,
        pal: Palette,
        inp: &'a mut Input,
        st: &'a mut UiState,
        view: Rect,
    ) -> Ui<'a> {
        let (mx, my) = inp.mouse;
        let input_layer = if st.modal {
            LAYER_MODAL
        } else if st.popup.is_some() && st.popup_rect.contains(mx, my) {
            LAYER_POPUP
        } else {
            LAYER_PAGE
        };
        Ui {
            gfx,
            pal,
            inp,
            st,
            view,
            layers: Default::default(),
            layer: LAYER_PAGE,
            clips: Vec::new(),
            input_layer,
            cursor: CursorKind::Arrow,
            repaint: false,
            wake: None,
            next_popup: None,
            next_modal: false,
            focus_claimed: false,
            tip: None,
            hovered_id: None,
        }
    }

    /// Ends the frame: the commands of all layers in drawing order.
    pub fn finish(mut self) -> Frame {
        let (mx, my) = self.inp.mouse;
        // popups: close on a press outside them and outside their opener
        match self.next_popup {
            Some((r, opener)) => {
                if self.inp.pressed && !r.contains(mx, my) && !opener.contains(mx, my) {
                    self.st.popup = None;
                    self.repaint = true;
                } else {
                    self.st.popup_rect = r;
                    self.st.popup_opener = opener;
                }
            }
            None => self.st.popup = None,
        }
        if self.st.modal != self.next_modal {
            self.repaint = true;
        }
        self.st.modal = self.next_modal;
        // focus: a press anywhere else takes it away
        self.st.blurred = None;
        if self.inp.pressed && !self.focus_claimed && self.st.focus.is_some() {
            self.st.blurred = self.st.focus.take();
            self.st.edit = None;
            self.repaint = true;
        }
        if self.inp.released {
            self.st.active = None;
            self.st.thumb = None;
            self.st.pick_drag = 0;
        }
        // tooltip after the mouse rests on a widget
        match (self.hovered_id, self.st.hover) {
            (Some(h), Some((old, _))) if h == old => {}
            (Some(h), _) => {
                self.st.hover = Some((h, Instant::now()));
                self.wake_in(Duration::from_millis(600));
            }
            (None, _) => self.st.hover = None,
        }
        if let Some((text, anchor)) = self.tip.take() {
            self.draw_tip(&text, anchor);
        }
        let [a, b, c, d] = self.layers;
        let mut cmds = a;
        cmds.extend(b);
        cmds.extend(c);
        cmds.extend(d);
        Frame {
            cmds,
            repaint: self.repaint,
            wake: self.wake,
            cursor: self.cursor,
        }
    }

    pub fn wake_in(&mut self, d: Duration) {
        self.wake = Some(self.wake.map_or(d, |w| w.min(d)));
    }

    // ---- drawing --------------------------------------------------------

    pub fn push(&mut self, c: Cmd) {
        self.layers[self.layer].push(c);
    }

    pub fn fill(&mut self, r: Rect, radius: f32, c: Color) {
        if c.a() > 0 {
            self.push(Cmd::Fill {
                r,
                radius,
                paint: Paint::Solid(c),
            });
        }
    }

    pub fn outline(&mut self, r: Rect, radius: f32, width: f32, c: Color) {
        self.push(Cmd::Outline {
            r,
            radius,
            stroke: Stroke::new(width, c),
        });
    }

    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: Color) {
        self.push(Cmd::Line {
            a,
            b,
            stroke: Stroke::new(width, c),
        });
    }

    pub fn text(&mut self, r: Rect, s: &str, style: TextStyle, c: Color) {
        if !s.is_empty() {
            self.push(Cmd::Text {
                text: s.to_owned(),
                r,
                style,
                color: c,
            });
        }
    }

    pub fn glyph(&mut self, r: Rect, ch: char, size: f32, c: Color) {
        self.push(Cmd::Glyph {
            ch,
            r,
            size,
            color: c,
        });
    }

    /// Wrapped text from (x, y), `w` wide; returns its height.
    pub fn para(&mut self, x: f32, y: f32, w: f32, s: &str, style: TextStyle, c: Color) -> f32 {
        let style = style.wrapped();
        let h = self.gfx.measure(s, style, w).h;
        self.text(Rect::new(x, y, w, h), s, style, c);
        h
    }

    pub fn measure(&self, s: &str, style: TextStyle) -> f32 {
        self.gfx.measure(s, style, 100_000.0).w
    }

    pub fn para_height(&self, w: f32, s: &str, style: TextStyle) -> f32 {
        self.gfx.measure(s, style.wrapped(), w).h
    }

    /// Section heading (upper case, small, muted), like 1.3's h3.
    pub fn heading(&mut self, r: Rect, s: &str) {
        let c = self.pal.muted;
        self.text(r, &s.to_uppercase(), heading_style(), c);
    }

    pub fn push_clip(&mut self, r: Rect) {
        let r = match self.clips.last() {
            Some(c) => r.clip(c),
            None => r,
        };
        self.clips.push(r);
        self.push(Cmd::PushClip(r));
    }

    pub fn pop_clip(&mut self) {
        self.clips.pop();
        self.push(Cmd::PopClip);
    }

    // ---- interaction ----------------------------------------------------

    fn mouse_in(&self, r: &Rect) -> bool {
        let (x, y) = self.inp.mouse;
        self.inp.inside
            && r.contains(x, y)
            && self.layer == self.input_layer
            && self.clips.last().is_none_or(|c| c.contains(x, y))
    }

    /// Hover/press/click logic of a widget with `id` at `r`.
    pub fn interact(&mut self, id: Id, r: Rect, enabled: bool) -> Resp {
        let inside = enabled && self.mouse_in(&r);
        let mut resp = Resp {
            hovered: inside && self.st.active.is_none_or(|a| a == id),
            ..Resp::default()
        };
        if resp.hovered {
            self.hovered_id = Some(id);
        }
        if resp.hovered && self.inp.pressed {
            self.st.active = Some(id);
            resp.pressed = true;
            self.repaint = true;
        }
        if self.st.active == Some(id) {
            resp.held = self.inp.down;
            if self.inp.released {
                resp.clicked = inside;
                self.repaint = true;
            }
        }
        resp
    }

    /// Shows `text` near `r` after the mouse rested on widget `id`.
    pub fn tooltip(&mut self, id: Id, r: Rect, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some((h, since)) = self.st.hover
            && h == id
            && self.hovered_id == Some(id)
        {
            if since.elapsed() >= Duration::from_millis(550) {
                self.tip = Some((text.to_owned(), r));
            } else {
                self.wake_in(Duration::from_millis(600));
            }
        }
    }

    fn draw_tip(&mut self, text: &str, anchor: Rect) {
        let style = small().wrapped();
        let w = self.measure(text, small()).min(320.0) + 2.0;
        let h = self.gfx.measure(text, style, w).h;
        let mut r = Rect::new(anchor.x, anchor.bottom() + 6.0, w + 16.0, h + 10.0);
        if r.right() > self.view.right() - 4.0 {
            r.x = self.view.right() - 4.0 - r.w;
        }
        if r.bottom() > self.view.bottom() - 4.0 {
            r.y = anchor.y - 6.0 - r.h;
        }
        r.x = r.x.max(4.0);
        let saved = self.layer;
        self.layer = LAYER_TIP;
        let (bg, line, fg) = (
            self.pal.panel.with_alpha(0xFF),
            self.pal.line,
            self.pal.text,
        );
        self.fill(r.offset(0.0, 2.0), 6.0, self.pal.shadow.fade(0.35));
        self.fill(r, 5.0, bg);
        self.outline(r, 5.0, 1.0, line);
        self.text(r.inset_xy(8.0, 5.0), text, style, fg);
        self.layer = saved;
    }

    // ---- popups and dialogs ------------------------------------------------

    pub fn popup_open(&self, id: Id) -> bool {
        self.st.popup == Some(id)
    }

    pub fn open_popup(&mut self, id: Id) {
        self.st.popup = Some(id);
        // input goes to the popup from the next frame on
        self.st.popup_rect = Rect::default();
        self.repaint = true;
    }

    pub fn close_popup(&mut self) {
        self.st.popup = None;
        self.repaint = true;
    }

    /// Draws into the popup layer while `f` runs; `r` is the popup's area,
    /// `opener` the widget that opened it (pressing it does not close).
    pub fn in_popup<R>(&mut self, r: Rect, opener: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
        let saved = (self.layer, std::mem::take(&mut self.clips));
        self.layer = LAYER_POPUP;
        self.next_popup = Some((r, opener));
        // a popup opened this frame takes input from the next one
        if self.st.popup_rect == Rect::default() {
            self.st.popup_rect = r;
        }
        let out = f(self);
        (self.layer, self.clips) = saved;
        out
    }

    /// Draws into the modal layer (dims the page, takes all input).
    pub fn in_modal<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R {
        let saved = (self.layer, std::mem::take(&mut self.clips));
        self.layer = LAYER_MODAL;
        self.next_modal = true;
        let dim = self.pal.shadow.fade(0.55);
        let view = self.view;
        self.fill(view, 0.0, dim);
        let out = f(self);
        (self.layer, self.clips) = saved;
        out
    }

    pub fn modal_open(&self) -> bool {
        self.st.modal
    }

    // ---- scroll areas -------------------------------------------------------

    /// Starts a vertical scroll area: returns the y offset to add to content
    /// positions. Call `end_scroll` with the content's bottom.
    pub fn begin_scroll(&mut self, id: Id, r: Rect) -> f32 {
        let content = self.st.content.get(&id).copied().unwrap_or(r.h);
        let max = (content - r.h).max(0.0);
        let mut off = self
            .st
            .scroll
            .get(&id)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, max);
        if self.mouse_in(&r) && self.inp.wheel != 0.0 && max > 0.0 {
            off = (off - self.inp.wheel * 48.0).clamp(0.0, max);
            self.inp.wheel = 0.0;
            self.repaint = true;
        }
        self.st.scroll.insert(id, off);
        self.push_clip(r);
        -off
    }

    /// Ends a scroll area; `bottom` is where its content ended (with the
    /// offset applied).
    pub fn end_scroll(&mut self, id: Id, r: Rect, bottom: f32) {
        self.pop_clip();
        let off = self.st.scroll.get(&id).copied().unwrap_or(0.0);
        let content = bottom + off - r.y;
        let old = self.st.content.insert(id, content);
        if old.is_none_or(|o| (o - content).abs() > 0.5) {
            self.repaint = true;
        }
        if content <= r.h + 0.5 {
            return;
        }
        // scrollbar
        let track = Rect::new(r.right() - 6.0, r.y + 2.0, 4.0, r.h - 4.0);
        let th = (track.h * r.h / content).max(24.0);
        let max = content - r.h;
        let ty = track.y + (track.h - th) * (off / max);
        let thumb = Rect::new(track.x, ty, track.w, th);
        let tid = id ^ 0x5C_0011;
        let resp = self.interact(tid, thumb.grow(3.0), true);
        if resp.pressed {
            self.st.thumb = Some((id, self.inp.mouse.1 - ty));
        }
        if let Some((sid, grab)) = self.st.thumb
            && sid == id
            && self.inp.down
        {
            let ny = (self.inp.mouse.1 - grab - track.y).clamp(0.0, track.h - th);
            let noff = ny / (track.h - th).max(1.0) * max;
            if (noff - off).abs() > 0.1 {
                self.st.scroll.insert(id, noff);
                self.repaint = true;
            }
        }
        let c = if resp.hovered || self.st.thumb.is_some_and(|t| t.0 == id) {
            self.pal.muted
        } else {
            self.pal.scrollbar
        };
        self.fill(thumb, 2.0, c);
    }

    // ---- widgets --------------------------------------------------------------

    fn button_colors(&self, kind: Btn, on: bool, hot: bool) -> (Color, Color, Color) {
        let p = &self.pal;
        match kind {
            Btn::Primary => {
                let bg = if hot {
                    p.accent.mix(Color::WHITE, 0.15)
                } else {
                    p.accent
                };
                (bg, bg, p.on_accent)
            }
            Btn::DangerFill => {
                let bg = if hot {
                    p.bad.mix(Color::WHITE, 0.15)
                } else {
                    p.bad
                };
                (bg, bg, Color::WHITE)
            }
            Btn::Ghost => {
                let bg = if on {
                    p.accent.fade(0.18)
                } else if hot {
                    p.button_hover.fade(0.8)
                } else {
                    Color::TRANSPARENT
                };
                let line = if on {
                    p.accent
                } else if hot {
                    p.button_line_hover
                } else {
                    Color::TRANSPARENT
                };
                (bg, line, p.text)
            }
            Btn::Normal | Btn::Danger => {
                let bg = if on {
                    p.accent.fade(0.22).mix(p.button, 0.0)
                } else if hot {
                    p.button_hover
                } else {
                    p.button
                };
                let line = if on {
                    p.accent
                } else if hot && kind == Btn::Danger {
                    p.bad
                } else if hot {
                    p.button_line_hover
                } else {
                    p.line
                };
                let fg = if hot && kind == Btn::Danger {
                    p.bad
                } else {
                    p.text
                };
                (bg, line, fg)
            }
        }
    }

    /// A push button; true when clicked.
    pub fn button(&mut self, id: Id, r: Rect, label: &str, kind: Btn, enabled: bool) -> bool {
        self.button_on(id, r, label, kind, enabled, false)
    }

    pub fn button_on(
        &mut self,
        id: Id,
        r: Rect,
        label: &str,
        kind: Btn,
        enabled: bool,
        on: bool,
    ) -> bool {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let (bg, line, fg) = self.button_colors(kind, on, resp.hovered);
        let fade = if enabled { 1.0 } else { 0.4 };
        self.fill(r, RADIUS, bg.fade(fade));
        if line.a() > 0 {
            self.outline(r, RADIUS, 1.0, line.fade(fade));
        }
        let style = if matches!(kind, Btn::Primary | Btn::DangerFill) {
            semibold()
        } else {
            body()
        }
        .align(Align::Middle)
        .trimmed();
        self.text(r.inset_xy(8.0, 0.0), label, style, fg.fade(fade));
        resp.clicked
    }

    /// Width a button needs for `label`.
    pub fn button_w(&self, label: &str, primary: bool) -> f32 {
        let style = if primary { semibold() } else { body() };
        self.measure(label, style) + 26.0
    }

    /// A square button with a Fluent icon glyph.
    pub fn icon_button(
        &mut self,
        id: Id,
        r: Rect,
        glyph: char,
        enabled: bool,
        on: bool,
        tip: &str,
    ) -> bool {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let (bg, line, fg) = self.button_colors(Btn::Ghost, on, resp.hovered);
        self.fill(r, RADIUS, bg);
        if line.a() > 0 {
            self.outline(r, RADIUS, 1.0, line);
        }
        let fade = if enabled { 1.0 } else { 0.4 };
        self.glyph(r, glyph, 16.0, fg.fade(fade));
        self.tooltip(id, r, tip);
        resp.clicked
    }

    /// Segmented buttons; the index clicked.
    pub fn seg(
        &mut self,
        id: Id,
        r: Rect,
        items: &[&str],
        sel: Option<usize>,
        enabled: bool,
    ) -> Option<usize> {
        let n = items.len().max(1);
        let w = r.w / n as f32;
        let mut out = None;
        let p = self.pal;
        let fade = if enabled { 1.0 } else { 0.4 };
        self.fill(r, RADIUS, p.button.fade(fade));
        for (i, label) in items.iter().enumerate() {
            let cell = Rect::new(r.x + w * i as f32, r.y, w, r.h);
            let resp = self.interact(id.wrapping_add(i as u64 + 1), cell, enabled);
            if resp.hovered {
                self.cursor = CursorKind::Hand;
            }
            let on = sel == Some(i);
            if on {
                self.fill(cell, RADIUS, p.accent.fade(0.22 * fade));
            } else if resp.hovered {
                self.fill(cell, RADIUS, p.button_hover);
            }
            if i > 0 {
                self.line(
                    (cell.x, r.y + 1.0),
                    (cell.x, r.bottom() - 1.0),
                    1.0,
                    p.line.fade(fade),
                );
            }
            self.text(
                cell.inset_xy(6.0, 0.0),
                label,
                body().align(Align::Middle).trimmed(),
                p.text.fade(fade),
            );
            if resp.clicked {
                out = Some(i);
            }
        }
        self.outline(r, RADIUS, 1.0, p.line.fade(fade));
        if let Some(i) = sel {
            let cell = Rect::new(r.x + w * i as f32, r.y, w, r.h);
            self.outline(cell, RADIUS, 1.0, p.accent.fade(fade));
        }
        out
    }

    /// A check box with a label; the new value when toggled.
    pub fn check(
        &mut self,
        id: Id,
        r: Rect,
        label: &str,
        value: bool,
        enabled: bool,
    ) -> Option<bool> {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let p = self.pal;
        let fade = if enabled { 1.0 } else { 0.4 };
        let b = Rect::new(r.x, r.cy() - 8.0, 16.0, 16.0);
        if value {
            let bg = if resp.hovered {
                p.accent.mix(Color::WHITE, 0.12)
            } else {
                p.accent
            };
            self.fill(b, 3.5, bg.fade(fade));
            self.glyph(b, '\u{E73E}', 12.0, p.on_accent.fade(fade));
        } else {
            self.fill(b, 3.5, p.field.fade(fade));
            let line = if resp.hovered {
                p.button_line_hover
            } else {
                p.muted
            };
            self.outline(b, 3.5, 1.0, line.fade(fade));
        }
        let tr = Rect::new(b.right() + 9.0, r.y, (r.w - 25.0).max(0.0), r.h);
        self.text(tr, label, body().trimmed(), p.text.fade(fade));
        resp.clicked.then_some(!value)
    }

    /// A check box whose label wraps; returns (toggle, height used).
    pub fn check_wrapped(
        &mut self,
        id: Id,
        x: f32,
        y: f32,
        w: f32,
        label: &str,
        value: bool,
    ) -> (Option<bool>, f32) {
        let tw = (w - 25.0).max(10.0);
        let h = self.para_height(tw, label, body()).max(20.0);
        let r = Rect::new(x, y, w, h);
        let resp = self.interact(id, r, true);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let p = self.pal;
        let b = Rect::new(x, y + 2.0, 16.0, 16.0);
        if value {
            let bg = if resp.hovered {
                p.accent.mix(Color::WHITE, 0.12)
            } else {
                p.accent
            };
            self.fill(b, 3.5, bg);
            self.glyph(b, '\u{E73E}', 12.0, p.on_accent);
        } else {
            self.fill(b, 3.5, p.field);
            let line = if resp.hovered {
                p.button_line_hover
            } else {
                p.muted
            };
            self.outline(b, 3.5, 1.0, line);
        }
        self.para(x + 25.0, y, tw, label, body(), p.text);
        (resp.clicked.then_some(!value), h)
    }

    /// A slider over 0..=max in whole steps; the new value while dragged.
    pub fn slider(&mut self, id: Id, r: Rect, value: u32, max: u32, enabled: bool) -> Option<u32> {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let p = self.pal;
        let fade = if enabled { 1.0 } else { 0.4 };
        let track = Rect::new(r.x + 8.0, r.cy() - 2.0, (r.w - 16.0).max(1.0), 4.0);
        let frac = if max == 0 {
            0.0
        } else {
            value as f32 / max as f32
        };
        let kx = track.x + track.w * frac;
        self.fill(track, 2.0, p.line.fade(fade));
        self.fill(track.with_w(kx - track.x), 2.0, p.accent.fade(fade));
        // step marks
        if max > 0 && max <= 12 {
            for i in 0..=max {
                let x = track.x + track.w * i as f32 / max as f32;
                self.fill(
                    Rect::new(x - 1.0, track.bottom() + 4.0, 2.0, 3.0),
                    1.0,
                    p.muted.fade(0.5 * fade),
                );
            }
        }
        let knob = if resp.hovered || resp.held { 9.0 } else { 8.0 };
        self.push(Cmd::Circle {
            c: (kx, track.cy()),
            r: knob,
            fill: Some(Paint::Solid(p.accent.fade(fade))),
            stroke: Some(Stroke::new(2.0, p.panel.with_alpha(0xFF))),
        });
        if (resp.pressed || resp.held) && max > 0 {
            let f = ((self.inp.mouse.0 - track.x) / track.w).clamp(0.0, 1.0);
            let v = (f * max as f32).round() as u32;
            if v != value {
                self.repaint = true;
                return Some(v);
            }
        }
        None
    }

    /// A colour swatch; true when clicked.
    pub fn swatch(&mut self, id: Id, r: Rect, c: Color, on: bool, enabled: bool) -> bool {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let fade = if enabled { 1.0 } else { 0.35 };
        if on {
            self.outline(r.grow(2.5), RADIUS + 2.0, 2.0, self.pal.accent.fade(fade));
        }
        self.fill(r, 3.0, c.fade(fade));
        let edge = if resp.hovered {
            self.pal.text.fade(0.55)
        } else {
            self.pal.text.fade(0.17)
        };
        self.outline(r, 3.0, 1.0, edge.fade(fade));
        resp.clicked
    }

    /// Rounded chip; true when clicked.
    pub fn chip(&mut self, id: Id, r: Rect, label: &str, on: bool, enabled: bool) -> bool {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let p = self.pal;
        let fade = if enabled { 1.0 } else { 0.4 };
        let bg = if resp.hovered {
            p.button_hover
        } else {
            p.button
        };
        self.fill(r, r.h / 2.0, bg.fade(fade));
        let line = if on {
            p.accent
        } else if resp.hovered {
            p.button_line_hover
        } else {
            p.line
        };
        self.outline(r, r.h / 2.0, if on { 1.5 } else { 1.0 }, line.fade(fade));
        self.text(
            r.inset_xy(10.0, 0.0),
            label,
            TextStyle::new(Font::Text, 12.5)
                .align(Align::Middle)
                .trimmed(),
            p.text.fade(fade),
        );
        resp.clicked
    }

    pub fn chip_w(&self, label: &str) -> f32 {
        self.measure(label, TextStyle::new(Font::Text, 12.5)) + 22.0
    }

    /// Lays out chips left to right, wrapping; returns the clicked index and
    /// the height used.
    pub fn chips(
        &mut self,
        id: Id,
        x: f32,
        y: f32,
        w: f32,
        items: &[(&str, bool, bool)],
    ) -> (Option<usize>, f32) {
        let h = 26.0;
        let gap = 6.0;
        let (mut cx, mut cy) = (x, y);
        let mut hit = None;
        for (i, (label, on, enabled)) in items.iter().enumerate() {
            let cw = self.chip_w(label).min(w);
            if cx > x && cx + cw > x + w {
                cx = x;
                cy += h + gap;
            }
            if self.chip(
                id.wrapping_add(i as u64 + 1),
                Rect::new(cx, cy, cw, h),
                label,
                *on,
                *enabled,
            ) {
                hit = Some(i);
            }
            cx += cw + gap;
        }
        let used = if items.is_empty() { 0.0 } else { cy + h - y };
        (hit, used)
    }

    pub fn progress(&mut self, r: Rect, frac: f32, c: Color) {
        let line = self.pal.line;
        self.fill(r, r.h / 2.0, line);
        let w = r.w * frac.clamp(0.0, 1.0);
        if w > 0.5 {
            self.fill(r.with_w(w), r.h / 2.0, c);
        }
    }

    /// Position in the current layer, for drawing a background later
    /// (`card_behind`) once the content's height is known.
    pub fn mark(&self) -> usize {
        self.layers[self.layer].len()
    }

    /// Card background inserted at `mark` (behind what was drawn since).
    pub fn card_behind(&mut self, mark: usize, r: Rect) {
        let (bg, line) = (self.pal.panel, self.pal.line);
        let layer = &mut self.layers[self.layer];
        let at = mark.min(layer.len());
        layer.insert(
            at,
            Cmd::Outline {
                r,
                radius: 7.0,
                stroke: Stroke::new(1.0, line),
            },
        );
        layer.insert(
            at,
            Cmd::Fill {
                r,
                radius: 7.0,
                paint: Paint::Solid(bg),
            },
        );
    }

    /// A drop-down list; the index picked.
    pub fn select(
        &mut self,
        id: Id,
        r: Rect,
        items: &[String],
        sel: Option<usize>,
        enabled: bool,
    ) -> Option<usize> {
        self.select_with_hint(id, r, items, sel, enabled, "")
    }

    pub fn select_with_hint(
        &mut self,
        id: Id,
        r: Rect,
        items: &[String],
        sel: Option<usize>,
        enabled: bool,
        hint: &str,
    ) -> Option<usize> {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let p = self.pal;
        let open = self.popup_open(id);
        let fade = if enabled { 1.0 } else { 0.4 };
        self.fill(r, RADIUS, p.field.fade(fade));
        let line = if open {
            p.accent
        } else if resp.hovered {
            p.button_line_hover
        } else {
            p.line
        };
        self.outline(r, RADIUS, 1.0, line.fade(fade));
        let (shown, color) = match sel.and_then(|i| items.get(i)) {
            Some(s) => (s.as_str(), p.text),
            None => (hint, p.muted),
        };
        self.text(
            Rect::new(r.x + 10.0, r.y, r.w - 34.0, r.h),
            shown,
            body().trimmed(),
            color.fade(fade),
        );
        self.glyph(
            Rect::new(r.right() - 26.0, r.y, 18.0, r.h),
            '\u{E70D}',
            10.0,
            p.muted.fade(fade),
        );
        if resp.clicked {
            if open {
                self.close_popup();
            } else {
                self.open_popup(id);
            }
        }
        if !self.popup_open(id) {
            return None;
        }
        // the list
        let row = 30.0;
        let want = row * items.len() as f32 + 8.0;
        let below = self.view.bottom() - r.bottom() - 8.0;
        let above = r.y - self.view.y - 8.0;
        let h = want.min(below.max(above)).max(row + 8.0);
        let y = if want <= below || below >= above {
            r.bottom() + 4.0
        } else {
            r.y - 4.0 - h
        };
        let w = r.w.max(
            items
                .iter()
                .map(|s| self.measure(s, body()) + 34.0)
                .fold(0.0, f32::max)
                .min(self.view.w - 16.0),
        );
        let x = r.x.min(self.view.right() - 8.0 - w).max(8.0);
        let list = Rect::new(x, y, w, h);
        let mut picked = None;
        self.in_popup(list, r, |ui| {
            ui.fill(list.offset(0.0, 3.0), 8.0, p.shadow.fade(0.5));
            ui.fill(list, 7.0, p.panel.with_alpha(0xFF));
            ui.outline(list, 7.0, 1.0, p.line);
            let area = list.inset(4.0);
            let sid = id ^ 0x11_57;
            let off = ui.begin_scroll(sid, area);
            let mut yy = area.y + off;
            for (i, s) in items.iter().enumerate() {
                let rr = Rect::new(area.x, yy, area.w, row);
                let resp = ui.interact(id.wrapping_add(1000 + i as u64), rr, true);
                if resp.hovered {
                    ui.cursor = CursorKind::Hand;
                    ui.fill(rr, 4.0, p.button_hover);
                }
                if sel == Some(i) {
                    ui.fill(
                        Rect::new(rr.x + 2.0, rr.y + 8.0, 3.0, rr.h - 16.0),
                        1.5,
                        p.accent,
                    );
                }
                ui.text(rr.inset_xy(12.0, 0.0), s, body().trimmed(), p.text);
                if resp.clicked {
                    picked = Some(i);
                }
                yy += row;
            }
            ui.end_scroll(sid, area, yy);
        });
        if picked.is_some() || self.inp.take_key(0x1B) {
            self.close_popup();
        }
        picked
    }

    // ---- text fields ------------------------------------------------------------

    /// A one-line text field editing `buf`; reports changes and Enter.
    pub fn text_field(
        &mut self,
        id: Id,
        r: Rect,
        buf: &mut String,
        hint: &str,
        enabled: bool,
    ) -> FieldResp {
        let mut out = FieldResp::default();
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Text;
        }
        let style = body();
        let focused = self.st.focus == Some(id);
        if resp.pressed {
            self.focus_claimed = true;
            if !focused {
                self.st.focus = Some(id);
                let n = buf.encode_utf16().count();
                self.st.edit = Some(Edit {
                    id,
                    caret: n,
                    anchor: 0,
                    scroll: 0.0,
                });
            }
        }
        if self.st.blurred == Some(id) {
            out.blurred = true;
        }
        let focused = self.st.focus == Some(id);
        if focused {
            self.focus_claimed |= self.inp.pressed && self.mouse_in(&r);
        }
        let inner = r.inset_xy(9.0, 0.0);
        if focused {
            let mut e = match self.st.edit.take() {
                Some(e) if e.id == id => e,
                _ => {
                    let n = buf.encode_utf16().count();
                    Edit {
                        id,
                        caret: n,
                        anchor: n,
                        scroll: 0.0,
                    }
                }
            };
            let mut units: Vec<u16> = buf.encode_utf16().collect();
            let n0 = units.len();
            e.caret = e.caret.min(n0);
            e.anchor = e.anchor.min(n0);
            // mouse: place the caret / select by dragging
            if (resp.pressed || resp.held) && self.st.active == Some(id) {
                let stops = self.gfx.caret_stops(buf, style);
                let mx = self.inp.mouse.0 - inner.x + e.scroll;
                let at = nearest(&stops, mx);
                e.caret = at;
                if resp.pressed && !self.inp.shift {
                    e.anchor = at;
                }
                if resp.pressed && self.inp.double {
                    e.anchor = 0;
                    e.caret = units.len();
                }
            }
            let (lo, hi) = (e.caret.min(e.anchor), e.caret.max(e.anchor));
            let keys: Vec<Key> = std::mem::take(&mut self.inp.keys);
            let mut rest = Vec::new();
            let mut changed = false;
            for k in keys {
                if k.up {
                    rest.push(k);
                    continue;
                }
                let (lo, hi) = (e.caret.min(e.anchor), e.caret.max(e.anchor));
                match k.vk {
                    0x25 => {
                        // left
                        if e.caret > 0 && !(lo != hi && !self.inp.shift) {
                            e.caret -= 1;
                        } else if lo != hi && !self.inp.shift {
                            e.caret = lo;
                        }
                        if !self.inp.shift {
                            e.anchor = e.caret;
                        }
                    }
                    0x27 => {
                        if e.caret < units.len() && !(lo != hi && !self.inp.shift) {
                            e.caret += 1;
                        } else if lo != hi && !self.inp.shift {
                            e.caret = hi;
                        }
                        if !self.inp.shift {
                            e.anchor = e.caret;
                        }
                    }
                    0x24 => {
                        e.caret = 0;
                        if !self.inp.shift {
                            e.anchor = 0;
                        }
                    }
                    0x23 => {
                        e.caret = units.len();
                        if !self.inp.shift {
                            e.anchor = e.caret;
                        }
                    }
                    0x08 => {
                        if lo != hi {
                            units.drain(lo..hi);
                            e.caret = lo;
                        } else if e.caret > 0 {
                            units.remove(e.caret - 1);
                            e.caret -= 1;
                        }
                        e.anchor = e.caret;
                        changed = true;
                    }
                    0x2E => {
                        if lo != hi {
                            units.drain(lo..hi);
                            e.caret = lo;
                        } else if e.caret < units.len() {
                            units.remove(e.caret);
                        }
                        e.anchor = e.caret;
                        changed = true;
                    }
                    0x0D => out.submitted = true,
                    0x1B => out.cancelled = true,
                    0x41 if self.inp.ctrl => {
                        e.anchor = 0;
                        e.caret = units.len();
                    }
                    0x43 | 0x58 if self.inp.ctrl => {
                        if lo != hi {
                            let s = String::from_utf16_lossy(&units[lo..hi]);
                            crate::clip::copy(&s);
                            if k.vk == 0x58 {
                                units.drain(lo..hi);
                                e.caret = lo;
                                e.anchor = lo;
                                changed = true;
                            }
                        }
                    }
                    0x56 if self.inp.ctrl => {
                        if let Some(s) = crate::clip::paste() {
                            let s: String = s.chars().filter(|c| !c.is_control()).collect();
                            units.drain(lo..hi);
                            let ins: Vec<u16> = s.encode_utf16().collect();
                            let at = lo;
                            units.splice(at..at, ins.iter().copied());
                            e.caret = at + ins.len();
                            e.anchor = e.caret;
                            changed = true;
                        }
                    }
                    // keep app shortcuts (Ctrl+S) and Tab for others
                    _ => rest.push(k),
                }
            }
            self.inp.keys = rest;
            let chars: Vec<char> = std::mem::take(&mut self.inp.chars);
            for ch in chars {
                if ch.is_control() {
                    continue;
                }
                let (lo, hi) = (e.caret.min(e.anchor), e.caret.max(e.anchor));
                units.drain(lo..hi);
                let mut b = [0u16; 2];
                let ins = ch.encode_utf16(&mut b);
                units.splice(lo..lo, ins.iter().copied());
                e.caret = lo + ins.len();
                e.anchor = e.caret;
                changed = true;
            }
            if changed {
                *buf = String::from_utf16_lossy(&units);
                out.changed = true;
                self.repaint = true;
            }
            let _ = (lo, hi);
            // keep the caret visible
            let stops = self.gfx.caret_stops(buf, style);
            let cx = stops.get(e.caret).copied().unwrap_or(0.0);
            if cx - e.scroll > inner.w - 2.0 {
                e.scroll = cx - inner.w + 2.0;
            }
            if cx - e.scroll < 0.0 {
                e.scroll = cx;
            }
            // draw
            let p = self.pal;
            self.fill(r, RADIUS, p.field);
            self.outline(r, RADIUS, 1.0, p.accent);
            self.push_clip(inner);
            let (slo, shi) = (e.caret.min(e.anchor), e.caret.max(e.anchor));
            if slo != shi {
                let x0 = stops.get(slo).copied().unwrap_or(0.0) - e.scroll;
                let x1 = stops.get(shi).copied().unwrap_or(0.0) - e.scroll;
                self.fill(
                    Rect::new(inner.x + x0, r.cy() - 10.0, x1 - x0, 20.0),
                    2.0,
                    p.accent.fade(0.35),
                );
            }
            self.text(
                Rect::new(inner.x - e.scroll, r.y, 100_000.0, r.h),
                buf,
                style,
                p.text,
            );
            if buf.is_empty() {
                self.text(inner, hint, style.trimmed(), p.muted);
            }
            let x = inner.x + cx - e.scroll;
            self.fill(Rect::new(x, r.cy() - 9.0, 1.5, 18.0), 0.0, p.text);
            self.pop_clip();
            self.st.edit = Some(e);
        } else {
            let p = self.pal;
            let fade = if enabled { 1.0 } else { 0.4 };
            self.fill(r, RADIUS, p.field.fade(fade));
            let line = if resp.hovered {
                p.button_line_hover
            } else {
                p.line
            };
            self.outline(r, RADIUS, 1.0, line.fade(fade));
            if buf.is_empty() {
                self.text(inner, hint, style.trimmed(), p.muted.fade(fade));
            } else {
                self.text(inner, buf, style.trimmed(), p.text.fade(fade));
            }
        }
        out
    }

    /// Gives `id` the keyboard focus (a dialog's field).
    pub fn focus(&mut self, id: Id, len: usize) {
        self.st.focus = Some(id);
        self.st.edit = Some(Edit {
            id,
            caret: len,
            anchor: 0,
            scroll: 0.0,
        });
        self.repaint = true;
    }

    /// No field has the keyboard any more.
    pub fn close_focus(&mut self) {
        self.st.focus = None;
        self.st.edit = None;
        self.repaint = true;
    }

    pub fn has_focus(&self) -> bool {
        self.st.focus.is_some()
    }

    /// A number field; the new value (clamped) on Enter or when it loses
    /// focus with a valid number.
    pub fn num_field(
        &mut self,
        id: Id,
        r: Rect,
        value: u32,
        min: u32,
        max: u32,
        enabled: bool,
    ) -> Option<u32> {
        let focused = self.st.focus == Some(id);
        let mut buf = if focused || self.st.blurred == Some(id) {
            self.st
                .buffers
                .get(&id)
                .cloned()
                .unwrap_or_else(|| value.to_string())
        } else {
            value.to_string()
        };
        let resp = self.text_field(id, r, &mut buf, "", enabled);
        let commit = resp.submitted || resp.blurred;
        if commit {
            self.st.buffers.remove(&id);
            if resp.submitted {
                self.st.focus = None;
                self.st.edit = None;
                self.repaint = true;
            }
            let v = buf.trim().parse::<u64>().ok()?;
            let v = (v.min(u64::from(max)) as u32).max(min);
            return (v != value).then_some(v);
        }
        if self.st.focus == Some(id) {
            self.st.buffers.insert(id, buf);
        }
        None
    }

    // ---- colour picker -----------------------------------------------------------

    /// A colour well; opens a picker (hue bar, saturation/value square, hex
    /// field). Returns the new colour while it changes.
    pub fn colour_button(&mut self, id: Id, r: Rect, value: Color, enabled: bool) -> Option<Color> {
        let resp = self.interact(id, r, enabled);
        if resp.hovered {
            self.cursor = CursorKind::Hand;
        }
        let p = self.pal;
        let open = self.popup_open(id);
        let fade = if enabled { 1.0 } else { 0.4 };
        self.fill(r, RADIUS, p.field.fade(fade));
        self.outline(
            r,
            RADIUS,
            1.0,
            if open { p.accent } else { p.line }.fade(fade),
        );
        self.fill(r.inset(4.0), 2.5, value.fade(fade));
        self.outline(r.inset(4.0), 2.5, 1.0, p.text.fade(0.18 * fade));
        if resp.clicked {
            if open {
                self.close_popup();
            } else {
                self.open_popup(id);
                self.st.pick_hue = hsv_of(value).0;
                self.st.buffers.remove(&(id ^ 0x04E7));
            }
        }
        if !self.popup_open(id) {
            return None;
        }
        let w = 252.0;
        let h = 248.0;
        let below = self.view.bottom() - r.bottom() - 8.0;
        let y = if below >= h + 4.0 {
            r.bottom() + 4.0
        } else {
            (r.y - 4.0 - h).max(8.0)
        };
        let x = r.x.min(self.view.right() - 8.0 - w).max(8.0);
        let pop = Rect::new(x, y, w, h);
        let mut out = None;
        let (h0, s0, v0) = hsv_of(value);
        let hue = if s0 > 0.0 && v0 > 0.0 {
            h0
        } else {
            self.st.pick_hue
        };
        self.in_popup(pop, r, |ui| {
            ui.fill(pop.offset(0.0, 3.0), 9.0, p.shadow.fade(0.5));
            ui.fill(pop, 8.0, p.panel.with_alpha(0xFF));
            ui.outline(pop, 8.0, 1.0, p.line);
            let inner = pop.inset(12.0);
            let sq = Rect::new(inner.x, inner.y, inner.w, 150.0);
            let bar = Rect::new(inner.x, sq.bottom() + 10.0, inner.w, 14.0);
            let row = Rect::new(inner.x, bar.bottom() + 12.0, inner.w, 30.0);
            // saturation (white → hue) and value (transparent → black)
            let pure = hsv(hue, 1.0, 1.0);
            ui.push(Cmd::Fill {
                r: sq,
                radius: 4.0,
                paint: Paint::Linear {
                    a: (sq.x, sq.y),
                    b: (sq.right(), sq.y),
                    stops: vec![(0.0, Color::WHITE), (1.0, pure)],
                },
            });
            ui.push(Cmd::Fill {
                r: sq,
                radius: 4.0,
                paint: Paint::Linear {
                    a: (sq.x, sq.y),
                    b: (sq.x, sq.bottom()),
                    stops: vec![(0.0, Color::TRANSPARENT), (1.0, Color::BLACK)],
                },
            });
            let hues: Vec<(f32, Color)> = (0..=6)
                .map(|i| (i as f32 / 6.0, hsv(i as f32 / 6.0, 1.0, 1.0)))
                .collect();
            ui.push(Cmd::Fill {
                r: bar,
                radius: 7.0,
                paint: Paint::Linear {
                    a: (bar.x, bar.y),
                    b: (bar.right(), bar.y),
                    stops: hues,
                },
            });
            let rs = ui.interact(id ^ 0x5A_0517, sq, true);
            let rb = ui.interact(id ^ 0xB4_77, bar.grow(3.0), true);
            if rs.hovered || rb.hovered {
                ui.cursor = CursorKind::Cross;
            }
            if rs.pressed {
                ui.st.pick_drag = 1;
            }
            if rb.pressed {
                ui.st.pick_drag = 2;
            }
            let (mx, my) = ui.inp.mouse;
            match ui.st.pick_drag {
                1 if ui.inp.down || rs.pressed => {
                    let s = ((mx - sq.x) / sq.w).clamp(0.0, 1.0);
                    let v = 1.0 - ((my - sq.y) / sq.h).clamp(0.0, 1.0);
                    out = Some(hsv(hue, s, v));
                }
                2 if ui.inp.down || rb.pressed => {
                    let nh = ((mx - bar.x) / bar.w).clamp(0.0, 0.9999);
                    ui.st.pick_hue = nh;
                    let (s, v) = if s0 == 0.0 && v0 == 0.0 {
                        (1.0, 1.0)
                    } else {
                        (s0, v0)
                    };
                    out = Some(hsv(nh, s.max(0.05), v.max(0.05)));
                }
                _ => {}
            }
            // markers
            let (_, s1, v1) = hsv_of(out.unwrap_or(value));
            let m = (sq.x + s1 * sq.w, sq.y + (1.0 - v1) * sq.h);
            ui.push(Cmd::Circle {
                c: m,
                r: 6.0,
                fill: None,
                stroke: Some(Stroke::new(2.0, Color::WHITE)),
            });
            ui.push(Cmd::Circle {
                c: m,
                r: 7.5,
                fill: None,
                stroke: Some(Stroke::new(1.0, Color::BLACK.fade(0.6))),
            });
            let hx = bar.x + ui.st.pick_hue.max(hue).min(1.0) * bar.w;
            let hx = if out.is_some() && ui.st.pick_drag == 2 {
                bar.x + ui.st.pick_hue * bar.w
            } else {
                hx.min(bar.x + hue * bar.w).max(bar.x + hue * bar.w)
            };
            ui.push(Cmd::Circle {
                c: (hx, bar.cy()),
                r: 8.0,
                fill: Some(Paint::Solid(hsv(hue, 1.0, 1.0))),
                stroke: Some(Stroke::new(2.5, Color::WHITE)),
            });
            // preview + hex
            let (prev, field) = row.split_left(46.0, 8.0);
            ui.fill(prev, 4.0, out.unwrap_or(value));
            ui.outline(prev, 4.0, 1.0, p.text.fade(0.18));
            let fid = id ^ 0x04E7;
            let mut hex = ui
                .st
                .buffers
                .get(&fid)
                .cloned()
                .unwrap_or_else(|| out.unwrap_or(value).to_hex());
            if ui.st.focus != Some(fid) {
                hex = out.unwrap_or(value).to_hex();
            }
            let fr = ui.text_field(fid, field, &mut hex, "#rrggbb", true);
            if fr.changed {
                let t = hex.trim().to_owned();
                let t = if t.starts_with('#') {
                    t
                } else {
                    format!("#{t}")
                };
                if let Some(c) = Color::from_hex(&t) {
                    out = Some(c);
                    ui.st.pick_hue = hsv_of(c).0;
                }
            }
            if ui.st.focus == Some(fid) {
                ui.st.buffers.insert(fid, hex);
            } else {
                ui.st.buffers.remove(&fid);
            }
            if fr.submitted {
                ui.close_popup();
            }
        });
        if self.inp.take_key(0x1B) {
            self.close_popup();
        }
        out.filter(|c| *c != value)
    }
}

/// Text field events.
#[derive(Clone, Copy, Default, Debug)]
pub struct FieldResp {
    pub changed: bool,
    pub submitted: bool,
    pub cancelled: bool,
    pub blurred: bool,
}

/// Index of the stop nearest to `x`.
fn nearest(stops: &[f32], x: f32) -> usize {
    let mut best = 0;
    let mut d = f32::MAX;
    for (i, s) in stops.iter().enumerate() {
        let dd = (s - x).abs();
        if dd < d {
            d = dd;
            best = i;
        }
    }
    best
}

/// Hue (turns 0..1), saturation, value → colour.
pub fn hsv(h: f32, s: f32, v: f32) -> Color {
    let h6 = (h.rem_euclid(1.0)) * 6.0;
    let c = v * s;
    let x = c * (1.0 - ((h6 % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    Color::rgb((to(r) << 16) | (to(g) << 8) | to(b))
}

/// Colour → (hue turns, saturation, value).
pub fn hsv_of(c: Color) -> (f32, f32, f32) {
    let r = f32::from(c.r()) / 255.0;
    let g = f32::from(c.g()) / 255.0;
    let b = f32::from(c.b()) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trip() {
        for c in [
            0xFF0000, 0x00FF40, 0x0064FF, 0xFF7A2F, 0x808080, 0x000000, 0xFFFFFF,
        ] {
            let col = Color::rgb(c);
            let (h, s, v) = hsv_of(col);
            assert_eq!(hsv(h, s, v), col, "{c:06x}");
        }
    }

    #[test]
    fn nearest_stop() {
        assert_eq!(nearest(&[0.0, 5.0, 9.0], 6.0), 1);
        assert_eq!(nearest(&[0.0, 5.0, 9.0], 100.0), 2);
    }
}
