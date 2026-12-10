//! The controller: owns the virtual camera, the session worker, the device list and the status.
//! The UI calls its methods and subscribes to changes; it never sets status itself (AGENTS rule 2).

use crate::capture::{Capture, RecordingStatus, PHOTO_TIMEOUT};
use crate::pipeline::{
    run_session, user_message, LiveSettings, SessionContext, SessionEvent, StreamSettings,
};
use crate::state::{backoff, transition, ConnectionState, Event, Status, RETRY_BUDGET};
use crate::store::{Store, Stored};
use phonecam_adb::wireless::{self, MdnsKind};
use phonecam_adb::{Adb, Device, DeviceState, DeviceTracker, Transport};
use phonecam_stream::ControlSender;
use phonecam_vcam::VirtualCamera;
use serde::Serialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// adb's port for `adb tcpip` (Android 10 Wi-Fi mode).
pub const WIFI_PORT: u16 = 5555;
/// How often the app checks that the OS still lists the virtual camera.
const CAMERA_CHECK_EVERY: Duration = Duration::from_secs(10);
/// How often remembered Wi-Fi phones that aren't listed are retried with `adb connect`.
const KNOWN_RETRY_EVERY: Duration = Duration::from_secs(15);

pub struct CoreConfig {
    pub adb: Adb,
    /// Bundled companion APK, installed when the phone lacks it or has an older one.
    pub apk: Option<PathBuf>,
    /// Where settings and remembered phones are kept. `None`: memory only.
    pub settings_file: Option<PathBuf>,
}

/// A phone as the UI lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub serial: String,
    pub model: Option<String>,
    /// "usb" or "wifi".
    pub transport: &'static str,
    /// "ready", "unauthorized", "offline", "away" (remembered, not reachable now) or adb's word.
    pub state: String,
    /// A Wi-Fi phone the app reconnects to automatically.
    pub remembered: bool,
}

/// A Wireless-debugging phone found over mDNS (Android 11+).
#[derive(Debug, Clone, Serialize)]
pub struct WirelessService {
    pub name: String,
    /// "pairing" (pairing screen open on the phone) or "connect" (already paired).
    pub kind: &'static str,
    pub addr: String,
}

type Listener<T> = Box<dyn Fn(&T) + Send + Sync>;

struct Shared {
    adb: Adb,
    apk: Option<PathBuf>,
    store: Store,
    stored: Mutex<Stored>,
    live: LiveSettings,
    /// Camera paused by the user: phone camera off, apps see the last frame. Kept until resumed
    /// (also across reconnects), never saved.
    paused: AtomicBool,
    /// Camera photo and recording (user-started only).
    capture: Capture,
    status: Mutex<Status>,
    status_listeners: Mutex<Vec<Listener<Status>>>,
    devices: Mutex<Vec<Device>>,
    device_listeners: Mutex<Vec<Listener<Vec<DeviceInfo>>>>,
    /// Bumped on every device-list change, to cut reconnect waits short.
    device_epoch: AtomicU64,
    camera: Mutex<Option<Box<dyn VirtualCamera>>>,
    camera_problem: Option<String>,
    /// Bumped on every connect/disconnect; a worker from an older generation stays silent.
    generation: AtomicU64,
    shutting_down: AtomicBool,
}

impl Shared {
    fn apply(&self, generation: u64, event: Event) {
        if self.generation.load(Ordering::SeqCst) == generation {
            self.apply_now(event);
        }
    }

    fn apply_now(&self, event: Event) {
        let new = {
            let mut status = self.status.lock().unwrap();
            let new = transition(&status, event);
            if new == *status {
                return;
            }
            *status = new.clone();
            new
        };
        tracing::info!(state = ?new.state, detail = %new.detail, "status");
        for l in self.status_listeners.lock().unwrap().iter() {
            l(&new);
        }
    }

    fn device_infos(&self) -> Vec<DeviceInfo> {
        let devices = self.devices.lock().unwrap().clone();
        let stored = self.stored.lock().unwrap();
        let known = |serial: &str| stored.known_wifi.iter().any(|k| k.addr == serial);
        let mut list: Vec<DeviceInfo> = devices
            .iter()
            .map(|d| DeviceInfo {
                serial: d.serial.clone(),
                model: d.model.clone(),
                transport: match d.transport {
                    Transport::Usb => "usb",
                    Transport::Tcp => "wifi",
                },
                state: match &d.state {
                    DeviceState::Device => "ready".into(),
                    DeviceState::Unauthorized => "unauthorized".into(),
                    DeviceState::Offline => "offline".into(),
                    DeviceState::Other(s) => s.clone(),
                },
                remembered: known(&d.serial),
            })
            .collect();
        for k in &stored.known_wifi {
            if !devices.iter().any(|d| d.serial == k.addr) {
                list.push(DeviceInfo {
                    serial: k.addr.clone(),
                    model: k.model.clone(),
                    transport: "wifi",
                    state: "away".into(),
                    remembered: true,
                });
            }
        }
        list
    }

    fn set_devices(&self, devices: Vec<Device>) {
        // Learn the model of remembered Wi-Fi phones, for when they're away.
        let mut changed = false;
        {
            let mut stored = self.stored.lock().unwrap();
            for d in &devices {
                if d.transport == Transport::Tcp
                    && d.state == DeviceState::Device
                    && stored.known_wifi.iter().any(|k| k.addr == d.serial)
                {
                    changed |= stored.remember(&d.serial, d.model.clone());
                }
            }
            if changed {
                self.store.save(&stored);
            }
        }
        *self.devices.lock().unwrap() = devices;
        self.device_epoch.fetch_add(1, Ordering::SeqCst);
        self.notify_devices();
    }

    fn notify_devices(&self) {
        let infos = self.device_infos();
        for l in self.device_listeners.lock().unwrap().iter() {
            l(&infos);
        }
    }

    fn update_stored(&self, f: impl FnOnce(&mut Stored) -> bool) {
        let mut stored = self.stored.lock().unwrap();
        if f(&mut stored) {
            self.store.save(&stored);
            drop(stored);
            self.notify_devices();
        }
    }
}

struct Worker {
    stop: Arc<AtomicBool>,
    sender: Arc<Mutex<Option<ControlSender>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(s) = self.sender.lock().unwrap().as_mut() {
            s.close();
        }
    }
}

pub struct Controller {
    shared: Arc<Shared>,
    worker: Mutex<Option<Worker>>,
    tracker: Arc<Mutex<Option<DeviceTracker>>>,
}

impl Controller {
    /// `camera` is the registered virtual camera, or the reason it couldn't be registered.
    pub fn new(config: CoreConfig, camera: Result<Box<dyn VirtualCamera>, String>) -> Self {
        let (camera, camera_problem) = match camera {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e)),
        };
        let store = Store::new(config.settings_file);
        let stored = store.load();
        Self {
            shared: Arc::new(Shared {
                adb: config.adb,
                apk: config.apk,
                live: LiveSettings::new(stored.settings.clone()),
                paused: AtomicBool::new(false),
                capture: Capture::default(),
                stored: Mutex::new(stored),
                store,
                status: Mutex::new(Status::default()),
                status_listeners: Mutex::new(Vec::new()),
                devices: Mutex::new(Vec::new()),
                device_listeners: Mutex::new(Vec::new()),
                device_epoch: AtomicU64::new(0),
                camera: Mutex::new(camera),
                camera_problem,
                generation: AtomicU64::new(0),
                shutting_down: AtomicBool::new(false),
            }),
            worker: Mutex::new(None),
            tracker: Arc::new(Mutex::new(None)),
        }
    }

    /// Starts watching devices (`adb track-devices`), reconnecting remembered Wi-Fi phones, and
    /// re-registering the virtual camera if the OS drops it.
    pub fn start_background(&self) {
        start_tracker(&self.shared, &self.tracker);
        let shared = Arc::clone(&self.shared);
        std::thread::Builder::new()
            .name("phonecam-camera-watch".into())
            .spawn(move || {
                while !shared.shutting_down.load(Ordering::SeqCst) {
                    sleep_while_running(&shared, CAMERA_CHECK_EVERY);
                    ensure_camera_listed(&shared);
                }
            })
            .expect("spawn camera watchdog");
        let shared = Arc::clone(&self.shared);
        std::thread::Builder::new()
            .name("phonecam-known-wifi".into())
            .spawn(move || {
                while !shared.shutting_down.load(Ordering::SeqCst) {
                    reconnect_known(&shared);
                    sleep_while_running(&shared, KNOWN_RETRY_EVERY);
                }
            })
            .expect("spawn known-wifi thread");
    }

    /// Calls `f` on every status change (from any thread).
    pub fn subscribe(&self, f: impl Fn(&Status) + Send + Sync + 'static) {
        self.shared
            .status_listeners
            .lock()
            .unwrap()
            .push(Box::new(f));
    }

    /// Calls `f` with the full device list on every change (from any thread).
    pub fn subscribe_devices(&self, f: impl Fn(&Vec<DeviceInfo>) + Send + Sync + 'static) {
        self.shared
            .device_listeners
            .lock()
            .unwrap()
            .push(Box::new(f));
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().unwrap().clone()
    }

    /// Phones adb sees, plus remembered Wi-Fi phones that are away.
    pub fn devices(&self) -> Vec<DeviceInfo> {
        if self.tracker.lock().unwrap().is_none() {
            if let Ok(d) = self.shared.adb.devices() {
                *self.shared.devices.lock().unwrap() = d;
            }
        }
        self.shared.device_infos()
    }

    pub fn settings(&self) -> StreamSettings {
        self.shared.live.get()
    }

    /// Changes lens, quality or rotation. Applied at once if connected; no reconnect needed.
    pub fn set_settings(&self, settings: StreamSettings) {
        self.shared.live.set(settings.clone());
        let mut stored = self.shared.stored.lock().unwrap();
        stored.settings = settings;
        self.shared.store.save(&stored);
    }

    /// Pauses or resumes the camera. Paused, the phone camera turns off and apps keep seeing the
    /// last frame. Works while connected or not; takes effect within one loop tick.
    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::SeqCst);
    }

    pub fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::SeqCst)
    }

    // ---- Camera photo and recording (user actions only; the only camera video on disk) ----

    /// Saves the camera picture (upright, as apps get it before fitting) as a PNG at `file`.
    /// Turns the phone camera on if no app uses it, which takes a moment. Blocks until saved.
    pub fn take_photo(&self, file: &std::path::Path) -> Result<(), String> {
        self.require_connected()?;
        self.shared.capture.photo(file, PHOTO_TIMEOUT)
    }

    /// Starts recording the camera picture into `file` (`.mp4`). It keeps the phone camera on
    /// and stops when the user stops it, the phone disconnects or the disk is almost full.
    pub fn start_recording(&self, file: std::path::PathBuf) -> Result<(), String> {
        self.require_connected()?;
        let s = self.shared.live.get();
        self.shared.capture.start(file, s.fps, s.bitrate)
    }

    /// Stops the recording and waits until its file is finished. False if none was running.
    pub fn stop_recording(&self) -> bool {
        self.shared.capture.stop(None)
    }

    pub fn recording(&self) -> RecordingStatus {
        self.shared.capture.status()
    }

    /// Calls `f` when a recording starts or stops (with the file and why, from any thread).
    pub fn subscribe_recording(&self, f: impl Fn(&RecordingStatus) + Send + Sync + 'static) {
        self.shared.capture.subscribe(f);
    }

    fn require_connected(&self) -> Result<(), String> {
        if self.status().state == ConnectionState::Connected {
            Ok(())
        } else {
            Err("Connect a phone first.".into())
        }
    }

    /// Starts streaming `serial` into the virtual camera. Replaces any current connection.
    pub fn connect(&self, serial: &str) {
        self.stop_worker();
        let generation = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.apply_now(Event::DisconnectRequested);
        self.shared.apply_now(Event::ConnectRequested {
            device: serial.to_owned(),
        });
        if let Some(problem) = &self.shared.camera_problem {
            self.shared.apply_now(Event::ConnectFailed {
                reason: format!(
                    "The PhoneCam Bridge camera isn't installed on this PC ({problem})."
                ),
            });
            return;
        }

        let mut worker = Worker {
            stop: Arc::new(AtomicBool::new(false)),
            sender: Arc::new(Mutex::new(None)),
            thread: None,
        };
        let (shared, stop, sender) = (
            Arc::clone(&self.shared),
            Arc::clone(&worker.stop),
            Arc::clone(&worker.sender),
        );
        let serial = serial.to_owned();
        worker.thread = Some(
            std::thread::Builder::new()
                .name("phonecam-session".into())
                .spawn(move || worker_loop(&shared, generation, &serial, &stop, &sender))
                .expect("spawn session thread"),
        );
        *self.worker.lock().unwrap() = Some(worker);
    }

    pub fn disconnect(&self) {
        self.shared.capture.stop(None);
        self.stop_worker();
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.shared.apply_now(Event::DisconnectRequested);
    }

    /// Clears an Error or Disconnected status.
    pub fn dismiss(&self) {
        self.shared.apply_now(Event::Dismissed);
    }

    // ---- Wi-Fi (explicit user actions only, AGENTS rule 4) ----

    /// Android 10 Wi-Fi mode for a USB phone: `adb tcpip`, then connect over the network and
    /// remember it. If this phone is streaming over USB, the session moves to Wi-Fi.
    /// Returns the new `ip:port`.
    pub fn enable_wifi(&self, usb_serial: &str) -> Result<String, String> {
        let device = self.shared.adb.device(usb_serial);
        // Works for any Android version and any current link: USB, or Wireless debugging (whose
        // port changes every time; 5555 stays fixed until the phone restarts).
        let ip = match device.wifi_ip().map_err(|e| e.to_string())? {
            Some(ip) => ip,
            None => match usb_serial.parse::<SocketAddr>().map(|a| a.ip()) {
                Ok(std::net::IpAddr::V4(ip)) => ip,
                _ => return Err(
                    "The phone isn't on Wi-Fi. Turn Wi-Fi on, join the same network as this PC, and retry."
                        .into(),
                ),
            },
        };
        let addr = format!("{ip}:{WIFI_PORT}");
        let model = self.find_device(usb_serial).and_then(|d| d.model);
        device.tcpip(WIFI_PORT).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            match self.shared.adb.connect(&addr) {
                Ok(()) => break,
                Err(e) if Instant::now() >= deadline => {
                    return Err(format!(
                        "Wi-Fi mode is on, but this PC can't reach {addr}: {e}. Are both on the same network?"
                    ))
                }
                Err(_) => {}
            }
        }
        self.shared.update_stored(|s| s.remember(&addr, model));
        if self.status().device.as_deref() == Some(usb_serial) && !self.is_idle() {
            self.connect(&addr);
        }
        Ok(addr)
    }

    /// Turns Android 10 Wi-Fi mode off (`adb usb`) and forgets the phone.
    pub fn disable_wifi(&self, addr: &str) -> Result<(), String> {
        if self.status().device.as_deref() == Some(addr) {
            self.disconnect();
        }
        if self.find_device(addr).is_some_and(|d| d.state == "ready") {
            self.shared
                .adb
                .device(addr)
                .usb()
                .map_err(|e| e.to_string())?;
        }
        let _ = self.shared.adb.disconnect(addr);
        self.forget(addr);
        Ok(())
    }

    /// Connects to `host[:port]` typed by the user and remembers it.
    pub fn add_address(&self, input: &str) -> Result<String, String> {
        let addr = normalize_addr(input)
            .ok_or("Type an address like 192.168.1.23 or 192.168.1.23:5555.")?;
        self.shared.adb.connect(&addr).map_err(|e| {
            format!("Couldn't reach {addr}: {e}. On Android 10, turn on Wi-Fi mode over USB first.")
        })?;
        self.shared.update_stored(|s| s.remember(&addr, None));
        Ok(addr)
    }

    /// Stops reconnecting to a Wi-Fi phone and drops its current adb connection, so it leaves
    /// the list. (A phone paired with Wireless debugging may come back by itself through mDNS
    /// until it's unpaired on the phone: Wireless debugging → Paired devices → Forget.)
    pub fn forget(&self, addr: &str) {
        if self.status().device.as_deref() == Some(addr) {
            self.disconnect();
        }
        self.shared.update_stored(|s| s.forget(addr));
        if self
            .find_device(addr)
            .is_some_and(|d| d.transport == "wifi")
        {
            let _ = self.shared.adb.disconnect(addr);
        }
        self.shared.notify_devices();
    }

    /// Keeps reconnecting to a Wi-Fi phone that was connected some other way (e.g. `adb connect`).
    pub fn remember(&self, addr: &str) {
        let model = self.find_device(addr).and_then(|d| d.model);
        self.shared.update_stored(|s| s.remember(addr, model));
    }

    /// Opt-in scan of this PC's /24 network for phones in fixed IP mode (port 5555) that aren't
    /// listed yet. Finds them only; it doesn't connect.
    pub fn scan_network(&self) -> Vec<String> {
        // Only a TCP check: no adb handshake, so no phone shows an "Allow debugging?" prompt.
        // The user picks which address to connect to (`add_address`).
        let listed: Vec<String> = self.devices().into_iter().map(|d| d.serial).collect();
        wireless::scan_subnet(WIFI_PORT, Duration::from_millis(300))
            .into_iter()
            .map(|a| a.to_string())
            .filter(|a| !listed.contains(a))
            .collect()
    }

    /// Android 11+ phones with Wireless debugging on, found over mDNS.
    pub fn wireless_services(&self) -> Result<Vec<WirelessService>, String> {
        Ok(self
            .shared
            .adb
            .mdns_services()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|s| WirelessService {
                name: s.name,
                kind: match s.kind {
                    MdnsKind::Pairing => "pairing",
                    MdnsKind::Connect => "connect",
                },
                addr: s.addr.to_string(),
            })
            .collect())
    }

    /// Pairs with the 6-digit code shown on the phone (Android 11+), then connects.
    pub fn pair(&self, addr: &str, code: &str) -> Result<(), String> {
        self.shared
            .adb
            .pair(addr, code)
            .map_err(|e| e.to_string())?;
        self.connect_paired(addr);
        Ok(())
    }

    /// After pairing, adb usually connects by itself (mDNS); help it along for the same host.
    fn connect_paired(&self, pairing_addr: &str) {
        let Ok(host) = pairing_addr.parse::<SocketAddr>().map(|a| a.ip()) else {
            return;
        };
        for _ in 0..5 {
            if let Ok(services) = self.shared.adb.mdns_services() {
                if let Some(s) = services
                    .iter()
                    .find(|s| s.kind == MdnsKind::Connect && s.addr.ip() == host)
                {
                    let _ = self.shared.adb.connect(&s.addr.to_string());
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// Called on Quit: stops the phone camera (waiting up to 3 s for a clean `StopVideo`) and
    /// removes the virtual camera.
    pub fn shutdown(&self) {
        self.shared.shutting_down.store(true, Ordering::SeqCst);
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.tracker.lock().unwrap().take();
        // Finish the recording's file before the process ends.
        self.shared.capture.stop(None);
        if let Some(mut w) = self.worker.lock().unwrap().take() {
            w.stop();
            if let Some(t) = w.thread.take() {
                let end = Instant::now() + Duration::from_secs(3);
                while !t.is_finished() && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
        self.shared.camera.lock().unwrap().take();
    }

    fn find_device(&self, serial: &str) -> Option<DeviceInfo> {
        self.devices().into_iter().find(|d| d.serial == serial)
    }

    fn is_idle(&self) -> bool {
        can_connect(self.status().state)
    }

    fn stop_worker(&self) {
        if let Some(w) = self.worker.lock().unwrap().take() {
            w.stop();
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.shared.shutting_down.store(true, Ordering::SeqCst);
        self.stop_worker();
    }
}

/// Runs `adb track-devices`, restarting it if adb's server goes away.
fn start_tracker(shared: &Arc<Shared>, slot: &Arc<Mutex<Option<DeviceTracker>>>) {
    if shared.shutting_down.load(Ordering::SeqCst) {
        return;
    }
    let on_change = {
        let shared = Arc::clone(shared);
        move |devices: Vec<Device>| shared.set_devices(devices)
    };
    let on_end = {
        let (shared, slot) = (Arc::clone(shared), Arc::clone(slot));
        move || {
            if shared.shutting_down.load(Ordering::SeqCst) {
                return;
            }
            tracing::warn!("adb track-devices ended; restarting in 2 s");
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                start_tracker(&shared, &slot);
            });
        }
    };
    match shared.adb.track_devices(on_change, on_end) {
        Ok(t) => *slot.lock().unwrap() = Some(t),
        Err(e) => {
            tracing::error!(error = %e, "can't track devices; retrying in 5 s");
            let (shared, slot) = (Arc::clone(shared), Arc::clone(slot));
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                start_tracker(&shared, &slot);
            });
        }
    }
}

fn sleep_while_running(shared: &Shared, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end && !shared.shutting_down.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Windows can silently drop a session-lifetime virtual camera (seen after the PC slept).
/// If that happened, register a new one; the session keeps feeding it through `shared.camera`.
fn ensure_camera_listed(shared: &Shared) {
    let mut cam = shared.camera.lock().unwrap();
    if shared.shutting_down.load(Ordering::SeqCst) || shared.camera_problem.is_some() {
        return; // never registered: connect reports why
    }
    match cam.as_mut().map(|c| c.is_listed()) {
        Some(true) => return,
        Some(false) => {
            tracing::warn!("the OS no longer lists the virtual camera; registering it again")
        }
        None => {} // a previous re-registration failed; try again
    }
    cam.take(); // unregister the dead one first
    match phonecam_vcam::start_virtual_camera() {
        Ok(new) => *cam = Some(new),
        Err(e) => tracing::error!(error = %e, "could not re-register the virtual camera"),
    }
}

/// `adb connect` to remembered Wi-Fi phones that aren't listed right now.
fn reconnect_known(shared: &Shared) {
    let away: Vec<String> = shared
        .device_infos()
        .into_iter()
        .filter(|d| d.state == "away")
        .map(|d| d.serial)
        .collect();
    for addr in away {
        if shared.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        if shared.adb.connect(&addr).is_ok() {
            tracing::info!(%addr, "remembered Wi-Fi phone is back");
        }
    }
}

fn worker_loop(
    shared: &Shared,
    generation: u64,
    serial: &str,
    stop: &AtomicBool,
    sender: &Mutex<Option<ControlSender>>,
) {
    let adb = shared.adb.device(serial);
    let cx = SessionContext {
        adb: &adb,
        apk: shared.apk.as_ref(),
        live: &shared.live,
        camera: &shared.camera,
        stop,
        paused: &shared.paused,
        sender,
        capture: &shared.capture,
    };
    let is_wifi = serial.parse::<SocketAddr>().is_ok();
    let mut ever_ready = false;
    let mut attempt = 0u32;
    let mut lost_at: Option<Instant> = None;
    loop {
        if is_wifi && attempt > 0 {
            let _ = shared.adb.connect(serial); // a Wi-Fi phone may need re-adding to adb
        }
        let mut was_ready = false;
        let result = run_session(&cx, &mut |e| match e {
            SessionEvent::Ready => {
                was_ready = true;
                shared.apply(generation, Event::Ready);
            }
            SessionEvent::CameraActive(on) => shared.apply(generation, Event::CameraActive(on)),
        });
        // A recording or photo never outlives its session: the file is finished now.
        shared.capture.fail_photo(None);
        if shared
            .capture
            .stop(Some("Recording stopped: the phone disconnected.".into()))
        {
            tracing::info!("recording stopped with the session");
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let err = match result {
            Ok(()) => return,
            Err(e) => e,
        };
        tracing::warn!(error = %err, "session ended");
        if matches!(err, crate::pipeline::PipelineError::StoppedOnPhone) {
            shared.apply(generation, Event::StoppedOnPhone);
            return;
        }
        let reason = user_message(&err);
        if was_ready {
            ever_ready = true;
            attempt = 0;
            lost_at = Some(Instant::now());
            shared.apply(
                generation,
                Event::StreamLost {
                    reason: reason.clone(),
                },
            );
        }
        if !ever_ready {
            shared.apply(generation, Event::ConnectFailed { reason });
            return;
        }
        if lost_at.is_some_and(|t| t.elapsed() >= RETRY_BUDGET) {
            shared.apply(generation, Event::RetriesExhausted { reason });
            return;
        }
        attempt += 1;
        if !wait_for_retry(backoff(attempt), stop, &shared.device_epoch) {
            return;
        }
        shared.apply(generation, Event::RetryStarted { attempt });
    }
}

/// Sleeps up to `d`, waking early when the device list changes (the phone may be back).
/// Returns `false` if `stop` was set meanwhile.
fn wait_for_retry(d: Duration, stop: &AtomicBool, device_epoch: &AtomicU64) -> bool {
    let epoch = device_epoch.load(Ordering::SeqCst);
    let end = Instant::now() + d;
    while Instant::now() < end {
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        if device_epoch.load(Ordering::SeqCst) != epoch {
            std::thread::sleep(Duration::from_millis(500)); // let adb finish bringing it up
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !stop.load(Ordering::SeqCst)
}

/// True for states in which a Connect button makes sense.
pub fn can_connect(state: ConnectionState) -> bool {
    matches!(
        state,
        ConnectionState::NotConnected | ConnectionState::Disconnected | ConnectionState::Error
    )
}

/// `192.168.1.23` → `192.168.1.23:5555`; keeps an explicit port. `None` if it isn't an address.
pub fn normalize_addr(input: &str) -> Option<String> {
    let input = input.trim();
    if let Ok(a) = input.parse::<SocketAddr>() {
        return Some(a.to_string());
    }
    input
        .parse::<std::net::IpAddr>()
        .ok()
        .map(|ip| SocketAddr::new(ip, WIFI_PORT).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_addresses() {
        assert_eq!(
            normalize_addr("192.168.1.23").as_deref(),
            Some("192.168.1.23:5555")
        );
        assert_eq!(
            normalize_addr(" 10.0.0.5:4444 ").as_deref(),
            Some("10.0.0.5:4444")
        );
        assert_eq!(normalize_addr("phone.local"), None);
        assert_eq!(normalize_addr(""), None);
    }

    #[test]
    fn remembered_away_phones_are_listed() {
        let c = Controller::new(
            CoreConfig {
                adb: Adb::with_path("adb-that-does-not-exist"),
                apk: None,
                settings_file: None,
            },
            Err("no camera in tests".into()),
        );
        c.shared
            .update_stored(|s| s.remember("10.0.0.5:5555", Some("Pixel Test".into())));
        let list = c.shared.device_infos();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].state, "away");
        assert!(list[0].remembered);
        c.shared.set_devices(vec![Device {
            serial: "10.0.0.5:5555".into(),
            state: DeviceState::Device,
            model: Some("Pixel Test".into()),
            transport: Transport::Tcp,
        }]);
        let list = c.shared.device_infos();
        assert_eq!((list.len(), list[0].state.as_str()), (1, "ready"));
    }

    #[test]
    fn forget_removes_a_remembered_phone_from_the_list() {
        let c = Controller::new(
            CoreConfig {
                adb: Adb::with_path("adb-that-does-not-exist"),
                apk: None,
                settings_file: None,
            },
            Err("no camera in tests".into()),
        );
        c.shared
            .update_stored(|s| s.remember("10.0.0.5:5555", None));
        assert_eq!(c.shared.device_infos().len(), 1);
        c.forget("10.0.0.5:5555");
        assert!(c.shared.device_infos().is_empty());
        assert!(c.shared.stored.lock().unwrap().known_wifi.is_empty());
    }

    struct VanishedCamera(Arc<AtomicBool>);
    impl VirtualCamera for VanishedCamera {
        fn consumer(&mut self) -> Option<phonecam_vcam::ConsumerState> {
            None
        }
        fn push_frame(
            &mut self,
            _: &phonecam_vcam::Nv12Frame,
        ) -> Result<bool, phonecam_vcam::BoxError> {
            Ok(false)
        }
        fn is_listed(&mut self) -> bool {
            false
        }
    }
    impl Drop for VanishedCamera {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_camera_the_os_dropped_is_released_and_replaced() {
        let dropped = Arc::new(AtomicBool::new(false));
        let c = Controller::new(
            CoreConfig {
                adb: Adb::with_path("adb-that-does-not-exist"),
                apk: None,
                settings_file: None,
            },
            Ok(Box::new(VanishedCamera(Arc::clone(&dropped)))),
        );
        ensure_camera_listed(&c.shared);
        assert!(
            dropped.load(Ordering::SeqCst),
            "the dead camera is unregistered"
        );
        // On Windows with the DLL registered a new camera now exists; elsewhere the slot is
        // empty and the next check tries again. Either way the dead one is gone.
        c.shutdown();
    }

    #[test]
    fn connect_without_camera_is_an_error_not_a_hang() {
        let c = Controller::new(
            CoreConfig {
                adb: Adb::with_path("adb-that-does-not-exist"),
                apk: None,
                settings_file: None,
            },
            Err("DLL not registered".into()),
        );
        c.connect("0123abcd");
        let s = c.status();
        assert_eq!(s.state, ConnectionState::Error);
        assert!(s.detail.contains("isn't installed"));
    }
}
