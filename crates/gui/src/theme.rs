//! Colours of the window, dark or light as Windows' app mode. The dark
//! palette is the one of 1.3 (app.css); the light one is its counterpart.
//! With Mica the page background is translucent so the backdrop shows.

/// 0xAARRGGBB.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Color(pub u32);

impl Color {
    pub const fn rgb(rgb: u32) -> Color {
        Color(0xFF00_0000 | rgb)
    }
    pub const TRANSPARENT: Color = Color(0);
    pub const BLACK: Color = Color::rgb(0);
    pub const WHITE: Color = Color::rgb(0xFF_FFFF);

    pub fn a(self) -> u8 {
        (self.0 >> 24) as u8
    }
    pub fn r(self) -> u8 {
        (self.0 >> 16) as u8
    }
    pub fn g(self) -> u8 {
        (self.0 >> 8) as u8
    }
    pub fn b(self) -> u8 {
        self.0 as u8
    }
    pub fn with_alpha(self, a: u8) -> Color {
        Color((self.0 & 0x00FF_FFFF) | (u32::from(a) << 24))
    }
    /// Alpha multiplied by `f` (0..1).
    pub fn fade(self, f: f32) -> Color {
        self.with_alpha((f32::from(self.a()) * f.clamp(0.0, 1.0)).round() as u8)
    }
    /// `self` mixed towards `other` by `t` (0 = self, 1 = other), alpha too.
    pub fn mix(self, other: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u32;
        Color(
            (m(self.a(), other.a()) << 24)
                | (m(self.r(), other.r()) << 16)
                | (m(self.g(), other.g()) << 8)
                | m(self.b(), other.b()),
        )
    }
    /// `#rrggbb` (any case); None for anything else.
    pub fn from_hex(s: &str) -> Option<Color> {
        let h = s.strip_prefix('#')?;
        if h.len() != 6 {
            return None;
        }
        u32::from_str_radix(h, 16).ok().map(Color::rgb)
    }
    pub fn to_hex(self) -> String {
        format!("#{:06x}", self.0 & 0x00FF_FFFF)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Window background (translucent over Mica).
    pub bg: Color,
    /// Top bar.
    pub bar: Color,
    /// Cards and the side panel.
    pub panel: Color,
    pub line: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    /// Text on the accent colour.
    pub on_accent: Color,
    pub ok: Color,
    pub bad: Color,
    pub warn: Color,
    /// Fn built-in functions (Keys tab, Settings).
    pub info: Color,
    pub button: Color,
    pub button_hover: Color,
    pub button_line_hover: Color,
    /// Text fields and selects.
    pub field: Color,
    pub scrollbar: Color,
    /// Behind the keyboard drawing (centre of the radial glow).
    pub stage: Color,
    pub shadow: Color,
}

const ACCENT: Color = Color::rgb(0xFF7A2F);

impl Palette {
    pub fn new(dark: bool, mica: bool) -> Palette {
        if dark {
            Palette {
                bg: if mica {
                    Color(0xB00B_0C0F)
                } else {
                    Color::rgb(0x0B0C0F)
                },
                bar: if mica {
                    Color(0xA007_080A)
                } else {
                    Color::rgb(0x07080A)
                },
                panel: if mica {
                    Color(0xE015_171C)
                } else {
                    Color::rgb(0x15171C)
                },
                line: Color::rgb(0x24272F),
                text: Color::rgb(0xE8EAEF),
                muted: Color::rgb(0x8A909E),
                accent: ACCENT,
                on_accent: Color::rgb(0x140802),
                ok: Color::rgb(0x3CCF7A),
                bad: Color::rgb(0xFF5C6C),
                warn: Color::rgb(0xFFC15C),
                info: Color::rgb(0x7FB2E5),
                button: Color::rgb(0x1D2027),
                button_hover: Color::rgb(0x22262E),
                button_line_hover: Color::rgb(0x3D424F),
                field: Color::rgb(0x0C0D11),
                scrollbar: Color::rgb(0x2E323B),
                stage: Color::rgb(0x1A1D24),
                shadow: Color(0xCC00_0000),
            }
        } else {
            Palette {
                bg: if mica {
                    Color(0xA0F3_F4F7)
                } else {
                    Color::rgb(0xF3F4F7)
                },
                bar: if mica {
                    Color(0x90FA_FAFB)
                } else {
                    Color::rgb(0xFAFAFB)
                },
                panel: if mica {
                    Color(0xE8FF_FFFF)
                } else {
                    Color::rgb(0xFFFFFF)
                },
                line: Color::rgb(0xDADDE3),
                text: Color::rgb(0x1B1D22),
                muted: Color::rgb(0x646B78),
                accent: Color::rgb(0xF06A1D),
                on_accent: Color::rgb(0xFFFFFF),
                ok: Color::rgb(0x1E9E57),
                bad: Color::rgb(0xD93445),
                warn: Color::rgb(0xB7791F),
                info: Color::rgb(0x2F6FB3),
                button: Color::rgb(0xF6F7F9),
                button_hover: Color::rgb(0xECEEF2),
                button_line_hover: Color::rgb(0xB9BEC8),
                field: Color::rgb(0xFFFFFF),
                scrollbar: Color::rgb(0xC3C7CF),
                stage: Color::rgb(0xE4E7EC),
                shadow: Color(0x5500_0000),
            }
        }
    }
}

/// Windows "app mode": `AppsUseLightTheme` = 0 means dark.
#[cfg(windows)]
pub fn windows_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: constant NUL-terminated strings; `value` is a live u32 of `size` bytes.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    rc.is_ok() && value == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip_and_mix() {
        let c = Color::from_hex("#FF7a2f").unwrap();
        assert_eq!(c, Color::rgb(0xFF7A2F));
        assert_eq!(c.to_hex(), "#ff7a2f");
        assert!(Color::from_hex("ff7a2f").is_none());
        assert!(Color::from_hex("#12345").is_none());
        assert_eq!(Color::BLACK.mix(Color::WHITE, 0.5), Color::rgb(0x808080));
        assert_eq!(Color::WHITE.fade(0.0).a(), 0);
    }
}
