//! The custody abstraction: somewhere outside the data directory that holds the
//! wrapping key.

use std::sync::Mutex;

use hearth_key_manager::WrapKey;

use crate::error::{Error, Result};

/// Holds the [`WrapKey`] that protects the sealed seed.
///
/// Implementations keep the key outside the Hearth Suite data directory, so a
/// copy of that directory alone does not reveal the seed.
pub trait SeedCustody: Send + Sync {
    /// The stored key, or `None` if custody holds none.
    ///
    /// # Errors
    /// Returns an error if the store cannot be read.
    fn load(&self) -> Result<Option<WrapKey>>;

    /// Store `key`, replacing any key already held.
    ///
    /// # Errors
    /// Returns an error if the store cannot be written.
    fn store(&self, key: &WrapKey) -> Result<()>;

    /// Remove the key. Succeeds if there was none.
    ///
    /// # Errors
    /// Returns an error if the store cannot be written.
    fn erase(&self) -> Result<()>;
}

/// In-memory custody for tests and fixtures. The key is zeroised when replaced,
/// erased or dropped. Never use it in a shipping build: the key does not
/// survive a restart.
#[derive(Default)]
pub struct MemoryCustody {
    key: Mutex<Option<WrapKey>>,
}

impl MemoryCustody {
    /// Empty custody.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl SeedCustody for MemoryCustody {
    fn load(&self) -> Result<Option<WrapKey>> {
        let guard = self
            .key
            .lock()
            .map_err(|_| Error::Store("custody lock poisoned".to_owned()))?;
        Ok(guard.as_ref().map(|k| WrapKey::from_bytes(*k.as_bytes())))
    }

    fn store(&self, key: &WrapKey) -> Result<()> {
        let mut guard = self
            .key
            .lock()
            .map_err(|_| Error::Store("custody lock poisoned".to_owned()))?;
        *guard = Some(WrapKey::from_bytes(*key.as_bytes()));
        Ok(())
    }

    fn erase(&self) -> Result<()> {
        let mut guard = self
            .key
            .lock()
            .map_err(|_| Error::Store("custody lock poisoned".to_owned()))?;
        *guard = None;
        Ok(())
    }
}
