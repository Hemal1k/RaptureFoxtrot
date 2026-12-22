//! Profiles: the complete desired keyboard state (ADR-0004), stored as TOML.
//!
//! A profile is turned into a list of onboard [`Write`]s; the daemon compares
//! them with what it applied last and skips identical writes (ADR-0005).
//! Keymap, macros and system settings cannot be read back, so a factory-state
//! write for one of them is skipped while that area's state is unknown
//! (never written by us): the keyboard keeps what the vendor tool left there
//! until the user configures something (ADR-0012).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::device::Layer;
use crate::effects::{self, Caps, Direction};
use crate::error::{Error, Result};
use crate::layout::Layout;
use crate::packet::{self, KeyAction, Lighting, MacroEvent, Rgb, Settings, macro_mode};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Executable file names (case-insensitive, e.g. `game.exe`) that
    /// activate this profile when their window is in the foreground.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    pub lighting: LightingCfg,
    /// Remapped keys; keys not listed keep their default function.
    #[serde(default, skip_serializing_if = "Keys::is_empty")]
    pub keys: Keys,
    /// Onboard macros; [`KeyAction::Macro`] `index` points into this list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub macros: Vec<Macro>,
    /// Key locks, Fn switch, key response time.
    #[serde(default, skip_serializing_if = "is_default_system")]
    pub system: Settings,
}

fn is_default_system(s: &Settings) -> bool {
    *s == Settings::default()
}

/// Key name (as in `devices/foxtrot/layout.toml`) to action, per layer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keys {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub base: BTreeMap<String, KeyAction>,
    #[serde(rename = "fn", skip_serializing_if = "BTreeMap::is_empty")]
    pub fn_layer: BTreeMap<String, KeyAction>,
}

impl Keys {
    pub fn is_empty(&self) -> bool {
        self.base.is_empty() && self.fn_layer.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Macro {
    pub name: String,
    #[serde(default)]
    pub steps: Vec<MacroEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LightingCfg {
    /// A built-in firmware effect (`effects::EFFECTS`).
    Effect {
        effect: String,
        #[serde(default = "white")]
        colour: Rgb,
        #[serde(default)]
        colourful: bool,
        #[serde(default = "default_brightness")]
        brightness: u8,
        #[serde(default = "default_speed")]
        speed: u8,
        /// Defaults to right (horizontal effects) or down (vertical ones).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<Direction>,
    },
    /// Per-key colours (custom mode + colour bank).
    PerKey {
        #[serde(default = "default_brightness")]
        brightness: u8,
        /// Colour of every key not listed in `keys`.
        #[serde(default)]
        base: Rgb,
        /// Key name (as in `devices/foxtrot/layout.toml`) → colour.
        #[serde(default)]
        keys: BTreeMap<String, Rgb>,
    },
}

fn white() -> Rgb {
    Rgb::new(0xFF, 0xFF, 0xFF)
}
fn default_brightness() -> u8 {
    effects::DEFAULT_BRIGHTNESS
}
fn default_speed() -> u8 {
    effects::DEFAULT_SPEED
}

/// One onboard write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "write", rename_all = "snake_case")]
pub enum Write {
    Lighting {
        lighting: Lighting,
    },
    CustomMode {
        brightness: u8,
    },
    ColourBank {
        bank: Vec<(u8, Rgb)>,
    },
    /// A whole keymap layer; slots not listed are default (`00`).
    Keymap {
        layer: Layer,
        slots: Vec<(u8, KeyAction)>,
    },
    /// All onboard macros.
    Macros {
        macros: Vec<Vec<MacroEvent>>,
    },
    System {
        settings: Settings,
    },
}

/// The onboard area a write replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Area {
    Lighting,
    Keymap(Layer),
    Macros,
    System,
}

impl Write {
    fn area(&self) -> Area {
        match self {
            Self::Lighting { .. } | Self::CustomMode { .. } | Self::ColourBank { .. } => {
                Area::Lighting
            }
            Self::Keymap { layer, .. } => Area::Keymap(*layer),
            Self::Macros { .. } => Area::Macros,
            Self::System { .. } => Area::System,
        }
    }

    pub fn is_lighting(&self) -> bool {
        self.area() == Area::Lighting
    }

    /// Factory state of an area that cannot be read back (default keymap,
    /// no macros, default settings).
    fn is_factory(&self) -> bool {
        match self {
            Self::Keymap { slots, .. } => slots.iter().all(|(_, a)| *a == KeyAction::Default),
            Self::Macros { macros } => macros.is_empty(),
            Self::System { settings } => *settings == Settings::default(),
            _ => false,
        }
    }
}

impl LightingCfg {
    /// The same lighting with brightness 0, which renders dark on the
    /// keyboard ([verified: test], docs/protocol.md). Only the brightness
    /// changes, so the daemon rewrites the mode packet but not the colour bank.
    pub fn dark(&self) -> Self {
        let mut l = self.clone();
        match &mut l {
            Self::Effect { brightness, .. } | Self::PerKey { brightness, .. } => *brightness = 0,
        }
        l
    }

    /// The same lighting in another colour, where the effect shows one colour.
    pub fn with_colour(&self, new: Rgb) -> Self {
        let mut l = self.clone();
        if let Self::Effect {
            effect,
            colour,
            colourful: false,
            ..
        } = &mut l
            && effects::by_id(effect).is_some_and(|e| e.caps.has(effects::Caps::COLOUR))
        {
            *colour = new;
        }
        l
    }

    /// Validate and translate into onboard writes. Nothing is sent here.
    pub fn writes(&self, layout: &Layout) -> Result<Vec<Write>> {
        match self {
            Self::Effect {
                effect,
                colour,
                colourful,
                brightness,
                speed,
                direction,
            } => {
                let e = effects::by_id(effect)
                    .ok_or_else(|| Error::Invalid(format!("unknown effect {effect:?}")))?;
                let direction = match direction {
                    Some(d) if !d.allowed(e.caps) => {
                        return Err(Error::Invalid(format!(
                            "effect {} has no direction {d:?}",
                            e.id
                        )));
                    }
                    Some(d) => *d,
                    None if e.caps.has(Caps::VERTICAL) => Direction::Down,
                    None => Direction::Right,
                };
                let l = Lighting {
                    mode: e.mode,
                    color: *colour,
                    colorful: *colourful,
                    brightness: *brightness,
                    speed: *speed,
                    direction: direction.byte(),
                };
                packet::lighting(&l)?; // range checks
                Ok(vec![Write::Lighting { lighting: l }])
            }
            Self::PerKey {
                brightness,
                base,
                keys,
            } => {
                packet::custom_mode(*brightness)?;
                let mut bank: Vec<(u8, Rgb)> = layout.lights().map(|i| (i, *base)).collect();
                for (name, c) in keys {
                    let key = layout
                        .by_name(name)
                        .ok_or_else(|| Error::Invalid(format!("unknown key {name:?}")))?;
                    if let Some(e) = bank.iter_mut().find(|(i, _)| *i == key.light_index) {
                        e.1 = *c;
                    }
                }
                Ok(vec![
                    Write::CustomMode {
                        brightness: *brightness,
                    },
                    Write::ColourBank { bank },
                ])
            }
        }
    }
}

/// Whether `target[i]` has to be written, given the writes applied last
/// (ADR-0005: do not rewrite flash needlessly).
///
/// * Lighting: compared as a whole plan of the same shape, because a
///   different number of lighting writes means a different mode.
/// * Keymap / macros / settings: compared with the last write of the same
///   area. With none recorded the state there is unknown (no readback); a
///   factory-state write is then skipped, so the keyboard keeps what was
///   configured before (ADR-0012).
pub fn needed(applied: &[Write], target: &[Write], i: usize) -> bool {
    let Some(t) = target.get(i) else {
        return false;
    };
    if t.is_lighting() {
        let old: Vec<&Write> = applied.iter().filter(|w| w.is_lighting()).collect();
        let new = target.iter().filter(|w| w.is_lighting()).count();
        let pos = target[..i].iter().filter(|w| w.is_lighting()).count();
        return !(old.len() == new && old.get(pos) == Some(&t));
    }
    match applied.iter().find(|a| a.area() == t.area()) {
        Some(a) => a != t,
        None => !t.is_factory(),
    }
}

/// Record a successful write of `w` in the applied state. Lighting writes
/// are recorded as a whole plan by [`settle`].
pub fn record(applied: &mut Vec<Write>, w: &Write) {
    if w.is_lighting() {
        return;
    }
    if let Some(a) = applied.iter_mut().find(|a| a.area() == w.area()) {
        *a = w.clone();
    } else {
        applied.push(w.clone());
    }
}

/// Applied state after the whole `target` plan went through: its lighting
/// plan replaces the old one; other areas keep their record unless written.
pub fn settle(applied: &mut Vec<Write>, target: &[Write]) {
    applied.retain(|w| !w.is_lighting());
    applied.extend(target.iter().filter(|w| w.is_lighting()).cloned());
}

/// Forget the lighting state (after a failed lighting write).
pub fn forget_lighting(applied: &mut Vec<Write>) {
    applied.retain(|w| !w.is_lighting());
}

impl Profile {
    /// The keyboard's state as found before this project touched it:
    /// Static `#0064FF`, brightness 5, speed 3 (verified readback).
    pub fn factory() -> Self {
        Self {
            apps: Vec::new(),
            lighting: LightingCfg::Effect {
                effect: "static".into(),
                colour: Rgb::new(0x00, 0x64, 0xFF),
                colourful: false,
                brightness: 5,
                speed: 3,
                direction: None,
            },
            keys: Keys::default(),
            macros: Vec::new(),
            system: Settings::default(),
        }
    }

    pub fn from_toml(s: &str) -> Result<Self> {
        toml::from_str(s).map_err(|e| Error::Invalid(format!("profile: {e}")))
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| Error::Invalid(format!("profile: {e}")))
    }

    /// The full plan: lighting, then macros (keys refer to them), both
    /// keymap layers and the system settings. Validates everything first.
    pub fn writes(&self, layout: &Layout) -> Result<Vec<Write>> {
        self.writes_with(layout, self.lighting.writes(layout)?)
    }

    /// Like [`Self::writes`] with a different lighting plan (dark mode).
    pub fn writes_with(&self, layout: &Layout, lighting: Vec<Write>) -> Result<Vec<Write>> {
        let mut w = lighting;
        w.push(Write::Macros {
            macros: self.macro_events()?,
        });
        w.push(Write::Keymap {
            layer: Layer::Base,
            slots: self.slots(layout, Layer::Base)?,
        });
        w.push(Write::Keymap {
            layer: Layer::Fn,
            slots: self.slots(layout, Layer::Fn)?,
        });
        packet::settings(&self.system)?; // range checks
        w.push(Write::System {
            settings: self.system,
        });
        Ok(w)
    }

    fn macro_events(&self) -> Result<Vec<Vec<MacroEvent>>> {
        let list: Vec<Vec<MacroEvent>> = self.macros.iter().map(|m| m.steps.clone()).collect();
        let refs: Vec<&[MacroEvent]> = list.iter().map(Vec::as_slice).collect();
        packet::macros(&refs)?; // count and capacity checks
        Ok(list)
    }

    fn slots(&self, layout: &Layout, layer: Layer) -> Result<Vec<(u8, KeyAction)>> {
        let map = match layer {
            Layer::Base => &self.keys.base,
            Layer::Fn => &self.keys.fn_layer,
        };
        let mut slots = Vec::with_capacity(map.len());
        for (name, action) in map {
            let key = layout
                .by_name(name)
                .ok_or_else(|| Error::Invalid(format!("unknown key {name:?}")))?;
            // Remapping Fn itself would take the Fn layer (and the way back
            // to the defaults through it) away.
            if key.name == "Fn" {
                return Err(Error::Invalid("the Fn key cannot be remapped".into()));
            }
            // Fn+Esc held 3 s is the factory reset (user manual): the way
            // back if a profile makes the keyboard unusable. Keep it.
            if layer == Layer::Fn && key.name == "Esc" {
                return Err(Error::Invalid(
                    "Fn+Esc is the factory reset and cannot be remapped".into(),
                ));
            }
            if layer == Layer::Fn && key.fn_disable {
                return Err(Error::Invalid(format!(
                    "{name} cannot be remapped on the Fn layer"
                )));
            }
            if let KeyAction::Macro {
                index,
                mode,
                repeat,
            } = *action
            {
                if usize::from(index) >= self.macros.len() {
                    return Err(Error::Invalid(format!("{name}: no macro {index}")));
                }
                if mode > macro_mode::CLICK {
                    return Err(Error::Invalid(format!("{name}: macro mode {mode}")));
                }
                if mode == macro_mode::TIMES && repeat == 0 {
                    return Err(Error::Invalid(format!("{name}: repeat count 0")));
                }
            }
            if *action != KeyAction::Default {
                slots.push((key.key_index, *action));
            }
        }
        packet::keymap(&slots)?; // slot range checks
        Ok(slots)
    }

    /// Whether `exe` (a file name such as `Game.EXE`) activates this profile.
    pub fn matches_app(&self, exe: &str) -> bool {
        self.apps.iter().any(|a| a.eq_ignore_ascii_case(exe))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_colour_changes_one_colour_effects_only() {
        let red = Rgb::new(255, 0, 0);
        let make = |effect: &str, colourful| LightingCfg::Effect {
            effect: effect.into(),
            colour: Rgb::new(0, 0, 255),
            colourful,
            brightness: 5,
            speed: 3,
            direction: None,
        };
        let colour = |l: &LightingCfg| match l.with_colour(red) {
            LightingCfg::Effect { colour, .. } => colour,
            LightingCfg::PerKey { base, .. } => base,
        };
        assert_eq!(colour(&make("static", false)), red);
        assert_eq!(colour(&make("static", true)), Rgb::new(0, 0, 255));
        assert_eq!(colour(&make("spectrum", false)), Rgb::new(0, 0, 255));
    }
    use crate::device::{Foxtrot, Timing};
    use crate::io::MockIo;

    #[test]
    fn effect_profile_round_trips_and_defaults() {
        let p = Profile::from_toml(
            r##"
            apps = ["game.exe"]
            [lighting]
            kind = "effect"
            effect = "scrolling"
            colour = "#ff0000"
            "##,
        )
        .unwrap();
        assert!(p.matches_app("GAME.EXE"));
        let w = p.writes(&Layout::foxtrot().unwrap()).unwrap();
        let Write::Lighting { lighting: l } = &w[0] else {
            panic!("expected a lighting write")
        };
        assert_eq!((l.mode, l.brightness, l.speed), (0x0A, 5, 3));
        assert_eq!(l.direction, Direction::Down.byte());
        assert_eq!(Profile::from_toml(&p.to_toml().unwrap()).unwrap(), p);
    }

    #[test]
    fn per_key_profile_builds_a_full_bank() {
        let p = Profile::from_toml(
            r##"
            [lighting]
            kind = "per_key"
            base = "#101010"
            keys = { Esc = "#ff0000", W = "#00ff00" }
            "##,
        )
        .unwrap();
        let layout = Layout::foxtrot().unwrap();
        let w = p.writes(&layout).unwrap();
        assert_eq!(w[0], Write::CustomMode { brightness: 5 });
        let Write::ColourBank { bank } = &w[1] else {
            panic!("expected a colour bank")
        };
        assert_eq!(bank.len(), 99);
        let esc = layout.by_name("Esc").unwrap().light_index;
        assert!(bank.contains(&(esc, Rgb::new(0xFF, 0, 0))));
        assert_eq!(
            bank.iter()
                .filter(|(_, c)| *c == Rgb::new(16, 16, 16))
                .count(),
            97
        );
    }

    #[test]
    fn invalid_profiles_are_errors() {
        let layout = Layout::foxtrot().unwrap();
        for bad in [
            "[lighting]\nkind = \"effect\"\neffect = \"nope\"",
            "[lighting]\nkind = \"effect\"\neffect = \"rolling\"\ndirection = \"up\"",
            "[lighting]\nkind = \"effect\"\neffect = \"static\"\nbrightness = 9",
            "[lighting]\nkind = \"per_key\"\nkeys = { Nope = \"#ffffff\" }",
        ] {
            let r = Profile::from_toml(bad).and_then(|p| p.writes(&layout));
            assert!(r.is_err(), "{bad}");
        }
        assert!(
            Profile::from_toml("bogus = 1\n[lighting]\nkind = \"effect\"\neffect = \"static\"")
                .is_err()
        );
        assert!(
            Profile::from_toml(
                "[lighting]\nkind = \"effect\"\neffect = \"static\"\ncolour = \"red\""
            )
            .is_err()
        );
    }

    #[test]
    fn factory_profile_applies_on_the_mock() {
        let mut d = Foxtrot::new(MockIo::new(), Timing::NONE);
        for w in Profile::factory()
            .writes(&Layout::foxtrot().unwrap())
            .unwrap()
        {
            d.apply(&w).unwrap();
        }
        let stored = d.io().lighting.unwrap();
        assert_eq!(&stored[..4], &[0x01, 0x00, 0x64, 0xFF]);
    }

    fn keymap(layer: Layer, slots: Vec<(u8, KeyAction)>) -> Write {
        Write::Keymap { layer, slots }
    }

    #[test]
    fn unknown_areas_are_left_alone_until_configured() {
        let layout = Layout::foxtrot().unwrap();
        let plain = Profile::factory().writes(&layout).unwrap();
        // Lighting + macros + 2 keymaps + system.
        assert_eq!(plain.len(), 5);
        // Nothing applied yet: only the lighting is written.
        let need: Vec<bool> = (0..plain.len()).map(|i| needed(&[], &plain, i)).collect();
        assert_eq!(need, [true, false, false, false, false]);

        let mut remapped = Profile::factory();
        remapped
            .keys
            .base
            .insert("CapsLock".into(), KeyAction::Disabled);
        let target = remapped.writes(&layout).unwrap();
        assert_eq!(
            target[2],
            keymap(Layer::Base, vec![(55, KeyAction::Disabled)])
        );
        assert!(needed(&[], &target, 2));
        assert!(!needed(&[], &target, 3));

        // Applied: lighting + base keymap. Back to the plain profile: the
        // base layer must be reset, the rest stays untouched.
        let mut applied = Vec::new();
        record(&mut applied, &target[2]);
        settle(&mut applied, &target);
        let need: Vec<bool> = (0..plain.len())
            .map(|i| needed(&applied, &plain, i))
            .collect();
        assert_eq!(need, [false, false, true, false, false]);
        record(&mut applied, &plain[2]);
        assert!((0..plain.len()).all(|i| !needed(&applied, &plain, i)));
    }

    #[test]
    fn lighting_plans_compare_by_shape() {
        let layout = Layout::foxtrot().unwrap();
        let effect = Profile::factory().writes(&layout).unwrap();
        let mut per_key = Profile::factory();
        per_key.lighting = LightingCfg::PerKey {
            brightness: 5,
            base: Rgb::BLACK,
            keys: BTreeMap::new(),
        };
        let per_key = per_key.writes(&layout).unwrap();
        let mut applied = Vec::new();
        settle(&mut applied, &per_key);
        assert!(!needed(&applied, &per_key, 0) && !needed(&applied, &per_key, 1));
        assert!(needed(&applied, &effect, 0));
        // A failed lighting write forgets the lighting state.
        forget_lighting(&mut applied);
        assert!(needed(&applied, &per_key, 1));
    }

    #[test]
    fn keys_macros_and_system_round_trip_and_validate() {
        let layout = Layout::foxtrot().unwrap();
        let p = Profile::from_toml(
            r##"
            [lighting]
            kind = "effect"
            effect = "static"
            [keys.base]
            CapsLock = { type = "keyboard", mods = 1, usage = 6 }
            [keys.fn]
            A = { type = "macro", index = 0, mode = 1, repeat = 3 }
            [[macros]]
            name = "hello"
            steps = [
                { kind = "key", code = 11, down = true, delay = 20 },
                { kind = "key", code = 11, down = false, delay = 20 },
            ]
            [system]
            lock_win = true
            response = 4
            "##,
        )
        .unwrap();
        assert_eq!(Profile::from_toml(&p.to_toml().unwrap()).unwrap(), p);
        let w = p.writes(&layout).unwrap();
        assert_eq!(w.len(), 5);
        let Write::System { settings } = w[4] else {
            panic!("expected system settings")
        };
        assert!(settings.lock_win && !settings.lock_alt_tab);
        assert_eq!((settings.response, settings.sleep_code), (4, 0));

        for bad in [
            "[keys.base]\nNope = { type = \"disabled\" }",
            "[keys.base]\nFn = { type = \"disabled\" }",
            "[keys.fn]\nEsc = { type = \"disabled\" }",
            "[keys.base]\nA = { type = \"macro\", index = 0, mode = 0, repeat = 0 }",
            "[[macros]]\nname = \"m\"\n[keys.base]\nA = { type = \"macro\", index = 0, mode = 9, repeat = 0 }",
            "[[macros]]\nname = \"m\"\n[keys.base]\nA = { type = \"macro\", index = 0, mode = 1, repeat = 0 }",
            "[system]\nresponse = 0",
        ] {
            let toml = format!("[lighting]\nkind = \"effect\"\neffect = \"static\"\n{bad}");
            let r = Profile::from_toml(&toml).and_then(|p| p.writes(&layout));
            assert!(r.is_err(), "{bad}");
        }
    }
}
