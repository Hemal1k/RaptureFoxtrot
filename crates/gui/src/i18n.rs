//! English / Czech texts (`msgs.rs`). The language comes from the daemon's
//! settings; until they arrive, from the Windows display language.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::msgs::MSGS;

static CZECH: AtomicBool = AtomicBool::new(false);

pub fn set_czech(cs: bool) {
    CZECH.store(cs, Ordering::Relaxed);
}

pub fn czech() -> bool {
    CZECH.load(Ordering::Relaxed)
}

/// "cs" or "en", as stored in the daemon's settings.
pub fn code() -> &'static str {
    if czech() { "cs" } else { "en" }
}

/// The text of `key`; the key itself when it is missing (visible, not fatal).
pub fn t(key: &str) -> &str {
    #[cfg(target_os = "linux")]
    if let Some((en, cs)) = linux(key) {
        return if czech() { cs } else { en };
    }
    match MSGS.binary_search_by(|(k, _, _)| (*k).cmp(key)) {
        Ok(i) => {
            let (_, en, cs) = MSGS[i];
            if czech() { cs } else { en }
        }
        Err(_) => key,
    }
}

/// Texts that name something of Windows, for Linux.
#[cfg(target_os = "linux")]
fn linux(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "bg.hotkey" => (
            "Win+F12 turns the backlight off / on",
            "Win+F12 vypne / zapne podsvícení",
        ),
        "fnb.computer" => ("File manager", "Správce souborů"),
        "fnb.search" => ("System search", "Hledání v systému"),
        "fnb.osWin" => ("PC mode (Linux, Windows)", "Režim PC (Linux, Windows)"),
        "fnb.winLock" => ("Win key lock", "Zámek klávesy Win"),
        "keys.shortcuts" => ("System shortcuts", "Systémové zkratky"),
        "lights.displayOff" => (
            "when the system turns the display off",
            "když systém vypne monitor",
        ),
        _ => return None,
    })
}

/// `t(key)` with `{name}` placeholders filled.
pub fn tf(key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = t(key).to_owned();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// Effect ids come from the catalog; unknown ids show as the id.
pub fn effect_name(id: &str) -> String {
    let key = format!("effect.{id}");
    match MSGS.binary_search_by(|(k, _, _)| (*k).cmp(key.as_str())) {
        Ok(_) => t(&key).to_owned(),
        Err(_) => id.to_owned(),
    }
}

/// Czech for a Czech or Slovak Windows display language, else English.
#[cfg(windows)]
pub fn os_czech() -> bool {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    // SAFETY: no arguments.
    let lang = unsafe { GetUserDefaultUILanguage() };
    // primary language id (low 10 bits): 0x05 Czech, 0x1B Slovak
    matches!(lang & 0x3FF, 0x05 | 0x1B)
}

/// Czech for a Czech or Slovak desktop language, else English.
#[cfg(not(windows))]
pub fn os_czech() -> bool {
    foxtrot_core::paths::unix_language() == "cs"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        for pair in MSGS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{} before {}", pair[0].0, pair[1].0);
        }
    }

    #[test]
    fn lookup_and_placeholders() {
        set_czech(false);
        assert_eq!(t("tab.lighting"), "Lighting");
        assert_eq!(t("no.such.key"), "no.such.key");
        assert!(tf("profiles.nameTaken", &[("name", "x")]).contains("“x”"));
        assert_eq!(effect_name("no_such_effect"), "no_such_effect");
    }
}
