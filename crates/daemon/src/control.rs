//! Profile selection and request handling, independent of the transport.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use foxtrot_core::ipc::{Request, Response, Settings, Status};
use foxtrot_core::layout::Layout;
use foxtrot_core::profile::LightingCfg;

use crate::lights::{self, Signals};
use crate::store::Store;
use crate::worker::Job;
use crate::{autostart, shell};

pub struct Control {
    pub store: Store,
    pub layout: Layout,
    pub default_profile: String,
    pub status: Arc<Mutex<Status>>,
    jobs: Mutex<Sender<Job>>,
    /// GUI-changed settings (`settings.toml` + the autostart entry).
    settings: Mutex<Settings>,
    /// Backlight is off by a rule. Held while a profile's writes are built
    /// and queued, so a profile switch and a dark/light change cannot
    /// overtake each other in the job queue.
    dark: Mutex<bool>,
    /// Backlight turned off by hand (tray menu or hotkey); OR'd with the
    /// rules, not persisted.
    manual_dark: AtomicBool,
}

impl Control {
    pub fn new(
        store: Store,
        default_profile: String,
        status: Arc<Mutex<Status>>,
        jobs: Sender<Job>,
    ) -> Result<Self> {
        let mut settings = store.settings().unwrap_or_else(|e| {
            tracing::warn!("ignoring settings.toml: {e:#}");
            Settings::default()
        });
        settings.start_at_login = autostart::enabled();
        Ok(Self {
            settings: Mutex::new(settings),
            dark: Mutex::new(false),
            manual_dark: AtomicBool::new(false),
            store,
            layout: Layout::foxtrot()?,
            default_profile,
            status,
            jobs: Mutex::new(jobs),
        })
    }

    fn status(&self) -> MutexGuard<'_, Status> {
        // A poisoned lock only means another thread panicked mid-update; the
        // status fields are still plain data, so keep going.
        self.status.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn settings(&self) -> Settings {
        self.settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Profiles, the active one and whether it is pinned (tray menu).
    pub fn menu_state(&self) -> (Vec<String>, Option<String>, bool) {
        let profiles = self.store.list().unwrap_or_default();
        let s = self.status();
        (profiles, s.active_profile.clone(), s.pinned)
    }

    /// Keyboard found and opened by the worker (tray menu and tooltip).
    pub fn connected(&self) -> bool {
        self.status().connected
    }

    fn set_settings(&self, mut new: Settings) -> Result<()> {
        new.validate()?;
        let old = self.settings();
        // how the profile is chosen is changed by Activate / Auto only (a
        // GUI's copy of the settings may be older)
        new.auto_switch = old.auto_switch;
        new.profile.clone_from(&old.profile);
        if new.start_at_login != old.start_at_login {
            autostart::set(new.start_at_login)?;
        }
        self.store.save_settings(&new)?;
        if new.tray_icon != old.tray_icon {
            shell::set_tray_visible(new.tray_icon);
        }
        if new.tray_mono != old.tray_mono {
            shell::set_tray_mono(new.tray_mono);
        }
        if new.backlight_hotkey != old.backlight_hotkey {
            shell::set_hotkey(new.backlight_hotkey);
        }
        #[cfg(target_os = "linux")]
        if new.flash_notifications != old.flash_notifications {
            crate::linux::set_notifications(new.flash_notifications);
        }
        let recolour = new.system_colour != old.system_colour;
        *self.settings.lock().unwrap_or_else(|p| p.into_inner()) = new;
        if recolour {
            self.reapply();
        }
        self.check_lights();
        Ok(())
    }

    // ---- backlight on/off by hand ----------------------------------------

    pub fn backlight_off(&self) -> bool {
        self.manual_dark.load(Ordering::Relaxed)
    }

    /// Tray menu item and hotkey: turn the backlight off, or back on.
    pub fn toggle_backlight(&self) {
        let off = !self.manual_dark.fetch_xor(true, Ordering::Relaxed);
        tracing::info!(off, "backlight toggled");
        self.check_lights();
    }

    fn send(&self, job: Job) -> Result<()> {
        self.jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .send(job)
            .map_err(|_| anyhow!("keyboard worker stopped"))
    }

    /// `l` in the desktop's accent colour, when that is switched on and known.
    fn in_system_colour(&self, l: &LightingCfg) -> LightingCfg {
        match self.status().accent {
            Some(c) if self.settings().system_colour => l.with_colour(c),
            _ => l.clone(),
        }
    }

    /// The desktop's accent colour, now and when it changes.
    #[cfg(target_os = "linux")]
    pub fn set_accent(&self, accent: Option<foxtrot_core::Rgb>) {
        let changed = std::mem::replace(&mut self.status().accent, accent) != accent;
        if changed && self.settings().system_colour {
            self.reapply();
        }
    }

    /// Write the active profile again (equal areas are skipped by the worker).
    fn reapply(&self) {
        let (active, pinned) = {
            let s = self.status();
            (s.active_profile.clone(), s.pinned)
        };
        if let Some(name) = active
            && let Err(e) = self.activate(&name, pinned, true)
        {
            tracing::warn!("cannot re-apply {name}: {e:#}");
        }
    }

    /// Blink the keyboard, unless its backlight is off.
    pub fn flash(&self, colour: Option<foxtrot_core::Rgb>) -> Result<()> {
        if self.status().dark {
            return Ok(());
        }
        self.send(Job::Flash {
            keys: self.layout.lights().collect(),
            colour: colour.unwrap_or(foxtrot_core::Rgb::new(255, 255, 255)),
        })
    }

    /// Load `name`, queue its writes (dark while a lights-off rule holds)
    /// and record it as active.
    pub fn activate(&self, name: &str, pinned: bool, debounce: bool) -> Result<()> {
        let profile = self.store.load(name)?;
        let dark = self.dark.lock().unwrap_or_else(|p| p.into_inner());
        let shown = self.in_system_colour(&profile.lighting);
        let lighting = if *dark { shown.dark() } else { shown };
        let writes = lighting
            .writes(&self.layout)
            .and_then(|l| profile.writes_with(&self.layout, l))
            .with_context(|| format!("profile {name}"))?;
        self.send(Job::Apply { writes, debounce })?;
        drop(dark);
        let mut s = self.status();
        s.active_profile = Some(name.to_owned());
        s.pinned = pinned;
        Ok(())
    }

    /// Re-evaluate the lights-off rules; called about once a second.
    pub fn check_lights(&self) {
        let rules = self
            .settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .lights_off;
        let dark = self.backlight_off() || lights::should_be_dark(&rules, &Signals::now());
        self.set_dark(dark);
    }

    /// Turn the backlight off or back on by re-applying the active profile.
    fn set_dark(&self, dark: bool) {
        {
            let mut d = self.dark.lock().unwrap_or_else(|p| p.into_inner());
            if *d == dark {
                return;
            }
            *d = dark;
        }
        tracing::info!(dark, "lights");
        let (active, pinned) = {
            let mut s = self.status();
            s.dark = dark;
            (s.active_profile.clone(), s.pinned)
        };
        if let Some(name) = active
            && let Err(e) = self.activate(&name, pinned, false)
        {
            tracing::warn!("cannot re-apply {name}: {e:#}");
            self.status().last_error = Some(format!("{e:#}"));
        }
    }

    /// Remember how the profile is chosen, so a restart keeps it.
    fn remember(&self, auto: bool, profile: &str) {
        let mut s = self.settings.lock().unwrap_or_else(|p| p.into_inner());
        if s.auto_switch == auto && (auto || s.profile == profile) {
            return;
        }
        s.auto_switch = auto;
        if !auto {
            profile.clone_into(&mut s.profile);
        }
        if let Err(e) = self.store.save_settings(&s) {
            tracing::warn!("cannot store the profile choice: {e:#}");
        }
    }

    /// First profile after the start: by the foreground app when switching
    /// by app is on, else the profile chosen last (or the default).
    pub fn start(&self, exe: Option<String>) {
        let s = self.settings();
        if s.auto_switch {
            self.on_foreground(exe);
            return;
        }
        self.status().foreground_app = exe;
        let known = !s.profile.is_empty()
            && self
                .store
                .list()
                .is_ok_and(|names| names.contains(&s.profile));
        let name = if known {
            s.profile
        } else {
            self.default_profile.clone()
        };
        if let Err(e) = self.activate(&name, true, false) {
            tracing::warn!("cannot apply {name}: {e:#}");
            self.status().last_error = Some(format!("{e:#}"));
        }
    }

    /// Called by the foreground watcher with the current executable.
    pub fn on_foreground(&self, exe: Option<String>) {
        let (pinned, active, changed) = {
            let mut s = self.status();
            let changed = s.foreground_app != exe;
            s.foreground_app.clone_from(&exe);
            (s.pinned, s.active_profile.clone(), changed)
        };
        if pinned || (!changed && active.is_some()) {
            return;
        }
        let target = exe
            .as_deref()
            .and_then(|e| self.store.find_for_app(e))
            .unwrap_or_else(|| self.default_profile.clone());
        if active.as_deref() != Some(target.as_str()) {
            tracing::info!(app = ?exe, profile = %target, "switching profile");
            if let Err(e) = self.activate(&target, false, false) {
                tracing::warn!("cannot activate {target}: {e:#}");
                self.status().last_error = Some(format!("{e:#}"));
            }
        }
    }

    pub fn handle(&self, req: Request) -> Response {
        match self.try_handle(req) {
            Ok(r) => r,
            Err(e) => Response::Error {
                message: format!("{e:#}"),
            },
        }
    }

    fn try_handle(&self, req: Request) -> Result<Response> {
        Ok(match req {
            Request::Status => Response::Status(self.status().clone()),
            Request::ListProfiles => Response::Profiles {
                names: self.store.list()?,
            },
            Request::GetProfile { name } => Response::Profile {
                profile: self.store.load(&name)?,
            },
            Request::SaveProfile { name, profile } => {
                profile.writes(&self.layout)?; // reject invalid profiles before storing
                self.store.save(&name, &profile)?;
                let active = self.status().active_profile.clone();
                if active.as_deref() == Some(name.as_str()) {
                    let pinned = self.status().pinned;
                    self.activate(&name, pinned, true)?;
                }
                Response::Ok
            }
            Request::DeleteProfile { name } => {
                if name == self.default_profile {
                    return Err(anyhow!("the default profile cannot be deleted"));
                }
                self.store.delete(&name)?;
                let was_active = self.status().active_profile.as_deref() == Some(name.as_str());
                if was_active {
                    let default = self.default_profile.clone();
                    if self.settings().auto_switch {
                        self.status().pinned = false;
                        self.activate(&default, false, false)?;
                    } else {
                        self.activate(&default, true, false)?;
                        self.remember(false, &default);
                    }
                }
                Response::Ok
            }
            Request::Activate { name } => {
                self.activate(&name, true, false)?;
                self.remember(false, &name);
                Response::Ok
            }
            Request::Auto => {
                self.remember(true, "");
                {
                    let mut s = self.status();
                    s.pinned = false;
                    s.active_profile = None; // force re-evaluation
                }
                let exe = self.status().foreground_app.clone();
                self.on_foreground(exe);
                Response::Ok
            }
            Request::Resend => {
                let (active, pinned) = {
                    let s = self.status();
                    (s.active_profile.clone(), s.pinned)
                };
                let name = active.ok_or_else(|| anyhow!("no active profile"))?;
                self.send(Job::ForgetLighting)?;
                self.activate(&name, pinned, false)?;
                Response::Ok
            }
            Request::RunningApps => Response::Apps {
                names: crate::foreground::window_apps(),
            },
            Request::Preview { lighting } => {
                let writes = self.in_system_colour(&lighting).writes(&self.layout)?;
                self.send(Job::Apply {
                    writes,
                    debounce: true,
                })?;
                Response::Ok
            }
            Request::Flash { colour } => {
                self.flash(colour)?;
                Response::Ok
            }
            Request::ReadColours => {
                let (tx, rx) = mpsc::channel();
                self.send(Job::ReadColours(tx))?;
                let colours = rx
                    .recv_timeout(Duration::from_secs(5))
                    .map_err(|_| anyhow!("keyboard worker did not answer"))?
                    .map_err(|e| anyhow!(e))?;
                Response::Colours { colours }
            }
            Request::GetSettings => Response::Settings {
                settings: self.settings(),
            },
            Request::SetSettings { settings } => {
                self.set_settings(settings)?;
                Response::Ok
            }
            Request::Shutdown => {
                // Do not leave the keyboard dark without anyone to light it.
                self.set_dark(false);
                self.send(Job::Stop)?;
                Response::Ok
            }
        })
    }
}
