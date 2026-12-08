//! File name of the executable that owns the foreground window.

/// `None` when there is no foreground window or it cannot be inspected
/// (e.g. an elevated process seen from a normal one).
#[cfg(windows)]
pub fn foreground_exe() -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    // SAFETY: plain Win32 calls on a live local.
    let pid = unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid
    };
    exe_of(pid)
}

/// File name of process `pid`'s executable.
#[cfg(windows)]
fn exe_of(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    if pid == 0 {
        return None;
    }
    // SAFETY: every pointer refers to a live local, the buffer length is
    // passed alongside it and the handle is closed on every path after it
    // was opened.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(buf.get(..len as usize)?);
        std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    }
}

/// Executables that own a visible top-level window with a title (what the
/// user sees on the taskbar), sorted case-insensitively, without duplicates.
#[cfg(windows)]
pub fn window_apps() -> Vec<String> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW,
        GetWindowThreadProcessId, IsWindowVisible, WS_EX_TOOLWINDOW,
    };

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> i32 {
        // SAFETY: `lp` is the `&mut Vec<u32>` passed to EnumWindows below,
        // alive for the whole enumeration; `hwnd` comes from Windows.
        unsafe {
            let pids = &mut *(lp as *mut Vec<u32>);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if IsWindowVisible(hwnd) != 0
                && GetWindowTextLengthW(hwnd) > 0
                && GetWindow(hwnd, GW_OWNER).is_null()
                && ex & WS_EX_TOOLWINDOW == 0
            {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if !pids.contains(&pid) {
                    pids.push(pid);
                }
            }
        }
        1
    }

    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: the callback only touches `pids` through the pointer passed
    // here, which outlives the (synchronous) enumeration.
    unsafe { EnumWindows(Some(collect), (&raw mut pids) as LPARAM) };
    // Windows' own hosts of system UI, and this app.
    const SKIP: [&str; 9] = [
        "ApplicationFrameHost.exe",
        "TextInputHost.exe",
        "ShellExperienceHost.exe",
        "StartMenuExperienceHost.exe",
        "SearchHost.exe",
        "LockApp.exe",
        "SystemSettings.exe",
        "foxtrot-gui.exe",
        "foxtrotd.exe",
    ];
    let mut names: Vec<String> = pids
        .into_iter()
        .filter_map(exe_of)
        .filter(|n| !SKIP.iter().any(|s| s.eq_ignore_ascii_case(n)))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Not implemented yet on this platform (Linux: milestone M7). Returning
/// `None` keeps the default profile active instead of guessing.
#[cfg(not(windows))]
pub fn foreground_exe() -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn window_apps() -> Vec<String> {
    Vec::new()
}
