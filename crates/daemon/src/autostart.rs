//! Start `foxtrotd` at login: a shortcut `Rapture Foxtrot.lnk` in the user's
//! Startup folder (`FOLDERID_Startup`), nothing in the registry (2.2,
//! ADR-0022). Defender for Endpoint quarantined `Run` values of the user's
//! other apps; a Startup shortcut is the plain, visible way.
//!
//! Task Manager → Startup apps lists the shortcut and can switch it off: it
//! then writes `StartupApproved\StartupFolder\Rapture Foxtrot.lnk` (first byte
//! odd = off). That is only read here, and removed when the user switches the
//! setting in the app, so the new choice counts.
//!
//! Older versions wrote `HKCU\…\Run\Rapture Foxtrot`; [`take_over`] moves it to
//! the shortcut at the daemon's start (kept off if Task Manager had it off).
//! A 2.0 all-users installation may have left `HKLM\…\Run\Rapture Foxtrot`:
//! it is shown as on and only an administrator (reinstalling) can remove it.

#[cfg(windows)]
mod imp {
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result, bail};
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Startup, IShellLinkW, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath, ShellLink,
    };
    use windows::core::{HSTRING, Interface};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
        RegDeleteKeyValueW, RegGetValueW,
    };

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED_RUN: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const APPROVED_FOLDER: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";
    /// The `Run` value of older versions.
    const VALUE: &str = "Rapture Foxtrot";
    const LINK: &str = "Rapture Foxtrot.lnk";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A string value, if there.
    fn read_text(root: HKEY, key: &str, name: &str) -> Option<String> {
        let (key, name) = (wide(key), wide(name));
        let mut buf = [0u16; 1024];
        let mut size = u32::try_from(buf.len() * 2).ok()?;
        // SAFETY: NUL-terminated locals; `size` is the buffer's size in bytes.
        let r = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (r == ERROR_SUCCESS).then(|| {
            let units = (size as usize / 2).saturating_sub(1).min(buf.len());
            String::from_utf16_lossy(&buf[..units])
        })
    }

    /// The first byte of a binary value (the StartupApproved marks).
    fn first_byte(key: &str, name: &str) -> Option<u8> {
        let (key, name) = (wide(key), wide(name));
        let mut buf = [0u8; 64];
        let mut size = u32::try_from(buf.len()).ok()?;
        // SAFETY: NUL-terminated locals; `size` is the buffer's size in bytes.
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (r == ERROR_SUCCESS && size > 0).then_some(buf[0])
    }

    fn off_mark(key: &str, name: &str) -> bool {
        first_byte(key, name).is_some_and(|b| b & 1 == 1)
    }

    fn delete_value(root: HKEY, key: &str, name: &str) {
        let (key, name) = (wide(key), wide(name));
        // SAFETY: NUL-terminated locals. A missing value is fine.
        unsafe { RegDeleteKeyValueW(root, key.as_ptr(), name.as_ptr()) };
    }

    /// The `Run` value of an older version and its Task Manager mark go.
    fn remove_old() {
        delete_value(HKEY_CURRENT_USER, RUN_KEY, VALUE);
        delete_value(HKEY_CURRENT_USER, APPROVED_RUN, VALUE);
    }

    fn link_path() -> Option<PathBuf> {
        // SAFETY: the returned text is copied, then freed with CoTaskMemFree.
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_Startup, KNOWN_FOLDER_FLAG(0), None).ok()?;
            let folder = p.to_string().ok();
            CoTaskMemFree(Some(p.0.cast()));
            Some(PathBuf::from(folder?).join(LINK))
        }
    }

    fn com() {
        // SAFETY: initialises COM for this thread; a second call on the same
        // thread only returns S_FALSE (or RPC_E_CHANGED_MODE, also usable).
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
    }

    fn write_link(exe: &Path) -> Result<()> {
        let path = link_path().context("no Startup folder")?;
        com();
        // SAFETY: COM is initialised on this thread; calls on a live object.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe.as_os_str()))?;
            if let Some(dir) = exe.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            }
            link.SetDescription(&HSTRING::from("Rapture Foxtrot"))?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(path.as_os_str()), true)?;
        }
        Ok(())
    }

    /// Where an existing shortcut points.
    fn link_target(path: &Path) -> Option<PathBuf> {
        com();
        // SAFETY: COM is initialised on this thread; the buffer is a local.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistFile>()
                .ok()?
                .Load(&HSTRING::from(path.as_os_str()), STGM_READ)
                .ok()?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut::<WIN32_FIND_DATAW>(), 0)
                .ok()?;
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
        }
    }

    fn link_on() -> bool {
        link_path().is_some_and(|l| l.exists()) && !off_mark(APPROVED_FOLDER, LINK)
    }

    fn run_on() -> bool {
        read_text(HKEY_CURRENT_USER, RUN_KEY, VALUE).is_some() && !off_mark(APPROVED_RUN, VALUE)
    }

    fn all_users() -> bool {
        read_text(HKEY_LOCAL_MACHINE, RUN_KEY, VALUE).is_some()
    }

    /// On for this user (shortcut not switched off in Task Manager, or an old
    /// `Run` value not yet moved), or for all users by a 2.0 installation.
    pub fn enabled() -> bool {
        link_on() || run_on() || all_users()
    }

    /// Switched in the app's settings or by the installer (`--autostart`).
    pub fn set(on: bool) -> Result<()> {
        delete_value(HKEY_CURRENT_USER, APPROVED_FOLDER, LINK);
        remove_old();
        if on {
            write_link(&std::env::current_exe()?).context("cannot create the Startup shortcut")?;
        } else {
            if let Some(link) = link_path().filter(|l| l.exists()) {
                std::fs::remove_file(&link).context("cannot remove the Startup shortcut")?;
            }
            if all_users() {
                bail!(
                    "the app is set to start for all users by its installation; change it by reinstalling (administrator)"
                );
            }
        }
        Ok(())
    }

    /// At the daemon's start: an old `Run` value becomes the shortcut (to the
    /// program it named; none when Task Manager had it off), and a shortcut
    /// whose program is gone points to this one. A shortcut to another
    /// existing copy is left alone (a test build must not take it over).
    pub fn take_over() {
        if let Some(cmd) = read_text(HKEY_CURRENT_USER, RUN_KEY, VALUE) {
            let off = off_mark(APPROVED_RUN, VALUE);
            let named = PathBuf::from(cmd.trim().trim_matches('"'));
            let exe = if named.exists() {
                named
            } else {
                match std::env::current_exe() {
                    Ok(e) => e,
                    Err(_) => return,
                }
            };
            if !off && let Err(e) = write_link(&exe) {
                tracing::warn!("autostart: {e:#}");
                return; // the Run value stays, so the start at login is not lost
            }
            remove_old();
            tracing::info!("autostart: moved from the Run key to the Startup folder");
            return;
        }
        let Some(link) = link_path().filter(|l| l.exists()) else {
            return;
        };
        if link_target(&link).is_some_and(|t| !t.exists())
            && let Ok(exe) = std::env::current_exe()
            && let Err(e) = write_link(&exe)
        {
            tracing::warn!("autostart: {e:#}");
        }
    }
}

/// Linux: an XDG autostart entry `~/.config/autostart/<app>.desktop`, which the
/// desktops list and can switch off (`Hidden=true`).
#[cfg(not(windows))]
mod imp {
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result};

    const FILE: &str = "io.github.hemal1k.RaptureFoxtrot.Daemon.desktop";

    fn file() -> Option<PathBuf> {
        directories::BaseDirs::new().map(|b| b.config_dir().join("autostart").join(FILE))
    }

    /// The program path quoted for the `Exec` key.
    fn quoted(exe: &Path) -> String {
        let mut out = String::from("\"");
        for c in exe.to_string_lossy().chars() {
            match c {
                // escaped for the quotes, and the backslash once more for the
                // value itself
                '"' | '`' | '$' => out.extend(["\\\\", &c.to_string()]),
                '\\' => out.push_str("\\\\\\\\"),
                '%' => out.push_str("%%"),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    fn entry(exe: &Path) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName=Rapture Foxtrot\nComment=Keyboard lighting \
             service\nExec={}\nIcon=io.github.hemal1k.RaptureFoxtrot\nNoDisplay=true\n\
             X-KDE-autostart-phase=2\n",
            quoted(exe)
        )
    }

    fn is_on(text: &str) -> bool {
        !text.lines().any(|l| {
            matches!(
                l.replace(' ', "").to_ascii_lowercase().as_str(),
                "hidden=true" | "x-gnome-autostart-enabled=false"
            )
        })
    }

    pub fn enabled() -> bool {
        file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .is_some_and(|t| is_on(&t))
    }

    pub fn set(on: bool) -> Result<()> {
        let file = file().context("no home folder")?;
        if on {
            let exe = std::env::current_exe().context("cannot locate foxtrotd")?;
            if let Some(d) = file.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(&file, entry(&exe))
                .with_context(|| format!("cannot write {}", file.display()))?;
        } else if let Err(e) = std::fs::remove_file(&file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e).with_context(|| format!("cannot remove {}", file.display()));
        }
        Ok(())
    }

    pub fn take_over() {}

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn entry_is_quoted_and_read_back() {
            let e = entry(Path::new("/home/a b/$x/foxtrotd"));
            assert!(e.contains("Exec=\"/home/a b/\\\\$x/foxtrotd\"\n"), "{e}");
            assert!(is_on(&e));
            assert!(!is_on(&format!("{e}Hidden=true\n")));
        }
    }
}

pub use imp::{enabled, set, take_over};
