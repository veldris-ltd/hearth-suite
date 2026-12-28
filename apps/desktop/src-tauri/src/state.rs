//! Application state: the one embedded [`HearthCore`] the webview drives.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

use hearth_diagnostics::log::{Event, LocalLog, Outcome};
use hearth_ffi::HearthCore;
use hearth_key_manager::{MasterSeed, RecoveryPhrase};
use zeroize::Zeroizing;

use crate::ember::EmberSetup;
use crate::keystore::{self, Origin, SeedCustody};

/// The managed Tauri state.
pub struct AppState {
    /// The embedded core. A `Mutex` because Tauri commands may run on different
    /// threads; the core itself is cheap to call.
    pub core: Mutex<HearthCore>,
    /// Monotonic generation for scheduled reminders. Each `schedule_reminders`
    /// call bumps it so timers spawned by an earlier call become no-ops, which
    /// cancels stale reminders when the calendar is re-saved (seam #11).
    pub reminder_generation: AtomicU64,
    /// The Hearth Suite data directory (e.g. `%APPDATA%\\Hearth`).
    pub data_dir: PathBuf,
    /// The local, redacted event log (`<data>/logs`, P12.4).
    pub log: LocalLog,
    /// The OS secret store holding the key that wraps the identity seed
    /// (P13.1, ADR-HS-008).
    custody: Box<dyn SeedCustody>,
    /// Ember's backend and status (P13.2). Starts as "loading"; the background
    /// model load replaces it, and a restore re-applies it to the new core.
    ember: Mutex<EmberSetup>,
}

impl AppState {
    /// Open (or create) the local store and unlock the user's identity from
    /// OS custody, migrating a plaintext seed left by an earlier build.
    ///
    /// If custody holds no key for the sealed seed, or the wrong one, the app
    /// still starts, in a temporary session, and the returned notice tells the
    /// user to restore with their recovery phrase. Nothing on disk changes
    /// until they do.
    ///
    /// # Errors
    /// Returns a message for the user if there is no OS secret store, the
    /// sealed seed cannot be read, or the data directory or store cannot be
    /// set up. Nothing is ever written in the clear on the error path.
    pub fn initialise() -> Result<(Self, Option<String>), String> {
        let dir = hearth_data_dir()?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let log = LocalLog::new(dir.join("logs"));
        let custody = keystore::os_custody().map_err(|e| {
            // The technical cause goes to stderr for support; the user sees the
            // plain message.
            eprintln!("Hearth Suite custody: {e}");
            e.user_message()
        })?;
        let had_legacy = dir.join(hearth_custody::LEGACY_FILE).exists();
        let opened = match keystore::open_identity(&dir, custody.as_ref()) {
            Ok(opened) => opened,
            Err(e @ (keystore::Error::KeyMissing | keystore::Error::WrongKey)) => {
                let notice = format!(
                    "{} Choose \"I already have a recovery phrase\" on the next screen. \
                     Until you restore, Hearth Suite runs in a temporary session and keeps nothing.",
                    e.user_message()
                );
                return Ok((Self::locked(dir, log, custody)?, Some(notice)));
            }
            Err(e) => {
                if had_legacy {
                    let _ = log.record(&Event::SeedMigration {
                        outcome: Outcome::Failed,
                    });
                }
                return Err(e.user_message());
            }
        };
        if opened.origin == Origin::Migrated {
            let _ = log.record(&Event::SeedMigration {
                outcome: Outcome::Ok,
            });
        }
        let store_path = dir.join("hearth.store");
        let mut core = HearthCore::open(
            &store_path,
            opened.seed.expose(),
            EmberSetup::loading().boxed_backend(),
        )
        .map_err(|e| e.to_string())?;
        // Report "loading" until the background model check finishes, not the
        // core's own "not installed" default.
        let ember = EmberSetup::loading();
        core.set_ember_backend(ember.boxed_backend(), ember.status.clone());
        drop(opened);
        Ok((
            Self {
                core: Mutex::new(core),
                reminder_generation: AtomicU64::new(0),
                log,
                data_dir: dir,
                custody,
                ember: Mutex::new(ember),
            },
            None,
        ))
    }

    /// A temporary session for when custody cannot open the sealed seed: the
    /// core runs on a throwaway identity and an empty store in
    /// `<data>/locked-session`, inside the user's own data folder,
    /// so onboarding can offer restore. The throwaway seed is never sealed or
    /// written. Restoring switches the core to the real store
    /// ([`restore_from_phrase`](Self::restore_from_phrase)).
    fn locked(dir: PathBuf, log: LocalLog, custody: Box<dyn SeedCustody>) -> Result<Self, String> {
        let scratch = locked_session_dir(&dir);
        // A store left by an earlier temporary session holds only an empty
        // store under a seed that was never kept: start afresh.
        let _ = fs::remove_dir_all(&scratch);
        fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
        let throwaway = MasterSeed::generate().map_err(|e| e.to_string())?;
        let mut core = HearthCore::open(
            &scratch.join("hearth.store"),
            throwaway.expose(),
            EmberSetup::loading().boxed_backend(),
        )
        .map_err(|e| e.to_string())?;
        let ember = EmberSetup::loading();
        core.set_ember_backend(ember.boxed_backend(), ember.status.clone());
        Ok(Self {
            core: Mutex::new(core),
            reminder_generation: AtomicU64::new(0),
            log,
            data_dir: dir,
            custody,
            ember: Mutex::new(ember),
        })
    }

    /// Record a local diagnostics event. Logging never fails the operation it
    /// describes, so a write error is ignored.
    pub fn record(&self, event: &Event) {
        let _ = self.log.record(event);
    }

    /// Restore the identity from a BIP-39 recovery phrase (seam #7, `AC-SEC-17`).
    ///
    /// Recovers the master seed, seals it under OS custody (never to a file in
    /// the clear), reopens the core under the restored identity, and swaps it
    /// into the managed state.
    ///
    /// # Errors
    /// Returns a message if the phrase is invalid, custody cannot be written,
    /// or the store cannot be reopened.
    pub fn restore_from_phrase(&self, phrase: &str) -> Result<(), String> {
        let dir = &self.data_dir;
        let store_path = dir.join("hearth.store");
        // Recover the seed and open the core first, so an invalid phrase
        // changes nothing on disk or in custody.
        let seed = RecoveryPhrase::parse(phrase)
            .and_then(|p| p.to_seed())
            .map_err(|e| e.to_string())?;
        let restored = HearthCore::open(
            &store_path,
            seed.expose(),
            EmberSetup::loading().boxed_backend(),
        )
        .map_err(|e| e.to_string())?;
        keystore::store_restored(dir, self.custody.as_ref(), &seed)
            .map_err(|e| e.user_message())?;
        drop(seed);
        let mut core = self
            .core
            .lock()
            .map_err(|_| "core lock poisoned".to_owned())?;
        let mut restored = restored;
        if let Ok(ember) = self.ember.lock() {
            restored.set_ember_backend(ember.boxed_backend(), ember.status.clone());
        }
        let previous = std::mem::replace(&mut *core, restored);
        drop(previous);
        drop(core);
        // If this was a temporary session (lost custody key), its throwaway
        // store is no longer open: remove it.
        let _ = fs::remove_dir_all(locked_session_dir(dir));
        Ok(())
    }

    /// Ember's state as Help > About and diagnostics report it (AC-WIN-7).
    pub fn ember_model(&self) -> hearth_diagnostics::ModelStatus {
        self.ember
            .lock()
            .map_or(hearth_diagnostics::ModelStatus::NotInstalled, |setup| {
                crate::diagnostics::model_status(&setup)
            })
    }

    /// Hand Ember's backend and status to the core, and keep them for a later
    /// restore (P13.2).
    pub fn apply_ember(&self, setup: EmberSetup) {
        if let Ok(mut core) = self.core.lock() {
            core.set_ember_backend(setup.boxed_backend(), setup.status.clone());
        }
        if let Ok(mut slot) = self.ember.lock() {
            *slot = setup;
        }
    }

    /// Re-derive the recovery phrase from the sealed seed for Settings >
    /// Recovery, on the user's explicit request.
    ///
    /// # Errors
    /// Returns a message if custody cannot open the sealed seed.
    pub fn reveal_recovery_phrase(&self) -> Result<Zeroizing<String>, String> {
        keystore::reveal_phrase(&self.data_dir, self.custody.as_ref()).map_err(|e| e.user_message())
    }
}

/// The per-user Hearth Suite data directory (e.g. `%APPDATA%\Hearth`, `~/.local/share/Hearth`).
fn hearth_data_dir() -> Result<PathBuf, String> {
    dirs::data_dir()
        .map(|d| d.join("Hearth"))
        .ok_or_else(|| "could not locate a user data directory".to_owned())
}

/// Where a temporary session keeps its throwaway store: inside the per-user
/// data directory, never the shared temp folder, so another local user cannot
/// pre-create or swap it.
fn locked_session_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("locked-session")
}
