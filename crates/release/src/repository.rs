//! The four TUF roles and the client's walk through them (P15.3, AC-REL-6, ADR-HS-010).
//!
//! | File             | Role      | Lifetime | Key held                      | Stops            |
//! | ---------------- | --------- | -------- | ----------------------------- | ---------------- |
//! | `N.root.json`    | root      | 1 year   | offline, 2 of 3               | key compromise   |
//! | `timestamp.json` | timestamp | 1 day    | CI, re-signed several times a day | freeze        |
//! | `snapshot.json`  | snapshot  | 1 week   | CI                            | mix and match    |
//! | `targets.json`   | targets   | 3 months | CI, release environment only  | forged installers|
//!
//! A client pins the root keys in its binary ([`RootPins`]), follows the root files in order,
//! and only then trusts the keys they name for the other three roles. Signatures cover the
//! canonical form of the `signed` object as received, so a field added by a later version is
//! still covered here.
//!
//! Differences from the TUF specification, all deliberate: JSON keys are ML-DSA-65; canonical
//! JSON is compact with sorted keys; there are no delegations or consistent snapshots; and
//! renewing `targets.json` keeps its version, because that version is the app build it installs.

use std::collections::{BTreeMap, BTreeSet};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use hearth_seal::{ReleaseSigningKey, ReleaseVerifyingKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::metadata::{target_entry, Signature, SignedTargets, TargetEntry, VerifiedTargets};
use crate::time::is_utc;

const KEY_TYPE: &str = "ml-dsa-65";

/// The four roles, by their TUF names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Names the keys of every role.
    Root,
    /// Lists the released files.
    Targets,
    /// Pins the current `targets.json`.
    Snapshot,
    /// Pins the current `snapshot.json`.
    Timestamp,
}

impl Role {
    /// The TUF name, also the value of `_type`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Targets => "targets",
            Self::Snapshot => "snapshot",
            Self::Timestamp => "timestamp",
        }
    }
}

/// A public key as `root.json` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    keytype: String,
    scheme: String,
    keyval: KeyValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct KeyValue {
    public: String,
}

/// The keys that may sign a role, and how many of them must.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleKeys {
    /// Ids of the keys in [`SignedRoot::keys`].
    pub keyids: Vec<String>,
    /// How many different keys must sign.
    pub threshold: usize,
}

/// The keys of each role.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Roles {
    /// Offline keys that sign the next root.
    pub root: RoleKeys,
    /// Signs `targets.json`.
    pub targets: RoleKeys,
    /// Signs `snapshot.json`.
    pub snapshot: RoleKeys,
    /// Signs `timestamp.json`.
    pub timestamp: RoleKeys,
}

/// The signed body of a root file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedRoot {
    #[serde(rename = "_type")]
    type_: String,
    spec_version: String,
    /// Root version: 1, then one more for each rotation.
    pub version: u32,
    /// Last moment this root is valid.
    pub expires: String,
    /// Every key any role uses, by id.
    pub keys: BTreeMap<String, Key>,
    /// Which keys sign what.
    pub roles: Roles,
}

/// One role's named keys, for [`SignedRoot::new`].
pub type NamedKeys = Vec<(String, ReleaseVerifyingKey)>;

impl SignedRoot {
    /// A new root body. The root role needs a majority of its keys; the online roles need one.
    #[must_use]
    pub fn new(
        version: u32,
        expires: String,
        root: NamedKeys,
        targets: NamedKeys,
        snapshot: NamedKeys,
        timestamp: NamedKeys,
    ) -> Self {
        let mut keys = BTreeMap::new();
        let mut role = |named: NamedKeys, threshold: usize| RoleKeys {
            keyids: named
                .into_iter()
                .map(|(id, key)| {
                    let public = B64.encode(key.to_bytes());
                    keys.insert(
                        id.clone(),
                        Key {
                            keytype: KEY_TYPE.to_owned(),
                            scheme: KEY_TYPE.to_owned(),
                            keyval: KeyValue { public },
                        },
                    );
                    id
                })
                .collect(),
            threshold,
        };
        let threshold = majority(root.len());
        let roles = Roles {
            root: role(root, threshold),
            targets: role(targets, 1),
            snapshot: role(snapshot, 1),
            timestamp: role(timestamp, 1),
        };
        Self {
            type_: Role::Root.as_str().to_owned(),
            spec_version: "1.0.0".to_owned(),
            version,
            expires,
            keys,
            roles,
        }
    }

    /// The root role's public keys in base64, in the order of its key ids.
    #[must_use]
    pub fn root_keys_b64(&self) -> Vec<&str> {
        self.roles
            .root
            .keyids
            .iter()
            .filter_map(|id| self.keys.get(id))
            .map(|key| key.keyval.public.as_str())
            .collect()
    }

    fn role(&self, role: Role) -> &RoleKeys {
        match role {
            Role::Root => &self.roles.root,
            Role::Targets => &self.roles.targets,
            Role::Snapshot => &self.roles.snapshot,
            Role::Timestamp => &self.roles.timestamp,
        }
    }

    /// The id under which `key` may sign for `role`, if it may.
    #[must_use]
    pub fn keyid_for(&self, role: Role, key: &ReleaseVerifyingKey) -> Option<&str> {
        let public = B64.encode(key.to_bytes());
        self.role(role)
            .keyids
            .iter()
            .find(|id| {
                self.keys
                    .get(*id)
                    .is_some_and(|k| k.keyval.public == public)
            })
            .map(String::as_str)
    }

    /// The usable keys of a role. Refuses anything that would weaken its threshold.
    fn role_keys(&self, role: Role) -> Result<Quorum> {
        let RoleKeys { keyids, threshold } = self.role(role);
        let mut named = Vec::new();
        for id in keyids {
            let key = self.keys.get(id).ok_or_else(|| {
                Error::Metadata(format!("{} key {id} is not listed", role.as_str()))
            })?;
            if key.keytype != KEY_TYPE || key.scheme != KEY_TYPE {
                return Err(Error::Metadata(format!("key {id} is not {KEY_TYPE}")));
            }
            named.push((id.clone(), decode_key(id, &key.keyval.public)?));
        }
        Quorum::new(named, *threshold)
    }
}

/// `snapshot.json` or `timestamp.json`: the exact file the role vouches for.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SignedPointer {
    #[serde(rename = "_type")]
    type_: String,
    spec_version: String,
    version: u32,
    expires: String,
    meta: BTreeMap<String, FileMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileMeta {
    version: u32,
    #[serde(flatten)]
    entry: TargetEntry,
}

/// A set of different keys and how many of them must sign.
struct Quorum {
    keys: BTreeMap<String, ReleaseVerifyingKey>,
    threshold: usize,
}

impl Quorum {
    fn new(named: NamedKeys, threshold: usize) -> Result<Self> {
        let count = named.len();
        // One key under two ids must not count twice.
        let distinct: BTreeSet<Vec<u8>> = named.iter().map(|(_, key)| key.to_bytes()).collect();
        let keys: BTreeMap<_, _> = named.into_iter().collect();
        if keys.len() != count || distinct.len() != count {
            return Err(Error::Metadata("a signing key is listed twice".to_owned()));
        }
        if threshold == 0 || threshold > count {
            return Err(Error::Metadata(format!(
                "a threshold of {threshold} is impossible with {count} keys"
            )));
        }
        Ok(Self { keys, threshold })
    }

    /// Require signatures from `threshold` different keys over the canonical body.
    fn check(&self, envelope: &Envelope) -> Result<()> {
        let message = canonical(&envelope.signed)?;
        let mut signers = BTreeSet::new();
        for signature in &envelope.signatures {
            let valid = self.keys.get(&signature.keyid).is_some_and(|key| {
                B64.decode(&signature.sig)
                    .is_ok_and(|raw| key.verify(&message, &raw).is_ok())
            });
            if valid {
                signers.insert(&signature.keyid);
            }
        }
        if signers.len() >= self.threshold {
            Ok(())
        } else {
            Err(Error::Untrusted)
        }
    }
}

/// The root keys baked into a client: the start of its chain of trust.
pub struct RootPins(Quorum);

impl RootPins {
    /// Parse the build-time pins: comma-separated key ids and, in the same order, base64 keys.
    /// A majority of them must sign, so three pinned keys need two signatures.
    ///
    /// # Errors
    /// [`Error::Metadata`] if there are none, the lists differ in length, or a key is malformed
    /// or repeated. The client then has no roots and refuses every update.
    pub fn parse(ids: &str, keys_b64: &str) -> Result<Self> {
        let ids: Vec<&str> = ids.split(',').map(str::trim).collect();
        let keys: Vec<&str> = keys_b64.split(',').map(str::trim).collect();
        if ids.len() != keys.len() || ids.iter().any(|id| id.is_empty()) {
            return Err(Error::Metadata("no usable pinned root keys".to_owned()));
        }
        let named = ids
            .iter()
            .zip(keys)
            .map(|(id, key)| Ok(((*id).to_owned(), decode_key(id, key)?)))
            .collect::<Result<NamedKeys>>()?;
        let threshold = majority(named.len());
        Quorum::new(named, threshold).map(Self)
    }
}

/// The newest versions a client has accepted, so that a replay of older files is refused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeenVersions {
    /// Root version.
    pub root: u32,
    /// Timestamp version.
    pub timestamp: u32,
    /// Snapshot version.
    pub snapshot: u32,
}

/// A channel's metadata files as fetched, before any of it is trusted.
#[derive(Debug, Clone, Default)]
pub struct Repository {
    /// `1.root.json`, `2.root.json` and so on, in order.
    pub roots: Vec<String>,
    /// `timestamp.json`.
    pub timestamp: String,
    /// `snapshot.json`.
    pub snapshot: String,
    /// `targets.json`.
    pub targets: String,
}

/// What a successful [`Repository::verify`] proves.
pub struct VerifiedRepository {
    /// The released files.
    pub targets: VerifiedTargets,
    /// Versions to remember for the next check.
    pub seen: SeenVersions,
}

impl Repository {
    /// Run the whole client check at time `now` ([`crate::utc`]).
    ///
    /// # Errors
    /// [`Error::Untrusted`] for missing signatures, [`Error::Expired`], [`Error::Replayed`] for
    /// versions older than `seen`, and [`Error::Metadata`] or [`Error::Json`] for malformed files.
    pub fn verify(
        &self,
        pins: &RootPins,
        seen: &SeenVersions,
        now: &str,
    ) -> Result<VerifiedRepository> {
        let root = verify_roots(&self.roots, pins)?;
        not_older(Role::Root, root.version, seen.root)?;
        not_expired(Role::Root, &root.expires, now)?;

        let timestamp: SignedPointer = open(&self.timestamp, Role::Timestamp, &root)?;
        not_older(Role::Timestamp, timestamp.version, seen.timestamp)?;
        not_expired(Role::Timestamp, &timestamp.expires, now)?;

        let expected = timestamp.points_to("snapshot.json", &self.snapshot)?;
        let snapshot: SignedPointer = open(&self.snapshot, Role::Snapshot, &root)?;
        same_version(Role::Snapshot, snapshot.version, expected)?;
        not_older(Role::Snapshot, snapshot.version, seen.snapshot)?;
        not_expired(Role::Snapshot, &snapshot.expires, now)?;

        let expected = snapshot.points_to("targets.json", &self.targets)?;
        let targets = verify_targets(&self.targets, &root, now)?;
        same_version(Role::Targets, targets.version, expected)?;

        Ok(VerifiedRepository {
            seen: SeenVersions {
                root: root.version,
                timestamp: timestamp.version,
                snapshot: snapshot.version,
            },
            targets: VerifiedTargets::from_signed(targets),
        })
    }
}

impl SignedPointer {
    /// Check that `file` is the one this role vouches for, and return its stated version.
    fn points_to(&self, name: &str, file: &str) -> Result<u32> {
        let meta = self
            .meta
            .get(name)
            .ok_or_else(|| Error::Metadata(format!("{} does not list {name}", self.type_)))?;
        meta.entry.matches(name, file.as_bytes())?;
        Ok(meta.version)
    }
}

/// Follow the root files from the pinned keys and return the last one.
///
/// Each root must be signed by the keys before it and by its own, so a rotation needs both.
/// Expiry is for the caller to check: only the last root has to be current.
///
/// # Errors
/// [`Error::Untrusted`] if a link in the chain is not signed; [`Error::Metadata`] if there is no
/// root, or the versions are not 1, 2, 3 and so on.
pub fn verify_roots(roots: &[String], pins: &RootPins) -> Result<SignedRoot> {
    let mut trusted: Option<(SignedRoot, Quorum)> = None;
    for (file, version) in roots.iter().zip(1_u32..) {
        let envelope = Envelope::parse(file)?;
        let next: SignedRoot = envelope.body(Role::Root)?;
        if next.version != version {
            return Err(Error::Metadata(format!(
                "root version {} where {version} was expected",
                next.version
            )));
        }
        let own = next.role_keys(Role::Root)?;
        trusted
            .as_ref()
            .map_or(&pins.0, |(_, keys)| keys)
            .check(&envelope)?;
        own.check(&envelope)?;
        trusted = Some((next, own));
    }
    trusted
        .map(|(root, _)| root)
        .ok_or_else(|| Error::Metadata("no root metadata".to_owned()))
}

/// Verify `targets.json` under a trusted root. Unlike [`crate::ReleaseMetadata::verify`], this
/// requires an expiry.
///
/// # Errors
/// As [`Repository::verify`].
pub fn verify_targets(file: &str, root: &SignedRoot, now: &str) -> Result<SignedTargets> {
    let targets: SignedTargets = open(file, Role::Targets, root)?;
    let expires = targets
        .expires
        .as_deref()
        .ok_or_else(|| Error::Metadata("targets metadata has no expiry".to_owned()))?;
    not_expired(Role::Targets, expires, now)?;
    Ok(targets)
}

/// Sign `snapshot.json` for a `targets.json`, or `timestamp.json` for a `snapshot.json`.
///
/// # Errors
/// [`Error::Json`] if `file` is not metadata.
pub fn sign_pointer(
    role: Role,
    file: &str,
    version: u32,
    expires: String,
    keyid: &str,
    key: &ReleaseSigningKey,
) -> Result<String> {
    #[derive(Deserialize)]
    struct Versioned {
        version: u32,
    }
    let name = match role {
        Role::Snapshot => "targets.json",
        Role::Timestamp => "snapshot.json",
        Role::Root | Role::Targets => {
            return Err(Error::Metadata(format!(
                "{} is not a pointer role",
                role.as_str()
            )))
        }
    };
    let pointed: Versioned = serde_json::from_value(Envelope::parse(file)?.signed)?;
    let meta = FileMeta {
        version: pointed.version,
        entry: target_entry(file.as_bytes()),
    };
    let body = SignedPointer {
        type_: role.as_str().to_owned(),
        spec_version: "1.0.0".to_owned(),
        version,
        expires,
        meta: BTreeMap::from([(name.to_owned(), meta)]),
    };
    add_signature(&unsigned(&body)?, keyid, key)
}

/// A metadata file with no signatures yet, for signing one key at a time.
///
/// # Errors
/// [`Error::Json`] if `body` cannot be serialised.
pub fn unsigned<T: Serialize>(body: &T) -> Result<String> {
    Envelope {
        signed: serde_json::to_value(body)?,
        signatures: Vec::new(),
    }
    .to_json()
}

/// Add (or replace) `keyid`'s signature on a metadata file.
///
/// # Errors
/// [`Error::Json`] if `file` is not metadata.
pub fn add_signature(file: &str, keyid: &str, key: &ReleaseSigningKey) -> Result<String> {
    let mut envelope = Envelope::parse(file)?;
    envelope.signatures.retain(|s| s.keyid != keyid);
    envelope.signatures.push(Signature {
        keyid: keyid.to_owned(),
        sig: B64.encode(key.sign(&canonical(&envelope.signed)?)),
    });
    envelope.to_json()
}

/// The parts of a metadata file, before its body is trusted.
#[derive(Serialize, Deserialize)]
struct Envelope {
    signed: Value,
    signatures: Vec<Signature>,
}

impl Envelope {
    fn parse(json: &str) -> Result<Self> {
        Ok(serde_json::from_str(json)?)
    }

    fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// The typed body, which must say it is `role`: one role's signature is worth nothing for
    /// another, even where the same key holds both.
    fn body<T: DeserializeOwned>(&self, role: Role) -> Result<T> {
        if self.signed.get("_type").and_then(Value::as_str) != Some(role.as_str()) {
            return Err(Error::Metadata(format!("not {} metadata", role.as_str())));
        }
        Ok(serde_json::from_value(self.signed.clone())?)
    }
}

/// Parse a file and check its signatures against `role`'s keys in a trusted root.
fn open<T: DeserializeOwned>(file: &str, role: Role, root: &SignedRoot) -> Result<T> {
    let envelope = Envelope::parse(file)?;
    root.role_keys(role)?.check(&envelope)?;
    envelope.body(role)
}

/// Compact JSON with sorted keys. Sorted here because `serde_json` keeps insertion order when any
/// crate in the build turns on its `preserve_order` feature.
pub(crate) fn canonical(value: &Value) -> Result<Vec<u8>> {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let ordered: BTreeMap<_, _> = map.iter().collect();
                Value::Object(
                    ordered
                        .into_iter()
                        .map(|(k, v)| (k.clone(), sorted(v)))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    Ok(serde_json::to_vec(&sorted(value))?)
}

fn majority(keys: usize) -> usize {
    keys / 2 + 1
}

fn decode_key(id: &str, public: &str) -> Result<ReleaseVerifyingKey> {
    B64.decode(public)
        .ok()
        .and_then(|bytes| ReleaseVerifyingKey::from_bytes(&bytes).ok())
        .ok_or_else(|| Error::Metadata(format!("key {id} is not a valid {KEY_TYPE} public key")))
}

fn not_expired(role: Role, expires: &str, now: &str) -> Result<()> {
    if !is_utc(expires) {
        return Err(Error::Metadata(format!(
            "{} has a malformed expiry",
            role.as_str()
        )));
    }
    if expires <= now {
        return Err(Error::Expired {
            role: role.as_str(),
            expires: expires.to_owned(),
        });
    }
    Ok(())
}

fn not_older(role: Role, offered: u32, seen: u32) -> Result<()> {
    if offered < seen {
        return Err(Error::Replayed {
            role: role.as_str(),
            seen,
            offered,
        });
    }
    Ok(())
}

fn same_version(role: Role, version: u32, expected: u32) -> Result<()> {
    if version != expected {
        return Err(Error::Metadata(format!(
            "{} is version {version}, not {expected}",
            role.as_str()
        )));
    }
    Ok(())
}
