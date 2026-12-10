//! One session with the phone: phone → H.264 → decoder → rotate/fit → virtual camera.
//!
//! - **On demand:** the phone camera runs only while an app uses the webcam (`consumer_active`).
//!   Connected but unused, the phone just keeps an idle socket open.
//! - **Live settings:** lens, quality and rotation change without reconnecting.
//! - **No blank gaps:** while the phone sends nothing (switching lens, restarting the encoder) the
//!   last frame is repeated, so apps see a still picture instead of the placeholder.
//! - **Pause:** the phone camera turns off and apps keep seeing the last frame until resumed.
//! - **Capture:** a camera photo or recording also keeps the phone camera on and gets each upright
//!   frame (see `capture`).
//! - A reader thread owns the socket; this loop reacts to messages, the camera and settings.
//!
//! Everything stays in memory, except what the user captures.

use crate::capture::Capture;
use phonecam_adb::Adb;
use phonecam_stream::decode::DecodeError;
use phonecam_stream::protocol::ERROR_STOPPED_BY_USER;
use phonecam_stream::{
    new_decoder, nv12, CameraInfo, Control, ControlSender, Decoder, Message, Session,
    SessionOptions, StreamError,
};
use phonecam_vcam::{BoxError, ConsumerState, Nv12Frame, VirtualCamera};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Keep the phone camera on this long after the last app stops using the webcam, so apps that
/// briefly close and reopen it (when changing resolution, say) don't restart the phone camera.
pub const IDLE_GRACE: Duration = Duration::from_secs(5);
/// A streaming phone that sends nothing for this long counts as lost. Restarting the encoder for a new
/// quality takes up to ~4 s on the Android 10 test phone.
pub const SILENCE_LIMIT: Duration = Duration::from_secs(8);
/// With no new frame for this long, the last one is sent again. Well below the camera DLL's
/// 1 s staleness limit, well above a normal frame interval.
pub const HOLD_REPEAT: Duration = Duration::from_millis(250);

/// How to turn the picture. `Auto` uses the phone's sensor and how the phone is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Rotation {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "0")]
    R0,
    #[serde(rename = "90")]
    R90,
    #[serde(rename = "180")]
    R180,
    #[serde(rename = "270")]
    R270,
}

/// What to ask the phone for. Every field can change while connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamSettings {
    /// "back", "front", or a camera id.
    pub camera: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
    #[serde(default)]
    pub rotation: Rotation,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            camera: "back".into(),
            width: 1280,
            height: 720,
            fps: 30,
            bitrate: 6_000_000,
            rotation: Rotation::Auto,
        }
    }
}

/// Settings shared with the UI; `version` bumps on every change so the session notices.
#[derive(Default)]
pub struct LiveSettings {
    pub settings: Mutex<StreamSettings>,
    pub version: AtomicU64,
}

impl LiveSettings {
    pub fn new(settings: StreamSettings) -> Self {
        Self {
            settings: Mutex::new(settings),
            version: AtomicU64::new(0),
        }
    }

    pub fn get(&self) -> StreamSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn set(&self, s: StreamSettings) {
        *self.settings.lock().unwrap() = s;
        self.version.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error(transparent)]
    Stream(#[from] StreamError),
    #[error(transparent)]
    Adb(#[from] phonecam_adb::AdbError),
    #[error("video decoder: {0}")]
    Decode(#[from] DecodeError),
    #[error("virtual camera: {0}")]
    Camera(BoxError),
    #[error("the phone has no {0:?} camera")]
    NoSuchCamera(String),
    #[error("the phone reported {code}: {message}")]
    Phone { code: String, message: String },
    #[error("the phone stopped sending video")]
    Silent,
    #[error("stopped from the phone")]
    StoppedOnPhone,
}

/// What the session reports to the controller.
pub(crate) enum SessionEvent {
    Ready,
    CameraActive(bool),
}

pub(crate) struct SessionContext<'a> {
    pub adb: &'a Adb,
    pub apk: Option<&'a PathBuf>,
    pub live: &'a LiveSettings,
    pub camera: &'a Mutex<Option<Box<dyn VirtualCamera>>>,
    pub stop: &'a AtomicBool,
    /// Set by the user: the phone camera stays off and apps see the last frame.
    pub paused: &'a AtomicBool,
    /// Filled with a sender while connected, so `disconnect` can close the socket at once.
    pub sender: &'a Mutex<Option<ControlSender>>,
    /// Camera photo and recording.
    pub capture: &'a Capture,
}

/// Returns `Ok(())` when stopped on request, `Err` when the session failed or broke.
pub(crate) fn run_session(
    cx: &SessionContext<'_>,
    events: &mut dyn FnMut(SessionEvent),
) -> Result<(), PipelineError> {
    let opts = SessionOptions {
        apk: cx.apk.cloned(),
        ..Default::default()
    };
    let session = Session::connect(cx.adb, &opts)?;
    let cameras = session.cameras.clone();
    let mut ctl = session.sender()?;
    *cx.sender.lock().unwrap() = Some(session.sender()?);
    session.set_read_timeout(None)?;

    // The reader thread owns the session; dropping it there removes the adb forward.
    let (tx, rx) = mpsc::sync_channel::<Result<Message, StreamError>>(16);
    let reader = std::thread::Builder::new()
        .name("phonecam-reader".into())
        .spawn(move || {
            let mut session = session;
            loop {
                let msg = session.recv();
                let end = msg.is_err();
                if tx.send(msg).is_err() || end {
                    break;
                }
            }
        })
        .map_err(StreamError::Io)?;

    events(SessionEvent::Ready);
    let mut s = Streamer::new(cx, &cameras);
    let result = s.run(&rx, events);
    if s.streaming {
        let _ = ctl.send(&Control::StopVideo);
    }
    ctl.close();
    drop(rx); // unblocks the reader if it waits on a full channel
    let _ = reader.join();
    *cx.sender.lock().unwrap() = None;
    result
}

/// The last picture sent to the camera, upright, kept to fill gaps and to show while paused.
struct Held {
    upright: Vec<u8>,
    width: u32,
    height: u32,
    /// `upright` fitted to the app's size last time, so repeats don't redo the work.
    fitted: Vec<u8>,
    fitted_size: (u32, u32),
    sent_at: Instant,
}

/// Where the picture comes from, as the phone last described it.
struct SourceInfo {
    sensor_orientation: u32,
    facing: String,
}

struct Streamer<'a, 'c> {
    cx: &'a SessionContext<'c>,
    cameras: &'a [CameraInfo],
    applied: StreamSettings,
    applied_version: u64,
    streaming: bool,
    started_at: Instant,
    last_message: Instant,
    idle_since: Option<Instant>,
    announced_active: bool,
    decoder: Option<Box<dyn Decoder>>,
    source: Option<SourceInfo>,
    /// How the phone is held (0/90/180/270), from `Orientation` messages.
    device_orientation: u32,
    held: Option<Held>,
}

impl<'a, 'c> Streamer<'a, 'c> {
    fn new(cx: &'a SessionContext<'c>, cameras: &'a [CameraInfo]) -> Self {
        let now = Instant::now();
        Self {
            cx,
            cameras,
            applied: cx.live.get(),
            applied_version: cx.live.version.load(Ordering::SeqCst),
            streaming: false,
            started_at: now,
            last_message: now,
            idle_since: None,
            announced_active: false,
            decoder: None,
            source: None,
            device_orientation: 0,
            held: None,
        }
    }

    fn run(
        &mut self,
        rx: &mpsc::Receiver<Result<Message, StreamError>>,
        events: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), PipelineError> {
        loop {
            if self.cx.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            self.follow_consumer(events)?;
            self.serve_photo();
            self.apply_settings()?;
            self.repeat_held()?;
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(msg)) => {
                    self.last_message = Instant::now();
                    self.handle(msg, events)?;
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected)
                    if self.cx.stop.load(Ordering::SeqCst) =>
                {
                    return Ok(())
                }
                Ok(Err(e)) => return Err(e.into()),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(StreamError::Protocol("connection closed".into()).into())
                }
                Err(RecvTimeoutError::Timeout) => {
                    let quiet = self.last_message.elapsed().min(self.started_at.elapsed());
                    if self.streaming && quiet > SILENCE_LIMIT {
                        return Err(PipelineError::Silent);
                    }
                }
            }
        }
    }

    fn consumer(&self) -> Option<ConsumerState> {
        let mut cam = self.cx.camera.lock().unwrap();
        cam.as_mut()?
            .consumer()
            .filter(|c| c.active && c.width > 0 && c.height > 0)
    }

    /// Turns the phone camera on when an app uses the webcam (or a photo or recording waits for
    /// frames), off after [`IDLE_GRACE`], or at once when paused.
    fn follow_consumer(
        &mut self,
        events: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), PipelineError> {
        let in_use = self.consumer().is_some() || self.cx.capture.wants_frames();
        let paused = self.cx.paused.load(Ordering::SeqCst);
        if in_use && !paused {
            self.idle_since = None;
            if !self.streaming {
                self.start_video()?;
            }
        } else if self.streaming {
            let since = *self.idle_since.get_or_insert_with(Instant::now);
            if paused || since.elapsed() >= IDLE_GRACE {
                if paused {
                    tracing::info!("paused: turning the phone camera off, holding the last frame");
                } else {
                    tracing::info!("no app uses the webcam: turning the phone camera off");
                }
                self.send(&Control::StopVideo)?;
                self.streaming = false;
                self.decoder = None;
            }
        }
        // While paused an app still uses the camera (it sees the held frame).
        if !in_use && !self.streaming {
            self.held = None;
            if self.announced_active {
                self.announced_active = false;
                events(SessionEvent::CameraActive(false));
            }
        }
        Ok(())
    }

    /// A photo while no new frames come (paused): the held frame is the picture there is.
    fn serve_photo(&self) {
        if !self.cx.capture.photo_waiting() || self.streaming {
            return; // the next decoded frame answers it
        }
        match &self.held {
            Some(h) => self.cx.capture.offer(&h.upright, h.width, h.height),
            None if self.cx.paused.load(Ordering::SeqCst) => self
                .cx
                .capture
                .fail_photo(Some("The camera is paused. Resume it to take a photo.")),
            None => {} // the camera is starting
        }
    }

    /// Sends the last frame again when no new one came for [`HOLD_REPEAT`], so the camera never
    /// falls back to its placeholder during a lens switch, an encoder restart or a pause.
    fn repeat_held(&mut self) -> Result<(), PipelineError> {
        if self
            .held
            .as_ref()
            .is_none_or(|h| h.sent_at.elapsed() < HOLD_REPEAT)
        {
            return Ok(());
        }
        let Some(c) = self.consumer() else {
            return Ok(());
        };
        let held = self.held.as_mut().expect("checked above");
        if held.fitted_size != (c.width, c.height) {
            held.fitted = nv12::fit(&held.upright, held.width, held.height, c.width, c.height);
            held.fitted_size = (c.width, c.height);
        }
        held.sent_at = Instant::now();
        let mut cam = self.cx.camera.lock().unwrap();
        if let Some(vcam) = cam.as_mut() {
            vcam.push_frame(&Nv12Frame {
                width: c.width,
                height: c.height,
                data: &held.fitted,
            })
            .map_err(PipelineError::Camera)?;
        }
        Ok(())
    }

    fn start_video(&mut self) -> Result<(), PipelineError> {
        let s = &self.applied;
        let camera_id = self.camera_id(&s.camera)?;
        tracing::info!(camera = %s.camera, width = s.width, height = s.height, "turning the phone camera on");
        self.send(&Control::StartVideo {
            camera_id,
            width: s.width,
            height: s.height,
            fps: s.fps,
            bitrate: s.bitrate,
        })?;
        self.streaming = true;
        self.started_at = Instant::now();
        Ok(())
    }

    /// Applies settings the user changed while connected, without reconnecting.
    fn apply_settings(&mut self) -> Result<(), PipelineError> {
        let version = self.cx.live.version.load(Ordering::SeqCst);
        if version == self.applied_version {
            return Ok(());
        }
        let new = self.cx.live.get();
        let old = std::mem::replace(&mut self.applied, new.clone());
        self.applied_version = version;
        if !self.streaming {
            return Ok(()); // used at the next StartVideo
        }
        let encoder = |s: &StreamSettings| (s.width, s.height, s.fps, s.bitrate);
        if encoder(&old) != encoder(&new) {
            // The phone restarts its encoder in place and sends a new StreamInfo.
            self.start_video()?;
        } else if old.camera != new.camera {
            let camera_id = self.camera_id(&new.camera)?;
            self.send(&Control::SwitchCamera { camera_id })?;
            self.started_at = Instant::now();
        }
        // Rotation is applied here on the desktop, frame by frame.
        Ok(())
    }

    fn camera_id(&self, facing_or_id: &str) -> Result<String, PipelineError> {
        self.cameras
            .iter()
            .find(|c| c.id == facing_or_id)
            .or_else(|| self.cameras.iter().find(|c| c.facing == facing_or_id))
            .map(|c| c.id.clone())
            .ok_or_else(|| PipelineError::NoSuchCamera(facing_or_id.to_owned()))
    }

    fn send(&self, msg: &Control) -> Result<(), PipelineError> {
        match self.cx.sender.lock().unwrap().as_mut() {
            Some(s) => Ok(s.send(msg)?),
            None => Ok(()),
        }
    }

    fn handle(
        &mut self,
        msg: Message,
        events: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), PipelineError> {
        match msg {
            Message::Control(Control::StreamInfo {
                width,
                height,
                rotation,
                facing,
            }) => {
                tracing::info!(width, height, rotation, %facing, "phone stream");
                self.decoder = Some(new_decoder(width, height)?);
                self.source = Some(SourceInfo {
                    sensor_orientation: rotation,
                    facing,
                });
            }
            Message::Control(Control::Orientation { degrees }) => {
                self.device_orientation = degrees % 360;
            }
            Message::Control(Control::Error { code, .. }) if code == ERROR_STOPPED_BY_USER => {
                return Err(PipelineError::StoppedOnPhone)
            }
            Message::Control(Control::Error { code, message }) => {
                return Err(PipelineError::Phone { code, message })
            }
            Message::Control(_) | Message::Unknown(_) => {}
            Message::Video(packet) => {
                // Decode every packet (each frame depends on the previous ones), show the newest.
                let Some(dec) = self.decoder.as_mut() else {
                    return Ok(());
                };
                let frames = dec.decode(&packet)?;
                let Some(frame) = frames.last() else {
                    return Ok(());
                };
                if !self.announced_active {
                    self.announced_active = true;
                    events(SessionEvent::CameraActive(true));
                }
                self.publish(&frame.data, frame.width, frame.height)?;
            }
        }
        Ok(())
    }

    fn rotation(&self) -> u32 {
        match self.applied.rotation {
            Rotation::R0 => 0,
            Rotation::R90 => 90,
            Rotation::R180 => 180,
            Rotation::R270 => 270,
            Rotation::Auto => self.source.as_ref().map_or(0, |s| {
                auto_rotation(s.sensor_orientation, &s.facing, self.device_orientation)
            }),
        }
    }

    fn publish(&mut self, data: &[u8], w: u32, h: u32) -> Result<(), PipelineError> {
        let consumer = self.consumer();
        let capturing = self.cx.capture.wants_frames();
        if consumer.is_none() && !capturing {
            return Ok(());
        }
        if self.cx.paused.load(Ordering::SeqCst) {
            return Ok(()); // frames still in flight after pausing: keep the held one
        }
        let (rotated, rw, rh) = nv12::rotate(data, w, h, self.rotation());
        if capturing {
            self.cx.capture.offer(&rotated, rw, rh);
        }
        let (mut fitted, mut fitted_size) = (Vec::new(), (0, 0));
        if let Some(c) = consumer {
            fitted = nv12::fit(&rotated, rw, rh, c.width, c.height);
            fitted_size = (c.width, c.height);
            let mut cam = self.cx.camera.lock().unwrap();
            if let Some(vcam) = cam.as_mut() {
                vcam.push_frame(&Nv12Frame {
                    width: c.width,
                    height: c.height,
                    data: &fitted,
                })
                .map_err(PipelineError::Camera)?;
            }
        }
        self.held = Some(Held {
            upright: rotated,
            width: rw,
            height: rh,
            fitted,
            fitted_size,
            sent_at: Instant::now(),
        });
        Ok(())
    }
}

/// Clockwise rotation that makes the picture upright, from the camera's sensor orientation and
/// how the phone is held (Android's `OrientationEventListener` degrees). This is Android's own
/// formula for photo orientation; front cameras turn the other way.
pub fn auto_rotation(sensor_orientation: u32, facing: &str, device_orientation: u32) -> u32 {
    let (s, d) = (sensor_orientation % 360, device_orientation % 360);
    if facing == "front" {
        (s + 360 - d) % 360
    } else {
        (s + d) % 360
    }
}

/// Turns an error into the sentence shown to the user.
pub(crate) fn user_message(e: &PipelineError) -> String {
    match e {
        PipelineError::Stream(StreamError::HandshakeTimeout(_)) => {
            "The phone didn't answer. Unlock it and try again.".into()
        }
        PipelineError::Stream(StreamError::NoApk) => {
            "The companion app isn't installed and this build has no copy of it.".into()
        }
        PipelineError::Stream(StreamError::Io(_) | StreamError::Protocol(_)) => {
            "the connection to the phone closed".into()
        }
        PipelineError::Stream(StreamError::Adb(a)) | PipelineError::Adb(a) => adb_message(a),
        other => {
            let mut s = other.to_string();
            if let Some(first) = s.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            s
        }
    }
}

fn adb_message(e: &phonecam_adb::AdbError) -> String {
    let text = e.to_string();
    if text.contains("unauthorized") {
        "Accept the \"Allow USB debugging?\" prompt on your phone.".into()
    } else if text.contains("not found") || text.contains("offline") {
        "The phone isn't reachable. Check the cable or Wi-Fi.".into()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn user_messages_are_plain_sentences() {
        let closed = PipelineError::Stream(StreamError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "failed to fill whole buffer",
        )));
        assert_eq!(user_message(&closed), "the connection to the phone closed");
        let timeout = PipelineError::Stream(StreamError::HandshakeTimeout(Duration::from_secs(10)));
        assert!(user_message(&timeout).contains("Unlock"));
        let unauthorized = PipelineError::Adb(phonecam_adb::AdbError::Failed {
            args: "shell".into(),
            message: "device unauthorized".into(),
        });
        assert!(user_message(&unauthorized).contains("Allow USB debugging"));
        let camera = PipelineError::NoSuchCamera("front".into());
        assert_eq!(user_message(&camera), "The phone has no \"front\" camera");
    }

    #[test]
    fn auto_rotation_follows_android_formula() {
        // Typical back camera (sensor 90): upright in portrait needs a quarter turn.
        assert_eq!(auto_rotation(90, "back", 0), 90);
        assert_eq!(auto_rotation(90, "back", 90), 180);
        assert_eq!(auto_rotation(90, "back", 270), 0);
        // Typical front camera (sensor 270) turns the other way.
        assert_eq!(auto_rotation(270, "front", 0), 270);
        assert_eq!(auto_rotation(270, "front", 270), 0);
        assert_eq!(auto_rotation(270, "front", 90), 180);
    }

    /// Records pushed frames; the "app" uses it at 4x2.
    struct FakeCamera {
        pushed: std::sync::Arc<Mutex<Vec<Vec<u8>>>>,
        in_use: bool,
    }

    impl VirtualCamera for FakeCamera {
        fn consumer(&mut self) -> Option<ConsumerState> {
            Some(ConsumerState {
                active: self.in_use,
                width: 4,
                height: 2,
            })
        }
        fn push_frame(&mut self, frame: &Nv12Frame) -> Result<bool, BoxError> {
            self.pushed.lock().unwrap().push(frame.data.to_vec());
            Ok(true)
        }
    }

    struct Rig {
        adb: Adb,
        live: LiveSettings,
        camera: Mutex<Option<Box<dyn VirtualCamera>>>,
        stop: AtomicBool,
        paused: AtomicBool,
        sender: Mutex<Option<ControlSender>>,
        capture: Capture,
        pushed: std::sync::Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl Rig {
        fn new() -> Self {
            let pushed = std::sync::Arc::new(Mutex::new(Vec::new()));
            Self {
                adb: Adb::new(),
                live: LiveSettings::default(),
                camera: Mutex::new(Some(Box::new(FakeCamera {
                    pushed: pushed.clone(),
                    in_use: true,
                }))),
                stop: AtomicBool::new(false),
                paused: AtomicBool::new(false),
                sender: Mutex::new(None),
                capture: Capture::default(),
                pushed,
            }
        }
        fn cx(&self) -> SessionContext<'_> {
            SessionContext {
                adb: &self.adb,
                apk: None,
                live: &self.live,
                camera: &self.camera,
                stop: &self.stop,
                paused: &self.paused,
                sender: &self.sender,
                capture: &self.capture,
            }
        }
        fn pushes(&self) -> usize {
            self.pushed.lock().unwrap().len()
        }
    }

    fn cameras() -> Vec<CameraInfo> {
        vec![CameraInfo {
            id: "0".into(),
            facing: "back".into(),
            sizes: vec!["1280x720".into()],
            fps: vec![30],
            sensor_orientation: 90,
        }]
    }

    const FRAME: [u8; 12] = [7; 12]; // 4x2 NV12

    #[test]
    fn repeats_the_last_frame_during_gaps() {
        let rig = Rig::new();
        let cx = rig.cx();
        let cams = cameras();
        let mut s = Streamer::new(&cx, &cams);
        s.repeat_held().unwrap();
        assert_eq!(rig.pushes(), 0, "nothing to repeat before the first frame");

        s.publish(&FRAME, 4, 2).unwrap();
        assert_eq!(rig.pushes(), 1);
        s.repeat_held().unwrap();
        assert_eq!(rig.pushes(), 1, "a fresh frame isn't repeated");

        s.held.as_mut().unwrap().sent_at -= HOLD_REPEAT;
        s.repeat_held().unwrap();
        assert_eq!(rig.pushes(), 2);
        assert_eq!(rig.pushed.lock().unwrap()[1], FRAME.to_vec());
    }

    #[test]
    fn pause_stops_the_phone_camera_and_keeps_the_last_frame() {
        let rig = Rig::new();
        let cx = rig.cx();
        let cams = cameras();
        let mut s = Streamer::new(&cx, &cams);
        let events = std::cell::RefCell::new(Vec::new());
        let mut on = |e: SessionEvent| {
            if let SessionEvent::CameraActive(a) = e {
                events.borrow_mut().push(a)
            }
        };
        s.follow_consumer(&mut on).unwrap();
        assert!(s.streaming, "an app uses the camera: phone camera on");
        s.announced_active = true; // as after the first decoded frame
        s.publish(&FRAME, 4, 2).unwrap();

        rig.paused.store(true, Ordering::SeqCst);
        s.follow_consumer(&mut on).unwrap();
        assert!(!s.streaming, "paused: phone camera off at once");
        assert!(s.held.is_some(), "the last frame is kept");
        s.publish(&[9; 12], 4, 2).unwrap();
        assert_eq!(rig.pushes(), 1, "late frames after pausing are dropped");
        s.held.as_mut().unwrap().sent_at -= HOLD_REPEAT;
        s.repeat_held().unwrap();
        assert_eq!(rig.pushed.lock().unwrap().last().unwrap(), &FRAME.to_vec());
        assert!(events.borrow().is_empty(), "still in use while paused");

        rig.paused.store(false, Ordering::SeqCst);
        s.follow_consumer(&mut on).unwrap();
        assert!(s.streaming, "resumed: phone camera on again");
    }

    #[test]
    fn rotation_setting_json_matches_ui() {
        let s: StreamSettings = serde_json::from_str(
            r#"{"camera":"front","width":1920,"height":1080,"fps":30,"bitrate":1,"rotation":"90"}"#,
        )
        .unwrap();
        assert_eq!(s.rotation, Rotation::R90);
        let old: StreamSettings = serde_json::from_str(
            r#"{"camera":"back","width":1280,"height":720,"fps":30,"bitrate":1}"#,
        )
        .unwrap();
        assert_eq!(
            old.rotation,
            Rotation::Auto,
            "missing field defaults to auto"
        );
    }
}
