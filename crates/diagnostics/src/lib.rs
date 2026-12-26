//! Local, redacted diagnostics for Hearth Suite testers (P12.4, AC-WIN-7).
//!
//! Two parts, both local to the device:
//!
//! - [`log`]: an append-only event log of fixed, allow-listed events. Every
//!   line passes the observability redaction guard (AC-OBS-2) before it is
//!   written.
//! - [`archive`]: the diagnostics ZIP behind Help > Export diagnostics. The
//!   desktop shell gathers a [`DiagnosticsInfo`], calls [`archive::build`] and
//!   writes the bytes where the user chose. Nothing is sent anywhere.
//!
//! The crate has no network dependency, and the AC-WIN-7 tests check that it
//! keeps none.
//!
//! ```
//! use hearth_diagnostics::log::{Event, LocalLog, Outcome};
//!
//! let dir = std::env::temp_dir().join("hearth-diagnostics-doctest");
//! let log = LocalLog::new(&dir);
//! log.record(&Event::UpdateCheck { outcome: Outcome::UpToDate }).unwrap();
//! # std::fs::remove_dir_all(&dir).ok();
//! ```

pub mod archive;
pub mod error;
pub mod log;
pub mod zip;

pub use archive::{BuildInfo, DiagnosticsInfo, EmberInfo, HardwareInfo, ModelStatus, PlatformInfo};
pub use error::{Error, Result};
