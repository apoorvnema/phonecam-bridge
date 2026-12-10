//! PhoneCam Bridge desktop app: tray icon + one window. It only *renders* the status owned by
//! `phonecam-core` (AGENTS rule 2); every action is forwarded to the core `Controller`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(windows, feature = "portable"))]
mod portable;
mod screen;
mod update;

use phonecam_adb::Adb;
use phonecam_core::{
    ConnectionState, Controller, CoreConfig, DeviceInfo, Status, StreamSettings, WirelessService,
};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent, Wry};

const TRAY_ID: &str = "main";
/// Command-line flags the autostart entry passes: start in the tray and connect the phone.
const AUTOSTART_ARGS: [&str; 2] = ["--hidden", "--connect"];

pub(crate) struct AppState {
    core: Arc<Controller>,
    screens: screen::Screens,
}

/// Runs a blocking core call (adb, network) off the UI thread.
async fn blocking<T: Send + 'static>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&Controller) -> T + Send + 'static,
) -> Result<T, String> {
    let core = Arc::clone(&state.core);
    tauri::async_runtime::spawn_blocking(move || f(&core))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> Status {
    state.core.status()
}

#[tauri::command]
fn list_devices(state: State<'_, AppState>) -> Vec<DeviceInfo> {
    state.core.devices()
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> StreamSettings {
    state.core.settings()
}

/// Lens, quality and rotation: applied live while connected.
#[tauri::command]
fn set_settings(app: AppHandle, state: State<'_, AppState>, settings: StreamSettings) {
    state.core.set_settings(settings);
    if let Some(tray) = app.try_state::<TrayItems>() {
        tray.render_lens(&state.core.settings());
    }
}

#[tauri::command]
fn get_paused(state: State<'_, AppState>) -> bool {
    state.core.paused()
}

/// Pause: the phone camera turns off and apps keep seeing the last frame.
#[tauri::command]
fn set_paused(app: AppHandle, paused: bool) {
    apply_paused(&app, paused);
}

fn apply_paused(app: &AppHandle, paused: bool) {
    let core = &app.state::<AppState>().core;
    core.set_paused(paused);
    if let Some(tray) = app.try_state::<TrayItems>() {
        tray.render_pause(paused);
    }
    let _ = app.emit("paused", paused);
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

/// Start with the OS sign-in, in the tray, connecting the phone if exactly one is ready.
#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let launcher = app.autolaunch();
    if on {
        launcher.enable()
    } else {
        launcher.disable()
    }
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_update(app: AppHandle) -> Option<update::UpdateInfo> {
    app.state::<update::Updates>().0.lock().unwrap().clone()
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<Option<update::UpdateInfo>, String> {
    update::check(&app).await
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    update::install(&app).await
}

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
fn connect(state: State<'_, AppState>, serial: String) {
    state.core.connect(&serial);
}

#[tauri::command]
fn disconnect(state: State<'_, AppState>) {
    state.core.disconnect();
}

#[tauri::command]
fn dismiss(state: State<'_, AppState>) {
    state.core.dismiss();
}

#[tauri::command]
async fn enable_wifi(state: State<'_, AppState>, serial: String) -> Result<String, String> {
    blocking(&state, move |c| c.enable_wifi(&serial)).await?
}

#[tauri::command]
async fn disable_wifi(state: State<'_, AppState>, addr: String) -> Result<(), String> {
    blocking(&state, move |c| c.disable_wifi(&addr)).await?
}

#[tauri::command]
async fn add_address(state: State<'_, AppState>, addr: String) -> Result<String, String> {
    blocking(&state, move |c| c.add_address(&addr)).await?
}

#[tauri::command]
async fn forget(state: State<'_, AppState>, addr: String) -> Result<(), String> {
    blocking(&state, move |c| c.forget(&addr)).await
}

#[tauri::command]
fn remember(state: State<'_, AppState>, addr: String) {
    state.core.remember(&addr);
}

#[tauri::command]
fn screen_available(state: State<'_, AppState>) -> bool {
    state.screens.available()
}

#[tauri::command]
async fn show_screen(
    app: AppHandle,
    state: State<'_, AppState>,
    serial: String,
    name: String,
    toolbar: bool,
) -> Result<(), String> {
    let screens = state.screens.clone();
    tauri::async_runtime::spawn_blocking(move || screens.show(&app, &serial, &name, toolbar))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn hide_screen(state: State<'_, AppState>, serial: String) {
    state.screens.hide(&serial);
}

#[tauri::command]
async fn press_button(
    state: State<'_, AppState>,
    serial: String,
    key: String,
) -> Result<(), String> {
    let screens = state.screens.clone();
    tauri::async_runtime::spawn_blocking(move || screens.press(&serial, &key))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn scan_network(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    blocking(&state, |c| c.scan_network()).await
}

#[tauri::command]
async fn wireless_services(state: State<'_, AppState>) -> Result<Vec<WirelessService>, String> {
    blocking(&state, |c| c.wireless_services()).await?
}

#[tauri::command]
async fn pair(state: State<'_, AppState>, addr: String, code: String) -> Result<(), String> {
    blocking(&state, move |c| c.pair(&addr, &code)).await?
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        .init();

    #[cfg(all(windows, feature = "portable"))]
    if let Some(code) = portable::handle_args() {
        std::process::exit(code);
    }

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(AUTOSTART_ARGS.to_vec()),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Updates::default())
        .invoke_handler(tauri::generate_handler![
            get_status,
            list_devices,
            get_settings,
            set_settings,
            connect,
            disconnect,
            dismiss,
            enable_wifi,
            disable_wifi,
            add_address,
            forget,
            remember,
            scan_network,
            wireless_services,
            pair,
            screen_available,
            show_screen,
            hide_screen,
            press_button,
            get_paused,
            set_paused,
            get_autostart,
            set_autostart,
            get_update,
            check_update,
            install_update,
            app_version
        ])
        .setup(|app| {
            let (core, screens) = build_controller(app.handle());
            let core = Arc::new(core);
            #[cfg(windows)]
            allow_camera_preview(app.handle());
            let menu = TrayMenu::new(app.handle())?;
            TrayIconBuilder::with_id(TRAY_ID)
                .icon(state_icon(ConnectionState::NotConnected))
                .tooltip("PhoneCam Bridge: Not connected")
                .menu(&menu.menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_window(app),
                    "disconnect" => app.state::<AppState>().core.disconnect(),
                    "switch_lens" => {
                        let core = &app.state::<AppState>().core;
                        let mut s = core.settings();
                        s.camera = if s.camera == "front" { "back" } else { "front" }.into();
                        core.set_settings(s);
                        if let Some(m) = app.try_state::<TrayItems>() {
                            m.render_lens(&core.settings());
                        }
                        let _ = app.emit("settings", core.settings());
                    }
                    "pause" => {
                        let paused = app.state::<AppState>().core.paused();
                        apply_paused(app, !paused);
                    }
                    "update" => {
                        // Found: show the window, where Install is. Not yet: check now.
                        show_window(app);
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = update::check(&app).await;
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_window(tray.app_handle());
                    }
                })
                .build(app)?;

            let items = TrayItems {
                lens: menu.lens.clone(),
                pause: menu.pause.clone(),
                update: menu.update.clone(),
            };
            items.render_lens(&core.settings());
            app.manage(items);

            let handle = app.handle().clone();
            core.subscribe_devices(move |devices| {
                let _ = handle.emit("devices", devices);
            });
            core.start_background();

            let handle = app.handle().clone();
            core.subscribe(move |status| {
                menu.render(status);
                if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                    let _ = tray.set_icon(Some(state_icon(status.state)));
                    let _ = tray
                        .set_tooltip(Some(format!("PhoneCam Bridge: {}", status.state.label())));
                }
                let _ = handle.emit("status", status);
            });
            // `--connect`: connect to the only ready phone at launch (used by autostart and
            // tests). At sign-in adb and Wi-Fi can take a while, so keep looking for a bit.
            if std::env::args().any(|a| a == "--connect") {
                let core = Arc::clone(&core);
                std::thread::spawn(move || auto_connect(&core));
            }
            // `--hidden` (autostart): stay in the tray. The window is created hidden.
            if !std::env::args().any(|a| a == "--hidden") {
                show_window(app.handle());
            }
            app.manage(AppState { core, screens });
            update::start_checks(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window only hides it; the camera keeps running. Quit is in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                    // Releases the camera preview, if open, so the phone camera can go idle.
                    let _ = window.emit("window-hidden", ());
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to start PhoneCam Bridge");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Stop the phone camera and remove the virtual camera before the process ends.
            if let Some(state) = app.try_state::<AppState>() {
                state.screens.close_all();
                state.core.shutdown();
            }
        }
    });
}

/// Connects the only ready phone, waiting up to a minute for one to show up. Gives up if the
/// user connects (or more than one phone is ready) meanwhile.
fn auto_connect(core: &Controller) {
    use std::time::{Duration, Instant};
    let end = Instant::now() + Duration::from_secs(60);
    // Give track-devices a moment to report.
    std::thread::sleep(Duration::from_secs(2));
    loop {
        if !phonecam_core::can_connect(core.status().state) {
            return; // the user connected already
        }
        let ready: Vec<_> = core
            .devices()
            .into_iter()
            .filter(|d| d.state == "ready")
            .collect();
        match ready.as_slice() {
            [one] => return core.connect(&one.serial),
            [] if Instant::now() < end => std::thread::sleep(Duration::from_secs(2)),
            _ => {
                tracing::warn!(
                    count = ready.len(),
                    "--connect needs exactly one ready phone"
                );
                return;
            }
        }
    }
}

fn build_controller(app: &AppHandle) -> (Controller, screen::Screens) {
    // The portable exe carries its resources inside and unpacks them; otherwise they sit next to
    // the exe (installer layout).
    #[cfg(all(windows, feature = "portable"))]
    let resources = portable::unpack()
        .inspect_err(|e| tracing::error!(error = %e, "could not unpack the portable files"))
        .ok();
    #[cfg(not(all(windows, feature = "portable")))]
    let resources = app.path().resource_dir().ok();
    let bundled = |rel: &str| {
        resources
            .as_ref()
            .map(|d| d.join(rel))
            .filter(|p| p.is_file())
    };

    let adb_name = if cfg!(windows) {
        "adb/adb.exe"
    } else {
        "adb/adb"
    };
    let adb = bundled(adb_name).map_or_else(Adb::new, Adb::with_path);
    let scrcpy_name = if cfg!(windows) {
        "scrcpy/scrcpy.exe"
    } else {
        "scrcpy/scrcpy"
    };
    let scrcpy = bundled(scrcpy_name).or_else(|| {
        // Development build: the copy fetched by scripts/fetch-third-party.
        let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../third_party")
            .join(scrcpy_name);
        dev.is_file().then_some(dev)
    });
    let screens = screen::Screens::new(scrcpy, adb.path().to_path_buf());
    let apk = bundled("companion/phonecam-companion.apk").or_else(|| {
        // Development build: use the APK Gradle produced.
        let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../android/app/build/outputs/apk/debug/app-debug.apk");
        dev.is_file().then_some(dev)
    });
    if apk.is_none() {
        tracing::warn!("no companion APK found; phones that lack the app can't be connected");
    }

    #[cfg(all(windows, feature = "portable"))]
    portable::ensure_camera_registered();
    let camera = phonecam_vcam::start_virtual_camera().map_err(|e| e.to_string());
    if let Err(e) = &camera {
        tracing::error!(error = %e, "virtual camera unavailable");
    }
    let settings_file = app
        .path()
        .app_config_dir()
        .ok()
        .map(|d| d.join("settings.json"));
    let core = Controller::new(
        CoreConfig {
            adb,
            apk,
            settings_file,
        },
        camera,
    );
    (core, screens)
}

/// The camera preview in the main window uses getUserMedia. Allow it for our own window
/// without WebView2's permission prompt (it is the app's own UI, and only the camera).
#[cfg(windows)]
fn allow_camera_preview(app: &AppHandle) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
        COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    };
    use webview2_com::PermissionRequestedEventHandler;

    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.with_webview(|webview| unsafe {
        let Ok(core) = webview.controller().CoreWebView2() else {
            return;
        };
        let handler = PermissionRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args {
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                if kind == COREWEBVIEW2_PERMISSION_KIND_CAMERA {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                }
            }
            Ok(())
        }));
        let mut token = Default::default();
        if let Err(e) = core.add_PermissionRequested(&handler, &mut token) {
            tracing::warn!(error = %e, "camera preview permission handler not installed");
        }
    });
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

struct TrayMenu {
    menu: Menu<Wry>,
    status: MenuItem<Wry>,
    disconnect: MenuItem<Wry>,
    lens: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    update: MenuItem<Wry>,
}

/// Tray items whose text follows app state, kept in app state so the UI and tray stay in sync.
pub(crate) struct TrayItems {
    lens: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    update: MenuItem<Wry>,
}

impl TrayItems {
    fn render_lens(&self, s: &StreamSettings) {
        let other = if s.camera == "front" { "back" } else { "front" };
        let _ = self.lens.set_text(format!("Switch to {other} camera"));
    }

    fn render_pause(&self, paused: bool) {
        let _ = self.pause.set_text(if paused {
            "Resume camera"
        } else {
            "Pause camera (keep last frame)"
        });
    }

    pub(crate) fn render_update(&self, found: Option<&update::UpdateInfo>) {
        let _ = self.update.set_text(match found {
            Some(u) => format!("Update to {}…", u.version),
            None => "Check for updates".into(),
        });
    }
}

impl TrayMenu {
    fn new(app: &AppHandle) -> tauri::Result<Self> {
        let status = MenuItem::with_id(app, "status", "Not connected", false, None::<&str>)?;
        let disconnect = MenuItem::with_id(app, "disconnect", "Disconnect", false, None::<&str>)?;
        let lens = MenuItem::with_id(app, "switch_lens", "Switch camera", true, None::<&str>)?;
        let pause = MenuItem::with_id(
            app,
            "pause",
            "Pause camera (keep last frame)",
            true,
            None::<&str>,
        )?;
        let update = MenuItem::with_id(app, "update", "Check for updates", true, None::<&str>)?;
        let menu = Menu::with_items(
            app,
            &[
                &status,
                &PredefinedMenuItem::separator(app)?,
                &MenuItem::with_id(app, "show", "Open PhoneCam Bridge", true, None::<&str>)?,
                &lens,
                &pause,
                &disconnect,
                &PredefinedMenuItem::separator(app)?,
                &update,
                &MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?,
            ],
        )?;
        Ok(Self {
            menu,
            status,
            disconnect,
            lens,
            pause,
            update,
        })
    }

    fn render(&self, status: &Status) {
        let _ = self.status.set_text(status.state.label());
        let _ = self
            .disconnect
            .set_enabled(!phonecam_core::can_connect(status.state));
    }
}

/// A filled circle in the state's color (ARCHITECTURE §5), drawn at runtime: no image files.
fn state_icon(state: ConnectionState) -> Image<'static> {
    let (r, g, b) = match state {
        ConnectionState::NotConnected => (0x8a, 0x8f, 0x98),
        ConnectionState::Pairing => (0x3b, 0x82, 0xf6),
        ConnectionState::Connecting | ConnectionState::Reconnecting => (0xea, 0xb3, 0x08),
        ConnectionState::Connected => (0x22, 0xc5, 0x5e),
        ConnectionState::Disconnected => (0xf9, 0x73, 0x16),
        ConnectionState::Error => (0xef, 0x44, 0x44),
    };
    const SIZE: u32 = 32;
    let c = (SIZE as f32 - 1.0) / 2.0;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            // 1px anti-aliased edge; radius leaves a small margin like system icons.
            let alpha = (13.5 - d).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[r, g, b, (alpha * 255.0) as u8]);
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}
