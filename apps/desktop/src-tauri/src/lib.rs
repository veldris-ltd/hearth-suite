//! The Hearth Suite desktop client (Tauri).
//!
//! Embeds the Rust core ([`hearth_ffi::HearthCore`]) in the app process and
//! renders the web UI in the system webview, small footprint, "runs on
//! anything" (`AC-DESK-2`). The webview talks to the core through one command
//! ([`commands::hearth_invoke`]) that forwards to `hearth_ffi::call_json`, and
//! verified auto-update is handled by [`updater`] (`AC-DESK-3`).

mod backend;
mod commands;
mod diagnostics;
mod ember;
mod keystore;
mod state;
mod updater;
mod window;

use hearth_diagnostics::log::Event;
use tauri::Manager;

use state::AppState;

/// Build and run the desktop application.
///
/// # Panics
/// Panics if the Tauri runtime cannot start (a fatal, unrecoverable condition).
pub fn run() {
    // Unlock the identity before the event loop exists, so a missing OS secret
    // store stops start-up with a clear message instead of a half-built window
    // (P13.1, ADR-HS-008).
    let state = match AppState::initialise() {
        Ok((state, notice)) => {
            if let Some(notice) = notice {
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Warning)
                    .set_title("Restore your identity")
                    .set_description(&notice)
                    .set_buttons(rfd::MessageButtons::Ok)
                    .show();
            }
            state
        }
        Err(message) => {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Hearth Suite cannot start")
                .set_description(&message)
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
            eprintln!("Hearth Suite cannot start: {message}");
            std::process::exit(1);
        }
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            state.record(&Event::AppStarted {
                version: app.package_info().version.to_string(),
            });
            app.manage(state);
            // Verify and load Ember's model off the UI thread (P13.2).
            let handle = app.handle().clone();
            let candidates = {
                let state = handle.state::<AppState>();
                let mut dirs = Vec::new();
                if let Ok(resources) = handle.path().resource_dir() {
                    dirs.push(resources.join("models"));
                }
                dirs.push(state.data_dir.join("models"));
                dirs
            };
            std::thread::Builder::new()
                .name("ember-load".into())
                .spawn(move || {
                    let hardware = hearth_ember_bridge::HardwareProfile::detect();
                    let setup = ember::load(&candidates, &hardware);
                    let state = handle.state::<AppState>();
                    state.record(&Event::EmberModel {
                        outcome: if setup.status.state == "ready" {
                            hearth_diagnostics::log::Outcome::Ok
                        } else {
                            hearth_diagnostics::log::Outcome::Failed
                        },
                    });
                    state.apply_ember(setup);
                })?;
            // The main window is built here, not from tauri.conf.json, so it carries the
            // shared WebView2 arguments (window.rs).
            window::create_main(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::hearth_invoke,
            commands::restore_identity,
            commands::reveal_recovery_phrase,
            commands::schedule_reminders,
            diagnostics::about_info,
            diagnostics::export_diagnostics,
            updater::check_for_update,
            updater::install_update,
            window::open_document_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Hearth Suite desktop application");
}
