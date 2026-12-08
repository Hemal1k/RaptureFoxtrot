//! Default UI language before the user picks one: Czech for a Czech or Slovak
//! Windows display language, English otherwise.

#[cfg(windows)]
pub fn os_language() -> &'static str {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    // SAFETY: no arguments, returns a LANGID.
    let id = unsafe { GetUserDefaultUILanguage() };
    // Primary language id (low 10 bits): 0x05 Czech, 0x1B Slovak.
    match id & 0x3ff {
        0x05 | 0x1b => "cs",
        _ => "en",
    }
}

#[cfg(not(windows))]
pub fn os_language() -> &'static str {
    match std::env::var("LANG") {
        Ok(l) if l.starts_with("cs") || l.starts_with("sk") => "cs",
        _ => "en",
    }
}
