//! Camera photo and recording: the user's only ways to put camera video on disk (ADR 0008).
//!
//! Both take the upright picture the session makes for the virtual camera, before it is fitted
//! to the app's size. While either is waiting for frames the phone camera stays on, as if an app
//! used the webcam. Recording is a flag alongside the connection state, not a state itself; it
//! stops (and the file is finished) when the user stops it, the phone disconnects, or the disk
//! is almost full.

use phonecam_stream::record::{self, RecordFormat, Recorder};
use phonecam_stream::{nv12, picture};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Recording stops when the disk has less free space than this.
pub const MIN_FREE_SPACE: u64 = 1 << 30;
const FREE_SPACE_CHECK_EVERY: Duration = Duration::from_secs(5);
/// How long a photo may wait for the phone camera to start.
pub const PHOTO_TIMEOUT: Duration = Duration::from_secs(10);

/// What the UI and tray show about the camera recording.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RecordingStatus {
    pub recording: bool,
    /// The file being written, or the one just finished.
    pub file: Option<String>,
    /// Why it stopped, when it wasn't the user (disk full, phone gone, error).
    pub message: Option<String>,
}

/// An upright NV12 picture.
struct Picture {
    data: Vec<u8>,
    width: u32,
    height: u32,
    at: Instant,
}

struct Recording {
    tx: SyncSender<Picture>,
    thread: JoinHandle<()>,
    file: PathBuf,
    /// Why it was stopped, for the final status; `None` means the user stopped it.
    reason: Arc<Mutex<Option<String>>>,
}

type Listener = Box<dyn Fn(&RecordingStatus) + Send + Sync>;

#[derive(Default)]
pub(crate) struct Capture {
    photo: Mutex<Option<SyncSender<Result<Picture, String>>>>,
    recording: Mutex<Option<Recording>>,
    listeners: Arc<Mutex<Vec<Listener>>>,
}

impl Capture {
    /// True while a photo or a recording waits for frames: keeps the phone camera on.
    pub fn wants_frames(&self) -> bool {
        self.tidy();
        self.photo.lock().unwrap().is_some() || self.recording.lock().unwrap().is_some()
    }

    /// Hands a new upright frame to a waiting photo and to the recording.
    pub fn offer(&self, data: &[u8], width: u32, height: u32) {
        let picture = || Picture {
            data: data.to_vec(),
            width,
            height,
            at: Instant::now(),
        };
        if let Some(tx) = self.photo.lock().unwrap().take() {
            let _ = tx.try_send(Ok(picture()));
        }
        if let Some(r) = self.recording.lock().unwrap().as_ref() {
            // The recorder is behind: drop this frame rather than build up memory or latency.
            if let Err(TrySendError::Full(_)) = r.tx.try_send(picture()) {
                tracing::debug!("recorder busy; frame dropped");
            }
        }
    }

    pub fn subscribe(&self, f: impl Fn(&RecordingStatus) + Send + Sync + 'static) {
        self.listeners.lock().unwrap().push(Box::new(f));
    }

    pub fn status(&self) -> RecordingStatus {
        self.tidy();
        match self.recording.lock().unwrap().as_ref() {
            Some(r) => RecordingStatus {
                recording: true,
                file: Some(r.file.display().to_string()),
                message: None,
            },
            None => RecordingStatus::default(),
        }
    }

    /// Waits for the session's next frame (see [`Capture::offer`]) and saves it as a PNG.
    pub fn photo(&self, file: &Path, timeout: Duration) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(1);
        if self.photo.lock().unwrap().replace(tx).is_some() {
            tracing::debug!("a newer photo request replaced a waiting one");
        }
        let got = rx.recv_timeout(timeout);
        self.photo.lock().unwrap().take();
        let p = match got {
            Ok(p) => p?,
            Err(RecvTimeoutError::Timeout) => {
                return Err("The phone camera didn't send a picture in time.".into())
            }
            Err(RecvTimeoutError::Disconnected) => return Err("The phone disconnected.".into()),
        };
        picture::save_png(file, &p.data, p.width, p.height)
            .map_err(|e| format!("Couldn't save the photo: {e}"))
    }

    pub fn photo_waiting(&self) -> bool {
        self.photo.lock().unwrap().is_some()
    }

    /// Answers a waiting photo request with an error (or drops it with `None`: disconnected).
    pub fn fail_photo(&self, why: Option<&str>) {
        if let Some(tx) = self.photo.lock().unwrap().take() {
            if let Some(why) = why {
                let _ = tx.try_send(Err(why.to_owned()));
            }
        }
    }

    /// Starts recording into `file`. The file is created when the first frame arrives.
    pub fn start(&self, file: PathBuf, fps: u32, bitrate: u32) -> Result<(), String> {
        let mut slot = self.recording.lock().unwrap();
        if slot.is_some() {
            return Err("Already recording.".into());
        }
        let (tx, rx) = mpsc::sync_channel::<Picture>(2);
        let reason = Arc::new(Mutex::new(None));
        let thread = {
            let (file, reason, listeners) = (
                file.clone(),
                Arc::clone(&reason),
                Arc::clone(&self.listeners),
            );
            std::thread::Builder::new()
                .name("phonecam-recorder".into())
                .spawn(move || {
                    let ended = record_loop(&rx, &file, fps, bitrate);
                    let message = match ended {
                        Ok(None) => reason.lock().unwrap().take(),
                        Ok(Some(why)) | Err(why) => Some(why),
                    };
                    if let Some(m) = &message {
                        tracing::warn!(%m, "recording stopped");
                    }
                    let status = RecordingStatus {
                        recording: false,
                        file: file.is_file().then(|| file.display().to_string()),
                        message,
                    };
                    for l in listeners.lock().unwrap().iter() {
                        l(&status);
                    }
                })
                .map_err(|e| e.to_string())?
        };
        *slot = Some(Recording {
            tx,
            thread,
            file,
            reason,
        });
        drop(slot);
        let status = self.status();
        for l in self.listeners.lock().unwrap().iter() {
            l(&status);
        }
        Ok(())
    }

    /// Stops the recording and waits until the file is finished. `reason` is shown to the user
    /// (`None`: they stopped it). Returns false if nothing was recording.
    pub fn stop(&self, reason: Option<String>) -> bool {
        let Some(r) = self.recording.lock().unwrap().take() else {
            return false;
        };
        *r.reason.lock().unwrap() = reason;
        drop(r.tx); // the recorder finishes the file and reports
        let _ = r.thread.join();
        true
    }

    /// Forgets a recording whose thread ended by itself (disk full, error); it already reported.
    fn tidy(&self) {
        let mut slot = self.recording.lock().unwrap();
        if slot.as_ref().is_some_and(|r| r.thread.is_finished()) {
            slot.take();
        }
    }
}

/// Writes frames until the channel closes. `Ok(Some(why))`: it stopped by itself.
fn record_loop(
    rx: &mpsc::Receiver<Picture>,
    file: &Path,
    fps: u32,
    bitrate: u32,
) -> Result<Option<String>, String> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut writer: Option<(Box<dyn Recorder>, u32, u32, Instant)> = None;
    let mut last: Option<Vec<u8>> = None;
    let mut checked = Instant::now() - FREE_SPACE_CHECK_EVERY;
    let fail = |e: phonecam_stream::RecordError| format!("Recording stopped: {e}");
    let stopped_by_itself = loop {
        if checked.elapsed() >= FREE_SPACE_CHECK_EVERY {
            checked = Instant::now();
            if record::free_space(dir).is_some_and(|free| free < MIN_FREE_SPACE) {
                break Some("Recording stopped: the disk is almost full.".to_owned());
            }
        }
        let p = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(p) => p,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break None,
        };
        if writer.is_none() {
            // The first frame sets the size; later frames (another lens or rotation) are fitted
            // into it.
            let (width, height) = record::even_size(p.width, p.height);
            let format = RecordFormat {
                width,
                height,
                fps,
                bitrate,
            };
            let rec = record::new_recorder(file, format).map_err(fail)?;
            writer = Some((rec, width, height, p.at));
        }
        let (rec, w, h, start) = writer.as_mut().expect("created above");
        let frame = nv12::fit(&p.data, p.width, p.height, *w, *h);
        let time = p.at.duration_since(*start).as_micros() as u64;
        rec.write(&frame, time).map_err(fail)?;
        last = Some(frame);
    };
    let Some((mut rec, _, _, start)) = writer else {
        return Ok(stopped_by_itself);
    };
    // Show the last picture until the moment recording stopped (a pause or a gap at the end).
    if let Some(frame) = last {
        let _ = rec.write(&frame, start.elapsed().as_micros() as u64);
    }
    rec.finish().map_err(fail)?;
    Ok(stopped_by_itself)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: [u8; 12] = [16, 16, 16, 16, 16, 16, 16, 16, 128, 128, 128, 128]; // 4x2 black

    #[test]
    fn wants_frames_only_while_waiting() {
        let c = Capture::default();
        assert!(!c.wants_frames());
        c.offer(&FRAME, 4, 2); // nobody waits: nothing happens
        assert!(!c.wants_frames());
    }

    #[test]
    fn photo_waits_for_the_next_frame() {
        let dir = std::env::temp_dir().join(format!("pcb-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let c = Arc::new(Capture::default());

        let next = dir.join("next.png");
        let feeder = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                while !c.wants_frames() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                c.offer(&FRAME, 4, 2);
            })
        };
        c.photo(&next, Duration::from_secs(5)).unwrap();
        feeder.join().unwrap();
        assert!(next.is_file());
        assert!(!c.wants_frames(), "done waiting");

        let late = c.photo(&dir.join("late.png"), Duration::from_millis(50));
        assert!(late.unwrap_err().contains("in time"));

        let failer = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                while !c.photo_waiting() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                c.fail_photo(Some("paused"));
            })
        };
        let paused = c.photo(&dir.join("paused.png"), Duration::from_secs(5));
        failer.join().unwrap();
        assert_eq!(paused.unwrap_err(), "paused");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stop_reports_the_reason_once() {
        let c = Capture::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        {
            let seen = Arc::clone(&seen);
            c.subscribe(move |s| seen.lock().unwrap().push(s.clone()));
        }
        let dir = std::env::temp_dir().join(format!("pcb-rec-core-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        c.start(dir.join("never.mp4"), 30, 1_000_000).unwrap();
        assert!(c.wants_frames() && c.status().recording);
        assert!(c.start(dir.join("again.mp4"), 30, 1).is_err());
        assert!(c.stop(Some("The phone disconnected.".into())));
        assert!(!c.stop(None), "already stopped");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].recording);
        assert!(!seen[1].recording);
        assert_eq!(seen[1].file, None, "no frame came, so no file");
        assert_eq!(seen[1].message.as_deref(), Some("The phone disconnected."));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
