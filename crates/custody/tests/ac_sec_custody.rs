//! AC-SEC-13 (no seed in the clear), AC-SEC-14 (legacy seed migrated) and
//! AC-SEC-17 (restore through custody). ADR-HS-008.
//!
//! These run on every CI operating system with in-memory custody. The OS store
//! backend has its own opt-in test at the bottom.

use std::fs;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use hearth_custody::{
    load, open_or_create, store_restored, Error, MasterSeed, MemoryCustody, Origin, SeedCustody,
    WrapKey, LEGACY_FILE, SEALED_FILE,
};
use hearth_key_manager::RecoveryPhrase;
use hearth_seal::{seal, unseal, Identity};

/// A fixed fixture seed, so every encoding of it can be searched for.
const FIXTURE_SEED: [u8; 32] = [
    0xA7, 0x3C, 0x51, 0x9E, 0x02, 0xD4, 0x6B, 0xF0, 0x18, 0x8D, 0x27, 0xC5, 0x7A, 0x33, 0xE9, 0x40,
    0x91, 0x5F, 0x0C, 0xB2, 0x66, 0xDE, 0x14, 0x87, 0x3B, 0xA0, 0x59, 0xCF, 0x22, 0x7E, 0xE5, 0x08,
];

/// Every file under `dir`, recursively.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// Assert `secret` appears under `dir` in none of its likely encodings.
fn assert_absent(dir: &Path, secret: &[u8], what: &str) {
    let needles: Vec<Vec<u8>> = vec![
        secret.to_vec(),
        hex::encode(secret).into_bytes(),
        hex::encode_upper(secret).into_bytes(),
        STANDARD.encode(secret).into_bytes(),
        URL_SAFE_NO_PAD.encode(secret).into_bytes(),
    ];
    for file in files_under(dir) {
        let bytes = fs::read(&file).unwrap();
        for needle in &needles {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle.as_slice()),
                "{what} found in {}",
                file.display()
            );
        }
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = files_under(dir)
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn public_key(seed: &[u8; 32]) -> Vec<u8> {
    Identity::from_seed(seed).unwrap().public().to_bytes()
}

#[test]
fn ac_sec_13_first_run_leaves_no_seed_bytes_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let custody = MemoryCustody::new();

    let opened = open_or_create(dir.path(), &custody).unwrap();
    assert_eq!(opened.origin, Origin::Created);
    assert_eq!(names(dir.path()), vec![SEALED_FILE.to_owned()]);
    assert_absent(dir.path(), opened.seed.expose(), "the seed");

    // Under option B custody holds only the wrapping key, and that key is not
    // on disk either.
    let key = custody.load().unwrap().expect("custody holds the key");
    assert_absent(dir.path(), key.as_bytes(), "the wrapping key");

    // A relaunch unlocks the same identity.
    let again = open_or_create(dir.path(), &custody).unwrap();
    assert_eq!(again.origin, Origin::Loaded);
    assert_eq!(again.seed.expose(), opened.seed.expose());
}

#[test]
fn ac_sec_13_fixture_seed_is_found_nowhere_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let custody = MemoryCustody::new();
    store_restored(dir.path(), &custody, &MasterSeed::from_bytes(FIXTURE_SEED)).unwrap();
    assert_eq!(names(dir.path()), vec![SEALED_FILE.to_owned()]);
    assert_absent(dir.path(), &FIXTURE_SEED, "the fixture seed");
    assert_eq!(load(dir.path(), &custody).unwrap().expose(), &FIXTURE_SEED);
}

#[test]
fn ac_sec_14_legacy_plaintext_seed_is_migrated_and_destroyed() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(LEGACY_FILE), FIXTURE_SEED).unwrap();
    let before = public_key(&FIXTURE_SEED);
    let custody = MemoryCustody::new();

    let opened = open_or_create(dir.path(), &custody).unwrap();
    assert_eq!(opened.origin, Origin::Migrated);
    // The identity is unchanged.
    assert_eq!(opened.seed.expose(), &FIXTURE_SEED);
    assert_eq!(public_key(opened.seed.expose()), before);
    // The plaintext file is gone and the seed is nowhere on disk.
    assert!(!dir.path().join(LEGACY_FILE).exists());
    assert_eq!(names(dir.path()), vec![SEALED_FILE.to_owned()]);
    assert_absent(dir.path(), &FIXTURE_SEED, "the migrated seed");

    // The next launch loads it from custody.
    let again = open_or_create(dir.path(), &custody).unwrap();
    assert_eq!(again.origin, Origin::Loaded);
    assert_eq!(again.seed.expose(), &FIXTURE_SEED);
}

#[test]
fn ac_sec_14_an_interrupted_migration_is_finished() {
    let dir = tempfile::tempdir().unwrap();
    let custody = MemoryCustody::new();
    store_restored(dir.path(), &custody, &MasterSeed::from_bytes(FIXTURE_SEED)).unwrap();
    // The process stopped after sealing, before the plaintext was destroyed.
    fs::write(dir.path().join(LEGACY_FILE), FIXTURE_SEED).unwrap();

    let opened = open_or_create(dir.path(), &custody).unwrap();
    assert_eq!(opened.origin, Origin::Migrated);
    assert!(!dir.path().join(LEGACY_FILE).exists());
    assert_absent(dir.path(), &FIXTURE_SEED, "the seed");
}

#[test]
fn ac_sec_14_conflicting_or_malformed_legacy_files_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let custody = MemoryCustody::new();
    store_restored(dir.path(), &custody, &MasterSeed::from_bytes(FIXTURE_SEED)).unwrap();
    fs::write(dir.path().join(LEGACY_FILE), [1u8; 32]).unwrap();
    assert!(matches!(
        open_or_create(dir.path(), &custody),
        Err(Error::LegacyConflict)
    ));
    assert!(dir.path().join(LEGACY_FILE).exists(), "nothing is deleted");

    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join(LEGACY_FILE), b"not a seed").unwrap();
    assert!(matches!(
        open_or_create(other.path(), &MemoryCustody::new()),
        Err(Error::LegacyMalformed)
    ));
    assert!(other.path().join(LEGACY_FILE).exists());
    assert!(!other.path().join(SEALED_FILE).exists());
}

#[test]
fn ac_sec_17_restore_on_a_fresh_profile_rebuilds_the_identity_and_opens_a_bundle() {
    // The original device: an identity seals a Bundle to itself.
    let original = Identity::from_seed(&FIXTURE_SEED).unwrap();
    let sealed = seal(
        b"manifest",
        b"exported bundle content",
        &[original.public()],
        &original,
    )
    .unwrap();
    let words = RecoveryPhrase::from_seed(&FIXTURE_SEED).unwrap();

    // A fresh profile: empty data directory, empty custody.
    let dir = tempfile::tempdir().unwrap();
    let custody = MemoryCustody::new();
    let seed = RecoveryPhrase::parse(words.as_str())
        .unwrap()
        .to_seed()
        .unwrap();
    store_restored(dir.path(), &custody, &seed).unwrap();
    drop(seed);

    let reopened = open_or_create(dir.path(), &custody).unwrap();
    assert_eq!(reopened.origin, Origin::Loaded);
    let restored = Identity::from_seed(reopened.seed.expose()).unwrap();
    assert_eq!(restored.public().to_bytes(), original.public().to_bytes());
    assert_eq!(
        unseal(&sealed, &restored).unwrap(),
        b"exported bundle content"
    );
    // And no file holds the seed.
    assert_absent(dir.path(), &FIXTURE_SEED, "the restored seed");
}

#[test]
fn restore_replaces_an_existing_identity_under_the_same_custody_key() {
    let dir = tempfile::tempdir().unwrap();
    let custody = MemoryCustody::new();
    let first = open_or_create(dir.path(), &custody).unwrap();
    let key_before = custody.load().unwrap().unwrap();

    store_restored(dir.path(), &custody, &MasterSeed::from_bytes(FIXTURE_SEED)).unwrap();
    assert_eq!(load(dir.path(), &custody).unwrap().expose(), &FIXTURE_SEED);
    assert_ne!(first.seed.expose(), &FIXTURE_SEED);
    let key_after = custody.load().unwrap().unwrap();
    assert_eq!(key_before.as_bytes(), key_after.as_bytes());
}

#[test]
fn a_missing_or_wrong_custody_key_refuses_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let custody = MemoryCustody::new();
    open_or_create(dir.path(), &custody).unwrap();
    let sealed_before = fs::read(dir.path().join(SEALED_FILE)).unwrap();

    custody.erase().unwrap();
    assert!(matches!(
        open_or_create(dir.path(), &custody),
        Err(Error::KeyMissing)
    ));

    custody.store(&WrapKey::generate().unwrap()).unwrap();
    assert!(matches!(
        open_or_create(dir.path(), &custody),
        Err(Error::WrongKey)
    ));

    assert_eq!(
        fs::read(dir.path().join(SEALED_FILE)).unwrap(),
        sealed_before
    );
}

#[test]
fn user_messages_never_suggest_storing_the_seed_unprotected() {
    let message = Error::StoreUnavailable("no D-Bus".to_owned()).user_message();
    assert!(message.contains("will not store your identity unprotected"));
    assert!(Error::KeyMissing.user_message().contains("recovery phrase"));
}
