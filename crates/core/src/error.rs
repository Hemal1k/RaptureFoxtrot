use thiserror::Error;

/// Errors surfaced by the core library. None of them panic; callers decide.
#[derive(Debug, Error)]
pub enum Error {
    #[error("keyboard not found (VID 0C45, PID 8005, usage page FF13)")]
    NotFound,
    #[error("HID error: {0}")]
    Hid(String),
    #[error("keyboard stayed busy for command {cmd:#04x}")]
    Busy { cmd: u8 },
    #[error("command {cmd:#04x} rejected: reply {reply:02x?}")]
    Rejected { cmd: u8, reply: [u8; 4] },
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("layout data error: {0}")]
    Layout(String),
    #[error("daemon not running: {0}")]
    NotRunning(String),
    #[error("daemon communication: {0}")]
    Ipc(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<hidapi::HidError> for Error {
    fn from(e: hidapi::HidError) -> Self {
        Error::Hid(e.to_string())
    }
}
