//! `hearth-tuf-sign`: signs and checks the update metadata (P2-R1, P15.3, ADR-HS-010).
//!
//! Producer and verifier share the tested `hearth-release` crate, so they cannot drift. No
//! cryptography is implemented here; all signing goes through `hearth-seal` (`AC-SEC-6`).
//!
//! A `<dir>` holds a channel's files under the names the feed serves: `1.root.json` and so on,
//! `targets.json`, `snapshot.json`, `timestamp.json`.
//!
//! ```text
//! In CI:
//!   sign    --dir <dir> --version <n> [--keyid <id>] [--expires-days <n>] [--old-clients] [--out <f>]
//!             hash the artifacts in <dir> and sign targets.json
//!   renew   --dir <dir> --expires-days <n>      sign the same targets.json again, expiring later
//!   online  --dir <dir>                         sign snapshot.json (7 days) and timestamp.json (1 day)
//!   verify  --dir <dir> [--newer-than <n>]      run the client's check with the pinned root keys
//!
//! At the root key ceremony, offline:
//!   pubkey                                      print the public key of a seed
//!   root-new  --out <f> --version <n> --root <id>=<pub file> [--root ...] --targets <id>=<pub file>
//!             --snapshot <id>=<pub file> --timestamp <id>=<pub file> [--expires-days <n>]
//!   root-sign --file <f> --keyid <id>           add one root key's signature
//!   pins      --file <f>                        print the values to bake into release builds
//! ```
//!
//! Seeds are base64 of 32 bytes, read from the environment only: `HEARTH_RELEASE_ROLE_SEED`
//! (`pubkey`, `sign`, `renew`, `root-sign`), `HEARTH_SNAPSHOT_SEED` and `HEARTH_TIMESTAMP_SEED`
//! (`online`). `verify` reads the pins from `HEARTH_ROOT_KEY_ID` and `HEARTH_ROOT_PUBKEY_B64`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use hearth_release::{
    add_signature, sign_pointer, sign_targets, sign_targets_for_old_clients, unsigned, utc,
    verify_roots, verify_targets, NamedKeys, ReleaseMetadata, Repository, Role, RootPins,
    SeenVersions, SignedRoot, SignedTargets,
};
use hearth_seal::{ReleaseSigningKey, ReleaseVerifyingKey};

const ROLE_SEED: &str = "HEARTH_RELEASE_ROLE_SEED";
const DEFAULT_KEYID: &str = "hearth-release";
const COMMANDS: &str = "sign, renew, online, verify, pubkey, root-new, root-sign or pins";
const DAY: u64 = 86_400;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("hearth-tuf-sign: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    // nosemgrep: rust.lang.security.args.args -- CLI flag parsing only; argv[0] is never used
    let args: Vec<String> = env::args().skip(1).collect();
    let (command, rest) = args
        .split_first()
        .ok_or_else(|| format!("expected a command: {COMMANDS}"))?;
    match command.as_str() {
        "pubkey" => {
            Flags::parse(rest, &[])?;
            println!("{}", public_b64(&load_key(ROLE_SEED)?));
            Ok(())
        }
        "sign" => sign(&Flags::parse(
            rest,
            &[
                "dir",
                "version",
                "keyid",
                "expires-days",
                "old-clients",
                "out",
            ],
        )?),
        "renew" => renew(&Flags::parse(rest, &["dir", "expires-days"])?),
        "online" => online(&Flags::parse(rest, &["dir"])?),
        "verify" => verify(&Flags::parse(rest, &["dir", "newer-than"])?),
        "root-new" => root_new(&Flags::parse(
            rest,
            &[
                "out",
                "version",
                "root",
                "targets",
                "snapshot",
                "timestamp",
                "expires-days",
            ],
        )?),
        "root-sign" => root_sign(&Flags::parse(rest, &["file", "keyid"])?),
        "pins" => pins(&Flags::parse(rest, &["file"])?),
        other => Err(format!("unknown command {other:?}: expected {COMMANDS}")),
    }
}

/// Hash every artifact in `--dir` and sign the resulting `targets.json`.
fn sign(flags: &Flags) -> Result<(), String> {
    let key = load_key(ROLE_SEED)?;
    let dir = PathBuf::from(flags.one("dir")?);
    let version = flags.number("version")?;
    let out = flags
        .optional("out")?
        .map_or_else(|| dir.join("targets.json"), PathBuf::from);
    // Under a root, the key id is the one the root gives this key.
    let keyid = match (flags.optional("keyid")?, read_roots(&dir)?) {
        (Some(id), _) => id.to_owned(),
        (None, roots) if roots.is_empty() => DEFAULT_KEYID.to_owned(),
        (None, roots) => keyid(&last_root(&roots)?, Role::Targets, &key)?,
    };

    let mut signed = SignedTargets::new(version);
    if flags.optional("expires-days")?.is_some() {
        signed = signed.expiring(expiry(flags.number("expires-days")?)?);
    }
    let entries = fs::read_dir(&dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|e| format!("cannot read directory entry: {e}"))?
            .path();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if path.is_file() && !is_metadata_file(&path) {
            let bytes =
                fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            signed = signed.with_target(name, &bytes);
        }
    }
    let count = signed.targets.len();
    if count == 0 {
        return Err(format!("no artifacts to sign in {}", dir.display()));
    }
    let metadata = if flags.optional("old-clients")?.is_some() {
        sign_targets_for_old_clients(signed, &keyid, &key)
    } else {
        sign_targets(signed, keyid, &key)
    };
    let json = metadata.and_then(|m| m.to_json()).map_err(text)?;
    write(&out, &json)?;
    eprintln!(
        "hearth-tuf-sign: signed {count} target(s) at version {version} -> {}",
        out.display()
    );
    Ok(())
}

/// Sign the same `targets.json` again with a later expiry. Its version stays, because that is the
/// app build it installs.
fn renew(flags: &Flags) -> Result<(), String> {
    let key = load_key(ROLE_SEED)?;
    let dir = PathBuf::from(flags.one("dir")?);
    let root = verify_roots(&read_roots(&dir)?, &load_pins()?).map_err(text)?;
    let path = dir.join("targets.json");
    let file = read(&path)?;
    // Expired is the case this repairs, so check the signature as of the epoch.
    let targets = verify_targets(&file, &root, &utc(0)).map_err(text)?;
    let had_old = ReleaseMetadata::from_json(&file)
        .map_err(text)?
        .signatures
        .len()
        > 1;
    let signed = targets.expiring(expiry(flags.number("expires-days")?)?);
    let keyid = keyid(&root, Role::Targets, &key)?;
    let metadata = if had_old {
        sign_targets_for_old_clients(signed, &keyid, &key)
    } else {
        sign_targets(signed, keyid, &key)
    };
    write(&path, &metadata.and_then(|m| m.to_json()).map_err(text)?)
}

/// Sign `snapshot.json` and `timestamp.json` for a `targets.json` that verifies.
fn online(flags: &Flags) -> Result<(), String> {
    let dir = PathBuf::from(flags.one("dir")?);
    let root = verify_roots(&read_roots(&dir)?, &load_pins()?).map_err(text)?;
    let targets = read(&dir.join("targets.json"))?;
    let now = now()?;
    verify_targets(&targets, &root, &utc(now)).map_err(text)?;
    // The time in seconds rises without anyone keeping a counter, and fits until 2106.
    let version = u32::try_from(now).map_err(|_| "the clock is past 2106".to_owned())?;
    let mut file = targets;
    for (role, seed, days) in [
        (Role::Snapshot, "HEARTH_SNAPSHOT_SEED", 7),
        (Role::Timestamp, "HEARTH_TIMESTAMP_SEED", 1),
    ] {
        let key = load_key(seed)?;
        let keyid = keyid(&root, role, &key)?;
        file = sign_pointer(role, &file, version, expiry(days)?, &keyid, &key).map_err(text)?;
        write(&dir.join(format!("{}.json", role.as_str())), &file)?;
    }
    Ok(())
}

/// Run the client's check on a directory, with the pins a release build carries.
fn verify(flags: &Flags) -> Result<(), String> {
    let dir = PathBuf::from(flags.one("dir")?);
    let repository = Repository {
        roots: read_roots(&dir)?,
        timestamp: read(&dir.join("timestamp.json"))?,
        snapshot: read(&dir.join("snapshot.json"))?,
        targets: read(&dir.join("targets.json"))?,
    };
    let verified = repository
        .verify(&load_pins()?, &SeenVersions::default(), &utc(now()?))
        .map_err(text)?;
    if flags.optional("newer-than")?.is_some() {
        verified
            .targets
            .ensure_newer_than(flags.number("newer-than")?)
            .map_err(text)?;
    }
    println!("{}", verified.targets.version());
    Ok(())
}

/// Write an unsigned root file from public keys.
fn root_new(flags: &Flags) -> Result<(), String> {
    let days = match flags.optional("expires-days")? {
        Some(_) => flags.number("expires-days")?,
        None => 365,
    };
    let root = SignedRoot::new(
        flags.number("version")?,
        expiry(days)?,
        flags.named_keys("root")?,
        flags.named_keys("targets")?,
        flags.named_keys("snapshot")?,
        flags.named_keys("timestamp")?,
    );
    eprintln!(
        "root {} expires {} and needs {} of {} signatures",
        root.version,
        root.expires,
        root.roles.root.threshold,
        root.roles.root.keyids.len()
    );
    write(
        Path::new(flags.one("out")?),
        &unsigned(&root).map_err(text)?,
    )
}

/// Add one root key's signature to a root file.
fn root_sign(flags: &Flags) -> Result<(), String> {
    let path = Path::new(flags.one("file")?);
    let signed = add_signature(&read(path)?, flags.one("keyid")?, &load_key(ROLE_SEED)?);
    write(path, &signed.map_err(text)?)
}

/// Print the pins for a signed root file, having checked that they verify it.
fn pins(flags: &Flags) -> Result<(), String> {
    let file = read(Path::new(flags.one("file")?))?;
    let root = last_root(std::slice::from_ref(&file))?;
    let ids = root.roles.root.keyids.join(",");
    let keys = root.root_keys_b64().join(",");
    if root.version == 1 {
        let pins = RootPins::parse(&ids, &keys).map_err(text)?;
        verify_roots(&[file], &pins).map_err(text)?;
    }
    println!("HEARTH_ROOT_KEY_ID={ids}\nHEARTH_ROOT_PUBKEY_B64={keys}");
    Ok(())
}

/// `--name value` flags; `--old-clients` alone takes no value.
struct Flags(BTreeMap<String, Vec<String>>);

impl Flags {
    fn parse(args: &[String], known: &[&str]) -> Result<Self, String> {
        let mut flags: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let name = arg
                .strip_prefix("--")
                .filter(|name| known.contains(name))
                .ok_or_else(|| format!("unknown flag {arg:?}"))?;
            let value = if name == "old-clients" {
                String::new()
            } else {
                args.next()
                    .cloned()
                    .ok_or_else(|| format!("missing value for {arg}"))?
            };
            flags.entry(name.to_owned()).or_default().push(value);
        }
        Ok(Self(flags))
    }

    fn optional(&self, name: &str) -> Result<Option<&str>, String> {
        match self.0.get(name).map(Vec::as_slice) {
            None => Ok(None),
            Some([value]) => Ok(Some(value)),
            Some(_) => Err(format!("--{name} given more than once")),
        }
    }

    fn one(&self, name: &str) -> Result<&str, String> {
        self.optional(name)?
            .ok_or_else(|| format!("missing required --{name}"))
    }

    fn number(&self, name: &str) -> Result<u32, String> {
        self.one(name)?
            .parse()
            .map_err(|_| format!("--{name} must be a non-negative integer"))
    }

    /// Every `--name <id>=<public key file>`.
    fn named_keys(&self, name: &str) -> Result<NamedKeys, String> {
        let values = self
            .0
            .get(name)
            .ok_or_else(|| format!("missing required --{name}"))?;
        values
            .iter()
            .map(|value| {
                let (id, path) = value
                    .split_once('=')
                    .filter(|(id, _)| !id.is_empty() && !id.contains(','))
                    .ok_or_else(|| format!("--{name} must be <id>=<public key file>"))?;
                let key = B64
                    .decode(read(Path::new(path))?.trim())
                    .ok()
                    .and_then(|bytes| ReleaseVerifyingKey::from_bytes(&bytes).ok())
                    .ok_or_else(|| format!("{path} is not a public key"))?;
                Ok((id.to_owned(), key))
            })
            .collect()
    }
}

/// A signing key from the base64 seed in an environment variable.
fn load_key(variable: &str) -> Result<ReleaseSigningKey, String> {
    let encoded =
        env::var(variable).map_err(|_| format!("{variable} is not set (base64 of 32 bytes)"))?;
    let bytes = B64
        .decode(encoded.trim())
        .map_err(|e| format!("{variable} is not valid base64: {e}"))?;
    let seed: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
        format!(
            "{variable} must decode to exactly 32 bytes (got {})",
            bytes.len()
        )
    })?;
    ReleaseSigningKey::from_seed(&seed).map_err(|e| format!("invalid {variable}: {e}"))
}

fn load_pins() -> Result<RootPins, String> {
    let value = |name: &str| env::var(name).map_err(|_| format!("{name} is not set"));
    RootPins::parse(
        &value("HEARTH_ROOT_KEY_ID")?,
        &value("HEARTH_ROOT_PUBKEY_B64")?,
    )
    .map_err(text)
}

fn public_b64(key: &ReleaseSigningKey) -> String {
    B64.encode(key.verifying_key().to_bytes())
}

/// The id a root gives `key` in `role`; an error if the root does not let it sign.
fn keyid(root: &SignedRoot, role: Role, key: &ReleaseSigningKey) -> Result<String, String> {
    root.keyid_for(role, &key.verifying_key())
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "root {} does not name this key for {}",
                root.version,
                role.as_str()
            )
        })
}

/// `1.root.json`, `2.root.json` and so on, up to the first gap.
fn read_roots(dir: &Path) -> Result<Vec<String>, String> {
    (1_u32..)
        .map(|n| dir.join(format!("{n}.root.json")))
        .take_while(|path| path.exists())
        .map(|path| read(&path))
        .collect()
}

/// The newest root's body, unverified: only good for looking up a key id.
fn last_root(roots: &[String]) -> Result<SignedRoot, String> {
    #[derive(serde::Deserialize)]
    struct File {
        signed: SignedRoot,
    }
    let last = roots.last().ok_or("no root file")?;
    serde_json::from_str::<File>(last)
        .map(|file| file.signed)
        .map_err(|e| format!("not a root file: {e}"))
}

fn now() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "the clock is before 1970".to_owned())
}

fn expiry(days: u32) -> Result<String, String> {
    Ok(utc(now()? + u64::from(days) * DAY))
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    fs::write(path, contents).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[allow(clippy::needless_pass_by_value)] // for map_err
fn text(error: hearth_release::Error) -> String {
    error.to_string()
}

/// Whether a file is a metadata or signature sidecar, which must not be a target.
fn is_metadata_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "json" | "sig" | "pem" | "sha256"
            )
        })
}
