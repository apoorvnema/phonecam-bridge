//! One streaming session: phone → H.264 → decoder → virtual camera. Runs on the worker thread
//! until it is stopped or the stream breaks. Everything stays in memory.

use phonecam_adb::Adb;
use phonecam_stream::decode::{scale_nv12, DecodeError};
use phonecam_stream::{
    new_decoder, Control, ControlSender, Message, Session, SessionOptions, StreamError,
};
use phonecam_vcam::{BoxError, Nv12Frame, VirtualCamera};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// What to ask the phone for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamSettings {
    /// "back", "front", or a camera id.
    pub camera: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            camera: "back".into(),
            width: 1280,
            height: 720,
            fps: 30,
            bitrate: 6_000_000,
        }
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
}

pub(crate) struct SessionContext<'a> {
    pub adb: &'a Adb,
    pub apk: Option<&'a PathBuf>,
    pub settings: &'a StreamSettings,
    pub camera: &'a Mutex<Option<Box<dyn VirtualCamera>>>,
    pub stop: &'a AtomicBool,
    /// Filled with a sender while connected, so `disconnect` can close the socket at once.
    pub sender: &'a Mutex<Option<ControlSender>>,
}

/// Returns `Ok(())` when stopped on request, `Err` when the session failed or broke.
pub(crate) fn run_session(
    cx: &SessionContext<'_>,
    on_first_frame: &mut dyn FnMut(),
) -> Result<(), PipelineError> {
    let opts = SessionOptions {
        apk: cx.apk.cloned(),
        ..Default::default()
    };
    let mut session = Session::connect(cx.adb, &opts)?;
    *cx.sender.lock().unwrap() = Some(session.sender()?);
    if cx.stop.load(Ordering::SeqCst) {
        return Ok(());
    }
    let s = cx.settings;
    let cam = session
        .find_camera(&s.camera)
        .ok_or_else(|| PipelineError::NoSuchCamera(s.camera.clone()))?
        .clone();
    session.send(&Control::StartVideo {
        camera_id: cam.id,
        width: s.width,
        height: s.height,
        fps: s.fps,
        bitrate: s.bitrate,
    })?;
    // A phone that goes silent for 5 s counts as lost.
    session.set_read_timeout(Some(Duration::from_secs(5)))?;

    let mut decoder = None;
    let mut live = false;
    loop {
        let msg = match session.recv() {
            Ok(m) => m,
            Err(_) if cx.stop.load(Ordering::SeqCst) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if cx.stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        match msg {
            Message::Control(Control::StreamInfo { width, height, .. }) => {
                decoder = Some(new_decoder(width, height)?);
            }
            Message::Control(Control::Error { code, message }) => {
                return Err(PipelineError::Phone { code, message })
            }
            Message::Control(_) | Message::Unknown(_) => {}
            Message::Video(packet) => {
                let Some(dec) = decoder.as_mut() else {
                    continue;
                };
                let frames = dec.decode(&packet)?;
                let Some(frame) = frames.last() else { continue };
                if !live {
                    live = true;
                    on_first_frame();
                }
                let mut guard = cx.camera.lock().unwrap();
                let Some(vcam) = guard.as_mut() else { continue };
                let Some(c) = vcam
                    .consumer()
                    .filter(|c| c.active && c.width > 0 && c.height > 0)
                else {
                    continue; // nobody is watching: decode (to keep the reference chain) but don't copy
                };
                let data = scale_nv12(&frame.data, frame.width, frame.height, c.width, c.height);
                vcam.push_frame(&Nv12Frame {
                    width: c.width,
                    height: c.height,
                    data: &data,
                })
                .map_err(PipelineError::Camera)?;
            }
        }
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
        PipelineError::Stream(StreamError::Io(_)) => "the connection to the phone closed".into(),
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
}
