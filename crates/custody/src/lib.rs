//! Identity seed custody for Hearth Suite (ADR-HS-008, P13.1).
//!
//! The 32-byte identity seed never touches disk in the clear. On disk the data
//! directory holds `identity.sealed`, a [`SealedSeed`] wrapped with AES-256-GCM
//! under a random 256-bit [`WrapKey`]. The operating system's secret store
//! holds that key, and only that key:
//!
//! | Platform | Store |
//! |---|---|
//! | Windows | Credential Manager (DPAPI, per user) |
//! | macOS | Keychain (login keychain) |
//! | Linux | Secret Service over D-Bus (GNOME Keyring, KWallet) |
//!
//! This crate holds the platform-neutral part: the [`SeedCustody`] trait, the
//! identity file lifecycle and an in-memory custody for tests. The OS store
//! backend lives in the desktop shell (`apps/desktop/src-tauri/src/keystore.rs`),
//! so the core workspace does not depend on platform stores or D-Bus. Where no
//! secret store is reachable it refuses with [`Error::StoreUnavailable`]; there
//! is no plaintext fallback. The documented fallback is a passphrase-protected
//! seed ([`SealedSeed::seal_with_passphrase`], Argon2id at the house
//! parameters).
//!
//! [`open_or_create`] also migrates a plaintext `identity.seed` left by an
//! earlier build: it wraps the seed, reads the result back and checks it, then
//! overwrites the old file with random bytes, flushes it and deletes it
//! (`AC-SEC-14`).

mod custody;
mod error;
mod files;

pub use custody::{MemoryCustody, SeedCustody};
pub use error::{Error, Result};
pub use files::{load, open_or_create, store_restored, Opened, Origin, LEGACY_FILE, SEALED_FILE};
pub use hearth_key_manager::{MasterSeed, SealedSeed, WrapKey};
