//! AC-REL-5: a client takes only the genuine update (P15.3).
//!
//! The client's decision, in the order `apps/desktop/src-tauri/src/updater.rs` runs it, against
//! genuine, tampered, rolled-back, frozen and expired metadata. `ci/jobs/feed-check.sh` runs the
//! same check on the live feed.

mod common;

use common::{channel, pins, pointer, targets, LATER, MSI_BYTES, NOW, PAST, SNAPSHOT, TIMESTAMP};
use hearth_release::{artifact_name_from_url, Error, Repository, Result, Role, SeenVersions};

const URL: &str = "https://feed.example/beta/Hearth%20Suite_1.0.0-beta.43_x64_en-US.msi";

fn install(
    feed: &Repository,
    installed: u32,
    seen: &SeenVersions,
    bytes: &[u8],
) -> Result<(u32, SeenVersions)> {
    let verified = feed.verify(&pins(&[1, 2, 3]), seen, NOW)?;
    verified.targets.ensure_newer_than(installed)?;
    let name = artifact_name_from_url(URL).unwrap();
    verified.targets.verify_artifact(&name, bytes)?;
    Ok((verified.targets.version(), verified.seen))
}

fn fresh(feed: &Repository, bytes: &[u8]) -> Result<(u32, SeenVersions)> {
    install(feed, 42, &SeenVersions::default(), bytes)
}

#[test]
fn ac_rel_5_the_genuine_update_installs() {
    let (version, seen) = fresh(&channel(targets(43, LATER), 7), MSI_BYTES).unwrap();
    assert_eq!(version, 43);
    let expected = SeenVersions {
        root: 1,
        timestamp: 7,
        snapshot: 7,
    };
    assert_eq!(seen, expected);
}

#[test]
fn ac_rel_5_tampering_is_refused_in_every_file() {
    let good = channel(targets(43, LATER), 7);
    let patched: &[u8] = b"msi installer for build 43!";
    assert!(matches!(
        fresh(&good, patched),
        Err(Error::LengthMismatch { .. })
    ));
    let edits: [fn(&mut Repository) -> &mut String; 4] = [
        |r| &mut r.roots[0],
        |r| &mut r.timestamp,
        |r| &mut r.snapshot,
        |r| &mut r.targets,
    ];
    for (i, file) in edits.into_iter().enumerate() {
        let mut feed = good.clone();
        let file = file(&mut feed);
        // A later expiry: the change a freeze attack would want.
        let edited = file.replace("2027-01-16", "2037-01-16");
        assert_ne!(&edited, file);
        *file = edited;
        assert!(fresh(&feed, MSI_BYTES).is_err(), "file {i}");
    }
}

#[test]
fn ac_rel_5_rollback_is_refused() {
    let old = channel(targets(41, LATER), 7);
    assert!(matches!(
        fresh(&old, MSI_BYTES),
        Err(Error::Rollback { .. })
    ));
    // Genuine files from before the ones already seen.
    let (_, seen) = fresh(&channel(targets(43, LATER), 7), MSI_BYTES).unwrap();
    let replay = channel(targets(43, LATER), 6);
    assert!(matches!(
        install(&replay, 42, &seen, MSI_BYTES),
        Err(Error::Replayed {
            role: "timestamp",
            seen: 7,
            offered: 6
        })
    ));
}

#[test]
fn ac_rel_5_expired_metadata_is_refused_for_each_role() {
    let expired = |feed: Repository, name: &str| match fresh(&feed, MSI_BYTES) {
        Err(Error::Expired { role, .. }) => assert_eq!(role, name),
        other => panic!("{name}: {:?}", other.err()),
    };
    let good = channel(targets(43, LATER), 7);
    expired(channel(targets(43, PAST), 7), "targets");
    let mut feed = good.clone();
    feed.snapshot = pointer(Role::Snapshot, &feed.targets, 7, PAST, SNAPSHOT);
    feed.timestamp = pointer(Role::Timestamp, &feed.snapshot, 7, LATER, TIMESTAMP);
    expired(feed, "snapshot");
    let mut feed = good.clone();
    feed.timestamp = pointer(Role::Timestamp, &feed.snapshot, 7, PAST, TIMESTAMP);
    expired(feed, "timestamp");
    let mut feed = good;
    feed.roots = vec![common::root(1, PAST, &[1, 2, 3], &[1, 2])];
    expired(feed, "root");
}

#[test]
fn ac_rel_5_files_from_different_releases_do_not_mix() {
    let new = channel(targets(44, LATER), 8);
    let mut feed = channel(targets(43, LATER), 7);
    feed.timestamp.clone_from(&new.timestamp);
    assert!(fresh(&feed, MSI_BYTES).is_err(), "old snapshot");
    feed.snapshot.clone_from(&new.snapshot);
    assert!(fresh(&feed, MSI_BYTES).is_err(), "old targets");
}
