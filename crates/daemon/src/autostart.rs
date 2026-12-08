//! Start `foxtrotd` at login: a value in the user's `Run` key (no admin
//! rights needed). The registry is the source of truth, so removing the entry
//! elsewhere (Task Manager → Startup apps) is reflected in the GUI.

#[cfg(windows)]
mod imp {
    use anyhow::{Result, bail};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW,
        RegGetValueW, RegSetKeyValueW,
    };

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "Rapture Foxtrot";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// On for this user, or for all users (set by an all-users installation).
    pub fn enabled() -> bool {
        exists(HKEY_CURRENT_USER) || exists(HKEY_LOCAL_MACHINE)
    }

    fn exists(root: HKEY) -> bool {
        let (key, value) = (wide(RUN_KEY), wide(VALUE));
        // SAFETY: both strings are NUL-terminated locals; no data buffer is
        // requested, only whether the value exists as a string.
        let r = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        r == ERROR_SUCCESS
    }

    pub fn set(on: bool) -> Result<()> {
        let (key, value) = (wide(RUN_KEY), wide(VALUE));
        if on {
            let exe = std::env::current_exe()?;
            let data = wide(&format!("\"{}\"", exe.display()));
            let bytes = u32::try_from(data.len() * 2)?;
            // SAFETY: NUL-terminated locals; `bytes` is the size of `data`
            // including its terminator, as REG_SZ requires.
            let r = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    value.as_ptr(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    bytes,
                )
            };
            if r != ERROR_SUCCESS {
                bail!("cannot add the autostart entry (error {r})");
            }
        } else {
            // SAFETY: NUL-terminated locals.
            let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
            if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
                bail!("cannot remove the autostart entry (error {r})");
            }
            if exists(HKEY_LOCAL_MACHINE) {
                bail!(
                    "the app is set to start for all users by its installation; change it by reinstalling (administrator)"
                );
            }
        }
        Ok(())
    }
}

/// Linux (M7): an XDG autostart file would go here; not implemented yet.
#[cfg(not(windows))]
mod imp {
    use anyhow::{Result, bail};

    pub fn enabled() -> bool {
        false
    }

    pub fn set(on: bool) -> Result<()> {
        if on {
            bail!("start at login is not implemented on this platform yet");
        }
        Ok(())
    }
}

pub use imp::{enabled, set};
