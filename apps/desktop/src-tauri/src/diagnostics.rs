//! Help > About and Help > Export diagnostics (P12.4, AC-WIN-7).
//!
//! The shell gathers what only it can know (the installed version, the OS
//! build, the webview version, the hardware tier) into a
//! [`DiagnosticsInfo`]; `hearth-diagnostics` turns it and the local event log
//! into an archive, and the user picks where it is saved. Nothing is sent.

use std::time::{SystemTime, UNIX_EPOCH};

use hearth_diagnostics::archive;
use hearth_diagnostics::log::{Event, Outcome};
use hearth_diagnostics::{
    BuildInfo, DiagnosticsInfo, EmberInfo, HardwareInfo, ModelStatus, PlatformInfo,
};
use hearth_ember_bridge::{select_tier, HardwareProfile};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::ember::EmberSetup;
use crate::state::AppState;

/// The model Ember verified and loaded, or `NotInstalled` while it is loading,
/// missing, damaged or held back for lack of memory.
pub fn model_status(setup: &EmberSetup) -> ModelStatus {
    match (
        setup.status.state.as_str(),
        &setup.model_file,
        &setup.status.sha256,
    ) {
        ("ready", Some(file), Some(sha256)) => ModelStatus::Verified {
            file: file.clone(),
            sha256: sha256.clone(),
        },
        _ => ModelStatus::NotInstalled,
    }
}

/// What this build and machine are, for About and `manifest.json`.
pub fn gather(app: &AppHandle) -> DiagnosticsInfo {
    let profile = HardwareProfile::detect();
    let tier = select_tier(&profile);
    DiagnosticsInfo {
        build: BuildInfo {
            product: "Hearth Suite".to_owned(),
            version: app.package_info().version.to_string(),
            commit: stamped(option_env!("HEARTH_BUILD_COMMIT")),
            channel: stamped(option_env!("HEARTH_UPDATE_CHANNEL")),
        },
        platform: PlatformInfo {
            os: sysinfo::System::long_os_version(),
            os_build: sysinfo::System::kernel_version(),
            arch: std::env::consts::ARCH.to_owned(),
            webview: tauri::webview_version().ok(),
        },
        hardware: HardwareInfo {
            ram_mb: profile.ram_mb,
            cpu_threads: std::thread::available_parallelism().map_or(1, usize::from),
            tier: tier.id().to_owned(),
        },
        ember: EmberInfo {
            tier: tier.id().to_owned(),
            tier_name: tier.name().to_owned(),
            // The bundled model as Ember verified it on load (P13.2).
            model: app
                .try_state::<AppState>()
                .map_or(ModelStatus::NotInstalled, |state| state.ember_model()),
        },
    }
}

fn stamped(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// Help > About: product, version, commit, channel, Ember tier and model.
#[tauri::command]
pub fn about_info(app: AppHandle) -> DiagnosticsInfo {
    gather(&app)
}

/// Help > Export diagnostics: ask where to save, then write the archive.
///
/// Resolves to the saved path, or `None` if the user cancelled.
///
/// # Errors
/// Returns a plain-language message if the archive cannot be built or saved.
#[tauri::command]
pub async fn export_diagnostics(app: AppHandle) -> Result<Option<String>, String> {
    let result = tauri::async_runtime::spawn_blocking(move || save(&app))
        .await
        .map_err(|e| e.to_string())?;
    result
}

fn save(app: &AppHandle) -> Result<Option<String>, String> {
    let state = app.state::<AppState>();
    let info = gather(app);
    let file_name = format!("hearth-diagnostics-{}.zip", info.build.version);
    let Some(target) = app
        .dialog()
        .file()
        .set_title("Save diagnostics")
        .set_file_name(&file_name)
        .add_filter("ZIP archive", &["zip"])
        .blocking_save_file()
    else {
        state.record(&Event::DiagnosticsExport {
            outcome: Outcome::Cancelled,
        });
        return Ok(None);
    };
    let outcome = target
        .into_path()
        .map_err(|e| e.to_string())
        .and_then(|path| {
            let bytes = archive::build(&info, &state.data_dir, state.log.dir(), now_unix_ms())
                .map_err(|e| e.to_string())?;
            std::fs::write(&path, bytes).map_err(|e| format!("could not save the file: {e}"))?;
            Ok(path.display().to_string())
        });
    state.record(&Event::DiagnosticsExport {
        outcome: if outcome.is_ok() {
            Outcome::Ok
        } else {
            Outcome::Failed
        },
    });
    outcome.map(Some)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hearth_ffi::dto::EmberStatusDto;

    use super::*;
    use crate::backend::UnconfiguredBackend;

    fn setup(state: &str, file: Option<&str>, sha256: Option<&str>) -> EmberSetup {
        EmberSetup {
            backend: Arc::new(UnconfiguredBackend::loading()),
            status: EmberStatusDto {
                state: state.to_owned(),
                message: None,
                model: Some("Phi-3-mini-4k-instruct Q4".to_owned()),
                sha256: sha256.map(str::to_owned),
            },
            model_file: file.map(str::to_owned),
        }
    }

    #[test]
    fn a_loaded_model_is_reported_with_its_file_and_hash() {
        let sha = "8a83c7fb9049a9b2e92266fa7ad04933bb53aa1e85136b7b30f1b8000ff2edef";
        match model_status(&setup(
            "ready",
            Some("Phi-3-mini-4k-instruct-q4.gguf"),
            Some(sha),
        )) {
            ModelStatus::Verified { file, sha256 } => {
                assert_eq!(file, "Phi-3-mini-4k-instruct-q4.gguf");
                assert_eq!(sha256, sha);
            }
            ModelStatus::NotInstalled => panic!("a ready model must be reported as verified"),
        }
    }

    #[test]
    fn a_model_that_is_not_ready_is_not_reported_as_installed() {
        for state in ["loading", "not_installed", "damaged", "insufficient_memory"] {
            assert!(
                matches!(
                    model_status(&setup(state, None, None)),
                    ModelStatus::NotInstalled
                ),
                "{state}"
            );
        }
        // Ready without a verified file and hash is not enough.
        assert!(matches!(
            model_status(&setup("ready", None, Some("ab"))),
            ModelStatus::NotInstalled
        ));
    }
}
