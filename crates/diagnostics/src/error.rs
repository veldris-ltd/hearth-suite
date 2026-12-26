//! Diagnostics errors.

/// A diagnostics error.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Reading the data directory or writing the log failed.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// A JSON (de)serialisation error.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// An event or log line failed the redaction guard (AC-OBS-2).
    #[error("redaction guard: {0}")]
    Unsafe(#[from] hearth_observability::Error),

    /// An archive entry is too large for a ZIP without ZIP64 (4 GiB).
    #[error("archive entry {0:?} is too large")]
    TooLarge(String),
}

/// Diagnostics result alias.
pub type Result<T> = std::result::Result<T, Error>;
