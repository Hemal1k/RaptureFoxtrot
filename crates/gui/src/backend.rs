//! Talks to foxtrotd on its own thread, so the window never waits for the
//! pipe. Requests are queued; each reply is posted back and the window is
//! woken with `WM_BACKEND`. The daemon is started once if nothing answers.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use foxtrot_core::ipc::{Client, Request, Response};

/// What a reply is for (the app decides what to do with it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tag {
    Status,
    Profiles,
    /// A profile's apps (profile list refresh).
    Apps(String),
    Open(String),
    Settings,
    SetSettings,
    Save(String),
    Activate(String),
    Preview,
    Restore,
    ReadColours,
    Resend,
    /// New profile stored under this name (then opened).
    Created(String),
    /// Copy stored under the new name (old, new); the old one goes next.
    Renamed(String, String),
    Deleted(String),
    /// Running programs.
    Running,
    /// Switching by app turned on or off.
    Auto,
    /// Status after `Auto`.
    AutoStatus,
    /// App list of a profile stored.
    AppsSaved(String),
    Other(&'static str),
}

pub struct Reply {
    pub tag: Tag,
    pub result: Result<Response, String>,
}

#[cfg(windows)]
pub const WM_BACKEND: u32 = 0x8000 + 1; // WM_APP + 1

pub struct Backend {
    tx: Sender<(Tag, Request)>,
    pub rx: Receiver<Reply>,
}

impl Backend {
    /// `wake` is called (from the backend thread) after every reply.
    pub fn start(wake: impl Fn() + Send + 'static) -> Backend {
        let (tx, jobs) = channel::<(Tag, Request)>();
        let (out, rx) = channel();
        std::thread::Builder::new()
            .name("backend".into())
            .spawn(move || {
                let mut client: Option<Client> = None;
                for (tag, req) in jobs {
                    let result = call(&mut client, &req);
                    if out.send(Reply { tag, result }).is_err() {
                        break;
                    }
                    wake();
                }
            })
            .ok();
        Backend { tx, rx }
    }

    pub fn send(&self, tag: Tag, req: Request) {
        let _ = self.tx.send((tag, req));
    }

    /// One request, waited for (used on close only).
    pub fn call_now(req: &Request) -> Result<Response, String> {
        let mut c = Client::connect().map_err(|e| e.to_string())?;
        c.call(req).map_err(|e| e.to_string())
    }
}

/// Error replies become `Err`, so callers handle one error path.
fn call(client: &mut Option<Client>, req: &Request) -> Result<Response, String> {
    // a broken connection (daemon restarted) is retried once
    for attempt in 0..2 {
        if client.is_none() {
            *client = Some(match Client::connect() {
                Ok(c) => c,
                Err(_) => connect_after_spawn()?,
            });
        }
        let Some(c) = client.as_mut() else { continue };
        match c.call(req) {
            Ok(Response::Error { message }) => return Err(message),
            Ok(r) => return Ok(r),
            Err(e) => {
                *client = None;
                if attempt == 1 {
                    return Err(e.to_string());
                }
            }
        }
    }
    Err("foxtrotd does not answer".into())
}

fn daemon_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate the app: {e}"))?;
    let path = exe
        .parent()
        .map(|d| d.join(format!("foxtrotd{}", std::env::consts::EXE_SUFFIX)))
        .ok_or("cannot locate the app directory")?;
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("{} not found", path.display()))
    }
}

/// Only the backend thread starts the daemon, so it is started once; the
/// daemon itself also refuses a second copy (named mutex).
fn connect_after_spawn() -> Result<Client, String> {
    let mut cmd = Command::new(daemon_path()?);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // its own process group: Ctrl+C in a terminal ends the window only
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    // not waited for: the daemon outlives the window by design
    cmd.spawn()
        .map_err(|e| format!("cannot start foxtrotd: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match Client::connect() {
            Ok(c) => return Ok(c),
            Err(e) if Instant::now() >= deadline => {
                return Err(format!("foxtrotd started but does not answer: {e}"));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}
