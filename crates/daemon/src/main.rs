//! `foxtrotd` — owns the FOXTROT keyboard, applies profiles, switches them
//! with the foreground application, turns the backlight off by rule, shows
//! the tray icon and serves clients over a local socket (ADR-0007).

// No console window when started at login or by the GUI. Debug builds keep
// the console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod control;
mod foreground;
#[cfg(target_os = "linux")]
mod idle;
mod lang;
mod lights;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod portal;
mod shell;
mod store;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod wm;
mod worker;

use std::io::BufReader;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Parser;
use foxtrot_core::Foxtrot;
use foxtrot_core::device::Timing;
use foxtrot_core::io::HidIo;
use foxtrot_core::ipc::{self, Client, Request, Status};
use interprocess::local_socket::{ListenerOptions, prelude::*};

use crate::control::Control;
use crate::store::Store;
use crate::worker::{Opener, Worker};

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Data directory (default: `data` next to the executable if present,
    /// else the user config directory).
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Log filter. Only problems are logged by default; `info` or `debug`
    /// tell what the service does (to look for a fault).
    #[arg(long, default_value = "warn")]
    log: String,
    /// Turn the start at login on or off for this user, then exit. The
    /// installer uses it, so the entry is written by the installed program
    /// itself (as the app's own setting does), not by the setup process.
    #[arg(long, value_parser = ["on", "off"])]
    autostart: Option<String>,
}

/// The log goes to stderr (on Linux the system journal keeps it) without the
/// user's name: the home folder is written as `~`.
struct LogOut;

impl std::io::Write for LogOut {
    // one call per message (`tracing_subscriber` formats it first)
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let line = String::from_utf8_lossy(buf);
        let home = std::env::home_dir().unwrap_or_default();
        std::io::stderr().write_all(without_home(&line, &home.to_string_lossy()).as_bytes())?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stderr().flush()
    }
}

fn without_home(line: &str, home: &str) -> String {
    // "/" or nothing is no home folder
    if home.len() < 2 {
        return line.to_owned();
    }
    line.replace(home, "~")
        // paths printed with {:?} on Windows
        .replace(&home.replace('\\', "\\\\"), "~")
}

fn main() {
    let args = Args::parse();
    if let Some(v) = &args.autostart {
        let code = match autostart::set(v == "on") {
            Ok(()) => 0,
            Err(_) => 1,
        };
        std::process::exit(code);
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(&args.log))
        .with_writer(|| LogOut)
        .init();
    if let Err(e) = run(args) {
        tracing::error!("{e:#}");
        std::process::exit(1);
    }
}

/// One daemon per user session: a named mutex held for the life of the
/// process. The socket check alone let two daemons started at the same moment
/// (several GUI requests at start-up, or login + GUI) both run.
#[cfg(windows)]
fn single_instance() -> Result<()> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "Local\\RaptureFoxtrotDaemon"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `name` is a NUL-terminated local alive for the call. The handle
    // is never closed on purpose: the mutex lives as long as this process.
    let (handle, err) = unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        (h, GetLastError())
    };
    if handle.is_null() {
        tracing::warn!("cannot create the single-instance mutex (error {err})");
    } else if err == ERROR_ALREADY_EXISTS {
        bail!("another foxtrotd is already running");
    }
    Ok(())
}

/// One daemon per user session: a lock on a file, freed by the kernel with the
/// process (however it ends).
#[cfg(not(windows))]
fn single_instance() -> Result<()> {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return Ok(()); // the socket check stays
    };
    let file = std::fs::File::create(PathBuf::from(dir).join("foxtrot-v1.lock"))?;
    match file.try_lock() {
        Ok(()) => {
            // open for the life of the process on purpose
            std::mem::forget(file);
            Ok(())
        }
        Err(std::fs::TryLockError::WouldBlock) => bail!("another foxtrotd is already running"),
        Err(std::fs::TryLockError::Error(e)) => {
            tracing::warn!("cannot lock the single-instance file: {e}");
            Ok(())
        }
    }
}

fn run(args: Args) -> Result<()> {
    single_instance()?;
    if Client::connect().is_ok() {
        bail!("another foxtrotd is already running");
    }
    autostart::take_over();
    let store = Store::open(store::resolve_root(args.data_dir)?)?;
    let config = store.config()?;
    store.ensure_default(&config.default_profile)?;
    tracing::info!(data = %store.root().display(), "starting");

    let status = Arc::new(Mutex::new(Status {
        version: env!("CARGO_PKG_VERSION").into(),
        connected: false,
        active_profile: None,
        pinned: false,
        foreground_app: None,
        last_error: None,
        dark: false,
        accent: None,
    }));

    let (jobs_tx, jobs_rx) = mpsc::channel();
    let opener: Opener<HidIo> = Box::new(|| {
        let api = hidapi::HidApi::new()?;
        let (io, info) = HidIo::open_first(&api)?;
        tracing::info!(path = %info.path, firmware = info.firmware, "opened keyboard");
        Ok(Foxtrot::new(io, Timing::VENDOR))
    });
    let worker = Worker::new(opener, Some(store.applied_path()), Arc::clone(&status));
    let worker = std::thread::Builder::new()
        .name("keyboard".into())
        .spawn(move || worker.run(jobs_rx))?;

    let control = Arc::new(Control::new(
        store,
        config.default_profile.clone(),
        Arc::clone(&status),
        jobs_tx,
    )?);

    // Initial profile (chosen last, or by the foreground app when switching by app is on).
    control.start(foreground::foreground_exe());
    let watcher = Arc::clone(&control);
    let poll = Duration::from_millis(config.poll_ms.clamp(100, 10_000));
    std::thread::Builder::new()
        .name("foreground".into())
        .spawn(move || {
            loop {
                std::thread::sleep(poll);
                watcher.on_foreground(foreground::foreground_exe());
            }
        })?;

    // Tray icon and display/lock notifications (ADR-0010/0011), plus a
    // once-a-second lights-off check that also catches the first input
    // after idle.
    shell::start(Arc::clone(&control));
    let lights_check = Arc::clone(&control);
    std::thread::Builder::new()
        .name("lights".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                lights_check.check_lights();
                #[cfg(target_os = "linux")]
                tray::check(&lights_check);
            }
        })?;

    let name = ipc::socket_name()?;
    #[cfg(unix)]
    if let Ok(path) = std::env::var("XDG_RUNTIME_DIR") {
        // Stale socket file from a crashed daemon (we checked above that no
        // daemon answers on it).
        let _ = std::fs::remove_file(PathBuf::from(path).join("foxtrot-v1.sock"));
    }
    let listener = ListenerOptions::new()
        .name(name)
        .create_sync()
        .context("cannot create the client socket")?;
    let server = Arc::clone(&control);
    std::thread::Builder::new()
        .name("ipc".into())
        .spawn(move || {
            for conn in listener.incoming() {
                match conn {
                    Ok(stream) => {
                        let c = Arc::clone(&server);
                        let spawned = std::thread::Builder::new()
                            .name("client".into())
                            .spawn(move || serve(&c, stream));
                        if let Err(e) = spawned {
                            tracing::warn!("cannot spawn client thread: {e}");
                        }
                    }
                    Err(e) => tracing::warn!("incoming connection failed: {e}"),
                }
            }
        })?;

    // The worker ends on `Shutdown`; the process exits with it.
    let joined = worker.join();
    shell::remove_tray();
    if joined.is_err() {
        bail!("keyboard worker panicked");
    }
    tracing::info!("stopped");
    Ok(())
}

fn serve(control: &Control, stream: interprocess::local_socket::Stream) {
    let mut conn = BufReader::new(stream);
    loop {
        let line = match ipc::read_line(&mut conn) {
            Ok(Some(l)) => l,
            Ok(None) => return,
            Err(e) => {
                tracing::debug!("client read: {e}");
                return;
            }
        };
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(req) => {
                tracing::debug!(?req, "request");
                control.handle(req)
            }
            Err(e) => foxtrot_core::ipc::Response::Error {
                message: format!("bad request: {e}"),
            },
        };
        if let Err(e) = ipc::write_json(conn.get_mut(), &response) {
            tracing::debug!("client write: {e}");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::without_home;

    #[test]
    fn the_log_does_not_name_the_user() {
        assert_eq!(
            without_home("data=/home/x/.local", "/home/x"),
            "data=~/.local"
        );
        assert_eq!(without_home(r"C:\Users\x\a", r"C:\Users\x"), r"~\a");
        assert_eq!(without_home(r"C:\\Users\\x\\a", r"C:\Users\x"), r"~\\a");
        assert_eq!(without_home("/a/b", "/"), "/a/b");
        assert_eq!(without_home("/a/b", ""), "/a/b");
    }
}
