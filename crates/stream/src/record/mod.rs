//! Recording the camera picture to an `.mp4`, behind a [`Recorder`] trait, using the OS's own
//! encoder and muxer (ADR 0008, ADR 0012): Media Foundation's Sink Writer on Windows.
//!
//! The recorder gets the same upright frames the virtual camera gets, so lens switches, rotation
//! and quality changes during a recording are fine. It is the only video writer in the app and
//! exists only while the user records.

use std::path::Path;

#[cfg(windows)]
mod win;

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[cfg(windows)]
    #[error("Media Foundation: {0}")]
    Win(#[from] windows::core::Error),
    #[error("recording isn't available on this platform yet")]
    Unsupported,
    #[error("frame of {got} bytes, expected {expected}")]
    BadFrame { got: usize, expected: usize },
}

/// What to record: frame size (even numbers), frame rate and target bitrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordFormat {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

pub trait Recorder: Send {
    /// Adds one NV12 frame of the recording's size, shown from `time_us` (since the start) on.
    fn write(&mut self, nv12: &[u8], time_us: u64) -> Result<(), RecordError>;
    /// Writes the end of the file. Without it the `.mp4` can't be played.
    fn finish(self: Box<Self>) -> Result<(), RecordError>;
}

/// Creates the file and the platform recorder.
pub fn new_recorder(path: &Path, format: RecordFormat) -> Result<Box<dyn Recorder>, RecordError> {
    #[cfg(windows)]
    {
        Ok(Box::new(win::MfRecorder::new(path, format)?))
    }
    #[cfg(not(windows))]
    {
        let _ = (path, format);
        Err(RecordError::Unsupported)
    }
}

/// Free bytes on the disk that holds `dir`, if the OS says.
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        win::free_space(dir)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        None
    }
}

/// Size to record a `width`x`height` picture at: even numbers, as encoders want.
pub fn even_size(width: u32, height: u32) -> (u32, u32) {
    ((width & !1).max(2), (height & !1).max(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_even() {
        assert_eq!(even_size(1280, 720), (1280, 720));
        assert_eq!(even_size(721, 1281), (720, 1280));
        assert_eq!(even_size(1, 1), (2, 2));
    }

    /// Writes a short real file through the OS encoder (Windows only; needs Media Foundation).
    #[cfg(windows)]
    #[test]
    fn records_a_playable_mp4() {
        let dir = std::env::temp_dir().join(format!("pcb-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.mp4");
        let format = RecordFormat {
            width: 320,
            height: 240,
            fps: 30,
            bitrate: 1_000_000,
        };
        let mut rec = new_recorder(&path, format).unwrap();
        let mut frame = vec![0u8; 320 * 240 * 3 / 2];
        for i in 0..30u64 {
            frame[..320 * 240].fill((16 + i * 6) as u8);
            rec.write(&frame, i * 33_333).unwrap();
        }
        assert!(matches!(
            rec.write(&frame[1..], 1_000_000),
            Err(RecordError::BadFrame { .. })
        ));
        rec.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let has = |tag: &[u8]| bytes.windows(4).any(|w| w == tag);
        assert!(
            has(b"moov") && has(b"mdat") && has(b"avc1"),
            "not a finished mp4"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
