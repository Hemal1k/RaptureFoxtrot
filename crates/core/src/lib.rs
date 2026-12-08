//! Core library for the Rapture FOXTROT (`0C45:8005`) keyboard.
//!
//! * [`packet`] — pure packet builders; every byte is documented in
//!   `docs/protocol.md` with its source.
//! * [`io`] — the feature-report transport trait, the hidapi implementation
//!   and an in-memory mock device used by tests.
//! * [`device`] — transaction sequencing (START / data / SAVE / FINISH),
//!   pacing and busy handling.
//! * [`layout`] — the physical key / LED table from `devices/foxtrot`.

pub mod catalog;
pub mod device;
pub mod effects;
pub mod error;
pub mod io;
pub mod ipc;
pub mod layout;
pub mod packet;
pub mod paths;
pub mod profile;

pub use device::Foxtrot;
pub use error::{Error, Result};
pub use packet::Rgb;
