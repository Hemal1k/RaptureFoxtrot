//! On-screen approximation of the firmware effects (port of 1.3's
//! simulate.ts). The keyboard animates effects itself; reading the shown
//! colours back (`04 F5`) continuously makes the real keyboard flicker
//! (docs/protocol.md), so the window draws its own rendition. Only the timing
//! is anchored on a measurement (Breath period ≈ 8 s at speed 1, ≈ 2.4 s at
//! speed 5); the shapes are an illustration.

use foxtrot_core::effects::{Caps, Direction};
use foxtrot_core::packet::{MAX_BRIGHTNESS, Rgb};
use foxtrot_core::profile::LightingCfg;

use crate::theme::Color;

/// What the simulation needs of a key.
#[derive(Clone, Copy, Debug)]
pub struct KeyPos {
    /// Centre on the 800×300 canvas.
    pub cx: f32,
    pub cy: f32,
    pub light_index: u8,
}

/// Effects whose look does not change over time.
pub fn is_animated(effect: &str) -> bool {
    !matches!(effect, "static" | "off" | "colourful")
}

// key-centre extent of the layout canvas
const X0: f64 = 23.0;
const X1: f64 = 777.0;
const Y0: f64 = 28.0;
const Y1: f64 = 274.0;

/// Cycle stretch for the effects that were not timed on the device [odhad].
const SLOWER: f64 = 1.5;

type Rgbf = [f64; 3];

fn hue(h: f64) -> Rgbf {
    let x = h.rem_euclid(1.0) * 6.0;
    let f = |v: f64| 255.0 * (((x + v) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0);
    [f(0.0), f(4.0), f(2.0)]
}

fn noise(n: f64) -> f64 {
    let s = (n * 12.9898 + 78.233).sin() * 43758.5453;
    s - s.floor()
}

/// Seconds per cycle; fitted to the measured Breath periods.
fn period(speed: u8) -> f64 {
    8.0 * 0.74f64.powf(f64::from(speed) - 1.0)
}

fn norm(k: &KeyPos) -> (f64, f64) {
    (
        (f64::from(k.cx) - X0) / (X1 - X0),
        (f64::from(k.cy) - Y0) / (Y1 - Y0),
    )
}

fn along(p: (f64, f64), d: Direction) -> f64 {
    match d {
        Direction::Right => p.0,
        Direction::Left => 1.0 - p.0,
        Direction::Down => p.1,
        Direction::Up => 1.0 - p.1,
    }
}

fn to_color(c: Rgbf, f: f64) -> Color {
    let v = |x: f64| (x * f).round().clamp(0.0, 255.0) as u32;
    Color::rgb((v(c[0]) << 16) | (v(c[1]) << 8) | v(c[2]))
}

pub fn rgb_color(c: Rgb) -> Color {
    Color::rgb((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b))
}

pub fn color_rgb(c: Color) -> Rgb {
    Rgb::new(c.r(), c.g(), c.b())
}

/// Written colour scaled by a brightness level (0 below the visible minimum).
pub fn scale(c: Rgb, level: u8, min_bright: u8) -> Color {
    let f = if level < min_bright {
        0.0
    } else {
        f64::from(level) / f64::from(MAX_BRIGHTNESS)
    };
    to_color([f64::from(c.r), f64::from(c.g), f64::from(c.b)], f)
}

/// Colours (as written to the keyboard) of all keys at time `ms`.
pub fn simulate(l: &LightingCfg, caps: u8, keys: &[KeyPos], ms: f64, min_bright: u8) -> Vec<Color> {
    let LightingCfg::Effect {
        effect,
        colour,
        colourful,
        brightness,
        speed,
        direction,
    } = l
    else {
        return vec![Color::BLACK; keys.len()];
    };
    if effect == "off" {
        return vec![Color::BLACK; keys.len()];
    }
    let caps = Caps(caps);
    let level = if caps.has(Caps::BRIGHTNESS) {
        *brightness
    } else {
        MAX_BRIGHTNESS
    };
    let gain = if level < min_bright {
        0.0
    } else {
        f64::from(level) / f64::from(MAX_BRIGHTNESS)
    };
    let multi = *colourful || !caps.has(Caps::COLOUR);
    let own: Rgbf = [
        f64::from(colour.r),
        f64::from(colour.g),
        f64::from(colour.b),
    ];
    // only Breath was timed on the device; the others run slower [odhad]
    let slow = if effect == "breath" || effect == "pulsating" {
        1.0
    } else {
        SLOWER
    };
    let p = period(if caps.has(Caps::SPEED) { *speed } else { 3 }) * slow;
    let phase = ms / 1000.0 / p;
    let dir = direction.unwrap_or(if caps.has(Caps::VERTICAL) {
        Direction::Down
    } else {
        Direction::Right
    });
    let tint = |h: f64| if multi { hue(h) } else { own };
    let out = |c: Rgbf, f: f64| to_color(c, f * gain);
    let wave = |s: f64| {
        if multi {
            out(hue(s), 1.0)
        } else {
            out(own, 0.5 + 0.5 * (2.0 * std::f64::consts::PI * s).cos())
        }
    };

    // simulated key presses for the reactive effects: one every 1.35 s
    let step = 900.0 * SLOWER;
    struct Press {
        at: (f64, f64),
        idx: usize,
        age: f64,
        slot: f64,
    }
    let recent: Vec<Press> = (0..3)
        .filter_map(|back| {
            let slot = (ms / step).floor() - f64::from(back);
            if keys.is_empty() {
                return None;
            }
            let idx = ((noise(slot) * keys.len() as f64).floor() as usize).min(keys.len() - 1);
            Some(Press {
                at: norm(&keys[idx]),
                idx,
                age: (ms - slot * step) / 1000.0,
                slot,
            })
        })
        .collect();

    let tau = 2.0 * std::f64::consts::PI;
    keys.iter()
        .enumerate()
        .map(|(i, k)| {
            let q = norm(k);
            match effect.as_str() {
                "static" | "colourful" => out(tint(q.0), 1.0),
                "breath" | "pulsating" => {
                    let a = 0.5 - 0.5 * (tau * phase).cos();
                    let c = tint(phase.floor() / 7.0);
                    out(
                        c,
                        if effect == "pulsating" {
                            0.25 + 0.75 * a
                        } else {
                            a
                        },
                    )
                }
                "spectrum" => out(hue(phase), 1.0),
                "scrolling" | "flowing" | "rolling" => wave(along(q, dir) - phase),
                "tilt" => wave((q.0 + q.1) / 2.0 - phase),
                "outward" => {
                    let r = ((q.0 - 0.5) * 2.6).hypot(q.1 - 0.5) - phase;
                    if multi {
                        out(hue(r), 1.0)
                    } else {
                        out(own, 0.5 + 0.5 * (tau * r * 1.5).cos())
                    }
                }
                "rotating" => {
                    let a = (q.1 - 0.5).atan2((q.0 - 0.5) * 2.6) / tau - phase;
                    wave(a)
                }
                "shuttle" => {
                    let t = phase.rem_euclid(1.0);
                    let bar = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
                    let s = along(q, dir);
                    out(tint(bar), (1.0 - (s - bar).abs() * 7.0).max(0.0))
                }
                "glittering" | "fluttering" => {
                    let li = f64::from(k.light_index);
                    let v = (phase * 2.5 + noise(li)).rem_euclid(1.0);
                    let f = if v < 0.18 { 1.0 - v / 0.18 } else { 0.0 };
                    let soft = if effect == "fluttering" { 0.15 } else { 0.0 };
                    out(
                        tint(noise(li + (phase * 2.5 + noise(li)).floor())),
                        f.max(soft),
                    )
                }
                "single_on" | "single_off" => {
                    let mut f: f64 = 0.0;
                    for p in &recent {
                        if p.idx == i {
                            f = f.max(1.0 - p.age / 1.6);
                        }
                    }
                    let f = f.max(0.0);
                    let c = tint(noise(f64::from(k.light_index)));
                    out(c, if effect == "single_on" { f } else { 1.0 - f })
                }
                "explode" | "ripples" | "launch" => {
                    let mut f: f64 = 0.0;
                    let mut h = 0.0;
                    for p in &recent {
                        let front = p.age * 1.1;
                        let dist = if effect == "launch" {
                            if (q.0 - p.at.0).abs() < 0.03 && q.1 <= p.at.1 {
                                (p.at.1 - q.1 - front).abs()
                            } else {
                                9.0
                            }
                        } else {
                            ((q.0 - p.at.0) * 2.6).hypot(q.1 - p.at.1) - front
                        };
                        let width = if effect == "explode" { 0.25 } else { 0.12 };
                        let v = (1.0 - dist.abs() / width).max(0.0) * (1.0 - p.age / 1.8).max(0.0);
                        if v > f {
                            f = v;
                            h = noise(p.slot);
                        }
                    }
                    out(tint(h), f)
                }
                _ => out(tint(q.0), 1.0),
            }
        })
        .collect()
}

/// What a written LED colour looks like on screen: the LED's light is
/// linear in the written value, a monitor reads values as sRGB, so the value
/// is treated as linear light and encoded as sRGB ([odhad]: physical model).
pub fn led_colour(written: Color) -> Color {
    let t = led_table();
    Color::rgb(
        (u32::from(t[usize::from(written.r())]) << 16)
            | (u32::from(t[usize::from(written.g())]) << 8)
            | u32::from(t[usize::from(written.b())]),
    )
}

fn led_table() -> &'static [u8; 256] {
    static T: std::sync::OnceLock<[u8; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u8; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let l = i as f64 / 255.0;
            let e = if l <= 0.003_130_8 {
                12.92 * l
            } else {
                1.055 * l.powf(1.0 / 2.4) - 0.055
            };
            *v = (e.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        t
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(cx: f32) -> KeyPos {
        KeyPos {
            cx,
            cy: 150.0,
            light_index: 1,
        }
    }

    #[test]
    fn static_effect_uses_colour_and_brightness() {
        let l = LightingCfg::Effect {
            effect: "static".into(),
            colour: Rgb::new(255, 0, 0),
            colourful: false,
            brightness: 5,
            speed: 3,
            direction: None,
        };
        let out = simulate(&l, 0x31, &[key(100.0)], 0.0, 2);
        assert_eq!(out[0], Color::rgb(0xFF0000));
        let dim = LightingCfg::Effect {
            effect: "static".into(),
            colour: Rgb::new(255, 0, 0),
            colourful: false,
            brightness: 1,
            speed: 3,
            direction: None,
        };
        assert_eq!(simulate(&dim, 0x31, &[key(100.0)], 0.0, 2)[0], Color::BLACK);
    }

    #[test]
    fn led_colour_brightens_low_channels() {
        assert_eq!(led_colour(Color::rgb(0x000000)), Color::rgb(0x000000));
        assert_eq!(led_colour(Color::rgb(0xFFFFFF)), Color::rgb(0xFFFFFF));
        // #0064FF looks turquoise on the keyboard: green is lifted a lot
        assert!(led_colour(Color::rgb(0x0064FF)).g() > 0xA0);
        assert!(!is_animated("static") && is_animated("breath"));
    }
}
