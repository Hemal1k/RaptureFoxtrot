//! The backlight shortcut through the desktop portal (`GlobalShortcuts`), for
//! desktops without KDE's KGlobalAccel: GNOME 48+, Hyprland and others whose
//! portal offers it. The desktop asks the user once to allow the shortcut and
//! lets them change the key in its own settings.

use std::collections::HashMap;

use anyhow::{Context, Result, ensure};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const APP: &str = "io.github.hemal1k.RaptureFoxtrot";
/// The id the shortcut has in the portal (and in the desktop's settings).
pub const SHORTCUT: &str = "backlight";

/// Calls a portal method that answers later with a `Response` signal on its
/// request object; returns the results of the answer.
fn request(
    bus: &Connection,
    token: &str,
    call: impl FnOnce() -> zbus::Result<OwnedObjectPath>,
) -> Result<HashMap<String, OwnedValue>> {
    let sender = bus
        .unique_name()
        .context("no name on the session bus")?
        .trim_start_matches(':')
        .replace('.', "_");
    // the signal is subscribed before the call: the answer may come at once
    let path = format!("{PATH}/request/{sender}/{token}");
    let req = Proxy::new(bus, DEST, path, "org.freedesktop.portal.Request")?;
    let mut answers = req.receive_signal("Response")?;
    call()?;
    let answer = answers.next().context("the portal did not answer")?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize()?;
    ensure!(code == 0, "the portal refused ({code})");
    Ok(results)
}

/// Binds the shortcut and calls `pressed` on every press, until the session
/// ends. Fails at once where the portal has no GlobalShortcuts.
pub fn run(bus: &Connection, description: &str, pressed: impl Fn()) -> Result<()> {
    // xdg-desktop-portal 1.19+: a program not in a sandbox says which app it is
    // (the .desktop file), so the desktop shows its name; older ones do not have it
    if let Ok(registry) = Proxy::new(bus, DEST, PATH, "org.freedesktop.host.portal.Registry") {
        let none: HashMap<&str, Value<'_>> = HashMap::new();
        let _ = registry.call::<_, _, ()>("Register", &(APP, none));
    }
    let gs = Proxy::new(bus, DEST, PATH, "org.freedesktop.portal.GlobalShortcuts")?;
    let _: u32 = gs
        .get_property("version")
        .context("no GlobalShortcuts portal")?;
    let session = request(bus, "foxtrot_session", || {
        let opts: HashMap<&str, Value<'_>> = HashMap::from([
            ("handle_token", Value::from("foxtrot_session")),
            ("session_handle_token", Value::from("foxtrot")),
        ]);
        gs.call("CreateSession", &(opts,))
    })?;
    let handle: String = session
        .get("session_handle")
        .context("no session")?
        .try_clone()?
        .try_into()?;
    let handle = ObjectPath::try_from(handle)?;
    let shortcut: HashMap<&str, Value<'_>> = HashMap::from([
        ("description", Value::from(description)),
        ("preferred_trigger", Value::from("LOGO+F12")),
    ]);
    request(bus, "foxtrot_bind", || {
        let opts: HashMap<&str, Value<'_>> =
            HashMap::from([("handle_token", Value::from("foxtrot_bind"))]);
        gs.call(
            "BindShortcuts",
            &(&handle, vec![(SHORTCUT, shortcut)], "", opts),
        )
    })?;
    tracing::info!("backlight shortcut bound through the desktop portal");
    for s in gs.receive_signal("Activated")? {
        let body = s.body();
        if let Ok((_, id, _, _)) =
            body.deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
            && id == SHORTCUT
        {
            pressed();
        }
    }
    Ok(())
}
