//! Window creation with one WebView2 argument set (P13 gate, AC-WIN-6, AC-REL-4).
//!
//! WebView2 ignores `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` whenever the app sets browser
//! arguments through the WebView2 API, and wry always does (its default switches off the
//! mini menu and SmartScreen). Two consequences, both seen on the Windows test runner:
//!
//! - flags meant to quiet WebView2's own background traffic never arrived, so the app set
//!   none and WebView2 made connections the zero-egress check (AC-REL-4) counts;
//! - msedgedriver passes WebView2 its debugging port through that variable, so WebDriver
//!   sessions never started ("DevToolsActivePort file doesn't exist").
//!
//! Every window is therefore built here with an explicit argument string. All webviews
//! share one WebView2 user-data folder, and WebView2 refuses a second environment on the
//! same folder with different options, so the main window and document windows must use
//! the same string.
//!
//! Test builds only (`--features webdriver`, which `ci/desktop/package.sh` sets for the
//! test channel alone): when tauri-driver launches the app it sets
//! `TAURI_WEBVIEW_AUTOMATION=true`, and the arguments msedgedriver placed in
//! `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` are appended. A stable or beta binary does not
//! contain this path, so no environment variable can open a debugging port on a user's
//! machine.

use std::sync::atomic::{AtomicUsize, Ordering};

use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

/// wry's own disabled features, kept: no mini menu, no PDF mini menu, no SmartScreen
/// (which sends visited URLs to Microsoft).
const DISABLED_FEATURES: [&str; 3] = ["msWebOOUI", "msPdfOOUI", "msSmartScreenProtection"];

/// Autoplay without a gesture, as Tauri sets, and no proxy: the webview loads only the app's
/// own pages (the app's network calls go through Rust), so it has no use for a proxy, and
/// without this switch it looks one up by WPAD on every start.
const BASE_ARGS: &str = "--autoplay-policy=no-user-gesture-required --no-proxy-server";

/// Chromium switches that turn off background requests the app never asked for: field
/// trials and component updates, domain reliability reports, sync, hyperlink auditing
/// pings, phishing-model downloads, default apps and first-run work. Metrics are
/// recorded locally only and never uploaded.
const QUIET_ARGS: &str = "--disable-background-networking --disable-component-update \
     --disable-domain-reliability --disable-sync --no-pings \
     --disable-client-side-phishing-detection --disable-default-apps --no-first-run \
     --metrics-recording-only";

/// Modules a document window can open (mirrors `MODULES` in `src/main.ts`).
const MODULES: [&str; 4] = ["writer", "sheets", "records", "calendar"];

/// The WebView2 arguments for every window of this process.
pub fn browser_args() -> String {
    let automation = cfg!(feature = "webdriver")
        && std::env::var("TAURI_WEBVIEW_AUTOMATION").as_deref() == Ok("true");
    let driver_args = if automation {
        std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").ok()
    } else {
        None
    };
    compose_args(driver_args.as_deref())
}

/// The fixed arguments, plus the WebDriver arguments when given.
///
/// Chromium keeps the last copy of a repeated switch, so the driver's arguments go first and
/// the fixed ones after them, and a `--disable-features` list from the driver is merged into
/// ours rather than left to replace it (run 52191779127: with the driver attached, WebView2
/// looked up SmartScreen, which our list switches off).
fn compose_args(driver_args: Option<&str>) -> String {
    let mut features: Vec<&str> = DISABLED_FEATURES.to_vec();
    let mut leading: Vec<&str> = Vec::new();
    for token in driver_args.unwrap_or_default().split_whitespace() {
        if let Some(list) = token.strip_prefix("--disable-features=") {
            for feature in list.split(',').filter(|f| !f.is_empty()) {
                if !features.contains(&feature) {
                    features.push(feature);
                }
            }
        } else {
            leading.push(token);
        }
    }
    let fixed = format!(
        "--disable-features={} {BASE_ARGS} {QUIET_ARGS}",
        features.join(",")
    );
    if leading.is_empty() {
        fixed
    } else {
        format!("{} {fixed}", leading.join(" "))
    }
}

/// Build a window on an app page with the shared arguments.
fn build<R: Runtime, M: Manager<R>>(
    manager: &M,
    label: &str,
    path: String,
) -> tauri::Result<tauri::WebviewWindow<R>> {
    WebviewWindowBuilder::new(manager, label, WebviewUrl::App(path.into()))
        .title("Hearth Suite")
        .inner_size(1100.0, 760.0)
        .min_inner_size(720.0, 480.0)
        .additional_browser_args(&browser_args())
        .build()
}

/// Create the main window (the configuration declares it with `"create": false`).
pub fn create_main<R: Runtime, M: Manager<R>>(manager: &M) -> tauri::Result<()> {
    build(manager, "main", "index.html".to_owned()).map(|_| ())
}

/// The page path for a document window, or an error for an unknown module or a
/// malformed Bundle ID. Only known modules and plain identifiers reach the URL.
fn document_path(module: &str, bundle_id: Option<&str>) -> Result<String, String> {
    if !MODULES.contains(&module) {
        return Err(format!("unknown module: {module}"));
    }
    let mut path = format!("index.html?module={module}");
    if let Some(id) = bundle_id {
        let valid = !id.is_empty()
            && id.len() <= 64
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !valid {
            return Err("malformed bundle id".to_owned());
        }
        path.push_str("&open=");
        path.push_str(id);
    }
    Ok(path)
}

/// Open a document in a new window (W28). Replaces the frontend's direct
/// `WebviewWindow` creation, which could not set the shared arguments and needed the
/// broader `core:webview:allow-create-webview-window` permission.
#[tauri::command]
pub fn open_document_window<R: Runtime>(
    app: AppHandle<R>,
    module: String,
    bundle_id: Option<String>,
) -> Result<(), String> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let path = document_path(&module, bundle_id.as_deref())?;
    let label = format!("doc-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    build(&app, &label, path)
        .map(|_| ())
        .map_err(|error| format!("could not open a window: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_wry_defaults_and_quiets_background_traffic() {
        let args = compose_args(None);
        assert!(args.contains("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"));
        for flag in [
            "--disable-background-networking",
            "--disable-component-update",
            "--no-pings",
            "--no-proxy-server",
        ] {
            assert!(args.contains(flag), "{flag} missing from {args}");
        }
        assert!(
            !args.contains("remote-debugging"),
            "no debugging port by default"
        );
    }

    #[test]
    fn driver_arguments_go_first_and_fixed_switches_win() {
        let args = compose_args(Some(" --remote-debugging-port=9222 "));
        assert!(args.starts_with("--remote-debugging-port=9222 --disable-features="));
        assert_eq!(compose_args(Some("  ")), compose_args(None));
    }

    #[test]
    fn a_driver_feature_list_is_merged_not_left_to_replace_ours() {
        let args = compose_args(Some("--disable-features=Translate,msWebOOUI --port=1"));
        assert_eq!(args.matches("--disable-features=").count(), 1, "{args}");
        assert!(args
            .contains("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate"));
        assert!(args.starts_with("--port=1 "));
    }

    #[test]
    #[cfg(not(feature = "webdriver"))]
    fn release_builds_ignore_the_driver_variables() {
        // Without the feature the environment is never read for extra arguments.
        std::env::set_var("TAURI_WEBVIEW_AUTOMATION", "true");
        std::env::set_var(
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            "--remote-debugging-port=9222",
        );
        let args = browser_args();
        std::env::remove_var("TAURI_WEBVIEW_AUTOMATION");
        std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
        assert!(!args.contains("remote-debugging"));
    }

    #[test]
    fn document_paths_admit_only_known_modules_and_plain_ids() {
        assert_eq!(
            document_path("writer", None).unwrap(),
            "index.html?module=writer"
        );
        assert_eq!(
            document_path("sheets", Some("0b7c1f2e-9a4d-4e1b-8c3f-1d2e3f4a5b6c")).unwrap(),
            "index.html?module=sheets&open=0b7c1f2e-9a4d-4e1b-8c3f-1d2e3f4a5b6c"
        );
        assert!(document_path("https://example.com", None).is_err());
        assert!(document_path("writer", Some("x&module=records")).is_err());
        assert!(document_path("writer", Some("")).is_err());
        assert!(document_path("writer", Some(&"a".repeat(65))).is_err());
    }
}
