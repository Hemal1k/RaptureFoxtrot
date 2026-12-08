//! HID keyboard usages (USB HID Usage Tables, page 0x07): from Windows scan
//! codes (pressed keys on the drawing, key capture) and their short names.

/// Usage of a key from its scan code (set 1) and extended flag.
pub fn usage_of_scan(scan: u16, ext: bool) -> Option<u8> {
    let u = if ext {
        match scan {
            0x1C => 0x58, // numpad Enter
            0x1D => 0xE4, // right Ctrl
            0x35 => 0x54, // numpad /
            0x37 => 0x46, // Print Screen
            0x38 => 0xE6, // right Alt
            0x45 => 0x53, // Num Lock
            0x47 => 0x4A, // Home
            0x48 => 0x52, // up
            0x49 => 0x4B, // Page Up
            0x4B => 0x50, // left
            0x4D => 0x4F, // right
            0x4F => 0x4D, // End
            0x50 => 0x51, // down
            0x51 => 0x4E, // Page Down
            0x52 => 0x49, // Insert
            0x53 => 0x4C, // Delete
            0x5B => 0xE3, // left Win
            0x5C => 0xE7, // right Win
            0x5D => 0x65, // Menu
            _ => return None,
        }
    } else {
        const QWERTYUIOP: [u8; 10] = [0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13];
        const ASDFGHJKL: [u8; 9] = [0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F];
        const ZXCVBNM: [u8; 7] = [0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10];
        match scan {
            0x01 => 0x29,
            0x02..=0x0B => 0x1E + (scan - 0x02) as u8,
            0x0C => 0x2D,
            0x0D => 0x2E,
            0x0E => 0x2A,
            0x0F => 0x2B,
            0x10..=0x19 => QWERTYUIOP[usize::from(scan - 0x10)],
            0x1A => 0x2F,
            0x1B => 0x30,
            0x1C => 0x28,
            0x1D => 0xE0,
            0x1E..=0x26 => ASDFGHJKL[usize::from(scan - 0x1E)],
            0x27 => 0x33,
            0x28 => 0x34,
            0x29 => 0x35,
            0x2A => 0xE1,
            0x2B => 0x31,
            0x2C..=0x32 => ZXCVBNM[usize::from(scan - 0x2C)],
            0x33 => 0x36,
            0x34 => 0x37,
            0x35 => 0x38,
            0x36 => 0xE5,
            0x37 => 0x55,
            0x38 => 0xE2,
            0x39 => 0x2C,
            0x3A => 0x39,
            0x3B..=0x44 => 0x3A + (scan - 0x3B) as u8,
            0x45 => 0x48, // Pause (Num Lock comes extended)
            0x46 => 0x47,
            0x47 => 0x5F,
            0x48 => 0x60,
            0x49 => 0x61,
            0x4A => 0x56,
            0x4B => 0x5C,
            0x4C => 0x5D,
            0x4D => 0x5E,
            0x4E => 0x57,
            0x4F => 0x59,
            0x50 => 0x5A,
            0x51 => 0x5B,
            0x52 => 0x62,
            0x53 => 0x63,
            0x56 => 0x64,
            0x57 => 0x44,
            0x58 => 0x45,
            _ => return None,
        }
    };
    Some(u)
}

/// Short name of a usage (key editor, macro steps).
pub fn usage_name(usage: u8) -> String {
    let s = match usage {
        0x04..=0x1D => return char::from(b'A' + (usage - 0x04)).to_string(),
        0x1E..=0x26 => return char::from(b'1' + (usage - 0x1E)).to_string(),
        0x27 => "0",
        0x28 => "Enter",
        0x29 => "Esc",
        0x2A => "Backspace",
        0x2B => "Tab",
        0x2C => "Space",
        0x2D => "-",
        0x2E => "=",
        0x2F => "[",
        0x30 => "]",
        0x31 => "\\",
        0x33 => ";",
        0x34 => "'",
        0x35 => "`",
        0x36 => ",",
        0x37 => ".",
        0x38 => "/",
        0x39 => "Caps Lock",
        0x3A..=0x45 => return format!("F{}", usage - 0x39),
        0x46 => "Print Screen",
        0x47 => "Scroll Lock",
        0x48 => "Pause",
        0x49 => "Insert",
        0x4A => "Home",
        0x4B => "Page Up",
        0x4C => "Delete",
        0x4D => "End",
        0x4E => "Page Down",
        0x4F => "→",
        0x50 => "←",
        0x51 => "↓",
        0x52 => "↑",
        0x53 => "Num Lock",
        0x54 => "Num /",
        0x55 => "Num *",
        0x56 => "Num -",
        0x57 => "Num +",
        0x58 => "Num Enter",
        0x59..=0x61 => return format!("Num {}", usage - 0x58),
        0x62 => "Num 0",
        0x63 => "Num .",
        0x64 => "\\ (ISO)",
        0x65 => "Menu",
        0xE0 => "Ctrl",
        0xE1 => "Shift",
        0xE2 => "Alt",
        0xE3 => "Win",
        0xE4 => "Right Ctrl",
        0xE5 => "Right Shift",
        0xE6 => "AltGr",
        0xE7 => "Right Win",
        _ => return format!("0x{usage:02x}"),
    };
    s.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_codes() {
        assert_eq!(usage_of_scan(0x1E, false), Some(0x04)); // A
        assert_eq!(usage_of_scan(0x2C, false), Some(0x1D)); // Z (physical)
        assert_eq!(usage_of_scan(0x0B, false), Some(0x27)); // 0
        assert_eq!(usage_of_scan(0x58, false), Some(0x45)); // F12
        assert_eq!(usage_of_scan(0x1C, true), Some(0x58)); // numpad Enter
        assert_eq!(usage_of_scan(0x45, true), Some(0x53)); // Num Lock
        assert_eq!(usage_name(0x04), "A");
        assert_eq!(usage_name(0x27), "0");
        assert_eq!(usage_name(0x45), "F12");
        assert_eq!(usage_name(0x61), "Num 9");
    }
}
