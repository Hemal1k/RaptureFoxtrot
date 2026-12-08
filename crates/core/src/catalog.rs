//! Static data the GUI is generated from (keys, effects, limits), served by
//! the Tauri `catalog` command.

use serde::Serialize;

use crate::effects::{self, MIN_VISIBLE_BRIGHTNESS};
use crate::error::Result;
use crate::layout::Layout;

#[derive(Debug, Serialize)]
pub struct KeyView {
    pub name: String,
    pub light_index: u8,
    pub row: u8,
    pub col: u8,
    /// `[left, top, width, height]` on the vendor 800×300 canvas.
    pub rect: [u16; 4],
    /// HID usage the key sends (shows pressed keys in the GUI).
    pub code: u8,
}

#[derive(Debug, Serialize)]
pub struct EffectView {
    pub id: &'static str,
    pub mode: u8,
    pub caps: u8,
}

#[derive(Debug, Serialize)]
pub struct Catalog {
    pub keys: Vec<KeyView>,
    pub effects: Vec<EffectView>,
    pub min_visible_brightness: u8,
}

impl Catalog {
    pub fn foxtrot() -> Result<Self> {
        let layout = Layout::foxtrot()?;
        Ok(Catalog {
            keys: layout
                .keys
                .into_iter()
                .map(|k| KeyView {
                    name: k.name,
                    light_index: k.light_index,
                    row: k.row,
                    col: k.col,
                    rect: k.rect,
                    code: k.code,
                })
                .collect(),
            effects: effects::EFFECTS
                .iter()
                .map(|e| EffectView {
                    id: e.id,
                    mode: e.mode,
                    caps: e.caps.0,
                })
                .collect(),
            min_visible_brightness: MIN_VISIBLE_BRIGHTNESS,
        })
    }
}
