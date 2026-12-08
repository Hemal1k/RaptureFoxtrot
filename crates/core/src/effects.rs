//! Built-in hardware effects.
//!
//! Source: default `t_light_data` rows created by the vendor at `0x42b280`
//! (mode byte, name string id 521..540, `config_func` bitmask), with the
//! bitmask meaning taken from the control toggling at `0x42aa94`..`0x42ac59`.

/// Which parameters an effect uses (vendor `config_func`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Caps(pub u8);

impl Caps {
    pub const BRIGHTNESS: u8 = 0x01;
    pub const SPEED: u8 = 0x02;
    /// Horizontal direction pair (vendor radios left/right, values 0/1).
    pub const HORIZONTAL: u8 = 0x04;
    /// Vertical direction pair (vendor radios up/down, values 2/3).
    pub const VERTICAL: u8 = 0x08;
    /// Preset colour palette.
    pub const PALETTE: u8 = 0x10;
    /// Free colour + "colourful" checkbox.
    pub const COLOUR: u8 = 0x20;

    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

/// Direction byte (lighting data byte 11).
///
/// Values from the vendor radio click handler (`0x42c55a`: control 0x5b → 1,
/// 0x5c → 0, 0x5d → 2, 0x5e → 3) [verified: RE]. Names describe the motion
/// observed on the keyboard (user, 2026-12-01): Rolling 0 moves right and 1
/// moves left — the opposite of the vendor's arrow images — Scrolling 2 moves
/// up and 3 moves down [verified: test].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Right = 0,
    Left = 1,
    Up = 2,
    Down = 3,
}

impl Direction {
    pub const fn byte(self) -> u8 {
        self as u8
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "right" | "0" => Some(Self::Right),
            "left" | "1" => Some(Self::Left),
            "up" | "2" => Some(Self::Up),
            "down" | "3" => Some(Self::Down),
            _ => None,
        }
    }

    /// Whether `caps` offers this direction (the vendor only sends the pair
    /// its UI shows).
    pub fn allowed(self, caps: Caps) -> bool {
        match self {
            Self::Right | Self::Left => caps.has(Caps::HORIZONTAL),
            Self::Up | Self::Down => caps.has(Caps::VERTICAL),
        }
    }
}

/// Brightness levels 0 and 1 both render dark; 2..=5 = 25/50/75/100 %
/// (readback `#3F3F3F`, `#7F7F7F`, `#BEBEBE`, `#FDFDFD` for white, user saw
/// level 1 dark) [verified: test].
pub const MIN_VISIBLE_BRIGHTNESS: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Effect {
    /// Firmware mode byte.
    pub mode: u8,
    /// Stable identifier (English vendor name, lower-case).
    pub id: &'static str,
    pub caps: Caps,
}

const fn e(mode: u8, id: &'static str, caps: u8) -> Effect {
    Effect {
        mode,
        id,
        caps: Caps(caps),
    }
}

/// All effects in vendor UI order.
pub const EFFECTS: [Effect; 20] = [
    e(0x01, "static", 0x31),
    e(0x02, "single_on", 0x33),
    e(0x03, "single_off", 0x33),
    e(0x04, "glittering", 0x33),
    e(0x05, "fluttering", 0x33),
    e(0x06, "colourful", 0x03),
    e(0x07, "breath", 0x33),
    e(0x08, "spectrum", 0x03),
    e(0x09, "outward", 0x33),
    e(0x0A, "scrolling", 0x3B),
    e(0x0B, "rolling", 0x37),
    e(0x0C, "rotating", 0x37),
    e(0x0D, "explode", 0x33),
    e(0x0E, "launch", 0x33),
    e(0x0F, "ripples", 0x33),
    e(0x10, "flowing", 0x37),
    e(0x11, "pulsating", 0x33),
    e(0x12, "tilt", 0x37),
    e(0x13, "shuttle", 0x33),
    e(0x00, "off", 0x00),
];

/// Vendor default (`rgb-keyboard.xml`: `default_mode="11"`, brightness 5, speed 3).
pub const DEFAULT_MODE: u8 = 0x0B;
pub const DEFAULT_BRIGHTNESS: u8 = 5;
pub const DEFAULT_SPEED: u8 = 3;

pub fn by_id(id: &str) -> Option<&'static Effect> {
    EFFECTS.iter().find(|e| e.id.eq_ignore_ascii_case(id))
}

pub fn by_mode(mode: u8) -> Option<&'static Effect> {
    EFFECTS.iter().find(|e| e.mode == mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_consistent() {
        let mut modes: Vec<u8> = EFFECTS.iter().map(|e| e.mode).collect();
        modes.sort_unstable();
        assert_eq!(modes, (0..=0x13).collect::<Vec<_>>());
        assert_eq!(by_mode(DEFAULT_MODE).map(|e| e.id), Some("rolling"));
        assert!(by_id("Static").unwrap().caps.has(Caps::COLOUR));
        assert!(!by_id("spectrum").unwrap().caps.has(Caps::COLOUR));
        assert!(by_id("scrolling").unwrap().caps.has(Caps::VERTICAL));
        assert!(by_id("rolling").unwrap().caps.has(Caps::HORIZONTAL));
        let scrolling = by_id("scrolling").unwrap().caps;
        assert!(Direction::Up.allowed(scrolling));
        assert!(!Direction::Left.allowed(scrolling));
        assert_eq!(Direction::parse("DOWN"), Some(Direction::Down));
        assert_eq!(Direction::parse("1").map(Direction::byte), Some(1));
    }
}
