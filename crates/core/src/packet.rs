//! Pure packet builders. No I/O here, so everything is covered by golden tests.
//!
//! Byte sources are listed in `docs/protocol.md`; the vendor function each
//! builder mirrors is named in its doc comment.

use crate::error::{Error, Result};

/// Payload length of every feature report on the 0xFF13 interface.
pub const REPORT_LEN: usize = 64;
pub type Report = [u8; REPORT_LEN];

/// End marker the vendor writes as `mov word ptr [..], 0x55aa` (bytes `AA 55`).
pub const TRAILER: [u8; 2] = [0xAA, 0x55];

/// Command bytes (`04 <cmd>`).
pub mod cmd {
    pub const START: u8 = 0x18;
    pub const SAVE: u8 = 0x02;
    pub const FINISH: u8 = 0xF0;
    pub const LIGHTING: u8 = 0x13;
    pub const KEYMAP_BASE: u8 = 0x11;
    pub const KEYMAP_FN: u8 = 0x27;
    pub const SETTINGS: u8 = 0x17;
    pub const MACRO_START: u8 = 0x19;
    pub const MACRO_DATA: u8 = 0x15;
    pub const BANK_WRITE: u8 = 0x23;
    pub const BANK_READ: u8 = 0xF5;
    pub const DIRECT: u8 = 0x20;
}

/// Reply status at byte 3.
pub const STATUS_OK: u8 = 0x01;
pub const STATUS_BUSY: u8 = 0xFF;
/// Command echoed but not processed yet ([verified: test], see `Timing::pending_polls`).
pub const STATUS_PENDING: u8 = 0x00;

/// Number of 64-byte chunks of the colour bank / keymap table.
pub const TABLE_CHUNKS: u8 = 9;
pub const TABLE_LEN: usize = TABLE_CHUNKS as usize * REPORT_LEN; // 576
/// Direct (live) frame: 8 chunks of RGB entries, no trailer (`0x427f60`).
pub const DIRECT_CHUNKS: u8 = 8;
pub const DIRECT_LEN: usize = DIRECT_CHUNKS as usize * REPORT_LEN; // 512
/// Highest LED/slot index addressable in a 576-byte table (bytes 572..575
/// would overlap the trailer, so index 143 is unusable).
pub const MAX_TABLE_INDEX: u8 = 142;

/// Colour; serialised as `"#rrggbb"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
    /// Parse `RRGGBB` or `#RRGGBB`.
    pub fn from_hex(s: &str) -> Result<Self> {
        let h = s.strip_prefix('#').unwrap_or(s);
        if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Invalid(format!("colour must be RRGGBB, got {s:?}")));
        }
        let v = u32::from_str_radix(h, 16)
            .map_err(|_| Error::Invalid(format!("colour must be RRGGBB, got {s:?}")))?;
        Ok(Self::new((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Scale by `level / 256` exactly like the vendor (`imul; cdq; sar 8`).
    pub fn scaled(self, level: u16) -> Self {
        let f = |c: u8| ((u32::from(c) * u32::from(level)) >> 8).min(255) as u8;
        Self::new(f(self.r), f(self.g), f(self.b))
    }
}

/// `04 <cmd> <sub> 00 00 00 00 00 <b8> 00 ...`
pub fn control(command: u8, sub: u8, b8: u8) -> Report {
    let mut r = [0u8; REPORT_LEN];
    r[0] = 0x04;
    r[1] = command;
    r[2] = sub;
    r[8] = b8;
    r
}

/// Global lighting effect, as stored in the vendor `t_light_data` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Lighting {
    /// Firmware mode byte (0 = off). Mapping to effect names: see `docs/protocol.md`.
    pub mode: u8,
    pub color: Rgb,
    /// "colorful" column: rainbow instead of `color`.
    pub colorful: bool,
    /// 0..=5
    pub brightness: u8,
    /// 0..=5
    pub speed: u8,
    /// 0..=3
    pub direction: u8,
}

pub const MAX_BRIGHTNESS: u8 = 5;
pub const MAX_SPEED: u8 = 5;
pub const MAX_DIRECTION: u8 = 3;
/// Mode byte selecting the per-key colour bank (`0x44b7e8`).
pub const MODE_CUSTOM: u8 = 0x80;

/// Lighting data packet (`0x42afd0`): mode, R, G, B at 0..3, colorful at 8,
/// brightness 9, speed 10, direction 11, trailer at 14..15. For mode 0 the
/// vendor sends only the mode byte and the trailer.
pub fn lighting(l: &Lighting) -> Result<Report> {
    check_range("brightness", l.brightness, MAX_BRIGHTNESS)?;
    check_range("speed", l.speed, MAX_SPEED)?;
    check_range("direction", l.direction, MAX_DIRECTION)?;
    let mut r = [0u8; REPORT_LEN];
    r[0] = l.mode;
    if l.mode != 0 {
        r[1] = l.color.r;
        r[2] = l.color.g;
        r[3] = l.color.b;
        r[8] = u8::from(l.colorful);
        r[9] = l.brightness;
        r[10] = l.speed;
        r[11] = l.direction;
    }
    r[14..16].copy_from_slice(&TRAILER);
    Ok(r)
}

/// Custom (per-key) mode select (`0x44b7e8`): `80`, brightness at 9, trailer.
pub fn custom_mode(brightness: u8) -> Result<Report> {
    check_range("brightness", brightness, MAX_BRIGHTNESS)?;
    let mut r = [0u8; REPORT_LEN];
    r[0] = MODE_CUSTOM;
    r[9] = brightness;
    r[14..16].copy_from_slice(&TRAILER);
    Ok(r)
}

/// Per-key colour bank (`0x44b945`): `[idx, R, G, B]` at `idx * 4`, trailer
/// at 574..575, everything else zero.
pub fn colour_bank(colours: &[(u8, Rgb)]) -> Result<[u8; TABLE_LEN]> {
    let mut t = [0u8; TABLE_LEN];
    for &(idx, c) in colours {
        let at = table_offset(idx)?;
        t[at..at + 4].copy_from_slice(&[idx, c.r, c.g, c.b]);
    }
    t[TABLE_LEN - 2..].copy_from_slice(&TRAILER);
    Ok(t)
}

/// Parse a colour bank read back with `04 F5` (9 × 64 bytes).
/// Entries whose stored index does not match their position are skipped.
pub fn parse_colour_bank(raw: &[u8]) -> Vec<(u8, Rgb)> {
    raw.as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(pos, e)| {
            let idx = u8::try_from(pos).ok()?;
            (e[0] == idx && idx != 0).then(|| (idx, Rgb::new(e[1], e[2], e[3])))
        })
        .collect()
}

impl TryFrom<String> for Rgb {
    type Error = Error;
    fn try_from(s: String) -> Result<Self> {
        Self::from_hex(&s)
    }
}

impl From<Rgb> for String {
    fn from(c: Rgb) -> String {
        c.to_hex()
    }
}

/// The keyboard reports each written channel value `x` as
/// `floor(x * 254 / 256)` (verified on hardware for 233 distinct values,
/// 2026-12-01). Inverse: the smallest `x` giving `v`. Exact for every `x`
/// except the collisions 1 → 0 and 129 → 128 (off by one).
pub const fn unscale_readback(v: u8) -> u8 {
    let x = (v as u16 * 256).div_ceil(254);
    if x > 255 { 255 } else { x as u8 }
}

impl Rgb {
    /// Estimate the written colour from a `04 F5` readback.
    pub const fn from_readback(c: Rgb) -> Rgb {
        Rgb::new(
            unscale_readback(c.r),
            unscale_readback(c.g),
            unscale_readback(c.b),
        )
    }
}

/// Direct frame (`0x427f60`): sequential `[led, R, G, B]` entries, 512 bytes.
pub fn direct_frame(entries: &[(u8, Rgb)]) -> Result<[u8; DIRECT_LEN]> {
    if entries.len() > DIRECT_LEN / 4 {
        return Err(Error::Invalid(format!(
            "{} direct entries, max {}",
            entries.len(),
            DIRECT_LEN / 4
        )));
    }
    let mut f = [0u8; DIRECT_LEN];
    for (n, &(idx, c)) in entries.iter().enumerate() {
        f[n * 4..n * 4 + 4].copy_from_slice(&[idx, c.r, c.g, c.b]);
    }
    Ok(f)
}

/// What a key slot does (`0x418550`; type byte = AJAZZ action enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyAction {
    /// `00 00 00 00` — firmware default for the key.
    Default,
    /// `05 03 00 00`
    Disabled,
    /// `01 kind value 00`: kind 1 = buttons (1 L, 2 R, 4 M, 8 back, 16 fwd), kind 3 = wheel (1 up, FF down).
    Mouse { kind: u8, value: u8 },
    /// `02 mods usage 00`; modifier bits as in the HID boot report.
    Keyboard { mods: u8, usage: u8 },
    /// `03 lo hi 00` — HID consumer usage.
    Consumer { usage: u16 },
    /// `05 02 func 00`
    Extra { func: u8 },
    /// `06 index mode repeat`
    Macro { index: u8, mode: u8, repeat: u8 },
    /// `07 a b c`
    Combo { keys: [u8; 3] },
}

impl KeyAction {
    pub fn encode(self) -> [u8; 4] {
        match self {
            KeyAction::Default => [0, 0, 0, 0],
            KeyAction::Disabled => [0x05, 0x03, 0, 0],
            KeyAction::Mouse { kind, value } => [0x01, kind, value, 0],
            KeyAction::Keyboard { mods, usage } => [0x02, mods, usage, 0],
            KeyAction::Consumer { usage } => {
                let [lo, hi] = usage.to_le_bytes();
                [0x03, lo, hi, 0]
            }
            KeyAction::Extra { func } => [0x05, 0x02, func, 0],
            KeyAction::Macro {
                index,
                mode,
                repeat,
            } => [0x06, index, mode, repeat],
            KeyAction::Combo { keys } => [0x07, keys[0], keys[1], keys[2]],
        }
    }
}

/// Keymap table (`0x418550`): 4-byte slot at `slot * 4`, trailer at 574.
pub fn keymap(slots: &[(u8, KeyAction)]) -> Result<[u8; TABLE_LEN]> {
    let mut t = [0u8; TABLE_LEN];
    for &(slot, action) in slots {
        let at = table_offset(slot)?;
        t[at..at + 4].copy_from_slice(&action.encode());
    }
    t[TABLE_LEN - 2..].copy_from_slice(&TRAILER);
    Ok(t)
}

/// System settings page (`0x4141a0`).
///
/// Byte sources [verified: RE]: the three lock check boxes are created with
/// captions 160 "Disable Windows Key" (stored at `+0x680`), 161 "Disable
/// ALT + F4" (`+0x67c`) and 162 "Disable ALT + TAB" (`+0x678`); the writer
/// copies `+0x678`, `+0x67c`, `+0x680` to bytes 2, 3, 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Byte 2.
    pub lock_alt_tab: bool,
    /// Byte 3.
    pub lock_alt_f4: bool,
    /// Byte 4.
    pub lock_win: bool,
    /// Byte 5, vendor "Fn Switch Function" (`fn_switch` in its profile DB);
    /// what the keyboard does with it: HW test pending.
    pub fn_switch: bool,
    /// Sleep-time code (byte 6): combo item data in the vendor tool,
    /// 0 = no sleep, 1 = 3 min, 2 = 5 min, 3 = 30 min [verified: RE
    /// `0x43b644..0x43b7c9`]. No visible effect over USB [verified: test],
    /// so profiles don't expose it.
    #[serde(skip)]
    pub sleep_code: u8,
    /// Key response time level 1..=5 (byte 8).
    pub response: u8,
}

impl Default for Settings {
    /// Locks off, Fn switch off, response 2 (vendor default), no sleep.
    fn default() -> Self {
        Self {
            sleep_code: 0,
            ..Self::VENDOR_DEFAULT
        }
    }
}

impl Settings {
    /// What the vendor tool stores for a new profile (`0x401ca9..0x401e0b`:
    /// fn_switch "0", sleep_time "1", key_respondtime "2"; lock boxes
    /// unchecked) [verified: RE].
    pub const VENDOR_DEFAULT: Settings = Settings {
        lock_alt_tab: false,
        lock_alt_f4: false,
        lock_win: false,
        fn_switch: false,
        sleep_code: 1,
        response: 2,
    };
}

pub fn settings(s: &Settings) -> Result<Report> {
    if !(1..=5).contains(&s.response) {
        return Err(Error::Invalid(format!(
            "response level {} not in 1..=5",
            s.response
        )));
    }
    let mut r = [0u8; REPORT_LEN];
    r[1] = 0x01;
    r[2] = u8::from(s.lock_alt_tab);
    r[3] = u8::from(s.lock_alt_f4);
    r[4] = u8::from(s.lock_win);
    r[5] = u8::from(s.fn_switch);
    r[6] = s.sleep_code;
    r[8] = s.response;
    r[62..64].copy_from_slice(&TRAILER);
    Ok(r)
}

/// Macro modes: item data of the vendor's mode combo box (`0x410409..0x41059e`,
/// read back with `GetCurData` at `0x412499`) [verified: RE].
pub mod macro_mode {
    /// 242 "Play Once"
    pub const ONCE: u8 = 0;
    /// 243 "Play Multiple Times"; the repeat byte is the loop count 1..=255.
    pub const TIMES: u8 = 1;
    /// 244 "Stop when key is pressed again"
    pub const UNTIL_PRESSED: u8 = 2;
    /// 246 "Release to stop"
    pub const WHILE_HELD: u8 = 3;
    /// 247 "Click to play"
    pub const CLICK: u8 = 4;
}

/// Macro buffer (`0x42d5e0`): 0xE00 bytes, 100 index slots.
pub const MACRO_BUF_LEN: usize = 0xE00;
pub const MAX_MACROS: usize = 100;
/// Vendor capacity check `(macros + actions) * 8 > 0xA8C` → refuse.
pub const MACRO_CAPACITY: usize = 0xA8C;
/// Shortest delay the vendor writes (`cmovg` with 10).
pub const MACRO_MIN_DELAY: u16 = 10;

/// One macro action: a key or mouse button going down or up, then a delay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroEvent {
    pub kind: MacroInput,
    /// HID keyboard usage, or mouse button bit (1 left, 2 right, 4 middle).
    pub code: u8,
    pub down: bool,
    /// Milliseconds after the event; the keyboard waits at least 10.
    pub delay: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroInput {
    Key,
    Mouse,
}

impl MacroEvent {
    /// Event entry `[00, 00, code, flags]` (key down `B0` / up `30`, mouse
    /// down `90` / up `10`) and delay entry `[lo, hi, 00, 50]`.
    fn entries(self) -> [[u8; 4]; 2] {
        let flags = match (self.kind, self.down) {
            (MacroInput::Key, true) => 0xB0,
            (MacroInput::Key, false) => 0x30,
            (MacroInput::Mouse, true) => 0x90,
            (MacroInput::Mouse, false) => 0x10,
        };
        let [lo, hi] = self.delay.max(MACRO_MIN_DELAY).to_le_bytes();
        [[0, 0, self.code, flags], [lo, hi, 0, 0x50]]
    }
}

/// Macro buffer (`0x42d5e0`), returned as the bytes to send (a multiple of
/// 64; the chunk count is `len / 64`).
///
/// * index: 100 × 4 bytes; slot `i` = u16 LE offset of macro `i`'s block,
///   `FF FF FF FF` for an empty macro, zero for unused slots;
/// * blocks from `0x190`: 8-byte header `[count lo, count hi, 0…]` and
///   `count` 4-byte entries (2 per action);
/// * chunks = ceil(used / 64) + 1, `AA 55` in the last two bytes.
pub fn macros(list: &[&[MacroEvent]]) -> Result<Vec<u8>> {
    if list.len() > MAX_MACROS {
        return Err(Error::Invalid(format!(
            "{} macros, max {MAX_MACROS}",
            list.len()
        )));
    }
    let actions: usize = list.iter().map(|m| m.len()).sum();
    if (list.len() + actions) * 8 > MACRO_CAPACITY {
        return Err(Error::Invalid(format!(
            "macros too long: {actions} actions in {} macros (the keyboard holds {} together)",
            list.len(),
            MACRO_CAPACITY / 8
        )));
    }
    let mut buf = vec![0u8; MACRO_BUF_LEN];
    let mut off = MAX_MACROS * 4;
    for (i, m) in list.iter().enumerate() {
        if m.is_empty() {
            buf[i * 4..i * 4 + 4].copy_from_slice(&[0xFF; 4]);
            continue;
        }
        let count = m.len() * 2;
        buf[i * 4..i * 4 + 2].copy_from_slice(&(off as u16).to_le_bytes());
        buf[off..off + 2].copy_from_slice(&(count as u16).to_le_bytes());
        for (j, e) in m.iter().enumerate() {
            let at = off + 8 + j * 8;
            let [ev, delay] = e.entries();
            buf[at..at + 4].copy_from_slice(&ev);
            buf[at + 4..at + 8].copy_from_slice(&delay);
        }
        off += count * 4 + 8;
    }
    // The capacity check keeps `off` ≤ 0x190 + 0xA8C, far below 0xE00.
    let len = (off.div_ceil(REPORT_LEN) + 1) * REPORT_LEN;
    buf.truncate(len);
    buf[len - 2..].copy_from_slice(&TRAILER);
    Ok(buf)
}

fn table_offset(idx: u8) -> Result<usize> {
    if idx > MAX_TABLE_INDEX {
        return Err(Error::Invalid(format!(
            "table index {idx} > {MAX_TABLE_INDEX}"
        )));
    }
    Ok(usize::from(idx) * 4)
}

fn check_range(name: &str, v: u8, max: u8) -> Result<()> {
    if v > max {
        return Err(Error::Invalid(format!("{name} {v} > {max}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn readback_inverse_is_exact_except_two_collisions() {
        let mut off = Vec::new();
        for x in 0..=255u16 {
            let v = (x * 254 / 256) as u8;
            let back = unscale_readback(v);
            if u16::from(back) != x {
                assert_eq!(u16::from(back).abs_diff(x), 1);
                off.push(x);
            }
        }
        assert_eq!(off, [1, 129]);
        assert_eq!(unscale_readback(0xFD), 0xFF);
        assert_eq!(unscale_readback(0x63), 0x64);
    }

    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn control_packets_match_vendor() {
        assert_eq!(
            hex(&control(cmd::START, 0, 0)[..10]),
            "04180000000000000000"
        );
        assert_eq!(
            hex(&control(cmd::LIGHTING, 0, 1)[..10]),
            "04130000000000000100"
        );
        assert_eq!(
            hex(&control(cmd::BANK_WRITE, 0, 9)[..10]),
            "04230000000000000900"
        );
        assert_eq!(
            hex(&control(cmd::SETTINGS, 1, 1)[..10]),
            "04170100000000000100"
        );
        assert!(control(cmd::SAVE, 0, 0)[10..].iter().all(|&b| b == 0));
    }

    #[test]
    fn lighting_layout() {
        let l = Lighting {
            mode: 11,
            color: Rgb::new(0x11, 0x22, 0x33),
            colorful: true,
            brightness: 5,
            speed: 3,
            direction: 2,
        };
        let p = lighting(&l).unwrap();
        assert_eq!(hex(&p[..16]), "0b11223300000000010503020000aa55");
        assert!(p[16..].iter().all(|&b| b == 0));
    }

    #[test]
    fn lighting_off_sends_only_mode_and_trailer() {
        let l = Lighting {
            mode: 0,
            color: Rgb::new(1, 2, 3),
            colorful: true,
            brightness: 5,
            speed: 5,
            direction: 3,
        };
        let p = lighting(&l).unwrap();
        assert_eq!(hex(&p[..16]), "0000000000000000000000000000aa55");
    }

    #[test]
    fn lighting_rejects_out_of_range() {
        let l = Lighting {
            mode: 1,
            color: Rgb::BLACK,
            colorful: false,
            brightness: 6,
            speed: 0,
            direction: 0,
        };
        assert!(lighting(&l).is_err());
    }

    #[test]
    fn custom_mode_matches_ak820_verified_packet() {
        assert_eq!(
            hex(&custom_mode(5).unwrap()[..16]),
            "8000000000000000000500000000aa55"
        );
    }

    #[test]
    fn colour_bank_layout() {
        // W = LED 39 red (ak820 HW-verified example uses the same index).
        let t = colour_bank(&[(39, Rgb::new(0xFF, 0, 0)), (1, Rgb::new(0, 0x63, 0xFD))]).unwrap();
        assert_eq!(hex(&t[4..8]), "010063fd");
        assert_eq!(hex(&t[156..160]), "27ff0000");
        assert_eq!(hex(&t[574..]), "aa55");
        assert_eq!(t.iter().filter(|&&b| b != 0).count(), 3 + 2 + 2);
        assert!(colour_bank(&[(143, Rgb::BLACK)]).is_err());
    }

    #[test]
    fn colour_bank_roundtrip_via_parser() {
        let input = vec![(1, Rgb::new(0, 0x63, 0xFD)), (121, Rgb::new(1, 2, 3))];
        let t = colour_bank(&input).unwrap();
        assert_eq!(parse_colour_bank(&t), input);
    }

    #[test]
    fn parses_real_readback_chunk() {
        // First chunk of backups/2026-12-01-initial-colour-bank-read.log.
        let mut chunk = vec![0u8; 4];
        for i in 1..=13u8 {
            chunk.extend([i, 0x00, 0x63, 0xFD]);
        }
        chunk.extend([14, 0, 0, 0, 15, 0, 0, 0]);
        let parsed = parse_colour_bank(&chunk);
        assert_eq!(parsed.len(), 15);
        assert_eq!(parsed[0], (1, Rgb::new(0, 0x63, 0xFD)));
        assert_eq!(parsed[13], (14, Rgb::BLACK));
    }

    #[test]
    fn direct_frame_is_sequential_without_trailer() {
        let f = direct_frame(&[(5, Rgb::new(1, 2, 3)), (119, Rgb::new(4, 5, 6))]).unwrap();
        assert_eq!(hex(&f[..8]), "0501020377040506");
        assert!(f[8..].iter().all(|&b| b == 0));
        assert!(direct_frame(&vec![(1, Rgb::BLACK); 129]).is_err());
    }

    #[test]
    fn vendor_scaling() {
        assert_eq!(Rgb::new(255, 128, 0).scaled(256), Rgb::new(255, 128, 0));
        assert_eq!(Rgb::new(255, 128, 1).scaled(128), Rgb::new(127, 64, 0));
    }

    #[test]
    fn key_action_encodings() {
        assert_eq!(KeyAction::Default.encode(), [0, 0, 0, 0]);
        assert_eq!(KeyAction::Disabled.encode(), [5, 3, 0, 0]);
        assert_eq!(
            KeyAction::Mouse { kind: 1, value: 1 }.encode(),
            [1, 1, 1, 0]
        );
        assert_eq!(
            KeyAction::Mouse {
                kind: 3,
                value: 0xFF
            }
            .encode(),
            [1, 3, 0xFF, 0]
        );
        assert_eq!(
            KeyAction::Keyboard {
                mods: 0x08,
                usage: 0x07
            }
            .encode(),
            [2, 8, 7, 0]
        ); // Win+D
        assert_eq!(
            KeyAction::Consumer { usage: 0xCD }.encode(),
            [3, 0xCD, 0, 0]
        );
        assert_eq!(
            KeyAction::Macro {
                index: 2,
                mode: 1,
                repeat: 3
            }
            .encode(),
            [6, 2, 1, 3]
        );
        let t = keymap(&[(39, KeyAction::Disabled)]).unwrap();
        assert_eq!(&t[156..160], &[5, 3, 0, 0]);
        assert_eq!(&t[574..], &TRAILER);
    }

    #[test]
    fn settings_layout() {
        let s = Settings {
            lock_alt_tab: true,
            lock_alt_f4: false,
            lock_win: true,
            fn_switch: true,
            sleep_code: 2,
            response: 3,
        };
        let p = settings(&s).unwrap();
        assert_eq!(hex(&p[..10]), "00010100010102000300");
        assert_eq!(&p[62..], &TRAILER);
        assert!(settings(&Settings { response: 0, ..s }).is_err());
    }

    #[test]
    fn macro_buffer_layout() {
        let key = |code, down, delay| MacroEvent {
            kind: MacroInput::Key,
            code,
            down,
            delay,
        };
        let a = [key(0x04, true, 5), key(0x04, false, 300)];
        let b = [MacroEvent {
            kind: MacroInput::Mouse,
            code: 1,
            down: true,
            delay: 20,
        }];
        let buf = macros(&[&a, &[], &b]).unwrap();
        // index: 0x190, empty, 0x190 + 8 + 4 * 4 = 0x1A8, unused.
        assert_eq!(hex(&buf[..16]), "90010000ffffffffa801000000000000");
        // block a: count 4; A down (delay clamped to 10), A up 300 ms.
        assert_eq!(hex(&buf[0x190..0x198]), "0400000000000000");
        assert_eq!(hex(&buf[0x198..0x1A8]), "000004b00a000050000004302c010050");
        // block b: count 2; left button down, 20 ms.
        assert_eq!(hex(&buf[0x1A8..0x1B8]), "02000000000000000000019014000050");
        // used = 0x1B8 = 440 bytes → ceil(440 / 64) + 1 = 8 chunks.
        assert_eq!(buf.len(), 8 * 64);
        assert_eq!(&buf[buf.len() - 2..], &TRAILER);
        // No macros: index only (400 bytes) → 7 + 1 chunks.
        assert_eq!(macros(&[]).unwrap().len(), 8 * 64);
    }

    #[test]
    fn macro_capacity_matches_vendor_check() {
        let e = MacroEvent {
            kind: MacroInput::Key,
            code: 4,
            down: true,
            delay: 10,
        };
        // (1 macro + 336 actions) * 8 = 2696 <= 2700; 337 actions → 2704.
        assert!(macros(&[&vec![e; 336]]).is_ok());
        assert!(macros(&[&vec![e; 337]]).is_err());
        let many: Vec<&[MacroEvent]> = vec![&[]; 101];
        assert!(macros(&many).is_err());
    }
}
