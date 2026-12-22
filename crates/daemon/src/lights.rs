//! Signals for the "lights off" rules (ADR-0010): display power state,
//! session lock and time since the last keyboard or mouse input.
//!
//! The firmware's sleep timer does nothing on the wired FOXTROT, so the
//! daemon turns the backlight off itself.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use foxtrot_core::ipc::LightsOff;

/// Set by the shell window (`crate::shell`) from `WM_POWERBROADCAST` /
/// `WM_WTSSESSION_CHANGE`.
pub static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
pub static LOCKED: AtomicBool = AtomicBool::new(false);

/// What the rules see right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signals {
    pub display_off: bool,
    pub locked: bool,
    /// `None` when unknown (then the idle rule never fires).
    pub idle: Option<Duration>,
}

impl Signals {
    pub fn now() -> Self {
        // no event on Linux; reading the kernel's state is a few small files
        #[cfg(target_os = "linux")]
        DISPLAY_OFF.store(crate::linux::displays_off(), Ordering::Relaxed);
        Self {
            display_off: DISPLAY_OFF.load(Ordering::Relaxed),
            locked: LOCKED.load(Ordering::Relaxed),
            idle: idle_time(),
        }
    }
}

/// Whether the backlight should be off under `rules`.
pub fn should_be_dark(rules: &LightsOff, s: &Signals) -> bool {
    let idle = rules.idle_minutes > 0
        && s.idle
            .is_some_and(|d| d >= Duration::from_secs(u64::from(rules.idle_minutes) * 60));
    (rules.display_off && s.display_off) || (rules.locked && s.locked) || idle
}

/// Time since the last input in this session (`GetLastInputInfo`).
#[cfg(windows)]
fn idle_time() -> Option<Duration> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a live local with `cbSize` set as the API requires.
    let ok = unsafe { GetLastInputInfo(&mut info) };
    if ok == 0 {
        return None;
    }
    // Both are 32-bit millisecond tick counts; wrapping_sub stays correct
    // across the 49.7-day wrap.
    // SAFETY: no arguments.
    let now = unsafe { GetTickCount() };
    Some(Duration::from_millis(u64::from(
        now.wrapping_sub(info.dwTime),
    )))
}

#[cfg(target_os = "linux")]
fn idle_time() -> Option<Duration> {
    crate::idle::time()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sig(display_off: bool, locked: bool, idle_s: Option<u64>) -> Signals {
        Signals {
            display_off,
            locked,
            idle: idle_s.map(Duration::from_secs),
        }
    }

    #[test]
    fn rules_combine_with_or() {
        let none = LightsOff::default();
        assert!(!should_be_dark(&none, &sig(true, true, Some(1 << 20))));
        let all = LightsOff {
            display_off: true,
            locked: true,
            idle_minutes: 20,
        };
        assert!(!should_be_dark(&all, &sig(false, false, Some(19 * 60))));
        assert!(should_be_dark(&all, &sig(false, false, Some(20 * 60))));
        assert!(should_be_dark(&all, &sig(true, false, Some(0))));
        assert!(should_be_dark(&all, &sig(false, true, Some(0))));
        assert!(!should_be_dark(&all, &sig(false, false, None)));
        let only_lock = LightsOff {
            locked: true,
            ..LightsOff::default()
        };
        assert!(!should_be_dark(
            &only_lock,
            &sig(true, false, Some(1 << 20))
        ));
    }
}
