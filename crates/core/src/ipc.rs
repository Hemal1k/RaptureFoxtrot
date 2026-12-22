//! Client/daemon protocol (ADR-0007): one JSON object per line over a local
//! socket — a named pipe on Windows, a Unix socket in `$XDG_RUNTIME_DIR`
//! (private to the user) on Linux.

use std::io::{self, BufRead, BufReader, Read, Write};

use interprocess::local_socket::{Name, Stream, prelude::*};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::packet::Rgb;
use crate::profile::{LightingCfg, Profile};

/// Longest accepted request/response line (a full profile is a few KiB).
pub const MAX_LINE: u64 = 1 << 20;

/// Socket name; versioned so that an old daemon is never misread.
pub fn socket_name() -> io::Result<Name<'static>> {
    #[cfg(unix)]
    {
        use interprocess::local_socket::GenericFilePath;
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let path = std::path::PathBuf::from(dir).join("foxtrot-v1.sock");
            return path.to_fs_name::<GenericFilePath>().map(|n| n.into_owned());
        }
    }
    use interprocess::local_socket::GenericNamespaced;
    "foxtrot-v1.sock"
        .to_ns_name::<GenericNamespaced>()
        .map(|n| n.into_owned())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "req", rename_all = "snake_case")]
pub enum Request {
    Status,
    ListProfiles,
    GetProfile {
        name: String,
    },
    /// Store a profile; re-applied at once if it is the active one.
    SaveProfile {
        name: String,
        profile: Profile,
    },
    DeleteProfile {
        name: String,
    },
    /// Activate a profile and pin it (auto-switch paused).
    Activate {
        name: String,
    },
    /// Resume automatic profile switching.
    Auto,
    /// Write the active profile's lighting again, even if it looks applied
    /// (the keyboard's own Fn shortcuts change it behind our back).
    Resend,
    /// Executables with a visible window now (for assigning apps to profiles).
    RunningApps,
    /// Show lighting without saving it (debounced onboard write).
    Preview {
        lighting: LightingCfg,
    },
    /// Displayed per-key colours, compensated for the readback scaling.
    ReadColours,
    /// Daemon settings (lights off, tray icon, start at login).
    GetSettings,
    /// Replace and store the daemon settings.
    SetSettings {
        settings: Settings,
    },
    /// Blink the whole keyboard shortly (live mode, nothing is stored); white
    /// without a colour. Not while the backlight is off.
    Flash {
        #[serde(default)]
        colour: Option<Rgb>,
    },
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "resp", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Error { message: String },
    Status(Status),
    Profiles { names: Vec<String> },
    Profile { profile: Profile },
    Colours { colours: Vec<(u8, Rgb)> },
    Settings { settings: Settings },
    Apps { names: Vec<String> },
}

/// Settings owned by the daemon, because they act while no window is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub lights_off: LightsOff,
    /// Icon in the notification area (the daemon keeps running without it).
    pub tray_icon: bool,
    /// One-colour tray icon (white on a dark taskbar, black on a light one)
    /// instead of the orange app icon. Off by default.
    pub tray_mono: bool,
    /// Start the daemon when the user logs in (Windows: a Startup-folder shortcut).
    pub start_at_login: bool,
    /// UI language of the tray menu, `en` or `cs` (follows the GUI).
    pub language: String,
    /// Global hotkey Ctrl+Alt+F12 turns the backlight off and on.
    pub backlight_hotkey: bool,
    /// One-colour effects take the desktop's accent colour (Linux).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub system_colour: bool,
    /// Blink the keyboard when a notification arrives (Linux).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub flash_notifications: bool,
    /// Switch profiles by the foreground app (off by default: the profile
    /// chosen by hand stays). Kept by the daemon; `SetSettings` cannot
    /// change it (`Activate` and `Auto` do).
    pub auto_switch: bool,
    /// Profile chosen by hand, used while `auto_switch` is off (also after
    /// a restart). Kept by the daemon like `auto_switch`.
    pub profile: String,
    /// Removed music mode; still accepted in old `settings.toml`, never written.
    #[serde(rename = "music", skip_serializing)]
    pub legacy_music: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lights_off: LightsOff::default(),
            tray_icon: true,
            tray_mono: false,
            start_at_login: false,
            language: "en".into(),
            backlight_hotkey: true,
            system_colour: false,
            flash_notifications: false,
            auto_switch: false,
            profile: String::new(),
            legacy_music: false,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<()> {
        if self.lights_off.idle_minutes > LightsOff::MAX_IDLE_MINUTES {
            return Err(Error::Invalid(format!(
                "idle timeout must be at most {} minutes",
                LightsOff::MAX_IDLE_MINUTES
            )));
        }
        if !matches!(self.language.as_str(), "en" | "cs") {
            return Err(Error::Invalid(format!(
                "unknown language {:?}",
                self.language
            )));
        }
        Ok(())
    }
}

/// When the daemon turns the backlight off (brightness 0) by itself. The
/// firmware's own sleep timer does nothing on the wired FOXTROT (ADR-0010),
/// so this is done in software and needs the daemon running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LightsOff {
    /// Windows turned the display off (power plan or Win+L timeout).
    pub display_off: bool,
    /// The session is locked.
    pub locked: bool,
    /// No keyboard or mouse input for this many minutes; 0 = never.
    pub idle_minutes: u32,
}

impl LightsOff {
    /// Longest accepted idle timeout (one day).
    pub const MAX_IDLE_MINUTES: u32 = 24 * 60;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    /// Keyboard currently open.
    pub connected: bool,
    pub active_profile: Option<String>,
    /// A profile was pinned with `Activate`; auto-switch is paused.
    pub pinned: bool,
    /// Executable in the foreground, if known.
    pub foreground_app: Option<String>,
    pub last_error: Option<String>,
    /// The backlight is off because of a [`LightsOff`] rule.
    #[serde(default)]
    pub dark: bool,
    /// The desktop's accent colour, if it has one (Linux).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<Rgb>,
}

/// Read one line of at most [`MAX_LINE`] bytes. `Ok(None)` = peer closed.
pub fn read_line<R: BufRead>(r: &mut R) -> io::Result<Option<String>> {
    let mut line = String::new();
    let n = r.by_ref().take(MAX_LINE).read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if !line.ends_with('\n') && n as u64 >= MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
    }
    Ok(Some(line))
}

pub fn write_json<W: Write, T: Serialize>(w: &mut W, value: &T) -> io::Result<()> {
    let mut s = serde_json::to_string(value).map_err(io::Error::other)?;
    s.push('\n');
    w.write_all(s.as_bytes())?;
    w.flush()
}

/// Connection to a running daemon.
pub struct Client {
    conn: BufReader<Stream>,
}

impl Client {
    /// Connect; fails quickly when no daemon is running.
    pub fn connect() -> Result<Self> {
        let name = socket_name().map_err(|e| Error::Ipc(format!("socket name: {e}")))?;
        let stream = Stream::connect(name).map_err(|e| Error::NotRunning(e.to_string()))?;
        Ok(Self {
            conn: BufReader::new(stream),
        })
    }

    pub fn call(&mut self, req: &Request) -> Result<Response> {
        write_json(self.conn.get_mut(), req).map_err(|e| Error::Ipc(e.to_string()))?;
        let line = read_line(&mut self.conn)
            .map_err(|e| Error::Ipc(e.to_string()))?
            .ok_or_else(|| Error::Ipc("daemon closed the connection".into()))?;
        serde_json::from_str(&line).map_err(|e| Error::Ipc(format!("bad response: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_one_json_line_each() {
        let req = Request::SaveProfile {
            name: "work".into(),
            profile: Profile::factory(),
        };
        let mut buf = Vec::new();
        write_json(&mut buf, &req).unwrap();
        assert_eq!(buf.iter().filter(|&&b| b == b'\n').count(), 1);
        let mut r = io::Cursor::new(buf);
        let line = read_line(&mut r).unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), req);
        assert!(read_line(&mut r).unwrap().is_none());
    }

    #[test]
    fn overlong_lines_are_rejected() {
        let mut r = io::Cursor::new(vec![b'x'; MAX_LINE as usize + 10]);
        assert!(read_line(&mut r).is_err());
    }

    #[test]
    fn wire_format_is_stable() {
        assert_eq!(
            serde_json::to_string(&Request::Activate { name: "a".into() }).unwrap(),
            r#"{"req":"activate","name":"a"}"#
        );
        assert_eq!(
            serde_json::to_string(&Response::Ok).unwrap(),
            r#"{"resp":"ok"}"#
        );
        let settings = Settings {
            lights_off: LightsOff {
                display_off: true,
                locked: false,
                idle_minutes: 20,
            },
            ..Settings::default()
        };
        assert_eq!(
            serde_json::to_string(&Request::SetSettings { settings }).unwrap(),
            r#"{"req":"set_settings","settings":{"lights_off":{"display_off":true,"locked":false,"idle_minutes":20},"tray_icon":true,"tray_mono":false,"start_at_login":false,"language":"en","backlight_hotkey":true,"auto_switch":false,"profile":""}}"#
        );
        // Older settings files without the newer fields still load.
        let old: Settings = serde_json::from_str(r#"{"lights_off":{"idle_minutes":5}}"#).unwrap();
        assert!(old.tray_icon && !old.tray_mono && old.lights_off.idle_minutes == 5);
        let bad = Settings {
            language: "de".into(),
            ..Settings::default()
        };
        assert!(bad.validate().is_err());
    }
}
