//! H.264 → NV12 decoding behind a [`Decoder`] trait, using the OS's built-in decoder
//! (ADR 0008): Media Foundation on Windows; VideoToolbox / FFmpeg later on macOS / Linux.

use crate::protocol::VideoPacket;

#[cfg(windows)]
pub mod win;

/// A decoded frame, tightly packed NV12 (`width*height` luma, then interleaved UV).
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub pts_us: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[cfg(windows)]
    #[error("Media Foundation decoder error: {0}")]
    Win(#[from] windows::core::Error),
    #[error("no H.264 decoder available on this platform yet")]
    Unsupported,
    #[error("decoder produced an unexpected frame: {0}")]
    BadOutput(String),
}

pub trait Decoder: Send {
    /// Feeds one packet and returns the frames that became ready (zero or more).
    /// Codec-config packets (SPS/PPS) are kept and sent along with the next picture.
    fn decode(&mut self, packet: &VideoPacket) -> Result<Vec<DecodedFrame>, DecodeError>;
}

/// Creates the platform decoder for a stream of `width`x`height` (from `StreamInfo`).
pub fn new_decoder(width: u32, height: u32) -> Result<Box<dyn Decoder>, DecodeError> {
    #[cfg(windows)]
    {
        Ok(Box::new(win::MfH264Decoder::new(width, height)?))
    }
    #[cfg(not(windows))]
    {
        let _ = (width, height);
        Err(DecodeError::Unsupported)
    }
}

/// Kept for callers of the old name; see [`crate::nv12`].
pub use crate::nv12::scale as scale_nv12;
