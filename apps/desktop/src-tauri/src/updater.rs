//! Verified auto-update (diagram 06d, AC-DESK-3, AC-REL-6, ADR-HS-010).
//!
//! The flow: fetch the channel's TUF metadata (root chain, timestamp, snapshot, targets), verify
//! all of it from the pinned root keys, **reject expired or older metadata, and match the
//! downloaded artifact's hash and length before anything is installed**. The cryptographic
//! substance is `hearth_release::Repository::verify`, tested in that crate; this module is the
//! network, the Tauri orchestration and the build-time configuration.
//!
//! Two independent layers must agree before an update is applied: the TUF / ML-DSA check here
//! and the platform updater's own signed download (`tauri-plugin-updater`).
//!
//! All trust material is provisioned at build time (`option_env!`) so it is baked into the
//! binary, never read from the runtime environment an attacker could influence. An unconfigured
//! build fails closed: every update is rejected and offline use is never blocked.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

use hearth_release::{
    artifact_name_from_url, utc, Error, Repository, RootPins, SeenVersions, VerifiedRepository,
    VerifiedTargets,
};

use hearth_diagnostics::log::{Event, Outcome};

use crate::state::AppState;

/// The ids of the pinned root keys, comma-separated (`hearth-tuf-sign pins`).
const ROOT_KEY_IDS: &str = match option_env!("HEARTH_ROOT_KEY_ID") {
    Some(ids) => ids,
    None => "",
};

/// The pinned root keys (ML-DSA-65, base64), comma-separated in the order of the ids. Without
/// them **every** update is rejected as untrusted: the client fails closed.
const ROOT_PUBKEYS_B64: &str = match option_env!("HEARTH_ROOT_PUBKEY_B64") {
    Some(keys) => keys,
    None => "",
};

/// The most a metadata file may weigh, so that a hostile feed cannot fill memory.
const MAX_METADATA_BYTES: usize = 1 << 20;

/// The most root rotations followed in one check.
const MAX_ROOTS: u32 = 64;

/// The TUF release channel base URL, baked at build time. Empty -> update checks
/// are a non-blocking no-op (offline-safe; the app still runs fully).
const CHANNEL_BASE_URL: &str = match option_env!("HEARTH_UPDATE_URL") {
    Some(url) => url,
    None => "",
};

/// Which channel this build follows (`beta` or `stable`).
const CHANNEL: &str = match option_env!("HEARTH_UPDATE_CHANNEL") {
    Some(channel) => channel,
    None => "stable",
};

/// The result of an update check, mirrored by the TypeScript `UpdateStatus`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpdateStatus {
    /// No newer verified update is available.
    UpToDate,
    /// A newer, signature-and-hash-verifiable update exists.
    Available {
        /// The offered metadata version.
        version: String,
    },
    /// The check failed (offline, unreachable, or verification error).
    Error {
        /// A plain-language explanation.
        message: String,
    },
}

/// The URL of this channel's feed directory, or `None` when no channel is configured (the update
/// feature is then a non-blocking no-op).
fn feed_url(base: &str, channel: &str) -> Option<String> {
    (!base.is_empty()).then(|| format!("{}/{channel}", base.trim_end_matches('/')))
}

/// The metadata version this build trusts as its floor (rollback protection).
///
/// The greater of the version baked at build time and the last version we
/// recorded installing, so a downgrade is always refused even across restarts.
fn current_version() -> u32 {
    let baked = option_env!("HEARTH_BUILD_VERSION")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    let persisted = version_file()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    resolve_version(baked, persisted)
}

/// Pure rollback floor: the newer of the baked and persisted versions.
fn resolve_version(baked: u32, persisted: u32) -> u32 {
    baked.max(persisted)
}

/// Where the updater keeps its state (per-user data directory).
fn state_file(name: &str) -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("Hearth").join(name))
}

/// Where the last-installed metadata version is recorded.
fn version_file() -> Option<PathBuf> {
    state_file("installed-version")
}

/// Record a value for later checks. Best effort: losing it costs replay protection back to the
/// baked floor, never the ability to work.
fn save(path: Option<PathBuf>, contents: &str) {
    if let Some(path) = path {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, contents);
    }
}

/// The metadata versions already accepted on this channel.
fn load_seen(path: &Path) -> SeenVersions {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Whether verified metadata offers something newer than `current`.
fn status_of(verified: Result<VerifiedTargets, String>, current: u32) -> UpdateStatus {
    match verified {
        Err(message) => UpdateStatus::Error { message },
        Ok(targets) if targets.ensure_newer_than(current).is_ok() => UpdateStatus::Available {
            version: targets.version().to_string(),
        },
        Ok(_) => UpdateStatus::UpToDate,
    }
}

/// Fetch one metadata file over HTTPS; `None` when the feed does not have it.
async fn fetch(client: &reqwest::Client, url: &str) -> Result<Option<String>, String> {
    let mut response = client.get(url).send().await.map_err(|e| e.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!(
            "release channel returned HTTP {}",
            response.status()
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > MAX_METADATA_BYTES {
            return Err("release metadata is too large".to_owned());
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Fetch every metadata file of a channel. Nothing in the result is trusted yet.
async fn fetch_repository(feed: &str) -> Result<Repository, String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let mut roots = Vec::new();
    for version in 1..=MAX_ROOTS {
        match fetch(&client, &format!("{feed}/{version}.root.json")).await? {
            Some(root) => roots.push(root),
            None => break,
        }
    }
    let mut files = Vec::new();
    for name in ["timestamp.json", "snapshot.json", "targets.json"] {
        let file = fetch(&client, &format!("{feed}/{name}")).await?;
        files.push(file.ok_or_else(|| format!("the release channel has no {name}"))?);
    }
    let [timestamp, snapshot, targets] =
        <[String; 3]>::try_from(files).map_err(|_| "release metadata is incomplete".to_owned())?;
    Ok(Repository {
        roots,
        timestamp,
        snapshot,
        targets,
    })
}

/// Check fetched metadata against the baked pins, the versions already seen and the clock.
fn verify(repository: &Repository, seen: &SeenVersions) -> Result<VerifiedRepository, Error> {
    let pins = RootPins::parse(ROOT_KEY_IDS, ROOT_PUBKEYS_B64)?;
    // A clock before 1970 reads as 1970, which only skips the expiry check.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    repository.verify(&pins, seen, &utc(now))
}

/// Our independent trust gate: the channel's release list, fetched and fully verified.
async fn verified_targets() -> Result<VerifiedTargets, String> {
    let feed = feed_url(CHANNEL_BASE_URL, CHANNEL)
        .ok_or_else(|| "release channel not configured".to_owned())?;
    let repository = fetch_repository(&feed).await?;
    // Per channel: beta and stable have separate roots and count separately.
    let path = state_file(&format!("update-metadata-{CHANNEL}.json"));
    let seen = path.as_deref().map(load_seen).unwrap_or_default();
    let verified = verify(&repository, &seen).map_err(|e| e.to_string())?;
    if verified.seen != seen {
        if let Ok(json) = serde_json::to_string(&verified.seen) {
            save(path, &json);
        }
    }
    Ok(verified.targets)
}

/// Check for a verified update (invoked from the webview on startup).
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> UpdateStatus {
    let status = status_of(verified_targets().await, current_version());
    app.state::<AppState>().record(&Event::UpdateCheck {
        outcome: match status {
            UpdateStatus::UpToDate => Outcome::UpToDate,
            UpdateStatus::Available { .. } => Outcome::Available,
            UpdateStatus::Error { .. } => Outcome::Failed,
        },
    });
    status
}

/// Download and install a verified update, then relaunch.
///
/// In order: (1) fetch and verify the TUF metadata again from the pinned
/// roots and reject rollbacks; (2) ask the platform updater for the matching
/// release and download its bytes (the plugin checks its own signature); (3)
/// match those bytes against the TUF-signed hash + length, the mandatory gate;
/// (4) install (OS-correct) and record the new version; (5) relaunch. Nothing is
/// written to disk before step 3 passes.
///
/// # Errors
/// Returns a plain-language message if the channel is unconfigured/unreachable,
/// verification fails, no matching artifact is offered, or the install fails.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let result = install_verified(&app).await;
    // Success restarts the app inside `install_verified`, which logs it first.
    if result.is_err() {
        app.state::<AppState>().record(&Event::UpdateInstall {
            outcome: Outcome::Failed,
        });
    }
    result
}

/// The body of [`install_update`]; see its documentation.
async fn install_verified(app: &AppHandle) -> Result<(), String> {
    // 1. Our independent trust gate: fetch + verify the TUF metadata.
    let verified = verified_targets().await?;
    verified
        .ensure_newer_than(current_version())
        .map_err(|e| e.to_string())?;

    // 2. Ask the platform updater for the matching release.
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no update offered by the channel".to_owned())?;

    // 3. Download the artifact (the plugin verifies its own signature), then
    //    require the bytes to match the TUF-signed target of the same name.
    //    The name comes from the download URL, never from guessing by
    //    extension: Windows publishes both an .msi and a -setup.exe (AC-WIN-4).
    let target = artifact_name_from_url(update.download_url.as_str())
        .ok_or_else(|| "the update URL names no installer file".to_owned())?;
    let bytes = update
        .download(|_downloaded, _total| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    verified
        .verify_artifact(&target, &bytes)
        .map_err(|e| e.to_string())?;

    // 4. Apply (OS-correct) and record the new installed version for rollback
    //    protection on the next launch.
    update.install(&bytes).map_err(|e| e.to_string())?;
    save(version_file(), &verified.version().to_string());

    // 5. Relaunch into the freshly installed version (diverges).
    app.state::<AppState>().record(&Event::UpdateInstall {
        outcome: Outcome::Ok,
    });
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_without_pinned_roots_refuses_every_update() {
        if ROOT_KEY_IDS.is_empty() {
            let refused = verify(&Repository::default(), &SeenVersions::default());
            assert!(matches!(refused, Err(Error::Metadata(_))));
        }
    }

    #[test]
    fn there_is_no_feed_without_a_channel_url() {
        assert_eq!(feed_url("", "beta"), None);
        for base in ["https://r.example", "https://r.example/"] {
            assert_eq!(
                feed_url(base, "stable").as_deref(),
                Some("https://r.example/stable")
            );
        }
    }

    #[test]
    fn unreadable_seen_versions_start_again_from_nothing() {
        // nosemgrep: rust.lang.security.temp-dir.temp-dir -- a test, with nothing secret in the file
        let path = std::env::temp_dir().join(format!("hearth-seen-{}", std::process::id()));
        assert_eq!(load_seen(&path), SeenVersions::default());
        let seen = SeenVersions {
            root: 2,
            timestamp: 9,
            snapshot: 7,
        };
        save(Some(path.clone()), &serde_json::to_string(&seen).unwrap());
        assert_eq!(load_seen(&path), seen);
        save(Some(path.clone()), "not json");
        assert_eq!(load_seen(&path), SeenVersions::default());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn rollback_floor_is_the_newer_version() {
        assert_eq!(resolve_version(0, 0), 0);
        assert_eq!(resolve_version(7, 3), 7); // baked build floor wins
        assert_eq!(resolve_version(3, 9), 9); // a later install wins
    }
}
