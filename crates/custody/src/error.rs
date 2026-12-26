//! Errors for seed custody.

/// Errors from seed custody and the identity files.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The data directory could not be read or written.
    #[error("identity file error: {0}")]
    Io(#[from] std::io::Error),

    /// Wrapping or unwrapping the seed failed.
    #[error("key manager error: {0}")]
    KeyManager(#[from] hearth_key_manager::Error),

    /// No OS secret store is reachable (for example Linux without a running
    /// Secret Service). Hearth Suite refuses to start rather than store the
    /// seed in the clear.
    #[error("no system keyring is available: {0}")]
    StoreUnavailable(String),

    /// The OS secret store refused a read or write.
    #[error("system keyring error: {0}")]
    Store(String),

    /// `identity.sealed` exists but custody holds no key for it, for example
    /// after the OS credential was deleted. Restore from the recovery phrase.
    #[error("the key that protects this identity is missing from the system keyring")]
    KeyMissing,

    /// The key in custody does not open `identity.sealed`.
    #[error("the system keyring holds a key that does not open this identity")]
    WrongKey,

    /// A legacy `identity.seed` is not 32 bytes.
    #[error("the legacy identity.seed file is not a 32-byte seed")]
    LegacyMalformed,

    /// A legacy `identity.seed` and `identity.sealed` both exist and hold
    /// different seeds. Nothing is deleted.
    #[error("identity.seed and identity.sealed hold different identities")]
    LegacyConflict,

    /// The sealed seed read back from disk did not match what was written.
    #[error("the sealed identity did not verify after writing")]
    VerifyFailed,
}

impl Error {
    /// A message for the user, in plain words, with what to do next.
    #[must_use]
    pub fn user_message(&self) -> String {
        match self {
            Self::StoreUnavailable(_) => {
                "Hearth Suite keeps the key to your identity in your system keyring, \
                 and none is available. On Linux, install and unlock a Secret Service keyring \
                 (GNOME Keyring or KWallet), then start Hearth Suite again. Hearth Suite will \
                 not store your identity unprotected."
                    .to_owned()
            }
            Self::KeyMissing | Self::WrongKey => {
                "Hearth Suite cannot unlock your identity on this device: \
                 the key in your system keyring is missing or does not match. Your documents \
                 are safe. Restore your identity with your 24-word recovery phrase."
                    .to_owned()
            }
            Self::LegacyConflict => {
                "Hearth Suite found two different identities in its data folder and \
                 has changed nothing. Export diagnostics from Help and report this."
                    .to_owned()
            }
            other => format!("Hearth Suite could not open your identity: {other}"),
        }
    }
}

/// A convenient `Result` alias for this crate.
pub type Result<T> = std::result::Result<T, Error>;
