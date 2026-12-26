//! The master seed and its at-rest form (ADR-HS-008).
//!
//! [`MasterSeed`] is the 32-byte root of a user's identity. It lives in memory
//! only, is zeroised on drop, and reaches disk only as a [`SealedSeed`]:
//!
//! - [`Protection::Custody`]: wrapped under a random [`WrapKey`] that the
//!   operating system's secret store holds (Windows Credential Manager, macOS
//!   Keychain, Linux Secret Service). The disk holds ciphertext only.
//! - [`Protection::Passphrase`]: wrapped under a key derived from a passphrase
//!   with Argon2id at [`KdfParams::HOUSE`] (`AC-SEC-15`). This is the fallback
//!   where no OS secret store is available.
//!
//! # Format (version 1)
//!
//! ```text
//! "HSSD" | format u8 = 1 | mode u8 | [kdf params (13) | salt (16)] | nonce (12) | ciphertext+tag
//! ```
//!
//! The KDF block is present only in passphrase mode. Everything before the
//! nonce is authenticated as AES-256-GCM associated data, so changing the mode
//! or the parameters makes the blob fail to open.

use hearth_seal::wrap::{self, KdfParams, WrapKey, KDF_PARAMS_LEN, KDF_SALT_LEN};
use hearth_seal::SEED_LEN;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::{Error, Result};

const MAGIC: &[u8; 4] = b"HSSD";
const FORMAT_V1: u8 = 1;
const MODE_CUSTODY: u8 = 1;
const MODE_PASSPHRASE: u8 = 2;
const PREFIX_LEN: usize = MAGIC.len() + 2;

/// The 32-byte master identity seed. Zeroised on drop (`AC-SEC-16`).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct MasterSeed([u8; SEED_LEN]);

impl MasterSeed {
    /// A fresh random seed from the operating-system CSPRNG.
    ///
    /// # Errors
    /// Returns [`Error::Crypto`] if the RNG fails.
    pub fn generate() -> Result<Self> {
        let mut seed = [0u8; SEED_LEN];
        getrandom::fill(&mut seed).map_err(|e| Error::Crypto(format!("rng: {e}")))?;
        Ok(Self(seed))
    }

    /// Take ownership of raw seed bytes. The caller should zeroise its copy.
    #[must_use]
    pub fn from_bytes(bytes: [u8; SEED_LEN]) -> Self {
        Self(bytes)
    }

    /// Copy a seed out of a slice, for example a legacy `identity.seed` file.
    ///
    /// # Errors
    /// Returns [`Error::Crypto`] if the slice is not exactly 32 bytes.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        <[u8; SEED_LEN]>::try_from(bytes)
            .map(Self)
            .map_err(|_| Error::Crypto("a master seed is 32 bytes".to_owned()))
    }

    /// The raw seed, for deriving keys. Do not copy it into long-lived storage.
    #[must_use]
    pub fn expose(&self) -> &[u8; SEED_LEN] {
        &self.0
    }
}

impl core::fmt::Debug for MasterSeed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MasterSeed(redacted)")
    }
}

/// A per-epoch seed derived from the [`MasterSeed`]. Zeroised on drop
/// (`AC-SEC-16`).
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct EpochSeed(pub(crate) [u8; SEED_LEN]);

impl EpochSeed {
    /// The raw epoch seed.
    #[must_use]
    pub fn expose(&self) -> &[u8; SEED_LEN] {
        &self.0
    }
}

/// How a [`SealedSeed`] is protected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    /// Wrapped under a random key held by the OS secret store.
    Custody,
    /// Wrapped under a passphrase-derived key.
    Passphrase {
        /// The Argon2id parameters used, read back from the blob.
        params: KdfParams,
        /// The Argon2id salt.
        salt: [u8; KDF_SALT_LEN],
    },
}

/// A [`MasterSeed`] encrypted for storage. Safe to write to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedSeed {
    protection: Protection,
    blob: Vec<u8>,
}

impl SealedSeed {
    /// Wrap `seed` under a key held by the OS secret store.
    ///
    /// # Errors
    /// Returns an error if the RNG or encryption fails.
    pub fn seal_with_key(seed: &MasterSeed, key: &WrapKey) -> Result<Self> {
        Self::seal(seed, key, Protection::Custody)
    }

    /// Wrap `seed` under `passphrase` with Argon2id at [`KdfParams::HOUSE`].
    ///
    /// # Errors
    /// Returns an error if the RNG, key derivation, or encryption fails.
    pub fn seal_with_passphrase(seed: &MasterSeed, passphrase: &[u8]) -> Result<Self> {
        let params = KdfParams::HOUSE;
        let salt = wrap::random_salt()?;
        let key = WrapKey::derive(passphrase, &salt, &params)?;
        Self::seal(seed, &key, Protection::Passphrase { params, salt })
    }

    /// Open a custody-protected seed with the key from the OS secret store.
    ///
    /// # Errors
    /// Returns [`Error::Unlock`] if the key is wrong, the blob was altered, or
    /// the seed is passphrase-protected.
    pub fn open_with_key(&self, key: &WrapKey) -> Result<MasterSeed> {
        if self.protection != Protection::Custody {
            return Err(Error::Unlock);
        }
        self.open(key)
    }

    /// Open a passphrase-protected seed, using the parameters stored in it.
    ///
    /// # Errors
    /// Returns [`Error::Unlock`] if the passphrase is wrong, the blob was
    /// altered, or the seed is custody-protected.
    pub fn open_with_passphrase(&self, passphrase: &[u8]) -> Result<MasterSeed> {
        let Protection::Passphrase { params, salt } = self.protection else {
            return Err(Error::Unlock);
        };
        let key = WrapKey::derive(passphrase, &salt, &params)?;
        self.open(&key)
    }

    /// How this seed is protected.
    #[must_use]
    pub fn protection(&self) -> Protection {
        self.protection
    }

    /// The Argon2id parameters, if passphrase-protected.
    #[must_use]
    pub fn kdf_params(&self) -> Option<KdfParams> {
        match self.protection {
            Protection::Passphrase { params, .. } => Some(params),
            Protection::Custody => None,
        }
    }

    /// Serialise for storage.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = header(self.protection);
        out.extend_from_slice(&self.blob);
        out
    }

    /// Parse a stored blob. Authenticity is checked when it is opened.
    ///
    /// # Errors
    /// Returns [`Error::Crypto`] if the bytes are not a supported sealed seed.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let malformed = || Error::Crypto("not a Hearth Suite sealed seed".to_owned());
        if bytes.len() < PREFIX_LEN || &bytes[..4] != MAGIC || bytes[4] != FORMAT_V1 {
            return Err(malformed());
        }
        let (protection, rest) = match bytes[5] {
            MODE_CUSTODY => (Protection::Custody, &bytes[PREFIX_LEN..]),
            MODE_PASSPHRASE => {
                let kdf_end = PREFIX_LEN + KDF_PARAMS_LEN;
                let salt_end = kdf_end + KDF_SALT_LEN;
                if bytes.len() < salt_end {
                    return Err(malformed());
                }
                let params_bytes: &[u8; KDF_PARAMS_LEN] = bytes[PREFIX_LEN..kdf_end]
                    .try_into()
                    .map_err(|_| malformed())?;
                let params = KdfParams::from_bytes(params_bytes)?;
                let salt = bytes[kdf_end..salt_end]
                    .try_into()
                    .map_err(|_| malformed())?;
                (Protection::Passphrase { params, salt }, &bytes[salt_end..])
            }
            _ => return Err(malformed()),
        };
        Ok(Self {
            protection,
            blob: rest.to_vec(),
        })
    }

    fn seal(seed: &MasterSeed, key: &WrapKey, protection: Protection) -> Result<Self> {
        let blob = wrap::wrap(key, seed.expose(), &header(protection))?;
        Ok(Self { protection, blob })
    }

    fn open(&self, key: &WrapKey) -> Result<MasterSeed> {
        let plain =
            wrap::unwrap(key, &self.blob, &header(self.protection)).map_err(|_| Error::Unlock)?;
        MasterSeed::from_slice(&plain).map_err(|_| Error::Unlock)
    }
}

/// The authenticated header: magic, format, mode and (for passphrases) the KDF
/// parameters and salt.
fn header(protection: Protection) -> Vec<u8> {
    let mut out = Vec::with_capacity(PREFIX_LEN + KDF_PARAMS_LEN + KDF_SALT_LEN);
    out.extend_from_slice(MAGIC);
    out.push(FORMAT_V1);
    match protection {
        Protection::Custody => out.push(MODE_CUSTODY),
        Protection::Passphrase { params, salt } => {
            out.push(MODE_PASSPHRASE);
            out.extend_from_slice(&params.to_bytes());
            out.extend_from_slice(&salt);
        }
    }
    out
}
