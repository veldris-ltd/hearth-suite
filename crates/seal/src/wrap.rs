//! Wrapping secrets at rest (ADR-HS-008).
//!
//! The identity seed is never written in the clear. It is wrapped under a
//! [`WrapKey`] with AES-256-GCM, either:
//!
//! - a random 256-bit key held by the operating system's secret store
//!   ([`WrapKey::generate`]), or
//! - a key derived from a passphrase with Argon2id at the house parameters
//!   ([`WrapKey::derive`], [`KdfParams::HOUSE`]).
//!
//! The caller passes its serialised header as associated data, so the KDF
//! parameters and format version are authenticated with the ciphertext.
//!
//! These are the only entry points other crates use for at-rest wrapping, so
//! `hearth-seal` stays the single call site of the primitives (`AC-SEC-6`).

use argon2::{Algorithm, Argon2, Params, Version};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::crypto;
use crate::error::{Error, Result};

/// Length of a [`WrapKey`] in bytes.
pub const WRAP_KEY_LEN: usize = 32;
/// Length of the salt [`WrapKey::derive`] expects.
pub const KDF_SALT_LEN: usize = 16;
/// Length of a serialised [`KdfParams`].
pub const KDF_PARAMS_LEN: usize = 13;
/// Parameter version 1: Argon2id v0x13 with explicit memory, time and lanes.
pub const KDF_VERSION_ARGON2ID_V1: u8 = 1;

/// Upper bounds a stored parameter set may ask for. A crafted file cannot make
/// the app allocate more than 1 GiB or spin for long before failing.
const MAX_M_COST_KIB: u32 = 1024 * 1024;
const MAX_T_COST: u32 = 16;
const MAX_P_COST: u32 = 16;

/// Argon2id parameters, with a version byte so later changes can migrate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    /// Parameter-set version ([`KDF_VERSION_ARGON2ID_V1`]).
    pub version: u8,
    /// Memory cost in KiB.
    pub m_cost_kib: u32,
    /// Time cost (passes).
    pub t_cost: u32,
    /// Parallelism (lanes).
    pub p_cost: u32,
}

impl KdfParams {
    /// The house parameters: Argon2id, m = 64 MiB, t = 3, p = 4 (`AC-SEC-15`).
    pub const HOUSE: Self = Self {
        version: KDF_VERSION_ARGON2ID_V1,
        m_cost_kib: 65_536,
        t_cost: 3,
        p_cost: 4,
    };

    /// Serialise as `version || m (u32 LE) || t (u32 LE) || p (u32 LE)`.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; KDF_PARAMS_LEN] {
        let mut out = [0u8; KDF_PARAMS_LEN];
        out[0] = self.version;
        out[1..5].copy_from_slice(&self.m_cost_kib.to_le_bytes());
        out[5..9].copy_from_slice(&self.t_cost.to_le_bytes());
        out[9..13].copy_from_slice(&self.p_cost.to_le_bytes());
        out
    }

    /// Parse a serialised parameter set and check it is one this build supports.
    ///
    /// # Errors
    /// Returns [`Error::InvalidKey`] for an unknown version or out-of-range
    /// values.
    pub fn from_bytes(bytes: &[u8; KDF_PARAMS_LEN]) -> Result<Self> {
        let word = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let params = Self {
            version: bytes[0],
            m_cost_kib: word(1),
            t_cost: word(5),
            p_cost: word(9),
        };
        params.check()?;
        Ok(params)
    }

    fn check(&self) -> Result<()> {
        if self.version != KDF_VERSION_ARGON2ID_V1 {
            return Err(Error::InvalidKey(format!(
                "unsupported KDF parameter version {}",
                self.version
            )));
        }
        let in_range = (8..=MAX_M_COST_KIB).contains(&self.m_cost_kib)
            && (1..=MAX_T_COST).contains(&self.t_cost)
            && (1..=MAX_P_COST).contains(&self.p_cost);
        if in_range {
            Ok(())
        } else {
            Err(Error::InvalidKey("KDF parameters out of range".to_owned()))
        }
    }
}

/// A 256-bit key that wraps a secret at rest. Zeroised on drop (`AC-SEC-16`).
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct WrapKey([u8; WRAP_KEY_LEN]);

impl WrapKey {
    /// A fresh random key from the operating-system CSPRNG.
    ///
    /// # Errors
    /// Returns [`Error::Crypto`] if the RNG fails.
    pub fn generate() -> Result<Self> {
        crypto::random_array::<WRAP_KEY_LEN>().map(Self)
    }

    /// Take ownership of raw key bytes, for example as read back from the OS
    /// secret store. The caller should zeroise its own copy.
    #[must_use]
    pub fn from_bytes(bytes: [u8; WRAP_KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Derive a key from a passphrase with Argon2id.
    ///
    /// # Errors
    /// Returns an error if the parameters are unsupported or Argon2 fails.
    pub fn derive(
        passphrase: &[u8],
        salt: &[u8; KDF_SALT_LEN],
        params: &KdfParams,
    ) -> Result<Self> {
        params.check()?;
        let argon_params = Params::new(
            params.m_cost_kib,
            params.t_cost,
            params.p_cost,
            Some(WRAP_KEY_LEN),
        )
        .map_err(|e| Error::Crypto(format!("argon2 params: {e}")))?;
        let mut key = [0u8; WRAP_KEY_LEN];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params)
            .hash_password_into(passphrase, salt, &mut key)
            .map_err(|e| Error::Crypto(format!("argon2: {e}")))?;
        Ok(Self(key))
    }

    /// The raw key bytes, for handing to the OS secret store.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; WRAP_KEY_LEN] {
        &self.0
    }
}

/// A random salt for [`WrapKey::derive`].
///
/// # Errors
/// Returns [`Error::Crypto`] if the RNG fails.
pub fn random_salt() -> Result<[u8; KDF_SALT_LEN]> {
    crypto::random_array::<KDF_SALT_LEN>()
}

/// Wrap `secret` under `key`, authenticating `aad`. Returns `nonce || ciphertext`.
///
/// # Errors
/// Returns [`Error::Crypto`] if the RNG or encryption fails.
pub fn wrap(key: &WrapKey, secret: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    crypto::aead_seal_aad(&key.0, secret, aad)
}

/// Unwrap a blob produced by [`wrap`]. The plaintext is zeroised on drop.
///
/// # Errors
/// Returns [`Error::Crypto`] if the key or `aad` is wrong or the blob was
/// altered.
pub fn unwrap(key: &WrapKey, blob: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    crypto::aead_open_aad(&key.0, blob, aad).map(Zeroizing::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheap parameters so unit tests stay fast; the house set is tested in
    /// key-manager's `ac_sec_15`.
    const FAST: KdfParams = KdfParams {
        version: KDF_VERSION_ARGON2ID_V1,
        m_cost_kib: 64,
        t_cost: 1,
        p_cost: 1,
    };

    #[test]
    fn house_parameters_are_the_documented_values() {
        assert_eq!(
            (
                KdfParams::HOUSE.m_cost_kib,
                KdfParams::HOUSE.t_cost,
                KdfParams::HOUSE.p_cost
            ),
            (65_536, 3, 4)
        );
        let bytes = KdfParams::HOUSE.to_bytes();
        assert_eq!(KdfParams::from_bytes(&bytes).unwrap(), KdfParams::HOUSE);
    }

    #[test]
    fn unknown_or_extreme_parameters_are_refused() {
        let mut bytes = KdfParams::HOUSE.to_bytes();
        bytes[0] = 2;
        assert!(KdfParams::from_bytes(&bytes).is_err());
        let huge = KdfParams {
            m_cost_kib: u32::MAX,
            ..KdfParams::HOUSE
        };
        assert!(KdfParams::from_bytes(&huge.to_bytes()).is_err());
    }

    #[test]
    fn wrap_round_trips_and_binds_key_and_aad() {
        let key = WrapKey::generate().unwrap();
        let blob = wrap(&key, b"seed bytes", b"header").unwrap();
        assert_eq!(
            unwrap(&key, &blob, b"header").unwrap().as_slice(),
            b"seed bytes"
        );
        assert!(unwrap(&key, &blob, b"other header").is_err());
        assert!(unwrap(&WrapKey::generate().unwrap(), &blob, b"header").is_err());
        let mut tampered = blob.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(unwrap(&key, &tampered, b"header").is_err());
    }

    #[test]
    fn derived_keys_depend_on_passphrase_and_salt() {
        let salt = random_salt().unwrap();
        let a = WrapKey::derive(b"correct horse", &salt, &FAST).unwrap();
        let b = WrapKey::derive(b"correct horse", &salt, &FAST).unwrap();
        let c = WrapKey::derive(b"wrong horse", &salt, &FAST).unwrap();
        let d = WrapKey::derive(b"correct horse", &random_salt().unwrap(), &FAST).unwrap();
        assert_eq!(a.as_bytes(), b.as_bytes());
        assert_ne!(a.as_bytes(), c.as_bytes());
        assert_ne!(a.as_bytes(), d.as_bytes());
    }
}
