//! App updates from GitHub releases (tauri-plugin-updater; ADR 0011).
//!
//! The app checks a while after start and then twice a day. It never installs on its own: the
//! installer restarts the app and would cut off a call that uses the camera. The user clicks
//! Install in the window (or the tray), and the camera and phone are released first.
//! The portable exe can't replace itself, so it only points to the release page.

use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

const FIRST_CHECK_AFTER: Duration = Duration::from_secs(15);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
pub const RELEASES_URL: &str = "https://github.com/apoorvnema/phonecam-bridge/releases/latest";

/// A newer version, as the UI shows it.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    /// False for the portable exe: it can only open the release page.
    pub can_install: bool,
}

/// The newest update found so far, for windows opened after the check.
#[derive(Default)]
pub struct Updates(pub Mutex<Option<UpdateInfo>>);

const PORTABLE: bool = cfg!(feature = "portable");

/// Checks now; on success remembers the result and tells the UI and tray.
pub async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let found = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    let info = found.map(|u| UpdateInfo {
        version: u.version,
        notes: u.body,
        can_install: !PORTABLE,
    });
    if let Some(i) = &info {
        tracing::info!(version = %i.version, "update available");
    }
    *app.state::<Updates>().0.lock().unwrap() = info.clone();
    let _ = app.emit("update", &info);
    if let Some(tray) = app.try_state::<crate::TrayItems>() {
        tray.render_update(info.as_ref());
    }
    Ok(info)
}

/// Background checks for the app's lifetime.
pub fn start_checks(app: &AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("phonecam-update-check".into())
        .spawn(move || {
            std::thread::sleep(FIRST_CHECK_AFTER);
            loop {
                if let Err(e) = tauri::async_runtime::block_on(check(&app)) {
                    tracing::warn!(error = %e, "update check failed");
                }
                std::thread::sleep(CHECK_EVERY);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "update checks not started");
    }
}

/// Downloads and installs the update, then restarts. The camera and phone are released before
/// the installer runs, because it stops the Frame Server to replace the camera DLL.
pub async fn install(app: &AppHandle) -> Result<(), String> {
    if PORTABLE {
        open_releases();
        return Ok(());
    }
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("PhoneCam Bridge is already up to date.")?;
    tracing::info!(version = %update.version, "downloading update");
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(state) = handle.try_state::<crate::AppState>() {
            state.screens.close_all();
            state.core.shutdown();
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    // On Windows this starts the installer and ends the process; the installer restarts the app.
    update.install(bytes).map_err(|e| e.to_string())?;
    app.restart();
}

/// Opens the latest release in the browser.
pub fn open_releases() {
    #[cfg(windows)]
    let r = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", RELEASES_URL])
        .spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(RELEASES_URL).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open")
        .arg(RELEASES_URL)
        .spawn();
    if let Err(e) = r {
        tracing::warn!(error = %e, "could not open the release page");
    }
}
