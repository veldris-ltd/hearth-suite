//! Loading Ember's bundled model at start-up (P13.2, ADR-HS-009).
//!
//! Runs on a background thread after the window opens: hashing 2.4 GB takes a
//! few seconds and must not hold up the UI. Until it finishes, the core answers
//! with a "getting ready" message. The order is fixed:
//!
//! 1. Memory: below 6 GB available, stop with a message naming the need
//!    (`AC-AI-12`).
//! 2. Locate: the installer's `resources/models`, else `<data>/models` (where a
//!    separately delivered model goes, see ADR-HS-009 on Windows installer size).
//! 3. Verify size and SHA-256 against `models.lock` before llama.cpp maps the
//!    file; a mismatch shows "Ember's model file is damaged..." (`AC-AI-7`).
//! 4. Load with llama.cpp, CPU only, and swap the backend into the core.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hearth_ember_bridge::model::{ModelError, LOCK_FILE};
use hearth_ember_bridge::{
    memory_shortfall, verify, HardwareProfile, InferenceBackend, LlamaBackend, LlamaOptions,
};
use hearth_ffi::dto::EmberStatusDto;

use crate::backend::UnconfiguredBackend;

/// The backend and status Ember runs with; kept so a restore can re-apply them
/// to the fresh core.
#[derive(Clone)]
pub struct EmberSetup {
    /// What answers Ember requests.
    pub backend: Arc<dyn InferenceBackend>,
    /// What the panel shows about it.
    pub status: EmberStatusDto,
    /// The verified weights file name, once the model is loaded (diagnostics).
    pub model_file: Option<String>,
}

impl EmberSetup {
    /// The state before the background load finishes.
    pub fn loading() -> Self {
        Self {
            backend: Arc::new(UnconfiguredBackend::loading()),
            status: status("loading", None, None, None),
            model_file: None,
        }
    }

    /// A boxed handle for `HearthCore::set_ember_backend`.
    pub fn boxed_backend(&self) -> Box<dyn InferenceBackend> {
        Box::new(Arc::clone(&self.backend))
    }
}

fn status(
    state: &str,
    message: Option<String>,
    model: Option<String>,
    sha256: Option<String>,
) -> EmberStatusDto {
    EmberStatusDto {
        state: state.to_owned(),
        message,
        model,
        sha256,
    }
}

fn unavailable(state: &str, message: String) -> EmberSetup {
    EmberSetup {
        backend: Arc::new(UnconfiguredBackend::with_message(message.clone())),
        status: status(state, Some(message), None, None),
        model_file: None,
    }
}

/// The first of `candidates` that holds a `models.lock`.
fn locate(candidates: &[PathBuf]) -> Option<&Path> {
    candidates
        .iter()
        .map(PathBuf::as_path)
        .find(|dir| dir.join(LOCK_FILE).is_file())
}

/// Check memory, find, verify and load the model. Never panics; every failure
/// becomes a status with a user-facing message (details go to stderr).
pub fn load(candidates: &[PathBuf], hardware: &HardwareProfile) -> EmberSetup {
    if let Some(message) = memory_shortfall(hardware) {
        return unavailable("insufficient_memory", message);
    }
    let Some(dir) = locate(candidates) else {
        let err = ModelError::NotInstalled("no models.lock in any model directory".into());
        eprintln!("Ember: {err}");
        return unavailable("not_installed", err.user_message().to_owned());
    };
    let verified = match verify(dir) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("Ember: {err}");
            let state = match err {
                ModelError::NotInstalled(_) => "not_installed",
                _ => "damaged",
            };
            return unavailable(state, err.user_message().to_owned());
        }
    };
    match LlamaBackend::load(&verified, LlamaOptions::default()) {
        Ok(backend) => EmberSetup {
            status: status(
                "ready",
                None,
                Some(verified.lock().name.clone()),
                Some(verified.lock().sha256.clone()),
            ),
            model_file: Some(verified.lock().file.clone()),
            backend: Arc::new(backend),
        },
        Err(err) => {
            // A file that hashes correctly but llama.cpp cannot load is still
            // unusable: treat it as damaged so the fix (reinstall) is the same.
            eprintln!("Ember: {err}");
            unavailable(
                "damaged",
                hearth_ember_bridge::model::DAMAGED_MESSAGE.to_owned(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw(available_ram_mb: u64) -> HardwareProfile {
        HardwareProfile {
            ram_mb: 16_384,
            available_ram_mb,
            vram_mb: 0,
            has_npu: false,
        }
    }

    #[test]
    fn low_memory_stops_before_touching_the_disk() {
        let setup = load(&[PathBuf::from("/nonexistent")], &hw(2_048));
        assert_eq!(setup.status.state, "insufficient_memory");
        assert!(setup.status.message.unwrap().contains("6 GB"));
    }

    #[test]
    fn no_model_anywhere_is_not_installed() {
        let empty = tempfile::tempdir().unwrap();
        let setup = load(&[empty.path().to_path_buf()], &hw(16_000));
        assert_eq!(setup.status.state, "not_installed");
    }

    #[test]
    fn a_damaged_model_is_reported_as_damaged() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.gguf"), b"not the model").unwrap();
        std::fs::write(
            dir.path().join(LOCK_FILE),
            format!(
                "[[model]]\nname = \"M\"\nfile = \"m.gguf\"\nsha256 = \"{}\"\nsize = 13\n\
                 licence = \"MIT\"\nsource = \"https://x\"\n",
                "0".repeat(64)
            ),
        )
        .unwrap();
        let setup = load(&[dir.path().to_path_buf()], &hw(16_000));
        assert_eq!(setup.status.state, "damaged");
        assert_eq!(
            setup.status.message.as_deref(),
            Some("Ember's model file is damaged. Reinstall Hearth Suite to repair it.")
        );
    }
}
