//! Fixed data of the FOXTROT Wired the window shows (ported from 1.3).

use crate::i18n::{t, tf};
use crate::theme::Color;

/// What the app asked to pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileReq {
    /// A profile file to import.
    Import,
    /// Where to export the named profile.
    Export(String),
    /// A program for the open profile's app list.
    Exe,
}

/// Built-in Fn combinations, Windows mode, from the vendor user manual
/// (RPT-GK98xxxx, 2025-07-16): key name (layout.toml), text key, hold 3 s.
pub static FN_BUILTIN: &[(&str, &str, bool)] = &[
    ("Esc", "fnb.reset", true),
    ("F1", "fnb.computer", false),
    ("F2", "fnb.mail", false),
    ("F3", "fnb.search", false),
    ("F4", "fnb.web", false),
    ("F5", "fnb.calc", false),
    ("F6", "fnb.player", false),
    ("F7", "fnb.prev", false),
    ("F8", "fnb.play", false),
    ("F9", "fnb.next", false),
    ("F10", "fnb.mute", false),
    ("F11", "fnb.volDown", false),
    ("F12", "fnb.volUp", false),
    ("Win_L", "fnb.winLock", false),
    ("P", "fnb.print", false),
    ("W", "fnb.osWin", true),
    ("M", "fnb.osMac", true),
    ("end", "fnb.colour", false),
    ("home", "fnb.effect", false),
    ("~`", "fnb.light", false),
    ("↑", "fnb.brightUp", false),
    ("↓", "fnb.brightDown", false),
    ("←", "fnb.speedDown", false),
    ("→", "fnb.speedUp", false),
];

/// Fn+Esc is the factory reset: never remapped (core rejects it too).
pub const FN_RESERVED: &str = "Esc";

pub fn fn_builtin(key: &str) -> Option<(&'static str, bool)> {
    FN_BUILTIN
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, l, h)| (*l, *h))
}

/// Key name as printed in the manual.
pub fn cap_name(key: &str) -> &str {
    match key {
        "Win_L" => "Win",
        "end" => "End",
        "home" => "Home",
        "~`" => "~",
        k => k,
    }
}

/// Red … white in the keyboard's own Fn+End order (user manual), then extras.
pub const COLORS: [Color; 11] = [
    Color::rgb(0xFF0000),
    Color::rgb(0xFF7A00),
    Color::rgb(0xFFD400),
    Color::rgb(0x00FF40),
    Color::rgb(0x00E5FF),
    Color::rgb(0x0064FF),
    Color::rgb(0x9000FF),
    Color::rgb(0xFFFFFF),
    Color::rgb(0x7DFF00),
    Color::rgb(0x2A00FF),
    Color::rgb(0xFF00C8),
];

/// Named key areas for quick selection in the per-key editor: id, text
/// key, key names (layout.toml).
pub static ZONES: &[(&str, &str, &[&str])] = &[
    (
        "frow",
        "zone.frow",
        &[
            "Esc", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        ],
    ),
    (
        "numbers",
        "zone.numbers",
        &[
            "~`", "!1", "@2", "#3", "$4", "%5", "^6", "&7", "*8", "(9", ")0", "_-", "+=",
        ],
    ),
    (
        "letters",
        "zone.letters",
        &[
            "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "A", "S", "D", "F", "G", "H", "J",
            "K", "L", "Z", "X", "C", "V", "B", "N", "M",
        ],
    ),
    ("wasd", "zone.wasd", &["W", "A", "S", "D"]),
    ("arrows", "zone.arrows", &["↑", "←", "↓", "→"]),
    ("nav", "zone.nav", &["del", "home", "end", "pgup", "PgDn"]),
    (
        "numpad",
        "zone.numpad",
        &[
            "Num",
            "//",
            "*",
            "-",
            "7",
            "8",
            "9",
            "+",
            "4",
            "5",
            "6",
            "1",
            "2",
            "3",
            "Num_Enter",
            "0",
            ".",
        ],
    ),
    (
        "mods",
        "zone.mods",
        &[
            "Tab", "CapsLock", "Shift_L", "Shift_R", "Ctrl_L", "Ctrl_R", "Win_L", "Alt_L", "Alt_R",
            "Fn",
        ],
    ),
];

pub const IDLE_CHOICES: [u32; 9] = [0, 5, 10, 15, 20, 30, 45, 60, 120];

/// The daemon's default profile (store.rs DEFAULT_PROFILE); cannot be
/// renamed or deleted.
pub const DEFAULT_PROFILE: &str = "default";

/// Versions are shown as major.minor (1.0, 1.1, 2.0).
pub fn short_version(v: &str) -> &str {
    v.strip_suffix(".0")
        .filter(|s| s.matches('.').count() == 1)
        .unwrap_or(v)
}

/// The daemon's rule for profile names (store.rs `validate_name`): 1–64 of
/// `A-Z a-z 0-9 space - _`, no leading or trailing space, no Windows device
/// name.
pub fn valid_name(name: &str) -> bool {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    let upper = name.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit());
    ok && !reserved
}

/// Why `v` cannot be a new name (None = fine). `except`: the profile being
/// renamed may keep its name.
pub fn name_problem(v: &str, except: Option<&str>, taken: &[String]) -> Option<String> {
    if !valid_name(v) {
        return Some(t("profiles.nameInvalid").to_owned());
    }
    if Some(v) != except && taken.iter().any(|p| p.eq_ignore_ascii_case(v)) {
        return Some(tf("profiles.nameTaken", &[("name", v)]));
    }
    None
}

/// Latin letters with diacritics → plain ASCII (Czech, Slovak, German, …).
fn fold(c: char) -> Option<char> {
    const FROM: &str = "áäàâãåčćçďéěëèêíïìîĺľłňńñóöòôõőŕřšśťúůüùûűýÿžźżÁÄÀÂÃÅČĆÇĎÉĚËÈÊÍÏÌÎĹĽŁŇŃÑÓÖÒÔÕŐŔŘŠŚŤÚŮÜÙÛŰÝŸŽŹŻ";
    const TO: &str = "aaaaaacccdeeeeeiiiilllnnnoooooorrsstuuuuuuyyzzzAAAAAACCCDEEEEEIIIILLLNNNOOOOOORRSSTUUUUUUYYZZZ";
    if c.is_ascii() {
        return Some(c);
    }
    FROM.chars()
        .position(|f| f == c)
        .and_then(|i| TO.chars().nth(i))
}

/// Any text → a valid, unused profile name ("Profile", "Name 2", …).
pub fn suggest_name(base: &str, taken: &[String]) -> String {
    let clean: String = base
        .chars()
        .filter_map(fold)
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .collect();
    let mut clean: String = clean.trim().chars().take(58).collect();
    clean = clean.trim_end().to_owned();
    if clean.is_empty() || !valid_name(&clean) {
        clean = "Profile".to_owned();
    }
    let mut n = clean.clone();
    let mut i = 2;
    while name_problem(&n, None, taken).is_some() && i < 100 {
        n = format!("{clean} {i}");
        i += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_names() {
        assert_eq!(short_version("2.0.0"), "2.0");
        assert_eq!(short_version("1.3.1"), "1.3.1");
        assert_eq!(cap_name("Win_L"), "Win");
        assert_eq!(fn_builtin("Esc"), Some(("fnb.reset", true)));
        assert!(fn_builtin("Q").is_none());
    }

    #[test]
    fn profile_names() {
        let taken = vec!["default".to_owned(), "Game".to_owned()];
        assert!(valid_name("My game_2-x"));
        for bad in ["", " a", "a ", "a/b", "con", "COM1", "é", &"x".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(name_problem("game", None, &taken).is_some());
        assert!(name_problem("Game", Some("Game"), &taken).is_none());
        assert_eq!(suggest_name("Nový profil", &taken), "Novy profil");
        assert_eq!(suggest_name("game", &taken), "game 2");
        assert_eq!(suggest_name("***", &taken), "Profile");
        assert_eq!(suggest_name("con", &taken), "Profile");
    }
}
