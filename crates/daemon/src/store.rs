//! Data directory (`foxtrot_core::paths`): profiles (`profiles/<name>.toml`),
//! `config.toml`, the settings changed from the GUI (`settings.toml`) and the
//! record of the last onboard writes (`applied.json`). The GUI keeps its
//! WebView data in `webview` beside them.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use foxtrot_core::ipc::Settings;
use foxtrot_core::paths;
use foxtrot_core::profile::Profile;
use serde::{Deserialize, Serialize};

pub const DEFAULT_PROFILE: &str = "default";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Profile used when no profile claims the foreground application.
    #[serde(default = "default_profile_name")]
    pub default_profile: String,
    /// Foreground polling interval in milliseconds.
    #[serde(default = "default_poll_ms")]
    pub poll_ms: u64,
}

fn default_profile_name() -> String {
    DEFAULT_PROFILE.into()
}
fn default_poll_ms() -> u64 {
    500
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_profile: default_profile_name(),
            poll_ms: default_poll_ms(),
        }
    }
}

/// Where the daemon keeps its files (`foxtrot_core::paths`). Data of older
/// layouts (`%AppData%\Foxtrot` up to 1.2, or a portable folder's old
/// arrangement) is moved in once.
pub fn resolve_root(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p);
    }
    let exe_dir = paths::exe_dir();
    let root = paths::data_root(exe_dir.as_deref())
        .context("cannot determine the user's data directory")?;
    let mut problems = paths::migrate(&root, &root);
    if paths::portable_root(exe_dir.as_deref()).is_none()
        && let Some(legacy) = paths::legacy_root()
    {
        problems.extend(paths::migrate(&legacy, &root));
    }
    for p in problems {
        tracing::warn!("data folder migration: {p}");
    }
    Ok(root)
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn open(root: PathBuf) -> Result<Self> {
        for dir in [paths::config_dir(&root), paths::profiles_dir(&root)] {
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn applied_path(&self) -> PathBuf {
        paths::config_dir(&self.root).join("applied.json")
    }

    fn profile_path(&self, name: &str) -> Result<PathBuf> {
        validate_name(name)?;
        Ok(paths::profiles_dir(&self.root).join(format!("{name}.toml")))
    }

    pub fn config(&self) -> Result<Config> {
        let path = paths::config_dir(&self.root).join("config.toml");
        match fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// GUI-changed settings; defaults when the file is missing.
    /// `start_at_login` is not trusted from here: the caller reads the
    /// system's autostart entry.
    pub fn settings(&self) -> Result<Settings> {
        let path = paths::config_dir(&self.root).join("settings.toml");
        match fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings {
                language: crate::lang::os_language().into(),
                ..Settings::default()
            }),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let path = paths::config_dir(&self.root).join("settings.toml");
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, toml::to_string(settings)?)?;
        fs::rename(&tmp, &path).with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }

    /// Create `default.toml` with the keyboard's original look if missing.
    pub fn ensure_default(&self, name: &str) -> Result<()> {
        if !self.profile_path(name)?.exists() {
            self.save(name, &Profile::factory())?;
        }
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(paths::profiles_dir(&self.root))? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "toml")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && validate_name(stem).is_ok()
            {
                names.push(stem.to_owned());
            }
        }
        names.sort_unstable_by_key(|n| n.to_lowercase());
        Ok(names)
    }

    pub fn load(&self, name: &str) -> Result<Profile> {
        let path = self.profile_path(name)?;
        let s = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Profile::from_toml(&s)?)
    }

    /// Atomic replace: write a temporary file, then rename over the target.
    pub fn save(&self, name: &str, profile: &Profile) -> Result<()> {
        let path = self.profile_path(name)?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, profile.to_toml()?)?;
        fs::rename(&tmp, &path).with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        let path = self.profile_path(name)?;
        fs::remove_file(&path).with_context(|| format!("deleting {}", path.display()))
    }

    /// First profile (by name) whose `apps` contains `exe`. Unreadable
    /// profiles are skipped with a warning rather than stopping the switch.
    pub fn find_for_app(&self, exe: &str) -> Option<String> {
        let names = self.list().ok()?;
        names.into_iter().find(|n| match self.load(n) {
            Ok(p) => p.matches_app(exe),
            Err(e) => {
                tracing::warn!(profile = %n, "skipping unreadable profile: {e:#}");
                false
            }
        })
    }
}

/// Profile names become file names: 1–64 of `A-Z a-z 0-9 space - _`, not
/// starting with a space. This rules out path traversal and reserved
/// characters on both platforms.
pub fn validate_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    // Windows reserved device names.
    let upper = name.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit());
    if !ok || reserved {
        bail!("invalid profile name {name:?}: use 1-64 letters, digits, spaces, - or _");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("foxtrotd-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::open(dir).unwrap()
    }

    #[test]
    fn names_are_validated() {
        for good in ["default", "Game 1", "work_late-2"] {
            assert!(validate_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "../x",
            "a/b",
            "a\\b",
            " x",
            "x ",
            "con",
            "COM1",
            "x.toml",
            &"a".repeat(65),
        ] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn save_list_load_delete_and_app_lookup() {
        let s = temp_store("crud");
        s.ensure_default(DEFAULT_PROFILE).unwrap();
        let mut game = Profile::factory();
        game.apps = vec!["Game.exe".into()];
        s.save("Gaming", &game).unwrap();
        fs::write(s.root().join("profiles").join("broken.toml"), "nonsense").unwrap();
        assert_eq!(s.list().unwrap(), ["broken", "default", "Gaming"]);
        assert_eq!(s.load("Gaming").unwrap(), game);
        assert_eq!(s.find_for_app("game.EXE").as_deref(), Some("Gaming"));
        assert_eq!(s.find_for_app("other.exe"), None);
        s.delete("Gaming").unwrap();
        assert!(s.load("Gaming").is_err());
        assert!(s.load("../config").is_err());
        let _ = fs::remove_dir_all(s.root());
    }

    #[test]
    fn settings_round_trip() {
        let s = temp_store("settings");
        let first = s.settings().unwrap();
        assert_eq!(first.language, crate::lang::os_language());
        assert_eq!(first.lights_off, Settings::default().lights_off);
        let mut settings = Settings::default();
        settings.lights_off.idle_minutes = 20;
        settings.tray_icon = false;
        settings.language = "cs".into();
        s.save_settings(&settings).unwrap();
        assert_eq!(s.settings().unwrap(), settings);
        let _ = fs::remove_dir_all(s.root());
    }

    #[test]
    fn old_music_setting_is_accepted_and_dropped() {
        let s = temp_store("music");
        fs::write(
            s.root().join("config").join("settings.toml"),
            "language = \"cs\"
music = true
",
        )
        .unwrap();
        let settings = s.settings().unwrap();
        assert_eq!(settings.language, "cs");
        s.save_settings(&settings).unwrap();
        let text = fs::read_to_string(s.root().join("config").join("settings.toml")).unwrap();
        assert!(!text.contains("music"), "{text}");
        let _ = fs::remove_dir_all(s.root());
    }

    #[test]
    fn missing_config_uses_defaults() {
        let s = temp_store("cfg");
        assert_eq!(s.config().unwrap().default_profile, DEFAULT_PROFILE);
        fs::write(
            s.root().join("config").join("config.toml"),
            "poll_ms = 250\n",
        )
        .unwrap();
        assert_eq!(s.config().unwrap().poll_ms, 250);
        let _ = fs::remove_dir_all(s.root());
    }
}
