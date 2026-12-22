//! State and logic of the window (App.svelte of 1.3): the open profile and
//! its draft, undo/redo, live preview, replies from the service, the top
//! bar and the pages.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use foxtrot_core::catalog::Catalog;
use foxtrot_core::ipc::{Request, Response, Settings, Status};
use foxtrot_core::profile::{LightingCfg, Profile};

use crate::backend::{Backend, Reply, Tag};
use crate::data::{DEFAULT_PROFILE, name_problem, suggest_name};
use crate::filedlg::FileReq;
use crate::geom::Rect;
use crate::gfx::{Align, Font, TextStyle};
use crate::i18n::{self, t};
use crate::keyboard::{Board, KbState};
use crate::pages;
use crate::theme::Color;
use crate::ui::{self, Btn, Ui, id};

const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(350);
const HISTORY_LIMIT: usize = 200;
const MERGE_WINDOW: Duration = Duration::from_millis(800);

pub const TOP_H: f32 = 54.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Lighting,
    Keys,
    Profiles,
    Settings,
}

/// A question or message shown over the window.
pub enum Dialog {
    Alert {
        title: String,
        message: String,
    },
    Confirm {
        title: String,
        message: String,
        danger: bool,
        then: Then,
    },
    /// A profile name (validated as the daemon does, and unique).
    Prompt {
        title: String,
        message: String,
        value: String,
        /// The profile being renamed may keep its name.
        except: Option<String>,
        then: PromptThen,
        focused: bool,
    },
}

/// What a confirmed name prompt does.
#[derive(Clone, Debug)]
pub enum PromptThen {
    /// Store this profile under the name, then open and activate it.
    Create(Box<Profile>),
    /// Rename the named profile.
    Rename(String),
    /// Add a macro with this name.
    NewMacro,
    /// Rename macro `i`.
    RenameMacro(usize),
}

impl PromptThen {
    fn is_macro(&self) -> bool {
        matches!(self, PromptThen::NewMacro | PromptThen::RenameMacro(_))
    }
}

/// Buttons of the Profiles page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileAction {
    New,
    Duplicate,
    Rename,
    Delete,
    Import,
    Export,
}

/// What a confirmed dialog does.
#[derive(Clone, Debug)]
pub enum Then {
    /// Open a profile, discarding unsaved edits (`activate` as `open`).
    Open(String, bool),
    /// Delete the named profile.
    DeleteProfile(String),
    /// Delete macro `i` of the open profile.
    DeleteMacro(usize),
}

pub struct App {
    pub backend: Backend,
    pub catalog: Option<Catalog>,
    pub status: Option<Status>,
    pub daemon_down: bool,
    pub error: Option<String>,
    pub settings: Option<Settings>,
    /// Settings sent and not yet confirmed.
    pending_settings: Option<Settings>,
    pub settings_error: Option<String>,
    pub profiles: Vec<String>,
    pub apps_of: HashMap<String, Vec<String>>,
    pub tab: Tab,
    pub name: Option<String>,
    pub draft: Option<Profile>,
    pub saved: Option<Profile>,
    /// The profile sent with the last save, until it is confirmed.
    saving: Option<Profile>,
    undo: Vec<Profile>,
    redo: Vec<Profile>,
    last_edit: (&'static str, Option<Instant>),
    /// The keyboard shows something other than the active profile.
    pub previewed: bool,
    /// Lighting last shown on the keyboard by this window.
    last_shown: Option<LightingCfg>,
    preview_at: Option<Instant>,
    pub dialog: Option<Dialog>,
    /// Requests in flight that block buttons (save).
    pub busy: u32,
    /// Animation clock of the on-screen effect simulation.
    pub started: Instant,
    opened_first: bool,
    profiles_known: bool,
    /// The keyboard drawing (built from the catalog).
    pub board: Option<Board>,
    pub kb: KbState,
    /// Keys selected in the per-key editor (catalog indices).
    pub selected: BTreeSet<usize>,
    /// Per-key brush colour.
    pub brush: Color,
    /// Key picked on the Keys tab.
    pub key_pick: Option<usize>,
    /// Layer edited on the Keys tab.
    pub key_layer: crate::pages::keys::Layer,
    /// "Press a key" capture of a keyboard action is running.
    pub capturing: bool,
    /// Macro waiting to be assigned to the next picked key.
    pub assign_macro: Option<usize>,
    /// A file dialog to show after the frame (it runs its own loop).
    pub file_req: Option<FileReq>,
    /// Running programs offered for the app list.
    pub running: Vec<String>,
    pub running_busy: bool,
    /// Profile the running list was last fetched for.
    pub running_for: Option<String>,
    /// Problem with the running list or the program picker.
    pub pick_error: Option<String>,
    /// Macro shown on the Profiles page.
    pub macro_sel: usize,
    /// Key events of the window are recorded into the shown macro.
    pub recording: bool,
    /// When the last recorded event came.
    pub rec_last: Option<Instant>,
    /// Lighting panel height without the effect tiles (last frame).
    pub panel_rest: f32,
}

impl App {
    pub fn new(backend: Backend) -> App {
        i18n::set_czech(i18n::os_czech());
        let mut app = App {
            backend,
            catalog: None,
            status: None,
            daemon_down: false,
            error: None,
            settings: None,
            pending_settings: None,
            settings_error: None,
            profiles: Vec::new(),
            apps_of: HashMap::new(),
            tab: Tab::Lighting,
            name: None,
            draft: None,
            saved: None,
            saving: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: ("", None),
            previewed: false,
            last_shown: None,
            preview_at: None,
            dialog: None,
            busy: 0,
            started: Instant::now(),
            opened_first: false,
            profiles_known: false,
            board: None,
            kb: KbState::default(),
            selected: BTreeSet::new(),
            brush: Color::rgb(0xFF3366),
            key_pick: None,
            key_layer: crate::pages::keys::Layer::Base,
            capturing: false,
            assign_macro: None,
            file_req: None,
            running: Vec::new(),
            running_busy: false,
            running_for: None,
            pick_error: None,
            macro_sel: 0,
            recording: false,
            rec_last: None,
            panel_rest: 380.0,
        };
        match Catalog::foxtrot() {
            Ok(c) => {
                app.board = Some(Board::new(&c.keys));
                app.catalog = Some(c);
            }
            Err(e) => app.error = Some(e.to_string()),
        }
        app.poll();
        app.refresh_profiles();
        app.backend.send(Tag::Settings, Request::GetSettings);
        app
    }

    // ---- service ---------------------------------------------------------

    pub fn poll(&mut self) {
        self.backend.send(Tag::Status, Request::Status);
    }

    pub fn refresh_profiles(&mut self) {
        self.backend.send(Tag::Profiles, Request::ListProfiles);
    }

    /// Handles all replies that arrived; true if anything changed.
    pub fn on_backend(&mut self) -> bool {
        let mut any = false;
        while let Ok(r) = self.backend.rx.try_recv() {
            self.reply(r);
            any = true;
        }
        any
    }

    fn reply(&mut self, Reply { tag, result }: Reply) {
        match (tag, result) {
            (Tag::Status, Ok(Response::Status(s))) => {
                self.status = Some(s);
                self.daemon_down = false;
                self.maybe_open_first();
            }
            (Tag::AutoStatus, Ok(Response::Status(s))) => {
                // with switching on, show what the keyboard now shows
                let show = s.active_profile.clone().filter(|_| !s.pinned);
                self.status = Some(s);
                self.daemon_down = false;
                if let Some(a) = show
                    && self.name.as_deref() != Some(a.as_str())
                    && !self.dirty()
                {
                    self.load(&a);
                }
            }
            (Tag::Status, _) => {
                self.daemon_down = true;
                self.status = None;
            }
            (Tag::Profiles, Ok(Response::Profiles { names })) => {
                for n in &names {
                    self.backend.send(
                        Tag::Apps(n.clone()),
                        Request::GetProfile { name: n.clone() },
                    );
                }
                self.apps_of.retain(|k, _| names.contains(k));
                self.profiles = names;
                self.profiles_known = true;
                self.maybe_open_first();
            }
            (Tag::Apps(n), Ok(Response::Profile { profile })) => {
                self.apps_of.insert(n, profile.apps);
            }
            (Tag::Apps(_), _) => {}
            (Tag::Open(n), Ok(Response::Profile { profile })) => {
                self.previewed = false;
                self.name = Some(n);
                self.last_shown = Some(profile.lighting.clone());
                self.saved = Some(profile.clone());
                self.draft = Some(profile);
                self.undo.clear();
                self.redo.clear();
                self.last_edit = ("", None);
                self.preview_at = None;
                pages::opened(self);
            }
            (Tag::Settings, Ok(Response::Settings { settings })) => {
                match settings.language.as_str() {
                    "cs" => i18n::set_czech(true),
                    "en" => i18n::set_czech(false),
                    _ => {}
                }
                self.settings = Some(settings);
                self.settings_error = None;
            }
            (Tag::Settings, Err(e)) => self.settings_error = Some(e),
            (Tag::SetSettings, Ok(_)) => {
                if let Some(s) = self.pending_settings.take() {
                    self.settings = Some(s);
                }
            }
            (Tag::SetSettings, Err(e)) => {
                self.pending_settings = None;
                self.settings_error = Some(e);
            }
            (Tag::Save(n), Ok(_)) => {
                self.busy = self.busy.saturating_sub(1);
                if self.name.as_deref() == Some(n.as_str()) {
                    // saved what was sent (kept in `saving`)
                    if let Some(p) = self.saving.take() {
                        self.saved = Some(p);
                    }
                }
                self.refresh_profiles();
            }
            (Tag::Save(_), Err(e)) => {
                self.busy = self.busy.saturating_sub(1);
                self.saving = None;
                self.error = Some(e);
            }
            (Tag::Activate(_), Ok(_)) | (Tag::Resend, Ok(_)) => self.poll(),
            (Tag::Created(n), Ok(_)) => {
                self.refresh_profiles();
                self.open(&n, true);
            }
            (Tag::Renamed(old, n), Ok(_)) => {
                // the copy is stored: now the old one can go
                self.backend.send(
                    Tag::Other("delete"),
                    Request::DeleteProfile { name: old.clone() },
                );
                let pinned_here = self
                    .status
                    .as_ref()
                    .is_some_and(|s| s.pinned && s.active_profile.as_deref() == Some(old.as_str()));
                if pinned_here {
                    self.backend.send(
                        Tag::Activate(n.clone()),
                        Request::Activate { name: n.clone() },
                    );
                }
                if self.name.as_deref() == Some(old.as_str()) {
                    self.name = Some(n);
                }
                self.refresh_profiles();
                self.poll();
            }
            (Tag::Deleted(n), Ok(_)) => {
                if self.name.as_deref() == Some(n.as_str()) {
                    self.name = None;
                    self.draft = None;
                    self.saved = None;
                    self.previewed = false;
                    self.undo.clear();
                    self.redo.clear();
                }
                let next = self
                    .status
                    .as_ref()
                    .and_then(|s| s.active_profile.clone())
                    .filter(|a| *a != n)
                    .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
                self.refresh_profiles();
                self.poll();
                self.load(&next);
            }
            (Tag::Running, Ok(Response::Apps { names })) => {
                self.running = names;
                self.running_busy = false;
            }
            (Tag::Running, Err(e)) => {
                self.running_busy = false;
                self.pick_error = Some(e);
            }
            (Tag::Auto, Ok(_)) => self.backend.send(Tag::AutoStatus, Request::Status),
            (Tag::AppsSaved(_), Err(e)) => {
                self.error = Some(e);
                self.refresh_profiles();
            }
            (Tag::ReadColours, Ok(Response::Colours { colours })) => {
                pages::lighting::read_back(self, &colours);
            }
            (_, Err(e)) => self.error = Some(e),
            (_, Ok(_)) => {}
        }
    }

    fn maybe_open_first(&mut self) {
        if self.opened_first || !self.profiles_known || self.status.is_none() {
            return;
        }
        self.opened_first = true;
        let first = self
            .status
            .as_ref()
            .and_then(|s| s.active_profile.clone())
            .or_else(|| self.profiles.first().cloned());
        if let Some(n) = first {
            self.load(&n);
        }
    }

    fn load(&mut self, n: &str) {
        self.backend.send(
            Tag::Open(n.to_owned()),
            Request::GetProfile { name: n.to_owned() },
        );
    }

    // ---- profile ---------------------------------------------------------

    pub fn dirty(&self) -> bool {
        self.draft.is_some() && self.draft != self.saved
    }

    /// Opens a profile in the editor; `activate` also shows it on the
    /// keyboard (and pins it). Asks first when edits would be lost.
    pub fn open(&mut self, n: &str, activate: bool) {
        if self.name.as_deref() != Some(n) && self.dirty() {
            self.dialog = Some(Dialog::Confirm {
                title: t("editor.revert").to_owned(),
                message: t("editor.discardConfirm").to_owned(),
                danger: true,
                then: Then::Open(n.to_owned(), activate),
            });
            return;
        }
        self.open_now(n, activate);
    }

    fn open_now(&mut self, n: &str, activate: bool) {
        if self.previewed && !activate {
            self.restore_active();
        }
        self.load(n);
        if activate {
            self.backend.send(
                Tag::Activate(n.to_owned()),
                Request::Activate { name: n.to_owned() },
            );
        }
    }

    /// Shows the active profile (or the automatic choice) again after a
    /// preview.
    pub fn restore_active(&mut self) {
        self.previewed = false;
        self.preview_at = None;
        self.backend.send(Tag::Restore, self.restore_request());
    }

    fn restore_request(&self) -> Request {
        match &self.status {
            Some(s) if s.pinned && s.active_profile.is_some() => Request::Activate {
                name: s.active_profile.clone().unwrap_or_default(),
            },
            _ => Request::Auto,
        }
    }

    pub fn save(&mut self) {
        if !self.dirty() || self.busy > 0 {
            return;
        }
        let (Some(n), Some(p)) = (self.name.clone(), self.draft.clone()) else {
            return;
        };
        self.busy += 1;
        self.saving = Some(p.clone());
        self.backend.send(
            Tag::Save(n.clone()),
            Request::SaveProfile {
                name: n.clone(),
                profile: p,
            },
        );
        // the daemon re-applies the active profile itself; a preview of
        // another profile gives way to the active one
        let active = self
            .status
            .as_ref()
            .and_then(|s| s.active_profile.as_deref());
        if self.previewed && active != Some(n.as_str()) {
            self.restore_active();
        }
        self.previewed = false;
        self.preview_at = None;
    }

    pub fn revert(&mut self) {
        let (Some(stored), Some(d)) = (self.saved.clone(), self.draft.take()) else {
            return;
        };
        self.push_undo(d);
        self.last_shown = Some(stored.lighting.clone());
        self.draft = Some(stored);
        self.preview_at = None;
        if self.previewed {
            self.restore_active();
        }
    }

    fn push_undo(&mut self, p: Profile) {
        if self.undo.len() >= HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(p);
        self.redo.clear();
    }

    /// Changes the draft with an undo step. Edits sharing `key` within
    /// 800 ms (slider drags, colour picking) make one step.
    pub fn edit(&mut self, key: &'static str, f: impl FnOnce(&mut Profile)) {
        let Some(d) = self.draft.as_ref() else {
            return;
        };
        let now = Instant::now();
        let merge = !key.is_empty()
            && self.last_edit.0 == key
            && self.last_edit.1.is_some_and(|at| now - at < MERGE_WINDOW);
        if !merge {
            let snapshot = d.clone();
            self.push_undo(snapshot);
        }
        self.last_edit = (key, Some(now));
        if let Some(d) = self.draft.as_mut() {
            f(d);
        }
        self.lighting_changed();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        let (Some(prev), Some(d)) = (self.undo.pop(), self.draft.take()) else {
            return;
        };
        self.redo.push(d);
        self.draft = Some(prev);
        self.last_edit = ("", None);
        self.lighting_changed();
    }

    pub fn redo(&mut self) {
        let (Some(next), Some(d)) = (self.redo.pop(), self.draft.take()) else {
            return;
        };
        self.undo.push(d);
        self.draft = Some(next);
        self.last_edit = ("", None);
        self.lighting_changed();
    }

    /// Schedules a preview when the lighting differs from what the keyboard
    /// shows (debounced).
    fn lighting_changed(&mut self) {
        let now = self.draft.as_ref().map(|d| &d.lighting);
        self.preview_at = if now.is_some() && now != self.last_shown.as_ref() {
            Some(Instant::now() + PREVIEW_DEBOUNCE)
        } else {
            None
        };
    }

    // ---- timers ----------------------------------------------------------

    /// Earliest moment the app needs a `tick`.
    pub fn deadline(&self) -> Option<Instant> {
        self.preview_at
    }

    pub fn tick(&mut self) {
        if self.preview_at.is_some_and(|at| Instant::now() >= at) {
            self.preview_at = None;
            if let Some(l) = self.draft.as_ref().map(|d| d.lighting.clone())
                && self.last_shown.as_ref() != Some(&l)
            {
                self.last_shown = Some(l.clone());
                self.previewed = true;
                self.backend
                    .send(Tag::Preview, Request::Preview { lighting: l });
            }
        }
    }

    /// An effect is animated on screen.
    pub fn animating(&self) -> bool {
        matches!(self.tab, Tab::Lighting | Tab::Keys) && pages::animated(self)
    }

    /// Animation time in ms.
    pub fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    /// Do not leave an unsaved preview on the keyboard.
    pub fn on_close(&mut self) {
        if self.previewed {
            let _ = Backend::call_now(&self.restore_request());
        }
    }

    // ---- profile actions -------------------------------------------------

    pub fn profile_action(&mut self, a: ProfileAction) {
        let Some(n) = self.name.clone() else {
            if a == ProfileAction::New {
                self.ask_name(PromptThen::Create(Box::new(Profile::factory())), None);
            } else if a == ProfileAction::Import {
                self.file_req = Some(FileReq::Import);
            }
            return;
        };
        let locked = n == DEFAULT_PROFILE;
        match a {
            ProfileAction::New => {
                self.ask_name(PromptThen::Create(Box::new(Profile::factory())), None);
            }
            ProfileAction::Duplicate => {
                let Some(mut copy) = self.draft.clone() else {
                    return;
                };
                // everything but the app list (two profiles for one app clash)
                copy.apps.clear();
                let start = suggest_name(&format!("{n} copy"), &self.profiles);
                self.prompt(PromptThen::Create(Box::new(copy)), start, None);
            }
            ProfileAction::Rename if !locked => {
                self.prompt(PromptThen::Rename(n.clone()), n.clone(), Some(n));
            }
            ProfileAction::Delete if !locked => {
                self.dialog = Some(Dialog::Confirm {
                    title: t("profiles.delete").to_owned(),
                    message: i18n::tf("profiles.confirmDelete", &[("name", &n)]),
                    danger: true,
                    then: Then::DeleteProfile(n),
                });
            }
            ProfileAction::Import => self.file_req = Some(FileReq::Import),
            ProfileAction::Export => self.file_req = Some(FileReq::Export(n)),
            _ => {}
        }
    }

    /// Name prompt for a new profile with a fresh suggestion.
    fn ask_name(&mut self, then: PromptThen, base: Option<&str>) {
        let base = base.unwrap_or(if i18n::czech() {
            "Novy profil"
        } else {
            "New profile"
        });
        let start = suggest_name(base, &self.profiles);
        self.prompt(then, start, None);
    }

    /// Name prompt for a macro (any non-empty name).
    pub fn ask_macro_name(&mut self, then: PromptThen, value: String) {
        self.recording = false;
        self.dialog = Some(Dialog::Prompt {
            title: t("macros.nameTitle").to_owned(),
            message: String::new(),
            value,
            except: None,
            then,
            focused: false,
        });
    }

    fn prompt(&mut self, then: PromptThen, value: String, except: Option<String>) {
        self.dialog = Some(Dialog::Prompt {
            title: t("profiles.nameTitle").to_owned(),
            message: t("profiles.nameHint").to_owned(),
            value,
            except,
            then,
            focused: false,
        });
    }

    fn prompt_done(&mut self, then: PromptThen, n: String) {
        match then {
            PromptThen::NewMacro => pages::macros::add(self, n),
            PromptThen::RenameMacro(i) => self.edit("", |p| {
                if let Some(m) = p.macros.get_mut(i) {
                    m.name = n;
                }
            }),
            PromptThen::Create(p) => self.backend.send(
                Tag::Created(n.clone()),
                Request::SaveProfile {
                    name: n,
                    profile: *p,
                },
            ),
            PromptThen::Rename(old) => {
                if n == old {
                    return;
                }
                // the stored profile (unsaved edits stay in the draft)
                let Some(stored) = self
                    .saved
                    .clone()
                    .filter(|_| self.name.as_deref() == Some(&old))
                else {
                    return;
                };
                self.backend.send(
                    Tag::Renamed(old, n.clone()),
                    Request::SaveProfile {
                        name: n,
                        profile: stored,
                    },
                );
            }
        }
    }

    /// A file dialog finished (`path` None = cancelled).
    pub fn file_done(&mut self, req: FileReq, path: Option<std::path::PathBuf>) {
        let Some(path) = path else {
            return;
        };
        match req {
            FileReq::Import => match read_profile(&path) {
                Ok(p) => {
                    let stem = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.ask_name(PromptThen::Create(Box::new(p)), Some(&stem));
                }
                Err(e) => self.error = Some(e),
            },
            FileReq::Export(n) => {
                let Some(p) = self
                    .saved
                    .clone()
                    .filter(|_| self.name.as_deref() == Some(&n))
                else {
                    return;
                };
                let written = p.to_toml().map_err(|e| e.to_string()).and_then(|text| {
                    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
                });
                match written {
                    Ok(()) => {
                        self.dialog = Some(Dialog::Alert {
                            title: t("profiles.export").replace('…', ""),
                            message: i18n::tf(
                                "profiles.exported",
                                &[("path", &path.display().to_string())],
                            ),
                        });
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            FileReq::Exe => {
                if let Some(exe) = path.file_name().map(|s| s.to_string_lossy().into_owned()) {
                    self.add_app(&exe);
                }
            }
        }
    }

    /// Apps of the open profile.
    pub fn apps(&self) -> &[String] {
        self.saved.as_ref().map_or(&[], |p| p.apps.as_slice())
    }

    pub fn add_app(&mut self, a: &str) {
        let mut apps = self.apps().to_vec();
        if a.is_empty() || apps.iter().any(|x| x.eq_ignore_ascii_case(a)) {
            return;
        }
        apps.push(a.to_owned());
        self.set_apps(apps);
    }

    pub fn remove_app(&mut self, a: &str) {
        let apps: Vec<String> = self.apps().iter().filter(|x| *x != a).cloned().collect();
        self.set_apps(apps);
    }

    /// Stores a new app list for the open profile right away; unsaved edits
    /// stay unsaved (only the list changes on disk).
    fn set_apps(&mut self, apps: Vec<String>) {
        let (Some(n), Some(mut stored)) = (self.name.clone(), self.saved.clone()) else {
            return;
        };
        stored.apps = apps.clone();
        self.backend.send(
            Tag::AppsSaved(n.clone()),
            Request::SaveProfile {
                name: n.clone(),
                profile: stored.clone(),
            },
        );
        self.saved = Some(stored);
        for p in self
            .draft
            .iter_mut()
            .chain(self.saving.iter_mut())
            .chain(self.undo.iter_mut())
            .chain(self.redo.iter_mut())
        {
            p.apps = apps.clone();
        }
        self.apps_of.insert(n, apps);
    }

    pub fn refresh_running(&mut self) {
        if !self.running_busy {
            self.running_busy = true;
            self.pick_error = None;
            self.running_for = self.name.clone();
            self.backend.send(Tag::Running, Request::RunningApps);
        }
    }

    /// Switching by app is on (no profile pinned).
    pub fn auto(&self) -> bool {
        self.status.as_ref().is_some_and(|s| !s.pinned)
    }

    pub fn set_auto(&mut self, on: bool) {
        let req = if on {
            Request::Auto
        } else {
            match self.status.as_ref().and_then(|s| s.active_profile.clone()) {
                Some(name) => Request::Activate { name },
                None => return,
            }
        };
        self.previewed = false;
        self.preview_at = None;
        self.backend.send(Tag::Auto, req);
    }

    // ---- settings --------------------------------------------------------

    pub fn change_settings(&mut self, f: impl FnOnce(&mut Settings)) {
        let Some(mut next) = self
            .pending_settings
            .clone()
            .or_else(|| self.settings.clone())
        else {
            return;
        };
        f(&mut next);
        self.settings_error = None;
        // shown at once; restored by the reply on failure
        self.pending_settings = Some(next.clone());
        self.backend
            .send(Tag::SetSettings, Request::SetSettings { settings: next });
    }

    /// Settings as shown (including a change on its way).
    pub fn shown_settings(&self) -> Option<&Settings> {
        self.pending_settings.as_ref().or(self.settings.as_ref())
    }

    pub fn set_language(&mut self, cs: bool) {
        i18n::set_czech(cs);
        let code = i18n::code().to_owned();
        if self.shown_settings().is_some_and(|s| s.language != code) {
            self.change_settings(|s| s.language = code);
        }
    }

    pub fn connection(&self) -> &'static str {
        if self.daemon_down {
            t("status.daemonDown")
        } else if self.status.as_ref().is_some_and(|s| s.connected) {
            t("status.connected")
        } else {
            t("status.disconnected")
        }
    }

    // ---- frame -----------------------------------------------------------

    pub fn frame(&mut self, ui: &mut Ui) {
        // keys held on the real keyboard light up on the drawing (before
        // shortcuts take their keys)
        if let Some(b) = self.board.as_ref() {
            self.kb.track_keys(ui, b);
        }
        if self.tab != Tab::Keys {
            self.assign_macro = None;
        }
        if self.tab != Tab::Profiles || self.dialog.is_some() {
            self.recording = false;
        }
        crate::pages::keys::capture(self, ui);
        crate::pages::macros::record(self, ui);
        self.shortcuts(ui);
        let view = ui.view;
        let bar = Rect::new(view.x, view.y, view.w, TOP_H);
        self.top_bar(ui, bar);
        let mut body = Rect::new(view.x, bar.bottom(), view.w, view.h - TOP_H);
        if let Some(e) = self.error.clone() {
            body = self.error_bar(ui, body, &e);
        }
        pages::draw(self, ui, body);
        self.dialogs(ui);
    }

    fn shortcuts(&mut self, ui: &mut Ui) {
        if ui.modal_open() {
            return;
        }
        // Esc clears the key selection (per-key editor)
        if !ui.inp.ctrl
            && !ui.has_focus()
            && self.tab == Tab::Lighting
            && !self.selected.is_empty()
            && ui.inp.take_key(0x1B)
        {
            self.selected.clear();
        }
        if !ui.inp.ctrl {
            return;
        }
        // Ctrl+1/2/3: tabs
        for (vk, tab) in [
            (0x31, Tab::Lighting),
            (0x32, Tab::Keys),
            (0x33, Tab::Profiles),
        ] {
            if ui.inp.take_key(vk) {
                self.tab = tab;
            }
        }
        if ui.inp.take_key(0x53) {
            self.save();
        }
        if ui.has_focus() {
            return;
        }
        if ui.inp.shift && ui.inp.take_key(0x5A) {
            self.redo();
        } else if ui.inp.take_key(0x5A) {
            self.undo();
        } else if ui.inp.take_key(0x59) {
            self.redo();
        } else if self.tab == Tab::Lighting
            && matches!(
                self.draft.as_ref().map(|d| &d.lighting),
                Some(LightingCfg::PerKey { .. })
            )
            && ui.inp.take_key(0x41)
            && let Some(b) = self.board.as_ref()
        {
            self.selected = (0..b.caps.len()).collect();
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let p = ui.pal;
        ui.fill(bar, 0.0, p.bar);
        ui.line(
            (bar.x, bar.bottom() - 0.5),
            (bar.right(), bar.bottom() - 0.5),
            1.0,
            p.line,
        );
        let h = 32.0;
        let y = bar.cy() - h / 2.0;
        let narrow = bar.w < 1180.0;
        let mut x = bar.x + 16.0;

        // profile menu
        let pr = Rect::new(x, y, 210.0, h);
        pages::profile_menu(self, ui, pr);
        x = pr.right() + 10.0;

        // tabs
        let tabs = [Tab::Lighting, Tab::Keys, Tab::Profiles];
        let labels: Vec<&str> = ["tab.lighting", "tab.keys", "tab.profiles"]
            .iter()
            .map(|k| t(k))
            .collect();
        let tab_w = labels
            .iter()
            .map(|l| ui.measure(l, ui::body()) + 28.0)
            .fold(if narrow { 0.0 } else { 84.0 }, f32::max);
        let tr = Rect::new(x, y, tab_w * 4.0, h);
        let sel = tabs.iter().position(|t| *t == self.tab);
        if let Some(i) = ui.seg(id("tabs"), tr, &labels, sel, self.draft.is_some()) {
            self.tab = tabs[i];
        }
        x = tr.right() + 10.0;
        let left_end = x;

        // right side, from the right edge
        let mut rx = bar.right() - 16.0;
        let gear = Rect::new(rx - 34.0, bar.cy() - 17.0, 34.0, 34.0);
        if ui.icon_button(
            id("gear"),
            gear,
            '\u{E713}',
            true,
            self.tab == Tab::Settings,
            t("info.title"),
        ) {
            self.tab = Tab::Settings;
            self.backend.send(Tag::Settings, Request::GetSettings);
        }
        rx = gear.x - 8.0;

        // connection pill
        let text = self.connection();
        let ok = self.status.as_ref().is_some_and(|s| s.connected);
        let bad = self.daemon_down || self.status.as_ref().is_some_and(|s| !s.connected);
        let col = if ok {
            p.ok
        } else if bad {
            p.bad
        } else {
            p.muted
        };
        let st = TextStyle::new(Font::Text, 12.0);
        let pw = if narrow {
            28.0
        } else {
            ui.measure(text, st) + 34.0
        };
        let pill = Rect::new(rx - pw, bar.cy() - 14.0, pw, 28.0);
        ui.fill(pill, 14.0, p.button);
        let led = (pill.x + 14.0, pill.cy());
        if ok {
            ui.push(crate::gfx::Cmd::Glow {
                items: vec![(Rect::new(led.0 - 4.0, led.1 - 4.0, 8.0, 8.0), 4.0, col)],
                sigma: 3.0,
            });
        }
        ui.push(crate::gfx::Cmd::Circle {
            c: led,
            r: 3.5,
            fill: Some(crate::gfx::Paint::Solid(col)),
            stroke: None,
        });
        if !narrow {
            ui.text(
                Rect::new(pill.x + 24.0, pill.y, pw - 30.0, pill.h),
                text,
                st,
                col,
            );
        }
        let pid = id("pill");
        ui.interact(pid, pill, true);
        let denied = bad
            && self.status.as_ref().is_some_and(|s| {
                s.last_error
                    .as_deref()
                    .is_some_and(|e| e.to_ascii_lowercase().contains("permission denied"))
            });
        ui.tooltip(pid, pill, if denied { t("status.denied") } else { text });
        rx = pill.x - 9.0;
        ui.line((rx, bar.y + 13.0), (rx, bar.bottom() - 13.0), 1.0, p.line);
        rx -= 9.0;

        // save, revert, redo, undo, state
        let dirty = self.dirty();
        let save_l = t("editor.save");
        let sw = ui.button_w(save_l, true);
        let sr = Rect::new(rx - sw, y, sw, h);
        if ui.button(
            id("save"),
            sr,
            save_l,
            Btn::Primary,
            dirty && self.busy == 0,
        ) {
            self.save();
        }
        ui.tooltip(id("save"), sr, "Ctrl+S");
        rx = sr.x - 8.0;
        let rev_l = t("editor.revert");
        let rw = ui.button_w(rev_l, false);
        let rr = Rect::new(rx - rw, y, rw, h);
        if ui.button(id("revert"), rr, rev_l, Btn::Normal, dirty) {
            self.revert();
        }
        rx = rr.x - 6.0;
        let redo_r = Rect::new(rx - 32.0, y, 32.0, h);
        let redo_tip = format!("{} (Ctrl+Y)", t("editor.redo"));
        if ui.icon_button(
            id("redo"),
            redo_r,
            '\u{E7A6}',
            self.can_redo(),
            false,
            &redo_tip,
        ) {
            self.redo();
        }
        let undo_r = Rect::new(redo_r.x - 34.0, y, 32.0, h);
        let undo_tip = format!("{} (Ctrl+Z)", t("editor.undo"));
        if ui.icon_button(
            id("undo"),
            undo_r,
            '\u{E7A7}',
            self.can_undo(),
            false,
            &undo_tip,
        ) {
            self.undo();
        }
        if self.draft.is_some() {
            let (s, c) = if dirty {
                (t("editor.unsaved"), p.warn)
            } else {
                (t("editor.saved"), p.muted)
            };
            let w = (undo_r.x - 8.0 - left_end).max(0.0);
            ui.text(
                Rect::new(left_end, bar.y, w, bar.h),
                s,
                TextStyle::new(Font::Text, 12.0).align(Align::End).trimmed(),
                c,
            );
        }
    }

    fn error_bar(&mut self, ui: &mut Ui, body: Rect, e: &str) -> Rect {
        let p = ui.pal;
        let w = body.w - 32.0;
        let msg = format!("{}: {e}", t("error.title"));
        let th = ui.para_height(w - 60.0, &msg, ui::body());
        let r = Rect::new(body.x + 16.0, body.y + 10.0, w, th + 16.0);
        ui.fill(r, 6.0, p.bad.fade(0.14));
        ui.outline(r, 6.0, 1.0, p.bad.fade(0.55));
        ui.para(r.x + 12.0, r.y + 8.0, w - 60.0, &msg, ui::body(), p.text);
        let close = Rect::new(r.right() - 34.0, r.y + (r.h - 26.0) / 2.0, 26.0, 26.0);
        if ui.icon_button(
            id("err.close"),
            close,
            '\u{E711}',
            true,
            false,
            t("dialog.close"),
        ) {
            self.error = None;
        }
        Rect::new(body.x, r.bottom(), body.w, body.bottom() - r.bottom())
    }

    fn dialogs(&mut self, ui: &mut Ui) {
        let Some(d) = self.dialog.as_ref() else {
            return;
        };
        if matches!(d, Dialog::Prompt { .. }) {
            self.prompt_dialog(ui);
            return;
        }
        let (title, message, confirm) = match d {
            Dialog::Alert { title, message } => (title.clone(), message.clone(), None),
            Dialog::Prompt { .. } => return,
            Dialog::Confirm {
                title,
                message,
                danger,
                then,
            } => (
                title.clone(),
                message.clone(),
                Some((*danger, then.clone())),
            ),
        };
        let mut close = false;
        let mut run: Option<Then> = None;
        ui.in_modal(|ui| {
            let p = ui.pal;
            let w = 420.0f32.min(ui.view.w - 40.0);
            let mh = ui.para_height(w - 40.0, &message, ui::body());
            let h = 20.0 + 24.0 + 10.0 + mh + 24.0 + 32.0 + 20.0;
            let r = Rect::new(ui.view.cx() - w / 2.0, ui.view.cy() - h / 2.0, w, h);
            ui.fill(r.offset(0.0, 6.0).grow(2.0), 12.0, p.shadow.fade(0.5));
            ui.fill(r, 9.0, p.panel.with_alpha(0xFF));
            ui.outline(r, 9.0, 1.0, p.line);
            ui.text(
                Rect::new(r.x + 20.0, r.y + 20.0, w - 40.0, 24.0),
                &title,
                TextStyle::new(Font::Semibold, 16.0).trimmed(),
                p.text,
            );
            ui.para(
                r.x + 20.0,
                r.y + 54.0,
                w - 40.0,
                &message,
                ui::body(),
                p.muted,
            );
            let by = r.bottom() - 20.0 - 32.0;
            let mut bx = r.right() - 20.0;
            match &confirm {
                Some((danger, then)) => {
                    let ok_l = t("dialog.ok");
                    let ow = ui.button_w(ok_l, true).max(84.0);
                    let okr = Rect::new(bx - ow, by, ow, 32.0);
                    let kind = if *danger {
                        Btn::DangerFill
                    } else {
                        Btn::Primary
                    };
                    if ui.button(id("dlg.ok"), okr, ok_l, kind, true) || ui.inp.take_key(0x0D) {
                        run = Some(then.clone());
                        close = true;
                    }
                    bx = okr.x - 8.0;
                    let cl = t("dialog.cancel");
                    let cw = ui.button_w(cl, false).max(84.0);
                    if ui.button(
                        id("dlg.cancel"),
                        Rect::new(bx - cw, by, cw, 32.0),
                        cl,
                        Btn::Normal,
                        true,
                    ) {
                        close = true;
                    }
                }
                None => {
                    let cl = t("dialog.close");
                    let cw = ui.button_w(cl, true).max(84.0);
                    if ui.button(
                        id("dlg.close"),
                        Rect::new(bx - cw, by, cw, 32.0),
                        cl,
                        Btn::Primary,
                        true,
                    ) || ui.inp.take_key(0x0D)
                    {
                        close = true;
                    }
                }
            }
            if ui.inp.take_key(0x1B) {
                close = true;
            }
        });
        if close {
            self.dialog = None;
            ui.repaint = true;
        }
        match run {
            Some(Then::Open(n, activate)) => {
                // edits are discarded: forget the dirty draft first
                self.draft = self.saved.clone();
                self.open_now(&n, activate);
            }
            Some(Then::DeleteMacro(i)) => pages::macros::delete(self, i),
            Some(Then::DeleteProfile(n)) => {
                self.backend
                    .send(Tag::Deleted(n.clone()), Request::DeleteProfile { name: n });
            }
            None => {}
        }
    }

    fn prompt_dialog(&mut self, ui: &mut Ui) {
        let taken = self.profiles.clone();
        let Some(Dialog::Prompt {
            title,
            message,
            value,
            except,
            then,
            focused,
        }) = self.dialog.as_mut()
        else {
            return;
        };
        let fid = id("dlg.field");
        if !*focused {
            ui.focus(fid, value.encode_utf16().count());
            *focused = true;
        }
        let mut close = false;
        let mut done: Option<String> = None;
        ui.in_modal(|ui| {
            let p = ui.pal;
            let w = 440.0f32.min(ui.view.w - 40.0);
            let mh = if message.is_empty() {
                -10.0
            } else {
                ui.para_height(w - 40.0, message, ui::body())
            };
            let h = 20.0 + 24.0 + 10.0 + mh + 10.0 + 32.0 + 6.0 + 18.0 + 14.0 + 32.0 + 20.0;
            let r = Rect::new(ui.view.cx() - w / 2.0, ui.view.cy() - h / 2.0, w, h);
            ui.fill(r.offset(0.0, 6.0).grow(2.0), 12.0, p.shadow.fade(0.5));
            ui.fill(r, 9.0, p.panel.with_alpha(0xFF));
            ui.outline(r, 9.0, 1.0, p.line);
            ui.text(
                Rect::new(r.x + 20.0, r.y + 20.0, w - 40.0, 24.0),
                title,
                TextStyle::new(Font::Semibold, 16.0).trimmed(),
                p.text,
            );
            let mut y = r.y + 54.0;
            if !message.is_empty() {
                y += ui.para(r.x + 20.0, y, w - 40.0, message, ui::body(), p.muted) + 10.0;
            }
            let fr = ui.text_field(
                fid,
                Rect::new(r.x + 20.0, y, w - 40.0, 32.0),
                value,
                "",
                true,
            );
            y += 32.0 + 6.0;
            let v = value.trim().to_owned();
            let problem = if then.is_macro() {
                v.is_empty().then(|| t("macros.nameEmpty").to_owned())
            } else {
                name_problem(&v, except.as_deref(), &taken)
            };
            if let Some(pr) = &problem {
                ui.text(
                    Rect::new(r.x + 20.0, y, w - 40.0, 18.0),
                    pr,
                    TextStyle::new(Font::Text, 12.5).trimmed(),
                    p.bad,
                );
            }
            let by = r.bottom() - 20.0 - 32.0;
            let ok_l = t("dialog.ok");
            let ow = ui.button_w(ok_l, true).max(84.0);
            let okr = Rect::new(r.right() - 20.0 - ow, by, ow, 32.0);
            if (ui.button(id("dlg.ok"), okr, ok_l, Btn::Primary, problem.is_none()) || fr.submitted)
                && problem.is_none()
            {
                done = Some(v);
            }
            let cl = t("dialog.cancel");
            let cw = ui.button_w(cl, false).max(84.0);
            if ui.button(
                id("dlg.cancel"),
                Rect::new(okr.x - 8.0 - cw, by, cw, 32.0),
                cl,
                Btn::Normal,
                true,
            ) || fr.cancelled
                || ui.inp.take_key(0x1B)
            {
                close = true;
            }
        });
        let then = then.clone();
        if close || done.is_some() {
            self.dialog = None;
            ui.close_focus();
            ui.repaint = true;
        }
        if let Some(n) = done {
            self.prompt_done(then, n);
        }
    }
}

/// Reads and checks a profile file the user picked (nothing is stored).
fn read_profile(path: &std::path::Path) -> Result<Profile, String> {
    const MAX_FILE: u64 = 1 << 20;
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let size = std::fs::metadata(path).map_err(|e| at(&e))?.len();
    if size > MAX_FILE {
        return Err(at(&"file too large for a profile"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| at(&e))?;
    let p = Profile::from_toml(&text).map_err(|e| at(&e))?;
    let layout = foxtrot_core::layout::Layout::foxtrot().map_err(|e| e.to_string())?;
    p.writes(&layout).map_err(|e| at(&e))?;
    Ok(p)
}
