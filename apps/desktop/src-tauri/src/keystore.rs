//! Identity seed custody for the desktop client (P13.1, ADR-HS-008).
//!
//! The seed is wrapped under a random key held by the OS secret store, through
//! the [`hearth_custody::SeedCustody`] trait (load, store, erase). This module
//! implements it as [`OsCustody`]; the file lifecycle and migration live in
//! `crates/custody`, where CI tests them on every OS:
//!
//! - Windows: Credential Manager.
//! - macOS: Keychain.
//! - Linux: Secret Service (GNOME Keyring, KWallet).
//!
//! The data directory holds only `identity.sealed` (ciphertext). Where no
//! secret store answers, start-up stops with a message and nothing is written:
//! there is no plaintext fallback. The documented fallback, a passphrase-
//! protected seed with the house Argon2id parameters, is supported by
//! `hearth_key_manager::SealedSeed` and gets its UI with the Linux release.

use std::path::Path;

use std::sync::Arc;

use hearth_custody::MasterSeed;
pub use hearth_custody::{Error, Opened, Origin, SeedCustody};
use hearth_key_manager::{RecoveryPhrase, WrapKey};
use keyring_core::{CredentialStore, Entry, Error as StoreError};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Error>;

/// Connect to the platform's secret store.
///
/// # Errors
/// Returns [`Error::StoreUnavailable`] when there is none.
pub fn os_custody() -> Result<Box<dyn SeedCustody>> {
    Ok(Box::new(OsCustody::open()?))
}

/// Open the identity in `dir`, creating it on first run and migrating a
/// plaintext `identity.seed` from an earlier build.
///
/// # Errors
/// See [`hearth_custody::open_or_create`].
pub fn open_identity(dir: &Path, custody: &dyn SeedCustody) -> Result<Opened> {
    hearth_custody::open_or_create(dir, custody)
}

/// Seal a restored seed under custody. The seed never reaches a file.
///
/// # Errors
/// See [`hearth_custody::store_restored`].
pub fn store_restored(dir: &Path, custody: &dyn SeedCustody, seed: &MasterSeed) -> Result<()> {
    hearth_custody::store_restored(dir, custody, seed)
}

/// Re-derive the recovery phrase from the sealed seed, for Settings > Recovery
/// when the user asks to see it. The seed and words are zeroised on drop; the
/// core itself no longer holds the phrase after onboarding.
///
/// # Errors
/// Returns an error if custody cannot open the sealed seed.
pub fn reveal_phrase(dir: &Path, custody: &dyn SeedCustody) -> Result<Zeroizing<String>> {
    let seed = hearth_custody::load(dir, custody)?;
    let phrase = RecoveryPhrase::from_seed(seed.expose())?;
    Ok(Zeroizing::new(phrase.as_str().to_owned()))
}

// ---- OS secret store backend -------------------------------------------------
/// The service name the key is filed under in the OS store.
const SERVICE: &str = "app.hearth-suite.identity";
/// The account name the key is filed under. One identity per OS user.
const ACCOUNT: &str = "seed-wrapping-key";

/// Custody in the operating system's secret store.
pub struct OsCustody {
    entry: Entry,
}

impl OsCustody {
    /// Connect to the platform's secret store and check it answers.
    ///
    /// # Errors
    /// Returns [`Error::StoreUnavailable`] if there is no usable store, for
    /// example Linux without a running Secret Service.
    pub fn open() -> Result<Self> {
        Self::open_as(SERVICE, ACCOUNT)
    }

    /// As [`open`](Self::open), filed under a different service and account.
    /// Used by tests so they never touch a real identity's key.
    ///
    /// # Errors
    /// Returns [`Error::StoreUnavailable`] if there is no usable store.
    fn open_as(service: &str, account: &str) -> Result<Self> {
        let store = platform_store()?;
        let entry = Entry::new_in_store(&store, service, account)
            .map_err(|e| Error::StoreUnavailable(e.to_string()))?;
        let custody = Self { entry };
        // Probe: a missing entry is fine, anything else means no usable store.
        match custody.entry.get_secret() {
            Ok(mut secret) => {
                zeroize::Zeroize::zeroize(&mut secret);
                Ok(custody)
            }
            Err(StoreError::NoEntry) => Ok(custody),
            Err(e) => Err(Error::StoreUnavailable(e.to_string())),
        }
    }
}

impl SeedCustody for OsCustody {
    fn load(&self) -> Result<Option<WrapKey>> {
        match self.entry.get_secret() {
            Ok(secret) => {
                let secret = Zeroizing::new(secret);
                let bytes: [u8; 32] = secret
                    .as_slice()
                    .try_into()
                    .map_err(|_| Error::Store("the stored key has the wrong length".to_owned()))?;
                Ok(Some(WrapKey::from_bytes(bytes)))
            }
            Err(StoreError::NoEntry) => Ok(None),
            Err(e) => Err(Error::Store(e.to_string())),
        }
    }

    fn store(&self, key: &WrapKey) -> Result<()> {
        self.entry
            .set_secret(key.as_bytes())
            .map_err(|e| Error::Store(e.to_string()))
    }

    fn erase(&self) -> Result<()> {
        match self.entry.delete_credential() {
            Ok(()) | Err(StoreError::NoEntry) => Ok(()),
            Err(e) => Err(Error::Store(e.to_string())),
        }
    }
}

#[cfg(target_os = "windows")]
fn platform_store() -> Result<Arc<CredentialStore>> {
    let store = windows_native_keyring_store::Store::new()
        .map_err(|e| Error::StoreUnavailable(e.to_string()))?;
    Ok(store)
}

#[cfg(target_os = "macos")]
fn platform_store() -> Result<Arc<CredentialStore>> {
    let store = apple_native_keyring_store::keychain::Store::new()
        .map_err(|e| Error::StoreUnavailable(e.to_string()))?;
    Ok(store)
}

#[cfg(target_os = "linux")]
fn platform_store() -> Result<Arc<CredentialStore>> {
    let store = zbus_secret_service_keyring_store::Store::new()
        .map_err(|e| Error::StoreUnavailable(e.to_string()))?;
    Ok(store)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn platform_store() -> Result<Arc<CredentialStore>> {
    Err(Error::StoreUnavailable(
        "no supported secret store on this platform".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real OS store. Opt-in, because machines differ in whether a keyring
    /// is unlocked: set `HEARTH_TEST_OS_CUSTODY=1` where one is.
    #[test]
    fn os_store_round_trips_a_key_under_a_test_entry() {
        if std::env::var("HEARTH_TEST_OS_CUSTODY").as_deref() != Ok("1") {
            eprintln!("skipped: set HEARTH_TEST_OS_CUSTODY=1 to test the OS secret store");
            return;
        }
        let account = format!("test-{}", std::process::id());
        let custody = OsCustody::open_as("app.hearth-suite.test", &account).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let seed = MasterSeed::from_bytes([0x5A; 32]);
        store_restored(&dir, &custody, &seed).unwrap();
        assert_eq!(
            hearth_custody::load(&dir, &custody).unwrap().expose(),
            seed.expose()
        );
        let on_disk = std::fs::read(dir.join(hearth_custody::SEALED_FILE)).unwrap();
        assert!(!on_disk.windows(32).any(|w| w == seed.expose()));
        custody.erase().unwrap();
        assert!(custody.load().unwrap().is_none());
    }
}
