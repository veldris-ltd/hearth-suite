//! AC-REL-6: the root role, its threshold and its rotation, and the move from clients that
//! knew only `targets.json` (P15.3, ADR-HS-010).

mod common;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use common::{
    channel, key, pins, pointer, root, root_body, signed_by, targets, LATER, MSI, MSI_BYTES, NOW,
    PAST, SNAPSHOT, TARGETS, TIMESTAMP,
};
use hearth_release::{
    sign_targets, sign_targets_for_old_clients, unsigned, verify_roots, Error, ReleaseMetadata,
    Repository, Role, RootPins, SeenVersions, SignedTargets, TrustedRoots, VerifiedRepository,
};

fn check(feed: &Repository, pinned: &[u8]) -> Result<VerifiedRepository, Error> {
    feed.verify(&pins(pinned), &SeenVersions::default(), NOW)
}

fn with_roots(roots: Vec<String>) -> Repository {
    Repository {
        roots,
        ..channel(targets(43, LATER), 7)
    }
}

#[test]
fn ac_rel_6_two_of_three_root_keys_must_sign() {
    for signers in [&[1, 2][..], &[1, 3], &[2, 3], &[1, 2, 3]] {
        let feed = with_roots(vec![root(1, LATER, &[1, 2, 3], signers)]);
        assert!(check(&feed, &[1, 2, 3]).is_ok(), "{signers:?}");
    }
    for signers in [&[][..], &[1], &[1, 9]] {
        let feed = with_roots(vec![root(1, LATER, &[1, 2, 3], signers)]);
        let refused = check(&feed, &[1, 2, 3]);
        assert!(matches!(refused, Err(Error::Untrusted)), "{signers:?}");
    }
    // The same signature twice is still one signature.
    let once = root(1, LATER, &[1, 2, 3], &[1]);
    let mut file: serde_json::Value = serde_json::from_str(&once).unwrap();
    let signature = file["signatures"][0].clone();
    file["signatures"].as_array_mut().unwrap().push(signature);
    let feed = with_roots(vec![file.to_string()]);
    assert!(matches!(check(&feed, &[1, 2, 3]), Err(Error::Untrusted)));
}

#[test]
fn ac_rel_6_a_root_rotation_is_accepted() {
    // Key 3 is lost and key 4 replaces it. The first root may have expired by then.
    let first = root(1, PAST, &[1, 2, 3], &[1, 2]);
    let second = root(2, LATER, &[1, 2, 4], &[1, 2]);
    let feed = with_roots(vec![first.clone(), second.clone()]);
    assert_eq!(check(&feed, &[1, 2, 3]).unwrap().seen.root, 2);
    // From there, key 4 counts.
    let third = root(3, LATER, &[1, 2, 4], &[1, 4]);
    let feed = with_roots(vec![first.clone(), second, third]);
    assert_eq!(check(&feed, &[1, 2, 3]).unwrap().seen.root, 3);
    // Holding the rotation back is a freeze: the first root's expiry catches it.
    let frozen = check(&with_roots(vec![first]), &[1, 2, 3]);
    assert!(matches!(frozen, Err(Error::Expired { role: "root", .. })));
}

#[test]
fn ac_rel_6_a_rotation_needs_the_old_keys_and_the_new() {
    let first = root(1, LATER, &[1, 2, 3], &[1, 2]);
    for (what, signers) in [("new keys only", &[7, 8][..]), ("old keys only", &[1, 2])] {
        let stolen = root(2, LATER, &[7, 8, 9], signers);
        let refused = check(&with_roots(vec![first.clone(), stolen]), &[1, 2, 3]);
        assert!(matches!(refused, Err(Error::Untrusted)), "{what}");
    }
    let skipped = root(3, LATER, &[1, 2, 3], &[1, 2]);
    assert!(check(&with_roots(vec![first, skipped]), &[1, 2, 3]).is_err());
}

#[test]
fn ac_rel_6_an_online_key_can_be_replaced_by_a_new_root() {
    // The targets key leaks: root 2 names another, and files signed by the old one stop counting.
    let first = root(1, LATER, &[1, 2, 3], &[1, 2]);
    let mut body = root_body(2, LATER, &[1, 2, 3]);
    let replacement = root_body(2, LATER, &[30]).roles.root;
    body.keys.extend(root_body(2, LATER, &[30]).keys);
    body.roles.targets = replacement;
    let second = signed_by(&unsigned(&body).unwrap(), &[1, 2]);
    let refused = check(&with_roots(vec![first, second]), &[1, 2, 3]);
    assert!(matches!(refused, Err(Error::Untrusted)));
}

#[test]
fn ac_rel_6_one_role_cannot_sign_for_another() {
    let good = channel(targets(43, LATER), 7);
    let mut feed = good.clone();
    feed.timestamp = pointer(Role::Timestamp, &feed.snapshot, 7, LATER, SNAPSHOT);
    assert!(matches!(check(&feed, &[1, 2, 3]), Err(Error::Untrusted)));
    // Nor can one role's genuine file stand in for another's.
    let mut feed = good.clone();
    feed.timestamp = pointer(Role::Snapshot, &feed.targets, 7, LATER, TIMESTAMP);
    assert!(matches!(check(&feed, &[1, 2, 3]), Err(Error::Metadata(_))));
}

#[test]
fn ac_rel_6_a_weakened_root_is_refused() {
    let resigned = |change: fn(&mut hearth_release::SignedRoot)| {
        let mut body = root_body(1, LATER, &[1, 2, 3]);
        change(&mut body);
        let file = signed_by(&unsigned(&body).unwrap(), &[1, 2]);
        verify_roots(&[file], &pins(&[1, 2, 3])).err()
    };
    assert!(resigned(|_| ()).is_none());
    let zero = resigned(|b| b.roles.root.threshold = 0);
    assert!(matches!(zero, Some(Error::Metadata(_))));
    let impossible = resigned(|b| b.roles.root.threshold = 4);
    assert!(matches!(impossible, Some(Error::Metadata(_))));
    let one_key_twice = resigned(|b| {
        let key = b.keys["k1"].clone();
        b.keys.insert("k3".to_owned(), key);
    });
    assert!(matches!(one_key_twice, Some(Error::Metadata(_))));
}

#[test]
fn ac_rel_6_pins_fail_closed() {
    let public = |seed| B64.encode(key(seed).verifying_key().to_bytes());
    let (a, b) = (public(1), public(2));
    for (ids, keys) in [
        ("", String::new()),
        ("k1", String::new()),
        ("", a.clone()),
        ("k1,k2", a.clone()),
        ("k1", format!("{a},{b}")),
        ("k1,k1", format!("{a},{b}")),
        ("k1,k2", format!("{a},{a}")),
        ("k1", "bm90IGEga2V5".to_owned()),
    ] {
        assert!(RootPins::parse(ids, &keys).is_err(), "{ids:?}");
    }
    assert!(RootPins::parse("k1, k2", &format!("{a}, {b}")).is_ok());
}

#[test]
fn ac_rel_6_a_field_from_a_later_version_does_not_break_this_one() {
    let mut body = serde_json::to_value(root_body(1, LATER, &[1, 2, 3])).unwrap();
    body["added_later"] = serde_json::json!({ "z": 1, "a": [true] });
    let file = signed_by(&unsigned(&body).unwrap(), &[1, 2]);
    assert!(check(&with_roots(vec![file.clone()]), &[1, 2, 3]).is_ok());
    // It is covered by the signature all the same.
    let edited = file.replace("true", "false");
    assert_ne!(edited, file);
    assert!(check(&with_roots(vec![edited]), &[1, 2, 3]).is_err());
}

/// The check that clients built before P15.3 carry, frozen here: they know no `expires`, so they
/// drop it and verify the remaining fields in this order.
mod old_client {
    use super::{Engine, TrustedRoots, B64};
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;

    #[derive(Serialize, Deserialize)]
    struct Hashes {
        sha256: String,
    }
    #[derive(Serialize, Deserialize)]
    struct Entry {
        hashes: Hashes,
        length: u64,
    }
    #[derive(Serialize, Deserialize)]
    struct Signed {
        _type: String,
        spec_version: String,
        version: u32,
        targets: BTreeMap<String, Entry>,
    }
    #[derive(Deserialize)]
    struct Signature {
        keyid: String,
        sig: String,
    }
    #[derive(Deserialize)]
    struct Metadata {
        signed: Signed,
        signatures: Vec<Signature>,
    }

    pub(super) fn accepts(json: &str, roots: &TrustedRoots) -> Option<u32> {
        let metadata: Metadata = serde_json::from_str(json).unwrap();
        let message = serde_json::to_vec(&metadata.signed).unwrap();
        metadata
            .signatures
            .iter()
            .any(|s| {
                roots
                    .get(&s.keyid)
                    .is_some_and(|key| key.verify(&message, &B64.decode(&s.sig).unwrap()).is_ok())
            })
            .then_some(metadata.signed.version)
    }
}

#[test]
fn ac_rel_6_old_and_new_clients_both_accept_a_transition_release() {
    let id = format!("k{TARGETS}");
    let body = SignedTargets::new(43)
        .expiring(LATER.to_owned())
        .with_target(MSI, MSI_BYTES);
    let old_roots = TrustedRoots::new().with_key(&id, key(TARGETS).verifying_key());

    let both = sign_targets_for_old_clients(body.clone(), &id, &key(TARGETS)).unwrap();
    let json = both.to_json().unwrap();
    assert_eq!(old_client::accepts(&json, &old_roots), Some(43));
    assert!(check(&channel(json.clone(), 7), &[1, 2, 3]).is_ok());
    // release-service accepts it too.
    let parsed = ReleaseMetadata::from_json(&json).unwrap();
    assert!(parsed.verify(&old_roots).is_ok());

    // Without the extra signature an old client refuses it.
    let new_only = sign_targets(body, id, &key(TARGETS)).unwrap();
    let json = new_only.to_json().unwrap();
    assert_eq!(old_client::accepts(&json, &old_roots), None);
}

#[test]
fn ac_rel_6_the_signature_for_old_clients_is_worth_nothing_to_new_ones() {
    // Strip the expiry and keep the signature that covers what is left.
    let id = format!("k{TARGETS}");
    let body = SignedTargets::new(43)
        .expiring(PAST.to_owned())
        .with_target(MSI, MSI_BYTES);
    let mut both = sign_targets_for_old_clients(body, &id, &key(TARGETS)).unwrap();
    both.signed.expires = None;
    let refused = check(&channel(both.to_json().unwrap(), 7), &[1, 2, 3]);
    assert!(matches!(
        refused,
        Err(Error::Untrusted | Error::Metadata(_))
    ));
}
