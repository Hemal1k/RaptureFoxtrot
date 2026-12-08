//! Physical key table, generated from the vendor `rgb-keyboard.xml`
//! (see `tools/re/gen_layout.py`) and embedded at compile time.

use serde::Deserialize;

use crate::error::{Error, Result};

const FOXTROT_LAYOUT: &str = include_str!("../devices/foxtrot/layout.toml");

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Key {
    /// Vendor key name (e.g. `Esc`, `!1`, `Shift_L`).
    pub name: String,
    /// Default HID keyboard usage.
    pub code: u8,
    /// Vendor key id.
    pub key_index: u8,
    /// LED index in the colour bank / direct frame.
    pub light_index: u8,
    pub row: u8,
    pub col: u8,
    /// Vendor UI rectangle `[left, top, width, height]` on an 800×300 canvas.
    pub rect: [u16; 4],
    /// Key cannot be remapped on the Fn layer.
    pub fn_disable: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Layout {
    pub cols: u8,
    pub rows: u8,
    #[serde(rename = "key")]
    pub keys: Vec<Key>,
}

impl Layout {
    /// The FOXTROT 99-key layout.
    pub fn foxtrot() -> Result<Self> {
        let l: Layout = toml::from_str(FOXTROT_LAYOUT).map_err(|e| Error::Layout(e.to_string()))?;
        l.validate()?;
        Ok(l)
    }

    fn validate(&self) -> Result<()> {
        let mut seen = [false; 256];
        for k in &self.keys {
            if k.light_index == 0 || k.light_index > crate::packet::MAX_TABLE_INDEX {
                return Err(Error::Layout(format!(
                    "{}: light index {} out of range",
                    k.name, k.light_index
                )));
            }
            let s = &mut seen[usize::from(k.light_index)];
            if *s {
                return Err(Error::Layout(format!(
                    "duplicate light index {}",
                    k.light_index
                )));
            }
            *s = true;
        }
        // Profiles address keys by name, so names must be unique.
        let mut names: Vec<String> = self.keys.iter().map(|k| k.name.to_lowercase()).collect();
        names.sort_unstable();
        if let Some(w) = names.windows(2).find(|w| w[0] == w[1]) {
            return Err(Error::Layout(format!("duplicate key name {:?}", w[0])));
        }
        Ok(())
    }

    pub fn by_name(&self, name: &str) -> Option<&Key> {
        self.keys.iter().find(|k| k.name.eq_ignore_ascii_case(name))
    }

    pub fn by_light(&self, idx: u8) -> Option<&Key> {
        self.keys.iter().find(|k| k.light_index == idx)
    }

    /// All LED indices in layout order.
    pub fn lights(&self) -> impl Iterator<Item = u8> + '_ {
        self.keys.iter().map(|k| k.light_index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foxtrot_layout_loads() {
        let l = Layout::foxtrot().unwrap();
        assert_eq!(l.keys.len(), 99);
        assert_eq!((l.cols, l.rows), (18, 6));
        assert_eq!(l.by_name("W").unwrap().light_index, 39);
        assert_eq!(l.by_name("Enter").unwrap().light_index, 85);
        assert_eq!(l.by_name("Num_Enter").unwrap().light_index, 106);
        assert_eq!(l.by_name("del").unwrap().light_index, 119);
    }

    #[test]
    fn lights_match_hardware_readback() {
        // Non-zero entries of tests/data/colour-bank-read.log (the keyboard's colour bank, read 2026-12-01 before any write).
        let lit: Vec<u8> = include_str!("../tests/data/colour-bank-read.log")
            .lines()
            .filter(|l| l.starts_with("< ") && !l.contains("f5 00 01"))
            .flat_map(|l| {
                let body = l[2..]
                    .split(" (n=")
                    .next()
                    .unwrap_or("")
                    .split("...")
                    .next()
                    .unwrap_or("");
                let b: Vec<u8> = body
                    .split_whitespace()
                    .filter_map(|h| u8::from_str_radix(h, 16).ok())
                    .collect();
                b.as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|e| e[1..] != [0, 0, 0])
                    .map(|e| e[0])
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut from_layout: Vec<u8> = Layout::foxtrot().unwrap().lights().collect();
        let mut lit_sorted = lit.clone();
        from_layout.sort_unstable();
        lit_sorted.sort_unstable();
        assert_eq!(lit_sorted, from_layout);
    }
}
