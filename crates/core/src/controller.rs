//! The controller: owns the virtual camera, the worker thread and the status. The UI calls
//! `connect` / `disconnect` and subscribes to status changes; it never sets status itself.

use crate::pipeline::{run_session, user_message, SessionContext, StreamSettings};
use crate::state::{backoff, transition, ConnectionState, Event, Status, RETRY_BUDGET};
use phonecam_adb::{Adb, AdbError, DeviceState, Transport};
use phonecam_stream::ControlSender;
use phonecam_vcam::VirtualCamera;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct CoreConfig {
    pub adb: Adb,
    /// Bundled companion APK, installed when the phone lacks it or has an older one.
    pub apk: Option<PathBuf>,
}

/// A phone as the UI lists it.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub serial: String,
    pub model: Option<String>,
    /// "usb" or "wifi".
    pub transport: &'static str,
    /// "ready", "unauthorized", "offline" or adb's own word.
    pub state: String,
}

type Listener = Box<dyn Fn(&Status) + Send + Sync>;

struct Shared {
    config: CoreConfig,
    status: Mutex<Status>,
    listeners: Mutex<Vec<Listener>>,
    camera: Mutex<Option<Box<dyn VirtualCamera>>>,
    camera_problem: Option<String>,
    /// Bumped on every connect/disconnect; a worker from an older generation stays silent.
    generation: AtomicU64,
}

impl Shared {
    fn apply(&self, generation: u64, event: Event) {
        if self.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        self.apply_now(event);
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
        for l in self.listeners.lock().unwrap().iter() {
            l(&new);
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
}

impl Controller {
    /// `camera` is the registered virtual camera, or the reason it couldn't be registered.
    pub fn new(config: CoreConfig, camera: Result<Box<dyn VirtualCamera>, String>) -> Self {
        let (camera, camera_problem) = match camera {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e)),
        };
        Self {
            shared: Arc::new(Shared {
                config,
                status: Mutex::new(Status::default()),
                listeners: Mutex::new(Vec::new()),
                camera: Mutex::new(camera),
                camera_problem,
                generation: AtomicU64::new(0),
            }),
            worker: Mutex::new(None),
        }
    }

    /// Calls `f` on every status change (from any thread).
    pub fn subscribe(&self, f: impl Fn(&Status) + Send + Sync + 'static) {
        self.shared.listeners.lock().unwrap().push(Box::new(f));
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().unwrap().clone()
    }

    /// Phones adb can see right now.
    pub fn devices(&self) -> Result<Vec<DeviceInfo>, AdbError> {
        Ok(self
            .shared
            .config
            .adb
            .devices()?
            .into_iter()
            .map(|d| DeviceInfo {
                serial: d.serial,
                model: d.model,
                transport: match d.transport {
                    Transport::Usb => "usb",
                    Transport::Tcp => "wifi",
                },
                state: match d.state {
                    DeviceState::Device => "ready".into(),
                    DeviceState::Unauthorized => "unauthorized".into(),
                    DeviceState::Offline => "offline".into(),
                    DeviceState::Other(s) => s,
                },
            })
            .collect())
    }

    /// Starts streaming `serial` into the virtual camera. Replaces any current connection.
    pub fn connect(&self, serial: &str, settings: StreamSettings) {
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
        let adb = self.shared.config.adb.device(serial);
        worker.thread = Some(
            std::thread::Builder::new()
                .name("phonecam-session".into())
                .spawn(move || worker_loop(&shared, generation, &adb, &settings, &stop, &sender))
                .expect("spawn session thread"),
        );
        *self.worker.lock().unwrap() = Some(worker);
    }

    pub fn disconnect(&self) {
        self.stop_worker();
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.shared.apply_now(Event::DisconnectRequested);
    }

    /// Clears an Error or Disconnected status.
    pub fn dismiss(&self) {
        self.shared.apply_now(Event::Dismissed);
    }

    /// Called on Quit: stops the phone camera (waiting up to 3 s for a clean `StopVideo`) and
    /// removes the virtual camera.
    pub fn shutdown(&self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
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

    fn stop_worker(&self) {
        if let Some(w) = self.worker.lock().unwrap().take() {
            w.stop();
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

fn worker_loop(
    shared: &Shared,
    generation: u64,
    adb: &Adb,
    settings: &StreamSettings,
    stop: &AtomicBool,
    sender: &Mutex<Option<ControlSender>>,
) {
    let cx = SessionContext {
        adb,
        apk: shared.config.apk.as_ref(),
        settings,
        camera: &shared.camera,
        stop,
        sender,
    };
    let mut ever_live = false;
    let mut attempt = 0u32;
    let mut lost_at: Option<Instant> = None;
    loop {
        let mut went_live = false;
        let result = run_session(&cx, &mut || {
            went_live = true;
            shared.apply(generation, Event::FirstFrame);
        });
        *sender.lock().unwrap() = None;
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let reason = match result {
            Ok(()) => return,
            Err(e) => {
                tracing::warn!(error = %e, "session ended");
                user_message(&e)
            }
        };
        if went_live {
            ever_live = true;
            attempt = 0;
            lost_at = Some(Instant::now());
            shared.apply(
                generation,
                Event::StreamLost {
                    reason: reason.clone(),
                },
            );
        }
        if !ever_live {
            shared.apply(generation, Event::ConnectFailed { reason });
            return;
        }
        if lost_at.is_some_and(|t| t.elapsed() >= RETRY_BUDGET) {
            shared.apply(generation, Event::RetriesExhausted { reason });
            return;
        }
        attempt += 1;
        if !sleep_unless_stopped(backoff(attempt), stop) {
            return;
        }
        shared.apply(generation, Event::RetryStarted { attempt });
    }
}

/// Sleeps in small steps; returns `false` if `stop` was set meanwhile.
fn sleep_unless_stopped(d: Duration, stop: &AtomicBool) -> bool {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if stop.load(Ordering::SeqCst) {
            return false;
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
