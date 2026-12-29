//! A complete signed channel, for the update tests.
#![allow(dead_code, unreachable_pub)] // shared by test files that each use part of it

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use hearth_release::{
    add_signature, sign_pointer, sign_targets, unsigned, NamedKeys, Repository, Role, RootPins,
    SignedRoot, SignedTargets,
};
use hearth_seal::ReleaseSigningKey;

pub const NOW: &str = "2027-01-15T12:00:00Z";
pub const LATER: &str = "2027-01-16T12:00:00Z";
pub const PAST: &str = "2027-01-15T11:59:59Z";
pub const MSI: &str = "Hearth Suite_1.0.0-beta.43_x64_en-US.msi";
pub const MSI_BYTES: &[u8] = b"msi installer for build 43";

/// Seeds: root keys 1 to 3 (4 joins in a rotation), then the online roles.
pub const TARGETS: u8 = 20;
pub const SNAPSHOT: u8 = 21;
pub const TIMESTAMP: u8 = 22;

pub fn key(seed: u8) -> ReleaseSigningKey {
    ReleaseSigningKey::from_seed(&[seed; 32]).unwrap()
}

pub fn named(seeds: &[u8]) -> NamedKeys {
    seeds
        .iter()
        .map(|&s| (format!("k{s}"), key(s).verifying_key()))
        .collect()
}

pub fn pins(seeds: &[u8]) -> RootPins {
    let ids: Vec<_> = seeds.iter().map(|s| format!("k{s}")).collect();
    let keys: Vec<_> = seeds
        .iter()
        .map(|&s| B64.encode(key(s).verifying_key().to_bytes()))
        .collect();
    RootPins::parse(&ids.join(","), &keys.join(",")).unwrap()
}

pub fn root_body(version: u32, expires: &str, root: &[u8]) -> SignedRoot {
    SignedRoot::new(
        version,
        expires.to_owned(),
        named(root),
        named(&[TARGETS]),
        named(&[SNAPSHOT]),
        named(&[TIMESTAMP]),
    )
}

pub fn signed_by(file: &str, signers: &[u8]) -> String {
    signers.iter().fold(file.to_owned(), |file, &s| {
        add_signature(&file, &format!("k{s}"), &key(s)).unwrap()
    })
}

pub fn root(version: u32, expires: &str, keys: &[u8], signers: &[u8]) -> String {
    signed_by(
        &unsigned(&root_body(version, expires, keys)).unwrap(),
        signers,
    )
}

pub fn pointer(role: Role, file: &str, version: u32, expires: &str, signer: u8) -> String {
    let id = format!("k{signer}");
    sign_pointer(role, file, version, expires.to_owned(), &id, &key(signer)).unwrap()
}

pub fn targets(build: u32, expires: &str) -> String {
    let body = SignedTargets::new(build)
        .expiring(expires.to_owned())
        .with_target(MSI, MSI_BYTES);
    sign_targets(body, format!("k{TARGETS}"), &key(TARGETS))
        .unwrap()
        .to_json()
        .unwrap()
}

/// A channel offering `targets`, with snapshot and timestamp at `online_version`.
pub fn channel(targets: String, online_version: u32) -> Repository {
    let snapshot = pointer(Role::Snapshot, &targets, online_version, LATER, SNAPSHOT);
    let timestamp = pointer(Role::Timestamp, &snapshot, online_version, LATER, TIMESTAMP);
    Repository {
        roots: vec![root(1, LATER, &[1, 2, 3], &[1, 2])],
        timestamp,
        snapshot,
        targets,
    }
}
