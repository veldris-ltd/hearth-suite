//! Identity creation, at-rest protection, recovery, and rotation.
//!
//! The master seed is protected at rest through [`SealedSeed`], which wraps it
//! with `hearth_seal::wrap` (AES-256-GCM under an Argon2id key at the house
//! parameters), so this crate calls no primitive directly (`AC-SEC-6`).

use hkdf::Hkdf;
use sha2::{Digest, Sha256};

use hearth_seal::{Identity, IdentityId, PublicIdentity, SEED_LEN};

use crate::error::{Error, Result};
use crate::recovery::RecoveryPhrase;
use crate::seed::{EpochSeed, MasterSeed, SealedSeed};

/// An identity at rest: public material in the clear, the master seed encrypted.
///
/// The master seed (the private key material) is **never** stored in plaintext
/// (`AC-SEC-8`); only `sealed_seed` is persisted.
#[derive(Clone)]
pub struct EncryptedIdentity {
    /// Stable identity id.
    pub id: IdentityId,
    /// Rotation epoch this keystore's public key corresponds to.
    pub epoch: u32,
    /// Serialized current public identity (for `IDENTITY.pq_public_key`).
    pub public_key: Vec<u8>,
    /// SHA-256 hex of the recovery phrase (for `IDENTITY.recovery_phrase_hash`).
    pub recovery_phrase_hash: String,
    /// The master seed, passphrase-protected (`IDENTITY.pq_private_key_encrypted`).
    pub sealed_seed: SealedSeed,
}

/// An unlocked identity, ready to seal, unseal, and sign.
pub struct UnlockedIdentity {
    master: MasterSeed,
    epoch: u32,
    identity: Identity,
}

impl UnlockedIdentity {
    /// The Seal identity for the current epoch.
    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// The public identity to share with senders.
    pub fn public(&self) -> PublicIdentity {
        self.identity.public()
    }

    /// The stable identity id.
    pub fn id(&self) -> IdentityId {
        self.identity.id()
    }

    /// The current rotation epoch.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }
}

/// Create a brand-new identity: returns the unlocked identity, its at-rest
/// keystore, and the recovery phrase to show the user once.
///
/// # Errors
/// Returns an error if the RNG, key derivation, or encryption fails.
pub fn create(passphrase: &[u8]) -> Result<(UnlockedIdentity, EncryptedIdentity, RecoveryPhrase)> {
    let master = MasterSeed::generate()?;
    let phrase = RecoveryPhrase::from_seed(master.expose())?;
    let unlocked = unlocked_from_master(master, 0)?;
    let encrypted = encrypt_at_rest(&unlocked, passphrase, &phrase)?;
    Ok((unlocked, encrypted, phrase))
}

/// Unlock a stored identity with its passphrase.
///
/// # Errors
/// Returns [`Error::Unlock`] if the passphrase is wrong or the keystore is
/// corrupt.
pub fn unlock(encrypted: &EncryptedIdentity, passphrase: &[u8]) -> Result<UnlockedIdentity> {
    let master = encrypted.sealed_seed.open_with_passphrase(passphrase)?;
    unlocked_from_master(master, encrypted.epoch)
}

/// Restore an identity from its recovery phrase on a clean install, re-encrypting
/// it at rest under `passphrase` (`AC-SEC-7`).
///
/// # Errors
/// Returns an error if the phrase is invalid or re-encryption fails.
pub fn restore(
    phrase: &RecoveryPhrase,
    passphrase: &[u8],
) -> Result<(UnlockedIdentity, EncryptedIdentity)> {
    let master = phrase.to_seed()?;
    let unlocked = unlocked_from_master(master, 0)?;
    let encrypted = encrypt_at_rest(&unlocked, passphrase, phrase)?;
    Ok((unlocked, encrypted))
}

/// Rotate to the next key epoch, producing a fresh public key while remaining
/// recoverable from the same phrase.
///
/// # Errors
/// Returns an error if key derivation or re-encryption fails.
pub fn rotate(
    current: &UnlockedIdentity,
    phrase: &RecoveryPhrase,
    passphrase: &[u8],
) -> Result<(UnlockedIdentity, EncryptedIdentity)> {
    let next_epoch = current.epoch.saturating_add(1);
    let unlocked = unlocked_from_master(current.master.clone(), next_epoch)?;
    let encrypted = encrypt_at_rest(&unlocked, passphrase, phrase)?;
    Ok((unlocked, encrypted))
}

// ---- internals --------------------------------------------------------------

/// Derive the identity for a given epoch from the master seed.
fn unlocked_from_master(master: MasterSeed, epoch: u32) -> Result<UnlockedIdentity> {
    let hk = Hkdf::<Sha256>::new(Some(b"hearth-keymgr-epoch-v1"), master.expose());
    let mut epoch_seed = EpochSeed([0u8; SEED_LEN]);
    hk.expand(&epoch.to_le_bytes(), &mut epoch_seed.0)
        .map_err(|_| Error::Crypto("epoch key derivation".to_owned()))?;
    let identity = Identity::from_seed(epoch_seed.expose())?;
    Ok(UnlockedIdentity {
        master,
        epoch,
        identity,
    })
}

fn encrypt_at_rest(
    unlocked: &UnlockedIdentity,
    passphrase: &[u8],
    phrase: &RecoveryPhrase,
) -> Result<EncryptedIdentity> {
    let sealed_seed = SealedSeed::seal_with_passphrase(&unlocked.master, passphrase)?;

    let mut hasher = Sha256::new();
    hasher.update(phrase.as_str().as_bytes());

    Ok(EncryptedIdentity {
        id: unlocked.id(),
        epoch: unlocked.epoch,
        public_key: unlocked.public().to_bytes(),
        recovery_phrase_hash: hex::encode(hasher.finalize()),
        sealed_seed,
    })
}
