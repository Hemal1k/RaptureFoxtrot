//! The only thread that talks to the keyboard (ADR-0007).
//!
//! * Onboard writes are coalesced: a debounced job waits [`DEBOUNCE`] for
//!   newer jobs and only the latest is written (ADR-0005).
//! * Writes equal to what was applied last — also across restarts, via
//!   `applied.json` — are skipped, so switching back and forth between the
//!   same profiles or restarting the daemon does not rewrite flash.
//! * HID errors drop the handle; the job stays pending and is retried after
//!   the keyboard is found again.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use foxtrot_core::io::FeatureIo;
use foxtrot_core::ipc::Status;
use foxtrot_core::profile::{self, Write};
use foxtrot_core::{Foxtrot, Rgb};

pub const DEBOUNCE: Duration = Duration::from_millis(300);
const RETRY: Duration = Duration::from_secs(2);
const IDLE_CHECK: Duration = Duration::from_secs(5);

pub type ColoursReply = Sender<Result<Vec<(u8, Rgb)>, String>>;

pub enum Job {
    Apply {
        writes: Vec<Write>,
        debounce: bool,
    },
    ReadColours(ColoursReply),
    /// Blink all these keys in one colour.
    Flash {
        keys: Vec<u8>,
        colour: Rgb,
    },
    /// Forget what lighting was applied, so the next apply rewrites it.
    ForgetLighting,
    Stop,
}

pub type Opener<IO> = Box<dyn FnMut() -> foxtrot_core::Result<Foxtrot<IO>> + Send>;

pub struct Worker<IO: FeatureIo> {
    open: Opener<IO>,
    dev: Option<Foxtrot<IO>>,
    applied: Vec<Write>,
    applied_path: Option<PathBuf>,
    pending: Option<Vec<Write>>,
    due: Option<Instant>,
    status: Arc<Mutex<Status>>,
}

impl<IO: FeatureIo> Worker<IO> {
    pub fn new(
        open: Opener<IO>,
        applied_path: Option<PathBuf>,
        status: Arc<Mutex<Status>>,
    ) -> Self {
        let applied = applied_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            open,
            dev: None,
            applied,
            applied_path,
            pending: None,
            due: None,
            status,
        }
    }

    pub fn run(mut self, jobs: Receiver<Job>) {
        self.ensure_device();
        loop {
            let wait = match self.due {
                Some(due) => due.saturating_duration_since(Instant::now()),
                None => IDLE_CHECK,
            };
            match jobs.recv_timeout(wait) {
                Ok(Job::Apply { writes, debounce }) => {
                    self.pending = Some(writes);
                    let delay = if debounce { DEBOUNCE } else { Duration::ZERO };
                    self.due = Some(Instant::now() + delay);
                }
                Ok(Job::ReadColours(reply)) => {
                    let r = self.read_colours();
                    let _ = reply.send(r);
                }
                Ok(Job::Flash { keys, colour }) => self.flash(&keys, colour),
                Ok(Job::ForgetLighting) => profile::forget_lighting(&mut self.applied),
                Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    if self.pending.is_some() {
                        self.flush();
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.due.is_some_and(|d| Instant::now() >= d) {
                self.flush();
            } else if self.due.is_none() {
                self.ensure_device();
            }
        }
    }

    fn set_status(&self, f: impl FnOnce(&mut Status)) {
        if let Ok(mut s) = self.status.lock() {
            f(&mut s);
        }
    }

    fn ensure_device(&mut self) -> bool {
        if self.dev.is_some() {
            return true;
        }
        let opened = (self.open)().and_then(|mut d| d.resync().map(|()| d));
        match opened {
            Ok(d) => {
                tracing::info!("keyboard connected");
                self.dev = Some(d);
                self.set_status(|s| {
                    s.connected = true;
                    s.last_error = None;
                });
                true
            }
            Err(e) => {
                tracing::debug!("keyboard not available: {e}");
                // found but not opened (no permission): the window tells it
                let why = match e {
                    foxtrot_core::Error::NotFound => None,
                    e => Some(e.to_string()),
                };
                self.set_status(|s| {
                    s.connected = false;
                    if why.is_some() {
                        s.last_error = why;
                    }
                });
                false
            }
        }
    }

    fn lost(&mut self, e: &foxtrot_core::Error) {
        tracing::warn!("keyboard error: {e}");
        self.dev = None;
        let msg = e.to_string();
        self.set_status(|s| {
            s.connected = false;
            s.last_error = Some(msg);
        });
    }

    /// Write the pending state, skipping writes already on the keyboard.
    fn flush(&mut self) {
        let Some(target) = self.pending.take() else {
            self.due = None;
            return;
        };
        if !self.ensure_device() {
            self.pending = Some(target);
            self.due = Some(Instant::now() + RETRY);
            return;
        }
        let mut state = self.applied.clone();
        let mut written = 0usize;
        for (i, w) in target.iter().enumerate() {
            if !profile::needed(&self.applied, &target, i) {
                continue;
            }
            let Some(dev) = self.dev.as_mut() else { break };
            match dev.apply(w) {
                Ok(()) => {
                    written += 1;
                    profile::record(&mut state, w);
                }
                Err(e) => {
                    self.lost(&e);
                    // The failed area keeps its old record (which differs
                    // from the target), so the retry rewrites it; a failed
                    // lighting write leaves the lighting state unknown.
                    if w.is_lighting() {
                        profile::forget_lighting(&mut state);
                    }
                    self.applied = state;
                    self.persist_applied();
                    self.pending = Some(target);
                    self.due = Some(Instant::now() + RETRY);
                    return;
                }
            }
        }
        profile::settle(&mut state, &target);
        if written == 0 {
            tracing::debug!("state already on the keyboard, nothing written");
        } else {
            tracing::info!(written, total = target.len(), "wrote to keyboard");
        }
        self.applied = state;
        self.persist_applied();
        self.due = None;
        self.set_status(|s| s.last_error = None);
    }

    fn persist_applied(&self) {
        let Some(path) = &self.applied_path else {
            return;
        };
        let result = serde_json::to_string(&self.applied)
            .map_err(std::io::Error::other)
            .and_then(|s| std::fs::write(path, s));
        if let Err(e) = result {
            tracing::warn!("cannot record applied state in {}: {e}", path.display());
        }
    }

    /// Two short blinks made of live frames. They stay in the keyboard's RAM
    /// (no flash wear). It returns to the stored effect by itself some seconds
    /// after the last frame, so that one shows the colours from before.
    fn flash(&mut self, keys: &[u8], colour: Rgb) {
        if !self.ensure_device() {
            return;
        }
        let Ok(before) = self.read_colours() else {
            return;
        };
        let all = |c: Rgb| keys.iter().map(|k| (*k, c)).collect::<Vec<_>>();
        let before: Vec<_> = before
            .into_iter()
            .filter(|(k, _)| keys.contains(k))
            .collect();
        for (frame, ms) in [
            (all(colour), 180),
            (all(Rgb::default()), 120),
            (all(colour), 180),
            (before, 0),
        ] {
            let end = Instant::now() + Duration::from_millis(ms);
            loop {
                let Some(dev) = self.dev.as_mut() else { return };
                if let Err(e) = dev.direct_frame(&frame) {
                    self.lost(&e);
                    return;
                }
                if Instant::now() >= end {
                    break;
                }
            }
        }
    }

    fn read_colours(&mut self) -> Result<Vec<(u8, Rgb)>, String> {
        if !self.ensure_device() {
            return Err("keyboard not connected".into());
        }
        let Some(dev) = self.dev.as_mut() else {
            return Err("keyboard not connected".into());
        };
        match dev.read_colour_bank_unscaled() {
            Ok(c) => Ok(c),
            Err(e) => {
                let msg = e.to_string();
                self.lost(&e);
                Err(msg)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use foxtrot_core::device::Timing;
    use foxtrot_core::io::MockIo;
    use foxtrot_core::packet::Lighting;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    fn lighting(mode: u8) -> Vec<Write> {
        vec![Write::Lighting {
            lighting: Lighting {
                mode,
                color: Rgb::new(1, 2, 3),
                colorful: false,
                brightness: 5,
                speed: 3,
                direction: 0,
            },
        }]
    }

    /// Runs a worker on a mock keyboard and returns the number of lighting
    /// writes (`04 13`) it performed.
    fn run(jobs: Vec<Job>, applied: Option<PathBuf>) -> usize {
        let writes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&writes);
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status {
            version: String::new(),
            connected: false,
            active_profile: None,
            pinned: false,
            foreground_app: None,
            last_error: None,
            dark: false,
            accent: None,
        }));
        // The mock is handed out once; the counter is read when the worker
        // drops it, through a wrapper that counts preambles.
        struct Counting(MockIo, Arc<AtomicUsize>);
        impl FeatureIo for Counting {
            fn set(&mut self, r: &[u8; 64]) -> foxtrot_core::Result<()> {
                if r[0] == 0x04 && r[1] == 0x13 {
                    self.1.fetch_add(1, Ordering::SeqCst);
                }
                self.0.set(r)
            }
            fn get(&mut self) -> foxtrot_core::Result<[u8; 64]> {
                self.0.get()
            }
        }
        let opener: Opener<Counting> = Box::new(move || {
            Ok(Foxtrot::new(
                Counting(MockIo::new(), Arc::clone(&counter)),
                Timing::NONE,
            ))
        });
        let worker = Worker::new(opener, applied, status);
        let handle = std::thread::spawn(move || worker.run(rx));
        for j in jobs {
            tx.send(j).unwrap();
        }
        tx.send(Job::Stop).unwrap();
        handle.join().unwrap();
        writes.load(Ordering::SeqCst)
    }

    #[test]
    fn debounced_jobs_coalesce_into_one_write() {
        let jobs = (1..=5)
            .map(|m| Job::Apply {
                writes: lighting(m),
                debounce: true,
            })
            .collect();
        assert_eq!(run(jobs, None), 1);
    }

    #[test]
    fn a_flash_writes_no_stored_lighting() {
        let jobs = vec![Job::Flash {
            keys: vec![1, 2, 3],
            colour: Rgb::new(255, 255, 255),
        }];
        assert_eq!(run(jobs, None), 0);
    }

    #[test]
    fn identical_state_is_not_rewritten_even_after_restart() {
        let path =
            std::env::temp_dir().join(format!("foxtrotd-applied-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let once = |m| Job::Apply {
            writes: lighting(m),
            debounce: false,
        };
        assert_eq!(run(vec![once(1), once(1)], Some(path.clone())), 1);
        // New worker, same applied.json: nothing to do.
        assert_eq!(run(vec![once(1)], Some(path.clone())), 0);
        assert_eq!(run(vec![once(2)], Some(path.clone())), 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn forgotten_lighting_is_rewritten() {
        let once = |m| Job::Apply {
            writes: lighting(m),
            debounce: false,
        };
        assert_eq!(run(vec![once(1), Job::ForgetLighting, once(1)], None), 2);
    }
}
