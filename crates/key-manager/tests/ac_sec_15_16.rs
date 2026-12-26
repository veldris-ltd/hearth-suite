//! AC-SEC-15 (house Argon2id parameters) and AC-SEC-16 (secrets zeroised).
//! ADR-HS-008.

use hearth_key_manager::{
    create, unlock, EpochSeed, KdfParams, MasterSeed, Protection, RecoveryPhrase, SealedSeed,
    WrapKey,
};
use zeroize::ZeroizeOnDrop;

/// AC-SEC-16: compile-time assertion. If any of these types stops zeroising on
/// drop, this file no longer compiles.
const fn assert_zeroize_on_drop<T: ZeroizeOnDrop>() {}
const _: () = {
    assert_zeroize_on_drop::<MasterSeed>(); // the seed
    assert_zeroize_on_drop::<WrapKey>(); // the master (wrapping) key
    assert_zeroize_on_drop::<EpochSeed>(); // the epoch key
    assert_zeroize_on_drop::<RecoveryPhrase>(); // the recovery phrase
};

#[test]
fn ac_sec_16_secret_types_zeroise_on_drop() {
    // The assertions above run at compile time; this test documents them in
    // the test report under the AC name.
    assert_zeroize_on_drop::<MasterSeed>();
}

/// AC-SEC-15: key-manager derives a key, and the parameters read back from the
/// stored blob are m = 65536 KiB, t = 3, p = 4 with a version byte.
#[test]
fn ac_sec_15_stored_blob_records_house_argon2id_parameters() {
    let (_unlocked, encrypted, _phrase) = create(b"a long passphrase").unwrap();
    let stored = encrypted.sealed_seed.to_bytes();

    let read_back = SealedSeed::from_bytes(&stored).unwrap();
    let params = read_back
        .kdf_params()
        .expect("passphrase blob carries KDF params");
    assert_eq!(params, KdfParams::HOUSE);
    assert_eq!(
        (
            params.version,
            params.m_cost_kib,
            params.t_cost,
            params.p_cost
        ),
        (1, 65_536, 3, 4)
    );

    // The raw bytes hold the version byte and the three parameters in order.
    assert_eq!(&stored[..6], b"HSSD\x01\x02");
    assert_eq!(stored[6], 1, "KDF parameter version byte");
    assert_eq!(&stored[7..11], &65_536u32.to_le_bytes());
    assert_eq!(&stored[11..15], &3u32.to_le_bytes());
    assert_eq!(&stored[15..19], &4u32.to_le_bytes());

    // And the stored form unlocks with the right passphrase only.
    let restored_identity = hearth_key_manager::EncryptedIdentity {
        sealed_seed: read_back,
        ..encrypted.clone()
    };
    assert!(unlock(&restored_identity, b"a long passphrase").is_ok());
    assert!(unlock(&restored_identity, b"wrong").is_err());
}

#[test]
fn ac_sec_15_parameters_are_authenticated_with_the_ciphertext() {
    let seed = MasterSeed::generate().unwrap();
    let sealed = SealedSeed::seal_with_passphrase(&seed, b"pass").unwrap();
    let mut bytes = sealed.to_bytes();
    // Weaken t from 3 to 2: still a valid parameter set, but the header is
    // associated data, so the blob must refuse to open.
    bytes[11] = 2;
    let altered = SealedSeed::from_bytes(&bytes).unwrap();
    assert!(altered.open_with_passphrase(b"pass").is_err());
    assert_eq!(
        sealed.open_with_passphrase(b"pass").unwrap().expose(),
        seed.expose()
    );
}

#[test]
fn custody_blob_round_trips_and_holds_no_seed_bytes() {
    let seed = MasterSeed::generate().unwrap();
    let key = WrapKey::generate().unwrap();
    let sealed = SealedSeed::seal_with_key(&seed, &key).unwrap();
    assert_eq!(sealed.protection(), Protection::Custody);
    let bytes = sealed.to_bytes();
    assert!(!bytes.windows(32).any(|w| w == seed.expose()));
    assert!(!bytes.windows(32).any(|w| w == key.as_bytes()));

    let parsed = SealedSeed::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.open_with_key(&key).unwrap().expose(), seed.expose());
    assert!(parsed.open_with_key(&WrapKey::generate().unwrap()).is_err());
    assert!(parsed.open_with_passphrase(b"anything").is_err());
}

#[test]
fn malformed_blobs_are_refused() {
    assert!(SealedSeed::from_bytes(b"").is_err());
    assert!(SealedSeed::from_bytes(b"HSSD\x02\x01rest").is_err());
    assert!(SealedSeed::from_bytes(b"HSSD\x01\x09rest").is_err());
    assert!(SealedSeed::from_bytes(b"HSSD\x01\x02short").is_err());
}
