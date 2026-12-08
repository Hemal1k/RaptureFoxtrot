//! Feature-report transport: the real hidapi device and a protocol mock.

use crate::error::Error;
use crate::error::Result;
use crate::packet::{REPORT_LEN, Report, STATUS_OK, TABLE_LEN, cmd};

pub const VID: u16 = 0x0C45;
pub const PIDS: [u16; 2] = [0x8005, 0x8006];
pub const USAGE_PAGE: u16 = 0xFF13;

/// One 64-byte feature report out, one in. Implementations must not panic.
pub trait FeatureIo {
    fn set(&mut self, report: &Report) -> Result<()>;
    fn get(&mut self) -> Result<Report>;
}

/// The configuration interface (MI_02, usage page 0xFF13) opened via hidapi.
pub struct HidIo {
    dev: hidapi::HidDevice,
}

/// Identity of a connected keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub path: String,
    pub pid: u16,
    pub firmware: u16,
    pub product: Option<String>,
}

impl HidIo {
    /// List all FOXTROT config interfaces currently attached.
    pub fn list(api: &hidapi::HidApi) -> Vec<DeviceInfo> {
        api.device_list()
            .filter(|d| {
                d.vendor_id() == VID
                    && PIDS.contains(&d.product_id())
                    && d.usage_page() == USAGE_PAGE
            })
            .map(|d| DeviceInfo {
                path: d.path().to_string_lossy().into_owned(),
                pid: d.product_id(),
                firmware: d.release_number(),
                product: d.product_string().map(str::to_owned),
            })
            .collect()
    }

    /// Open the first attached keyboard.
    pub fn open_first(api: &hidapi::HidApi) -> Result<(Self, DeviceInfo)> {
        let info = api
            .device_list()
            .find(|d| {
                d.vendor_id() == VID
                    && PIDS.contains(&d.product_id())
                    && d.usage_page() == USAGE_PAGE
            })
            .ok_or(Error::NotFound)?;
        let dev = info.open_device(api)?;
        let di = DeviceInfo {
            path: info.path().to_string_lossy().into_owned(),
            pid: info.product_id(),
            firmware: info.release_number(),
            product: info.product_string().map(str::to_owned),
        };
        Ok((Self { dev }, di))
    }
}

impl FeatureIo for HidIo {
    fn set(&mut self, report: &Report) -> Result<()> {
        let mut wire = [0u8; REPORT_LEN + 1];
        wire[1..].copy_from_slice(report);
        self.dev.send_feature_report(&wire)?;
        tracing::trace!(target: "foxtrot_core::wire", "> {}", short_hex(report));
        Ok(())
    }

    fn get(&mut self) -> Result<Report> {
        let mut wire = [0u8; REPORT_LEN + 1];
        let n = self.dev.get_feature_report(&mut wire)?;
        if n < REPORT_LEN {
            return Err(Error::Hid(format!("short feature report: {n} bytes")));
        }
        let mut out = [0u8; REPORT_LEN];
        out.copy_from_slice(&wire[1..]);
        tracing::trace!(target: "foxtrot_core::wire", "< {}", short_hex(&out));
        Ok(out)
    }
}

/// Hex dump of the first 16 bytes, for wire tracing.
pub fn short_hex(b: &[u8]) -> String {
    b.iter()
        .take(16)
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// In-memory model of the firmware's command state machine, built from the
/// behaviour documented in `docs/protocol.md`. Used by unit tests and by the
/// `--mock` CLI flag; it is never presented as a real device.
#[derive(Debug, Default)]
pub struct MockIo {
    /// Every report written, in order.
    pub written: Vec<Report>,
    /// Committed colour bank (576 bytes) and keymaps.
    pub bank: Vec<u8>,
    pub keymap_base: Vec<u8>,
    pub keymap_fn: Vec<u8>,
    pub macros: Vec<u8>,
    pub lighting: Option<Report>,
    pub settings: Option<Report>,
    /// Number of upcoming commands answered with `FF` (busy) before accepting.
    pub busy_replies: u32,
    /// Number of reply GETs per command answered "not processed yet"
    /// (echo + status `00`) before the real reply, as the hardware does when
    /// polled too early.
    pub pending_gets: u32,
    pending_left: u32,
    pending: Option<Pending>,
    reply: Option<Report>,
    read_queue: Vec<Report>,
    staged: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
enum Pending {
    Data { command: u8, chunks: u8 },
}

impl MockIo {
    pub fn new() -> Self {
        Self {
            bank: vec![0; TABLE_LEN],
            ..Self::default()
        }
    }

    fn ack(&mut self, report: &Report, status: u8) {
        let mut r = [0u8; REPORT_LEN];
        r[..3].copy_from_slice(&report[..3]);
        r[3] = status;
        r[8] = report[8];
        self.reply = Some(r);
        self.pending_left = self.pending_gets;
    }
}

impl FeatureIo for MockIo {
    fn set(&mut self, report: &Report) -> Result<()> {
        self.written.push(*report);
        if let Some(Pending::Data { command, chunks }) = self.pending {
            self.staged.extend_from_slice(report);
            self.reply = Some(*report);
            if self.staged.len() >= usize::from(chunks) * REPORT_LEN {
                self.pending = None;
                let data = std::mem::take(&mut self.staged);
                match command {
                    cmd::BANK_WRITE => self.bank = data,
                    cmd::KEYMAP_BASE => self.keymap_base = data,
                    cmd::KEYMAP_FN => self.keymap_fn = data,
                    cmd::MACRO_DATA => self.macros = data,
                    cmd::SETTINGS => {
                        let mut r = [0u8; REPORT_LEN];
                        r.copy_from_slice(&data[..REPORT_LEN]);
                        self.settings = Some(r);
                    }
                    cmd::LIGHTING => {
                        let mut l = [0u8; REPORT_LEN];
                        l.copy_from_slice(&data[..REPORT_LEN]);
                        self.lighting = Some(l);
                    }
                    _ => {}
                }
            }
            return Ok(());
        }
        if report[0] != 0x04 {
            self.ack(report, 0x00);
            return Ok(());
        }
        if self.busy_replies > 0 {
            self.busy_replies -= 1;
            self.ack(report, 0xFF);
            return Ok(());
        }
        match report[1] {
            cmd::BANK_WRITE
            | cmd::KEYMAP_BASE
            | cmd::KEYMAP_FN
            | cmd::LIGHTING
            | cmd::DIRECT
            | cmd::MACRO_DATA
            | cmd::SETTINGS => {
                self.pending = Some(Pending::Data {
                    command: report[1],
                    chunks: report[8],
                });
            }
            cmd::BANK_READ => {
                self.read_queue = self
                    .bank
                    .chunks(REPORT_LEN)
                    .rev()
                    .map(|c| {
                        let mut r = [0u8; REPORT_LEN];
                        r[..c.len()].copy_from_slice(c);
                        r
                    })
                    .collect();
            }
            _ => {}
        }
        self.ack(report, STATUS_OK);
        Ok(())
    }

    fn get(&mut self) -> Result<Report> {
        // The command reply is returned once; later reads drain queued data.
        if let Some(r) = self.reply {
            if self.pending_left > 0 {
                self.pending_left -= 1;
                let mut early = r;
                early[3] = 0x00;
                return Ok(early);
            }
            self.reply = None;
            return Ok(r);
        }
        Ok(self.read_queue.pop().unwrap_or([0u8; REPORT_LEN]))
    }
}
