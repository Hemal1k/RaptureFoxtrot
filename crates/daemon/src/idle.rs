//! Time since the last keyboard or mouse input on Wayland, from the
//! compositor (`ext-idle-notify-v1`). It sends one event when the input stops
//! and one when it comes back, so nothing is polled.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

/// Input counts as stopped after this long.
const QUIET: Duration = Duration::from_secs(5);

/// `None` = not known; `Some(None)` = in use; `Some(Some(t))` = idle since t.
static SINCE: Mutex<Option<Option<Instant>>> = Mutex::new(None);

fn set(v: Option<Option<Instant>>) {
    *SINCE.lock().unwrap_or_else(|p| p.into_inner()) = v;
}

pub fn time() -> Option<Duration> {
    let since = *SINCE.lock().unwrap_or_else(|p| p.into_inner());
    // no ext-idle-notify (X11, GNOME): asked when the lights rules look
    since
        .map(|s| s.map_or(Duration::ZERO, |t| t.elapsed()))
        .or_else(crate::wm::idle_fallback)
}

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => {
                let now = Instant::now();
                set(Some(Some(now.checked_sub(QUIET).unwrap_or(now))));
            }
            ext_idle_notification_v1::Event::Resumed => set(Some(None)),
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ExtIdleNotifierV1);

/// Follows the idle state until the compositor goes away.
pub fn run() -> Result<()> {
    let conn = Connection::connect_to_env().context("no Wayland session")?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ())?;
    let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=2, ())?;
    let ms = QUIET.as_millis() as u32;
    // version 2 can ignore programs that keep the screen on (a film): as on
    // Windows, only real input counts
    let _notification = if wayland_client::Proxy::version(&notifier) >= 2 {
        notifier.get_input_idle_notification(ms, &seat, &qh, ())
    } else {
        notifier.get_idle_notification(ms, &seat, &qh, ())
    };
    set(Some(None));
    loop {
        if let Err(e) = queue.blocking_dispatch(&mut State) {
            set(None);
            return Err(e.into());
        }
    }
}
