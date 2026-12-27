//! The tester's local event log: JSON lines, allow-listed events only.
//!
//! Nothing here takes free text. Each [`Event`] variant names exactly what it
//! records (a method name, an outcome word, a version), so no document
//! content, recovery word, key or path can reach the log by construction.
//! As a second line of defence every line passes the observability
//! redaction guard ([`hearth_observability::log`], AC-OBS-2) before it is
//! written. The log stays on the device: it leaves only inside a diagnostics
//! archive the user saves themselves ([`crate::archive`]).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hearth_observability::log::{assert_log_safe, redact};
use serde::Serialize;
use serde_json::Value;

use crate::error::Result;

/// The live log's file name, inside [`LocalLog::dir`].
pub const LOG_FILE: &str = "hearth.log";
/// The previous log, kept after one rotation.
pub const ROTATED_FILE: &str = "hearth.log.1";
/// Rotate once the live log reaches this size, so at most twice this is kept.
pub const MAX_LOG_BYTES: u64 = 256 * 1024;

/// The longest method name recorded; anything longer is logged as `other`.
const MAX_METHOD: usize = 48;

/// An outcome word for the events that have one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It worked.
    Ok,
    /// It failed.
    Failed,
    /// An update check found nothing newer.
    UpToDate,
    /// An update check found a newer, verified build.
    Available,
    /// The user cancelled.
    Cancelled,
}

/// Everything the local log can record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The app started.
    AppStarted {
        /// The installed version.
        version: String,
    },
    /// A core call returned an error. Only the method is kept, never its
    /// parameters or the error text (which can quote user input).
    CoreCallFailed {
        /// The core method, e.g. `list_documents`.
        method: String,
    },
    /// An update check finished.
    UpdateCheck {
        /// What it found.
        outcome: Outcome,
    },
    /// An update download and install finished.
    UpdateInstall {
        /// How it ended.
        outcome: Outcome,
    },
    /// Restoring an identity from a recovery phrase finished.
    IdentityRestore {
        /// How it ended.
        outcome: Outcome,
    },
    /// A plaintext `identity.seed` from an earlier build was wrapped under OS
    /// custody and destroyed (P13.1, `AC-SEC-14`). The seed is never logged.
    SeedMigration {
        /// How it ended.
        outcome: Outcome,
    },
    /// Ember's bundled model was checked and loaded at start-up (P13.2):
    /// `Failed` covers not installed, damaged and too little memory.
    EmberModel {
        /// How it ended.
        outcome: Outcome,
    },
    /// A diagnostics archive was exported (or the save was cancelled).
    DiagnosticsExport {
        /// How it ended.
        outcome: Outcome,
    },
}

impl Event {
    /// A [`Event::CoreCallFailed`] for `method`, reduced to a safe identifier:
    /// lowercase ASCII letters, digits and `_`, at most 48 characters, or
    /// `other` if the name is anything else.
    #[must_use]
    pub fn core_call_failed(method: &str) -> Self {
        let safe = !method.is_empty()
            && method.len() <= MAX_METHOD
            && method
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        Self::CoreCallFailed {
            method: if safe { method } else { "other" }.to_owned(),
        }
    }

    fn level(&self) -> &'static str {
        let failed = matches!(
            self,
            Self::UpdateCheck {
                outcome: Outcome::Failed
            } | Self::UpdateInstall {
                outcome: Outcome::Failed
            } | Self::IdentityRestore {
                outcome: Outcome::Failed
            } | Self::SeedMigration {
                outcome: Outcome::Failed
            } | Self::EmberModel {
                outcome: Outcome::Failed
            } | Self::DiagnosticsExport {
                outcome: Outcome::Failed
            }
        );
        if failed || matches!(self, Self::CoreCallFailed { .. }) {
            "warn"
        } else {
            "info"
        }
    }
}

/// An append-only, size-capped event log in one directory.
#[derive(Debug, Clone)]
pub struct LocalLog {
    dir: PathBuf,
}

impl LocalLog {
    /// A log that writes to `dir` (created on first write), normally the
    /// `logs` folder in the Hearth Suite data directory.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The directory the log lives in.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Append one event, rotating first if the live log is full.
    ///
    /// # Errors
    /// Returns an error if the line fails the redaction guard (which would be
    /// a bug in [`Event`]) or the file cannot be written.
    pub fn record(&self, event: &Event) -> Result<()> {
        self.record_at(event, now_unix_ms())
    }

    /// [`Self::record`] with an explicit timestamp (tests).
    ///
    /// # Errors
    /// As [`Self::record`].
    pub fn record_at(&self, event: &Event, ts_ms: u64) -> Result<()> {
        let mut line = serde_json::to_value(event)?;
        if let Value::Object(map) = &mut line {
            map.insert("ts_ms".to_owned(), Value::from(ts_ms));
            map.insert("level".to_owned(), Value::from(event.level()));
        }
        let line = redact(&line);
        assert_log_safe(&line)?;

        fs::create_dir_all(&self.dir)?;
        let current = self.dir.join(LOG_FILE);
        if fs::metadata(&current).map_or(0, |m| m.len()) >= MAX_LOG_BYTES {
            fs::rename(&current, self.dir.join(ROTATED_FILE))?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&current)?;
        let mut text = serde_json::to_string(&line)?;
        text.push('\n');
        file.write_all(text.as_bytes())?;
        Ok(())
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(dir: &Path, file: &str) -> Vec<Value> {
        fs::read_to_string(dir.join(file))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn records_allow_listed_events_as_json_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let log = LocalLog::new(tmp.path().join("logs"));
        log.record_at(
            &Event::AppStarted {
                version: "0.1.7".into(),
            },
            1,
        )
        .unwrap();
        log.record_at(&Event::core_call_failed("list_documents"), 2)
            .unwrap();
        log.record_at(
            &Event::UpdateCheck {
                outcome: Outcome::Failed,
            },
            3,
        )
        .unwrap();
        let got = lines(log.dir(), LOG_FILE);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0]["event"], "app_started");
        assert_eq!(got[0]["version"], "0.1.7");
        assert_eq!(got[1]["method"], "list_documents");
        assert_eq!(got[1]["level"], "warn");
        assert_eq!(got[2]["outcome"], "failed");
        assert_eq!(got[2]["ts_ms"], 3);
    }

    #[test]
    fn method_names_that_could_carry_input_become_other() {
        for bad in [
            "",
            "List_Documents",
            "unseal phrase words",
            "a/b",
            &"x".repeat(49),
        ] {
            assert_eq!(
                Event::core_call_failed(bad),
                Event::CoreCallFailed {
                    method: "other".into()
                },
                "{bad:?}"
            );
        }
    }

    #[test]
    fn rotates_when_full_and_keeps_one_previous_file() {
        let tmp = tempfile::tempdir().unwrap();
        let log = LocalLog::new(tmp.path());
        fs::write(
            tmp.path().join(LOG_FILE),
            vec![b'x'; usize::try_from(MAX_LOG_BYTES).unwrap()],
        )
        .unwrap();
        log.record_at(
            &Event::DiagnosticsExport {
                outcome: Outcome::Ok,
            },
            9,
        )
        .unwrap();
        assert_eq!(lines(tmp.path(), LOG_FILE).len(), 1);
        assert_eq!(
            fs::metadata(tmp.path().join(ROTATED_FILE)).unwrap().len(),
            MAX_LOG_BYTES
        );
    }
}
