#![no_main]
//! Fuzz the update metadata check against arbitrary files: it must never panic, and never accept,
//! since nothing here is signed by the pinned key.

use std::sync::OnceLock;

use hearth_release::{Repository, RootPins, SeenVersions, SignedRoot};
use libfuzzer_sys::fuzz_target;

/// Pins from `hearth-tuf-sign pubkey` for the seed of 32 zero bytes.
const KEY: &str = include_str!("release_metadata.pub");

fuzz_target!(|data: (String, String, String, String)| {
    static PINS: OnceLock<RootPins> = OnceLock::new();
    let pins = PINS.get_or_init(|| RootPins::parse("root", KEY).unwrap());
    let (root, timestamp, snapshot, targets) = data;
    // The body is parsed only after its signature passes, which fuzzing cannot forge.
    let _ = serde_json::from_str::<SignedRoot>(&root);
    let repository = Repository {
        roots: vec![root],
        timestamp,
        snapshot,
        targets,
    };
    let now = hearth_release::utc(0);
    assert!(repository
        .verify(pins, &SeenVersions::default(), &now)
        .is_err());
});
