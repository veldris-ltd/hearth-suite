//! The diagnostics archive a tester attaches to a bug report (AC-WIN-7).
//!
//! [`build`] returns the bytes of a ZIP the desktop shell writes to a path the
//! user chose. It holds:
//!
//! - `README.txt`: what the archive contains and that nothing was sent.
//! - `manifest.json`: the [`DiagnosticsInfo`] the shell gathered (versions,
//!   OS build, webview, hardware and Ember tier) and when it was made.
//! - `files.json`: the name and size of each file in the data directory. File
//!   contents are never read, so the store, the identity seed and Bundles
//!   cannot leak through this list.
//! - `logs/hearth.log`: the local event log, oldest first, with every line
//!   passed through the redaction guard again. A line that is not a JSON
//!   object, or that still fails the guard, is dropped and only counted.
//!
//! This module reads the local disk and builds bytes. It has no network path.

use std::fs;
use std::path::Path;

use hearth_observability::log::{assert_log_safe, redact};
use serde::Serialize;
use serde_json::Value;

use crate::error::Result;
use crate::log::{LOG_FILE, ROTATED_FILE};
use crate::zip::ZipWriter;

/// How deep `files.json` walks the data directory.
const MAX_DEPTH: usize = 4;
/// The most files `files.json` lists.
const MAX_FILES: usize = 500;

/// The build that made the archive.
#[derive(Debug, Clone, Serialize)]
pub struct BuildInfo {
    /// Product name, "Hearth Suite".
    pub product: String,
    /// Installed version.
    pub version: String,
    /// Short commit the build came from, if stamped.
    pub commit: Option<String>,
    /// Update channel, e.g. `beta`, if any.
    pub channel: Option<String>,
}

/// The machine the build runs on.
#[derive(Debug, Clone, Serialize)]
pub struct PlatformInfo {
    /// Operating system name and version, e.g. "Windows 11 Pro 23H2".
    pub os: Option<String>,
    /// OS build or kernel version, e.g. "22631".
    pub os_build: Option<String>,
    /// CPU architecture, e.g. `x86_64`.
    pub arch: String,
    /// Webview engine version (WebView2 on Windows, WebKitGTK on Linux).
    pub webview: Option<String>,
}

/// The hardware profile Ember chose its tier from.
#[derive(Debug, Clone, Serialize)]
pub struct HardwareInfo {
    /// Total system memory in MiB.
    pub ram_mb: u64,
    /// Logical CPU threads.
    pub cpu_threads: usize,
    /// The model tier this hardware selects, e.g. `phi3_mini`.
    pub tier: String,
}

/// Whether a local model is installed, and which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ModelStatus {
    /// No local model is installed; Ember is not set up.
    NotInstalled,
    /// A model was verified against its pinned hash when it was loaded.
    Verified {
        /// The weights file name.
        file: String,
        /// SHA-256 of the weights, lowercase hex.
        sha256: String,
    },
}

/// The on-device assistant.
#[derive(Debug, Clone, Serialize)]
pub struct EmberInfo {
    /// The active model tier id, e.g. `phi3_mini`.
    pub tier: String,
    /// The tier's display name, e.g. "Phi-3-mini (Q4)".
    pub tier_name: String,
    /// The installed model, if any.
    pub model: ModelStatus,
}

/// Everything the shell knows about the running build, shown in Help > About
/// and written to `manifest.json`.
#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsInfo {
    /// The build.
    pub build: BuildInfo,
    /// The machine.
    pub platform: PlatformInfo,
    /// The hardware profile.
    pub hardware: HardwareInfo,
    /// The assistant.
    pub ember: EmberInfo,
}

#[derive(Serialize)]
struct Manifest<'a> {
    format: u32,
    generated_at_unix_ms: u64,
    #[serde(flatten)]
    info: &'a DiagnosticsInfo,
    log_lines_dropped: usize,
}

#[derive(Serialize)]
struct FileEntry {
    path: String,
    bytes: u64,
}

const README: &str = "\
Hearth Suite diagnostics
========================

This archive was made on your device when you chose Help > Export diagnostics.
Hearth Suite did not send it anywhere. Attach it to a bug report only if you
choose to.

What it contains
- manifest.json: Hearth Suite version, commit and update channel; Windows
  edition and build number; WebView2 version; memory, CPU threads and the on-device
  AI model tier; whether a local AI model is installed.
- files.json: the name and size of each file in the Hearth Suite data folder.
  The contents of those files are not included.
- logs/hearth.log: the local event log. It records only fixed events (app
  started, an update check and its result, a feature that reported an error
  and its name). It never records document content, recovery words or keys.

What it never contains
- Your documents, sheets, records, calendars or contacts, or any Bundle.
- Your recovery phrase, identity seed or any other key.
";

/// Build the diagnostics archive for the data directory `data_dir`, whose
/// event log lives in `log_dir`.
///
/// # Errors
/// Returns an error if the manifest cannot be serialised or the archive grows
/// past the ZIP limits. Unreadable log files and directory entries are
/// skipped rather than failing the export.
pub fn build(
    info: &DiagnosticsInfo,
    data_dir: &Path,
    log_dir: &Path,
    generated_at_unix_ms: u64,
) -> Result<Vec<u8>> {
    let (log, dropped) = redacted_log(log_dir);
    let manifest = Manifest {
        format: 1,
        generated_at_unix_ms,
        info,
        log_lines_dropped: dropped,
    };
    let mut files = Vec::new();
    list_files(data_dir, data_dir, 0, &mut files);
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let mut zip = ZipWriter::new();
    zip.add("README.txt", README.as_bytes())?;
    zip.add(
        "manifest.json",
        serde_json::to_string_pretty(&manifest)?.as_bytes(),
    )?;
    zip.add(
        "files.json",
        serde_json::to_string_pretty(&files)?.as_bytes(),
    )?;
    zip.add("logs/hearth.log", log.as_bytes())?;
    zip.finish()
}

/// The rotated then the live log, every line re-redacted; plus the number of
/// lines dropped.
fn redacted_log(log_dir: &Path) -> (String, usize) {
    let mut out = String::new();
    let mut dropped = 0;
    for name in [ROTATED_FILE, LOG_FILE] {
        let Ok(bytes) = fs::read(log_dir.join(name)) else {
            continue;
        };
        for raw in String::from_utf8_lossy(&bytes).lines() {
            if raw.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(raw) {
                Ok(value @ Value::Object(_)) => {
                    let clean = redact(&value);
                    match (assert_log_safe(&clean), serde_json::to_string(&clean)) {
                        (Ok(()), Ok(text)) => {
                            out.push_str(&text);
                            out.push('\n');
                        }
                        _ => dropped += 1,
                    }
                }
                _ => dropped += 1,
            }
        }
    }
    (out, dropped)
}

/// Names and sizes under `dir`, never contents. Symbolic links are skipped.
fn list_files(root: &Path, dir: &Path, depth: usize, out: &mut Vec<FileEntry>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            list_files(root, &path, depth + 1, out);
        } else if kind.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = entry.metadata().map_or(0, |m| m.len());
            out.push(FileEntry { path: rel, bytes });
        }
    }
}
