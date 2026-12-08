//! Device access: transaction sequencing over a [`FeatureIo`].
//!
//! Mirrors the vendor send routines (see `docs/protocol.md` §1):
//! * normal `0x44ed70`: wait `cmd_delay`, SET, optionally GET and require `[3] == 01`;
//! * fast `0x44ef60`: 5 ms / SET / 5 ms / GET, resend on busy (`FF`);
//! * read `0x44f240`: command + ack, then N raw GETs.

use std::time::Duration;

use crate::error::{Error, Result};
use crate::io::FeatureIo;
use crate::packet::{
    self, KeyAction, Lighting, MacroEvent, REPORT_LEN, Report, Rgb, STATUS_BUSY, STATUS_OK,
    STATUS_PENDING, Settings, TABLE_CHUNKS, cmd,
};
use crate::profile::Write;

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Vendor `cmd_delaytime` (35 ms) before every normal SET.
    pub cmd_delay: Duration,
    /// Settle time between SET and the reply GET.
    pub reply_delay: Duration,
    /// Fast path delay before SET and before GET (vendor: 5 ms).
    pub fast_delay: Duration,
    /// Delay between raw chunks in the fast path (vendor: 2 ms).
    pub fast_chunk_delay: Duration,
    /// Delay between raw GETs while reading (vendor: 3 ms).
    pub read_delay: Duration,
    /// How often the reply GET is repeated while the keyboard answers with
    /// the command echo and status `00` (= not processed yet; verified, a
    /// 5 ms precise sleep is too short for `04 13`, 50 ms is enough).
    pub pending_polls: u32,
    /// How often a command answered with busy (`FF`) is resent.
    pub busy_retries: u32,
    pub busy_wait: Duration,
}

impl Timing {
    pub const VENDOR: Timing = Timing {
        cmd_delay: Duration::from_millis(35),
        reply_delay: Duration::from_millis(5),
        fast_delay: Duration::from_millis(5),
        fast_chunk_delay: Duration::from_millis(2),
        read_delay: Duration::from_millis(3),
        pending_polls: 60,
        busy_retries: 30,
        busy_wait: Duration::from_millis(100),
    };
    /// No waiting at all; for the mock device.
    pub const NONE: Timing = Timing {
        cmd_delay: Duration::ZERO,
        reply_delay: Duration::ZERO,
        fast_delay: Duration::ZERO,
        fast_chunk_delay: Duration::ZERO,
        read_delay: Duration::ZERO,
        pending_polls: 3,
        busy_retries: 20,
        busy_wait: Duration::ZERO,
    };
}

/// Keymap layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Base,
    Fn,
}

/// What follows the preamble inside a transaction.
enum Body<'a> {
    /// One data report, no reply expected.
    Report(&'a Report),
    /// A table sent as raw 64-byte chunks.
    Chunks(&'a [u8]),
}

pub struct Foxtrot<IO: FeatureIo> {
    io: IO,
    timing: Timing,
}

impl<IO: FeatureIo> Foxtrot<IO> {
    pub fn new(io: IO, timing: Timing) -> Self {
        Self { io, timing }
    }

    pub fn io(&self) -> &IO {
        &self.io
    }

    pub fn io_mut(&mut self) -> &mut IO {
        &mut self.io
    }

    pub fn into_io(self) -> IO {
        self.io
    }

    fn wait(&mut self, d: Duration) {
        if !d.is_zero() {
            std::thread::sleep(d);
        }
    }

    fn check(sent: &Report, reply: &Report) -> std::result::Result<(), u8> {
        if reply[0] == sent[0] && reply[1] == sent[1] {
            if reply[3] == STATUS_OK {
                return Ok(());
            }
            return Err(reply[3]);
        }
        Err(0)
    }

    fn is_pending(sent: &Report, reply: &Report) -> bool {
        reply[0] == sent[0] && reply[1] == sent[1] && reply[3] == STATUS_PENDING
    }

    /// GET the reply to `sent`, re-reading while the keyboard still reports
    /// the command as pending (echo with status `00`).
    fn reply(&mut self, sent: &Report, delay: Duration) -> Result<Report> {
        let mut reply = self.io.get()?;
        let mut polls = 0;
        while Self::is_pending(sent, &reply) && polls < self.timing.pending_polls {
            polls += 1;
            self.wait(delay.max(Duration::from_millis(1)));
            reply = self.io.get()?;
        }
        if polls > 0 {
            tracing::debug!(cmd = sent[1], polls, "reply was pending");
        }
        Ok(reply)
    }

    fn rejected(sent: &Report, reply: &Report) -> Error {
        Error::Rejected {
            cmd: sent[1],
            reply: [reply[0], reply[1], reply[2], reply[3]],
        }
    }

    /// Normal send. With `want_reply` the command is resent while the
    /// keyboard answers busy, up to `busy_retries` times.
    pub fn command(&mut self, report: &Report, want_reply: bool) -> Result<()> {
        let mut attempts = 0;
        loop {
            self.wait(self.timing.cmd_delay);
            self.io.set(report)?;
            if !want_reply {
                return Ok(());
            }
            self.wait(self.timing.reply_delay);
            let reply = self.reply(report, self.timing.reply_delay)?;
            match Self::check(report, &reply) {
                Ok(()) => return Ok(()),
                Err(STATUS_BUSY) if attempts < self.timing.busy_retries => {
                    attempts += 1;
                    tracing::debug!(cmd = report[1], attempts, "keyboard busy, retrying");
                    self.wait(self.timing.busy_wait);
                }
                Err(STATUS_BUSY) => return Err(Error::Busy { cmd: report[1] }),
                Err(_) => return Err(Self::rejected(report, &reply)),
            }
        }
    }

    /// Fast send (`0x44ef60`): resend while busy.
    fn command_fast(&mut self, report: &Report) -> Result<()> {
        let mut attempts = 0;
        loop {
            self.wait(self.timing.fast_delay);
            self.io.set(report)?;
            self.wait(self.timing.fast_delay);
            let reply = self.reply(report, self.timing.fast_delay)?;
            match Self::check(report, &reply) {
                Ok(()) => return Ok(()),
                Err(STATUS_BUSY) if attempts < self.timing.busy_retries => {
                    attempts += 1;
                    self.wait(self.timing.busy_wait);
                }
                Err(STATUS_BUSY) => return Err(Error::Busy { cmd: report[1] }),
                Err(_) => return Err(Self::rejected(report, &reply)),
            }
        }
    }

    fn raw_chunks(&mut self, data: &[u8], delay: Duration) -> Result<()> {
        for chunk in data.chunks(REPORT_LEN) {
            let mut r = [0u8; REPORT_LEN];
            r[..chunk.len()].copy_from_slice(chunk);
            self.wait(delay);
            self.io.set(&r)?;
        }
        Ok(())
    }

    /// START. On this firmware START (flag 0) answers `FF` even when idle and
    /// the next command is accepted, while *resending* START makes the next
    /// command fail (verified on hardware with hid-cli probe scripts). The vendor
    /// ignores START's result too, so `01` and `FF` are both accepted, once.
    fn start(&mut self) -> Result<()> {
        let req = packet::control(cmd::START, 0, 0);
        self.wait(self.timing.cmd_delay);
        self.io.set(&req)?;
        self.wait(self.timing.reply_delay);
        let reply = self.reply(&req, self.timing.reply_delay)?;
        match Self::check(&req, &reply) {
            Ok(()) | Err(STATUS_BUSY) => Ok(()),
            Err(_) => Err(Self::rejected(&req, &reply)),
        }
    }

    /// START → preamble → body → SAVE → FINISH. If the preamble or body
    /// fails, FINISH is still sent (without SAVE) so the keyboard leaves the
    /// transaction.
    fn transaction(&mut self, finish: bool, preamble: &Report, body: Body<'_>) -> Result<()> {
        self.start()?;
        let sent = (|| {
            self.command(preamble, true)?;
            match body {
                Body::Report(r) => self.command(r, false),
                Body::Chunks(t) => {
                    let delay = self.timing.cmd_delay;
                    self.raw_chunks(t, delay)
                }
            }
        })();
        if let Err(e) = sent {
            let _ = self.finish();
            return Err(e);
        }
        self.command(&packet::control(cmd::SAVE, 0, 0), true)?;
        if finish {
            self.command(&packet::control(cmd::FINISH, 0, 0), false)?;
        }
        Ok(())
    }

    /// Global lighting effect (`0x42afd0`). Persists onboard.
    pub fn set_lighting(&mut self, l: &Lighting) -> Result<()> {
        let data = packet::lighting(l)?;
        let pre = packet::control(cmd::LIGHTING, 0, 1);
        self.transaction(true, &pre, Body::Report(&data))
    }

    /// Switch to the per-key colour bank (`0x44b7e8`). Persists onboard.
    pub fn set_custom_mode(&mut self, brightness: u8) -> Result<()> {
        let data = packet::custom_mode(brightness)?;
        let pre = packet::control(cmd::LIGHTING, 0, 1);
        self.transaction(true, &pre, Body::Report(&data))
    }

    /// Write the per-key colour bank (`0x44b945`). Persists onboard.
    pub fn write_colour_bank(&mut self, colours: &[(u8, Rgb)]) -> Result<()> {
        let table = packet::colour_bank(colours)?;
        let pre = packet::control(cmd::BANK_WRITE, 0, TABLE_CHUNKS);
        self.transaction(true, &pre, Body::Chunks(&table))
    }

    /// One profile write (see [`crate::profile::Profile::writes`]).
    pub fn apply(&mut self, w: &Write) -> Result<()> {
        match w {
            Write::Lighting { lighting } => self.set_lighting(lighting),
            Write::CustomMode { brightness } => self.set_custom_mode(*brightness),
            Write::ColourBank { bank } => self.write_colour_bank(bank),
            Write::Keymap { layer, slots } => self.write_keymap(*layer, slots),
            Write::Macros { macros } => {
                let list: Vec<&[MacroEvent]> = macros.iter().map(Vec::as_slice).collect();
                self.write_macros(&list)
            }
            Write::System { settings } => self.write_settings(settings),
        }
    }

    /// Send the read-only `04 F5` request until the keyboard acknowledges a
    /// fresh read. Observed on hardware (hid-cli probe scripts):
    /// `FF` = the last transaction is still open (seen after every write) →
    /// FINISH and retry; echo with `00` after polling = a previous read is
    /// still being served, or an aborted write is still absorbing packets →
    /// drain and retry.
    fn start_read(&mut self, req: &Report) -> Result<()> {
        for _ in 0..TABLE_CHUNKS {
            self.wait(self.timing.read_delay);
            self.io.set(req)?;
            self.wait(self.timing.fast_delay);
            let ack = self.reply(req, self.timing.fast_delay)?;
            match Self::check(req, &ack) {
                Ok(()) => return Ok(()),
                Err(STATUS_BUSY) => {
                    tracing::debug!("transaction open, sending FINISH");
                    self.finish()?;
                    self.wait(self.timing.busy_wait);
                }
                Err(status) => {
                    tracing::debug!(status, "stale transfer, draining");
                    for _ in 0..TABLE_CHUNKS {
                        self.wait(self.timing.read_delay);
                        self.io.get()?;
                    }
                }
            }
        }
        Err(Error::Busy { cmd: req[1] })
    }

    /// FINISH without waiting for the reply.
    fn finish(&mut self) -> Result<()> {
        self.command(&packet::control(cmd::FINISH, 0, 0), false)
    }

    /// Read a 9-chunk table: ack, then 9 raw GETs. No FINISH: it is answered
    /// with `FF` after a read and not needed — a write directly after a read
    /// succeeds (verified on hardware).
    fn read_table(&mut self, req: &Report) -> Result<Vec<u8>> {
        self.start_read(req)?;
        let mut raw = Vec::with_capacity(packet::TABLE_LEN);
        for _ in 0..TABLE_CHUNKS {
            self.wait(self.timing.read_delay);
            raw.extend_from_slice(&self.io.get()?);
        }
        Ok(raw)
    }

    /// Bring the command pipe into a known state (use after opening).
    /// A `Busy` read means a transaction is open; the next write's START
    /// closes it, so that is not an error here.
    pub fn resync(&mut self) -> Result<()> {
        match self.read_table(&packet::control(cmd::BANK_READ, 0, TABLE_CHUNKS)) {
            Ok(_) | Err(Error::Busy { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Read the displayed per-key colours (`04 F5`, verified on hardware) as
    /// the keyboard reports them (scaled by 254/256, see
    /// [`packet::unscale_readback`]).
    pub fn read_colour_bank(&mut self) -> Result<Vec<(u8, Rgb)>> {
        let raw = self.read_table(&packet::control(cmd::BANK_READ, 0, TABLE_CHUNKS))?;
        Ok(packet::parse_colour_bank(&raw))
    }

    /// Like [`Self::read_colour_bank`], with each channel mapped back to the
    /// most likely written value ([`packet::unscale_readback`]). Use this for
    /// read-modify-write so colours don't drift.
    pub fn read_colour_bank_unscaled(&mut self) -> Result<Vec<(u8, Rgb)>> {
        Ok(self
            .read_colour_bank()?
            .into_iter()
            .map(|(i, c)| (i, Rgb::from_readback(c)))
            .collect())
    }

    /// Show a live frame (`0x427f60`) without the onboard transaction.
    pub fn direct_frame(&mut self, entries: &[(u8, Rgb)]) -> Result<()> {
        let frame = packet::direct_frame(entries)?;
        self.command_fast(&packet::control(cmd::DIRECT, 0, packet::DIRECT_CHUNKS))?;
        let delay = self.timing.fast_chunk_delay;
        self.raw_chunks(&frame, delay)?;
        self.command_fast(&packet::control(cmd::SAVE, 0, 0))
    }

    /// Write a keymap layer (`0x418550`). Persists onboard.
    pub fn write_keymap(&mut self, layer: Layer, slots: &[(u8, KeyAction)]) -> Result<()> {
        let table = packet::keymap(slots)?;
        let c = match layer {
            Layer::Base => cmd::KEYMAP_BASE,
            Layer::Fn => cmd::KEYMAP_FN,
        };
        let pre = packet::control(c, 0, TABLE_CHUNKS);
        self.transaction(true, &pre, Body::Chunks(&table))
    }

    /// Replace all onboard macros (`0x42d5e0`): `04 19` → `04 15` (b8 =
    /// chunks) → 30 ms → buffer → 30 ms → SAVE. The vendor sends neither
    /// START nor FINISH here [verified: RE]. On failure FINISH is sent so the
    /// keyboard leaves the transfer.
    pub fn write_macros(&mut self, list: &[&[MacroEvent]]) -> Result<()> {
        let buf = packet::macros(list)?;
        let chunks = u8::try_from(buf.len() / REPORT_LEN)
            .map_err(|_| Error::Invalid("macro buffer too long".into()))?;
        let settle = self.timing.cmd_delay;
        let sent = (|| {
            self.command(&packet::control(cmd::MACRO_START, 0, 0), true)?;
            self.command(&packet::control(cmd::MACRO_DATA, 0, chunks), true)?;
            self.wait(settle);
            self.raw_chunks(&buf, settle)?;
            self.wait(settle);
            self.command(&packet::control(cmd::SAVE, 0, 0), true)
        })();
        if sent.is_err() {
            let _ = self.finish();
        }
        sent
    }

    /// System settings (`0x4141a0`); the vendor sends no FINISH here.
    pub fn write_settings(&mut self, s: &Settings) -> Result<()> {
        let data = packet::settings(s)?;
        let pre = packet::control(cmd::SETTINGS, 1, 1);
        self.transaction(false, &pre, Body::Report(&data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use crate::io::MockIo;
    use crate::packet::cmd;

    fn dev() -> Foxtrot<MockIo> {
        Foxtrot::new(MockIo::new(), Timing::NONE)
    }

    fn heads(io: &MockIo) -> Vec<(u8, u8)> {
        io.written.iter().map(|r| (r[0], r[1])).collect()
    }

    #[test]
    fn colour_bank_write_then_read_back() {
        let mut d = dev();
        let colours = vec![(1, Rgb::new(0, 0x63, 0xFD)), (39, Rgb::new(255, 0, 0))];
        d.write_colour_bank(&colours).unwrap();
        let w = heads(d.io());
        assert_eq!(w[0], (4, cmd::START));
        assert_eq!(w[1], (4, cmd::BANK_WRITE));
        assert_eq!(w.len(), 2 + 9 + 2);
        assert_eq!(w[11], (4, cmd::SAVE));
        assert_eq!(w[12], (4, cmd::FINISH));
        assert_eq!(d.read_colour_bank().unwrap(), colours);
    }

    #[test]
    fn lighting_sequence() {
        let mut d = dev();
        let l = Lighting {
            mode: 1,
            color: Rgb::new(1, 2, 3),
            colorful: false,
            brightness: 5,
            speed: 3,
            direction: 0,
        };
        d.set_lighting(&l).unwrap();
        let w = heads(d.io());
        assert_eq!(
            w,
            vec![
                (4, cmd::START),
                (4, cmd::LIGHTING),
                (1, 1),
                (4, cmd::SAVE),
                (4, cmd::FINISH)
            ]
        );
        assert_eq!(d.io().lighting.unwrap()[..4], [1, 1, 2, 3]);
    }

    #[test]
    fn start_busy_is_accepted_without_resend() {
        let mut d = dev();
        d.io_mut().busy_replies = 1;
        d.set_custom_mode(5).unwrap();
        // START once (FF), preamble, data, SAVE, FINISH.
        assert_eq!(d.io().written.len(), 5);
    }

    #[test]
    fn busy_preamble_is_retried() {
        let mut d = dev();
        d.io_mut().busy_replies = 1;
        d.direct_frame(&[(1, Rgb::BLACK)]).unwrap();
        assert_eq!(d.io().written.len(), 2 + 8 + 1);
    }

    #[test]
    fn persistent_busy_is_an_error_not_a_panic() {
        let mut d = dev();
        d.io_mut().busy_replies = 1000;
        assert!(matches!(
            d.set_custom_mode(5),
            Err(Error::Busy { cmd: cmd::LIGHTING })
        ));
    }

    #[test]
    fn pending_reply_is_polled_not_rejected() {
        let mut d = dev();
        d.io_mut().pending_gets = 2;
        let l = Lighting {
            mode: 1,
            color: Rgb::new(0, 0x64, 0xFF),
            colorful: false,
            brightness: 5,
            speed: 3,
            direction: 0,
        };
        assert!(d.set_lighting(&l).is_ok());
        assert!(d.io().lighting.is_some());
    }

    #[test]
    fn endless_pending_reply_is_an_error_not_a_panic() {
        let mut d = dev();
        d.io_mut().pending_gets = 1000;
        assert!(matches!(
            d.set_custom_mode(5),
            Err(Error::Rejected {
                cmd: cmd::START,
                ..
            })
        ));
    }

    #[test]
    fn invalid_input_sends_nothing() {
        let mut d = dev();
        assert!(d.set_custom_mode(9).is_err());
        assert!(d.io().written.is_empty());
    }

    #[test]
    fn direct_frame_sequence() {
        let mut d = dev();
        d.direct_frame(&[(1, Rgb::new(255, 0, 0))]).unwrap();
        let w = heads(d.io());
        assert_eq!(w.len(), 1 + 8 + 1);
        assert_eq!(w[0], (4, cmd::DIRECT));
        assert_eq!(d.io().written[0][8], 8);
        assert_eq!(w[9], (4, cmd::SAVE));
    }

    #[test]
    fn keymap_and_settings_sequences() {
        let mut d = dev();
        d.write_keymap(Layer::Fn, &[(39, KeyAction::Disabled)])
            .unwrap();
        assert_eq!(&d.io().keymap_fn[156..160], &[5, 3, 0, 0]);
        let mut d = dev();
        d.write_settings(&Settings {
            response: 3,
            ..Settings::default()
        })
        .unwrap();
        let w = heads(d.io());
        assert_eq!(
            w,
            vec![(4, cmd::START), (4, cmd::SETTINGS), (0, 1), (4, cmd::SAVE)]
        );
    }

    #[test]
    fn macro_sequence() {
        let mut d = dev();
        let e = MacroEvent {
            kind: packet::MacroInput::Key,
            code: 4,
            down: true,
            delay: 10,
        };
        d.write_macros(&[&[e]]).unwrap();
        let w = heads(d.io());
        assert_eq!(w[0], (4, cmd::MACRO_START));
        assert_eq!(w[1], (4, cmd::MACRO_DATA));
        assert_eq!(d.io().written[1][8], 8);
        assert_eq!(w.len(), 2 + 8 + 1);
        assert_eq!(w[10], (4, cmd::SAVE));
        assert_eq!(&d.io().macros[..4], &[0x90, 0x01, 0, 0]);
    }
}
