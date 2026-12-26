//! The identity files in the data directory and their lifecycle.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use hearth_key_manager::{MasterSeed, SealedSeed, WrapKey};
use zeroize::Zeroizing;

use crate::custody::SeedCustody;
use crate::error::{Error, Result};

/// The sealed seed: ciphertext only, safe on disk.
pub const SEALED_FILE: &str = "identity.sealed";
/// The plaintext seed written by builds before P13.1. Migrated, then destroyed.
pub const LEGACY_FILE: &str = "identity.seed";
const TEMP_FILE: &str = "identity.sealed.tmp";

/// How [`open_or_create`] obtained the seed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// First run: a new identity was created and sealed.
    Created,
    /// The sealed identity was unlocked.
    Loaded,
    /// A plaintext `identity.seed` was wrapped and destroyed (`AC-SEC-14`).
    Migrated,
}

/// The unlocked seed and how it was obtained.
pub struct Opened {
    /// The master seed. Zeroised on drop.
    pub seed: MasterSeed,
    /// Created, loaded or migrated.
    pub origin: Origin,
}

/// Open the identity in `dir`, creating it on first run and migrating a legacy
/// plaintext seed if one is present.
///
/// # Errors
/// Returns an error if custody is unavailable or holds the wrong key, the files
/// cannot be read or written, or a written seed does not verify. On error,
/// nothing that held a usable seed has been deleted.
pub fn open_or_create(dir: &Path, custody: &dyn SeedCustody) -> Result<Opened> {
    let sealed_path = dir.join(SEALED_FILE);
    let legacy_path = dir.join(LEGACY_FILE);

    if sealed_path.exists() {
        let seed = load(dir, custody)?;
        if legacy_path.exists() {
            // A migration stopped after sealing: finish it, but only if the
            // plaintext copy is the same identity.
            let legacy = read_legacy(&legacy_path)?;
            if legacy.expose() != seed.expose() {
                return Err(Error::LegacyConflict);
            }
            shred(&legacy_path)?;
            return Ok(Opened {
                seed,
                origin: Origin::Migrated,
            });
        }
        return Ok(Opened {
            seed,
            origin: Origin::Loaded,
        });
    }

    if legacy_path.exists() {
        let seed = read_legacy(&legacy_path)?;
        write_sealed(dir, custody, &seed)?;
        shred(&legacy_path)?;
        return Ok(Opened {
            seed,
            origin: Origin::Migrated,
        });
    }

    let seed = MasterSeed::generate()?;
    write_sealed(dir, custody, &seed)?;
    Ok(Opened {
        seed,
        origin: Origin::Created,
    })
}

/// Unlock the sealed identity in `dir` with the key in custody.
///
/// # Errors
/// Returns [`Error::KeyMissing`] or [`Error::WrongKey`] if custody cannot open
/// it, or an I/O error if the file cannot be read.
pub fn load(dir: &Path, custody: &dyn SeedCustody) -> Result<MasterSeed> {
    let bytes = fs::read(dir.join(SEALED_FILE))?;
    let sealed = SealedSeed::from_bytes(&bytes)?;
    let key = custody.load()?.ok_or(Error::KeyMissing)?;
    sealed.open_with_key(&key).map_err(|_| Error::WrongKey)
}

/// Seal a seed recovered from the recovery phrase, replacing the identity in
/// `dir` (`AC-SEC-17`). The seed is never written in the clear, and any legacy
/// plaintext seed is destroyed.
///
/// # Errors
/// Returns an error if custody or the data directory cannot be written, or the
/// written seed does not verify.
pub fn store_restored(dir: &Path, custody: &dyn SeedCustody, seed: &MasterSeed) -> Result<()> {
    write_sealed(dir, custody, seed)?;
    let legacy_path = dir.join(LEGACY_FILE);
    if legacy_path.exists() {
        shred(&legacy_path)?;
    }
    Ok(())
}

// ---- internals --------------------------------------------------------------

/// The key in custody, or a new one stored there. Reusing an existing key
/// means a crash can never leave `identity.sealed` under a key custody has
/// since replaced.
fn custody_key(custody: &dyn SeedCustody) -> Result<WrapKey> {
    if let Some(key) = custody.load()? {
        return Ok(key);
    }
    let key = WrapKey::generate().map_err(hearth_key_manager::Error::from)?;
    custody.store(&key)?;
    match custody.load()? {
        Some(stored) if stored.as_bytes() == key.as_bytes() => Ok(key),
        _ => Err(Error::Store(
            "the system keyring did not keep the key".to_owned(),
        )),
    }
}

/// Seal `seed`, write it atomically, then read it back through custody and
/// check it before anything else is changed.
fn write_sealed(dir: &Path, custody: &dyn SeedCustody, seed: &MasterSeed) -> Result<()> {
    fs::create_dir_all(dir)?;
    let key = custody_key(custody)?;
    let sealed = SealedSeed::seal_with_key(seed, &key)?;
    drop(key);

    let temp = dir.join(TEMP_FILE);
    {
        let mut file = File::create(&temp)?;
        file.write_all(&sealed.to_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&temp, dir.join(SEALED_FILE))?;
    sync_dir(dir);

    let verified = load(dir, custody).map_err(|_| Error::VerifyFailed)?;
    if verified.expose() == seed.expose() {
        Ok(())
    } else {
        Err(Error::VerifyFailed)
    }
}

fn read_legacy(path: &Path) -> Result<MasterSeed> {
    let bytes = Zeroizing::new(fs::read(path)?);
    MasterSeed::from_slice(&bytes).map_err(|_| Error::LegacyMalformed)
}

/// Overwrite a file with random bytes, flush it to disk, then delete it.
///
/// Best effort against recovery: copy-on-write file systems and SSD wear
/// levelling can keep old blocks. ADR-HS-008 records this limit.
fn shred(path: &Path) -> Result<()> {
    let len = usize::try_from(fs::metadata(path)?.len())
        .unwrap_or(usize::MAX)
        .max(32);
    let mut noise = Zeroizing::new(vec![0u8; len.min(1 << 20)]);
    getrandom::fill(&mut noise).map_err(|e| Error::Store(format!("rng: {e}")))?;
    {
        let mut file = OpenOptions::new().write(true).open(path)?;
        file.write_all(&noise)?;
        file.sync_all()?;
    }
    fs::remove_file(path)?;
    if let Some(parent) = path.parent() {
        sync_dir(parent);
    }
    Ok(())
}

/// Flush a directory entry change (rename, delete) where the platform allows.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}
