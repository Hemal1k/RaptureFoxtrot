//! Which program is in front on desktops other than KDE Plasma, and the idle
//! time where the compositor has no `ext-idle-notify-v1`.
//!
//! * X11 (any desktop): `_NET_ACTIVE_WINDOW` and `_NET_CLIENT_LIST` on the root
//!   window, the process from `_NET_WM_PID`; idle time from the XScreenSaver
//!   extension.
//! * Hyprland: its event socket (`.socket2.sock`) and `j/clients`.
//! * Sway (and i3): the i3 IPC socket, `GET_TREE` and window events.
//! * GNOME on Wayland: idle time from Mutter's `IdleMonitor`. Its windows are
//!   closed to other programs without a GNOME Shell extension.
//!
//! Everything waits for events; nothing is polled.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::linux::{report_active, report_all, report_closed, report_opened};

/// The window manager whose windows we can follow, from the session's
/// environment; `None` = KDE Plasma (its KWin script) or nothing known.
pub enum Desktop {
    X11,
    Hyprland(PathBuf),
    Sway(PathBuf),
}

pub fn desktop() -> Option<Desktop> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty());
    let x11 = std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "x11")
        || (var("WAYLAND_DISPLAY").is_none() && var("DISPLAY").is_some());
    if x11 {
        return Some(Desktop::X11);
    }
    if let Some(sig) = var("HYPRLAND_INSTANCE_SIGNATURE") {
        let runtime = var("XDG_RUNTIME_DIR").map(PathBuf::from);
        // Hyprland 0.40+ keeps its sockets in the runtime folder, older ones in /tmp
        let dir = runtime
            .map(|r| r.join("hypr").join(&sig))
            .filter(|d| d.exists())
            .unwrap_or_else(|| PathBuf::from("/tmp/hypr").join(&sig));
        return Some(Desktop::Hyprland(dir));
    }
    if let Some(sock) = var("SWAYSOCK").or_else(|| var("I3SOCK")) {
        return Some(Desktop::Sway(PathBuf::from(sock)));
    }
    None
}

/// Follows the windows until the session ends.
pub fn run(desktop: Desktop) -> Result<()> {
    match desktop {
        Desktop::X11 => x11_windows(),
        Desktop::Hyprland(dir) => hyprland(&dir),
        Desktop::Sway(sock) => sway(&sock),
    }
}

// ---- X11 -------------------------------------------------------------------

mod x {
    pub use x11rb::connection::Connection as _;
    pub use x11rb::protocol::Event;
    pub use x11rb::protocol::screensaver::ConnectionExt as _;
    pub use x11rb::protocol::xproto::{
        AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window,
    };
    pub use x11rb::rust_connection::RustConnection;
}

fn atom(conn: &x::RustConnection, name: &str) -> Result<u32> {
    use x::*;
    Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
}

/// The 32-bit values of a window property (empty when it is not set).
fn property(conn: &x::RustConnection, win: x::Window, prop: u32, kind: x::AtomEnum) -> Vec<u32> {
    use x::*;
    conn.get_property(false, win, prop, kind, 0, 1024)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(Iterator::collect))
        .unwrap_or_default()
}

fn x11_windows() -> Result<()> {
    use x::*;
    let (conn, screen) = x11rb::connect(None).context("no X11 display")?;
    let root = conn.setup().roots[screen].root;
    let active = atom(&conn, "_NET_ACTIVE_WINDOW")?;
    let list = atom(&conn, "_NET_CLIENT_LIST")?;
    let pid_atom = atom(&conn, "_NET_WM_PID")?;
    let pid = |w: Window| {
        property(&conn, w, pid_atom, AtomEnum::CARDINAL)
            .first()
            .map_or(0, |p| *p as i32)
    };
    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    conn.flush()?;
    let read_list = || {
        let all: Vec<(String, i32)> = property(&conn, root, list, AtomEnum::WINDOW)
            .into_iter()
            .map(|w| (w.to_string(), pid(w)))
            .collect();
        report_all(all);
    };
    let read_active = || {
        let w = property(&conn, root, active, AtomEnum::WINDOW);
        report_active(w.first().filter(|w| **w != 0).map_or(0, |w| pid(*w)));
    };
    read_list();
    read_active();
    loop {
        if let Event::PropertyNotify(e) = conn.wait_for_event()? {
            if e.window != root {
                continue;
            }
            if e.atom == active {
                read_active();
            } else if e.atom == list {
                read_list();
            }
        }
    }
}

/// Time since the last input from the XScreenSaver extension (X11 sessions).
fn x11_idle() -> Option<Duration> {
    use x::*;
    static CONN: OnceLock<Option<(x::RustConnection, x::Window)>> = OnceLock::new();
    let (conn, root) = CONN
        .get_or_init(|| {
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots[screen].root;
            Some((conn, root))
        })
        .as_ref()?;
    let info = conn.screensaver_query_info(*root).ok()?.reply().ok()?;
    Some(Duration::from_millis(u64::from(info.ms_since_user_input)))
}

/// Idle time where the Wayland compositor does not tell it: X11, or GNOME's
/// Mutter over D-Bus.
pub fn idle_fallback() -> Option<Duration> {
    if matches!(desktop(), Some(Desktop::X11)) {
        return x11_idle();
    }
    let bus = crate::linux::bus()?;
    let p = zbus::blocking::Proxy::new(
        bus,
        "org.gnome.Mutter.IdleMonitor",
        "/org/gnome/Mutter/IdleMonitor/Core",
        "org.gnome.Mutter.IdleMonitor",
    )
    .ok()?;
    let ms: u64 = p.call("GetIdletime", &()).ok()?;
    Some(Duration::from_millis(ms))
}

// ---- Hyprland --------------------------------------------------------------

/// One request on Hyprland's command socket, its JSON answer.
fn hypr_ask(dir: &std::path::Path, what: &str) -> Result<Value> {
    let mut s = UnixStream::connect(dir.join(".socket.sock"))?;
    s.write_all(what.as_bytes())?;
    let mut answer = String::new();
    s.read_to_string(&mut answer)?;
    Ok(serde_json::from_str(&answer)?)
}

/// Window address (without "0x") → process, of all windows.
fn hypr_clients(dir: &std::path::Path) -> HashMap<String, i32> {
    let clients = hypr_ask(dir, "j/clients").unwrap_or_default();
    clients
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let addr = c["address"].as_str()?.trim_start_matches("0x").to_owned();
            Some((addr, c["pid"].as_i64()? as i32))
        })
        .collect()
}

fn hyprland(dir: &std::path::Path) -> Result<()> {
    let events = UnixStream::connect(dir.join(".socket2.sock"))
        .with_context(|| format!("no Hyprland socket in {}", dir.display()))?;
    let mut pids = hypr_clients(dir);
    report_all(pids.iter().map(|(a, p)| (a.clone(), *p)).collect());
    let active = hypr_ask(dir, "j/activewindow").unwrap_or_default();
    report_active(active["pid"].as_i64().unwrap_or(0) as i32);
    for line in BufReader::new(events).lines() {
        let line = line?;
        let Some((event, data)) = line.split_once(">>") else {
            continue;
        };
        let addr = data.split(',').next().unwrap_or_default().to_owned();
        match event {
            "openwindow" => {
                pids = hypr_clients(dir);
                if let Some(pid) = pids.get(&addr) {
                    report_opened(addr, *pid);
                }
            }
            "closewindow" => {
                pids.remove(&addr);
                report_closed(&addr);
            }
            "activewindowv2" => {
                if !addr.is_empty() && !pids.contains_key(&addr) {
                    pids = hypr_clients(dir);
                }
                report_active(pids.get(&addr).copied().unwrap_or(0));
            }
            _ => {}
        }
    }
    bail!("Hyprland closed its event socket")
}

// ---- Sway / i3 -------------------------------------------------------------

const I3_MAGIC: &[u8] = b"i3-ipc";
const GET_TREE: u32 = 4;
const SUBSCRIBE: u32 = 2;
const WINDOW_EVENT: u32 = 0x8000_0003;

fn i3_send(s: &mut UnixStream, kind: u32, payload: &str) -> Result<()> {
    let mut msg = I3_MAGIC.to_vec();
    msg.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    msg.extend_from_slice(&kind.to_ne_bytes());
    msg.extend_from_slice(payload.as_bytes());
    s.write_all(&msg)?;
    Ok(())
}

fn i3_read(s: &mut UnixStream) -> Result<(u32, Value)> {
    let mut head = [0u8; 14];
    s.read_exact(&mut head)?;
    anyhow::ensure!(&head[..6] == I3_MAGIC, "not an i3 IPC answer");
    let len = u32::from_ne_bytes(head[6..10].try_into()?) as usize;
    let kind = u32::from_ne_bytes(head[10..14].try_into()?);
    let mut body = vec![0u8; len];
    s.read_exact(&mut body)?;
    Ok((kind, serde_json::from_slice(&body)?))
}

/// Windows of the tree (nodes with a process) and the focused one's process.
fn i3_tree(node: &Value, all: &mut Vec<(String, i32)>, focused: &mut i32) {
    if let Some(pid) = node["pid"].as_i64().filter(|p| *p > 0) {
        all.push((node["id"].to_string(), pid as i32));
        if node["focused"].as_bool() == Some(true) {
            *focused = pid as i32;
        }
    }
    for key in ["nodes", "floating_nodes"] {
        for child in node[key].as_array().into_iter().flatten() {
            i3_tree(child, all, focused);
        }
    }
}

fn sway(sock: &std::path::Path) -> Result<()> {
    let mut s =
        UnixStream::connect(sock).with_context(|| format!("no Sway socket {}", sock.display()))?;
    i3_send(&mut s, GET_TREE, "")?;
    let (_, tree) = i3_read(&mut s)?;
    let (mut all, mut focused) = (Vec::new(), 0);
    i3_tree(&tree, &mut all, &mut focused);
    report_all(all);
    report_active(focused);
    i3_send(&mut s, SUBSCRIBE, r#"["window"]"#)?;
    loop {
        let (kind, e) = i3_read(&mut s)?;
        if kind != WINDOW_EVENT {
            continue;
        }
        let c = &e["container"];
        let id = c["id"].to_string();
        let pid = c["pid"].as_i64().unwrap_or(0) as i32;
        match e["change"].as_str() {
            Some("new") => report_opened(id, pid),
            Some("close") => report_closed(&id),
            Some("focus") => report_active(pid),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sway_tree_windows() {
        let tree: Value = serde_json::from_str(
            r#"{"id":1,"nodes":[{"id":2,"nodes":[
                {"id":10,"pid":100,"focused":false,"nodes":[],"floating_nodes":[]},
                {"id":11,"pid":200,"focused":true,"nodes":[],"floating_nodes":[]}]}],
              "floating_nodes":[{"id":12,"pid":300,"nodes":[],"floating_nodes":[]}]}"#,
        )
        .unwrap();
        let (mut all, mut focused) = (Vec::new(), 0);
        i3_tree(&tree, &mut all, &mut focused);
        assert_eq!(
            all,
            vec![("10".into(), 100), ("11".into(), 200), ("12".into(), 300)]
        );
        assert_eq!(focused, 200);
    }
}
