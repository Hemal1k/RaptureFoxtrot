//! The one folder that holds everything the app stores, each kind in its own
//! subfolder:
//!
//! ```text
//! <root>\config\     settings.toml, config.toml, applied.json
//! <root>\profiles\   <name>.toml
//! ```
//!
//! Versions 1.x also kept `<root>\webview\` (the WebView2 data of the old
//! window); 2.0 has no WebView, so that folder is removed on start.
//!
//! * Portable mode: a `data` folder next to the executables wins.
//! * Otherwise `%LocalAppData%\Rapture Foxtrot` (Linux: `$XDG_DATA_HOME/Rapture Foxtrot`),
//!   the same folder a per-user installation puts the program in.

use std::fs;
use std::path::{Path, PathBuf};

/// Folder name under the user's local data directory.
const APP_DIR: &str = "Rapture Foxtrot";
/// Folder name of versions up to 1.2, under the roaming config directory.
const LEGACY_DIR: &str = "Foxtrot";
/// Daemon files kept in `config\`.
const CONFIG_FILES: [&str; 3] = ["settings.toml", "config.toml", "applied.json"];

/// `data` next to the executables, if it exists (portable mode).
pub fn portable_root(exe_dir: Option<&Path>) -> Option<PathBuf> {
    exe_dir.map(|d| d.join("data")).filter(|d| d.is_dir())
}

/// The data folder for executables living in `exe_dir`.
pub fn data_root(exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(portable) = portable_root(exe_dir) {
        return Some(portable);
    }
    let base = directories::BaseDirs::new()?;
    Some(base.data_local_dir().join(APP_DIR))
}

/// Where versions up to 1.2 kept their data (`%AppData%\Foxtrot`).
pub fn legacy_root() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.config_dir().join(LEGACY_DIR))
}

pub fn config_dir(root: &Path) -> PathBuf {
    root.join("config")
}

pub fn profiles_dir(root: &Path) -> PathBuf {
    root.join("profiles")
}

/// UI language of a Unix desktop ("cs" or "en") from the locale variables, in
/// the order gettext uses.
#[cfg(unix)]
pub fn unix_language() -> &'static str {
    let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let l = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(set)
        .unwrap_or_default();
    if l.starts_with("cs") || l.starts_with("sk") {
        "cs"
    } else {
        "en"
    }
}

/// WebView2 data of the 1.x window (removed since 2.0).
const OLD_WEBVIEW: &str = "webview";

/// Folder of the running executable.
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
}

/// Move the data of an older layout in `old` into the layout of `root`
/// (`old` may be `root` itself). Two older layouts exist: before 1.2 all in
/// `<old>\config\` (profiles included), in 1.2 all directly in `<old>`.
/// Only what is not in the new place yet is moved; a clash is reported and
/// the old file stays. Errors are reported, never fatal. When `old` is
/// another folder, the emptied folders are removed. The WebView data of
/// 1.x goes in both places.
pub fn migrate(old: &Path, root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let _ = fs::remove_dir_all(root.join(OLD_WEBVIEW)); // 1.x only, a cache
    if !old.is_dir() {
        return problems;
    }
    let config = config_dir(root);
    let profiles = profiles_dir(root);
    for base in [old.join("config"), old.to_path_buf()] {
        let old_profiles = base.join("profiles");
        if old_profiles != profiles
            && let Ok(entries) = fs::read_dir(&old_profiles)
        {
            for entry in entries.flatten() {
                move_one(
                    &entry.path(),
                    &profiles.join(entry.file_name()),
                    &mut problems,
                );
            }
            let _ = fs::remove_dir(&old_profiles); // only when empty
        }
        for name in CONFIG_FILES {
            let (from, to) = (base.join(name), config.join(name));
            if from != to && from.is_file() {
                move_one(&from, &to, &mut problems);
            }
        }
    }
    if old != root {
        let _ = fs::remove_dir_all(old.join(OLD_WEBVIEW));
        let _ = fs::remove_dir(old.join("config"));
        let _ = fs::remove_dir(old);
    }
    problems
}

fn move_one(from: &Path, to: &Path, problems: &mut Vec<String>) {
    if to.exists() {
        problems.push(format!("{} kept: {} exists", from.display(), to.display()));
        return;
    }
    if let Some(parent) = to.parent()
        && let Err(e) = fs::create_dir_all(parent)
    {
        problems.push(format!("cannot create {}: {e}", parent.display()));
        return;
    }
    // rename fails across drives (a portable folder): copy, then delete
    let moved = fs::rename(from, to).or_else(|_| {
        fs::copy(from, to)?;
        fs::remove_file(from)
    });
    if let Err(e) = moved {
        problems.push(format!("cannot move {}: {e}", from.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("foxtrot-paths-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn layout_of_1_2_moves_into_subfolders_without_overwriting() {
        let old = temp("old12");
        let root = temp("new12");
        fs::create_dir_all(old.join("profiles")).unwrap();
        fs::create_dir_all(old.join("webview")).unwrap();
        fs::write(old.join("profiles").join("a.toml"), "x").unwrap();
        fs::write(old.join("settings.toml"), "old").unwrap();
        fs::write(old.join("applied.json"), "{}").unwrap();
        fs::create_dir_all(config_dir(&root)).unwrap();
        fs::write(config_dir(&root).join("settings.toml"), "new").unwrap();

        let problems = migrate(&old, &root);
        assert!(profiles_dir(&root).join("a.toml").is_file());
        assert!(config_dir(&root).join("applied.json").is_file());
        assert_eq!(
            fs::read_to_string(config_dir(&root).join("settings.toml")).unwrap(),
            "new"
        );
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(old.join("settings.toml").is_file(), "the clash stays");
        assert!(!old.join("webview").exists());
        let _ = fs::remove_dir_all(&old);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn layout_before_1_2_moves_and_old_folder_goes() {
        let old = temp("old11");
        let root = temp("new11");
        fs::create_dir_all(old.join("config").join("profiles")).unwrap();
        fs::write(old.join("config").join("profiles").join("b.toml"), "x").unwrap();
        fs::write(old.join("config").join("settings.toml"), "s").unwrap();

        assert!(migrate(&old, &root).is_empty());
        assert!(profiles_dir(&root).join("b.toml").is_file());
        assert!(config_dir(&root).join("settings.toml").is_file());
        assert!(!old.exists(), "the emptied old folder is removed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn portable_folder_is_rearranged_in_place() {
        let root = temp("portable");
        fs::create_dir_all(profiles_dir(&root)).unwrap();
        fs::create_dir_all(root.join(OLD_WEBVIEW)).unwrap();
        fs::write(profiles_dir(&root).join("c.toml"), "x").unwrap();
        fs::write(root.join("settings.toml"), "s").unwrap();

        assert!(migrate(&root, &root).is_empty());
        assert!(profiles_dir(&root).join("c.toml").is_file());
        assert!(config_dir(&root).join("settings.toml").is_file());
        assert!(!root.join(OLD_WEBVIEW).exists(), "1.x WebView data goes");
        let _ = fs::remove_dir_all(&root);
    }
}
