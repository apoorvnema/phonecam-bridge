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

/// Nearest-neighbour NV12 resize. Cheap and good enough when the app's requested size differs
/// slightly from what the phone delivers. Returns `src` unchanged if the sizes already match.
pub fn scale_nv12(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    if (sw, sh) == (dw, dh) {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw * dh * 3 / 2];
    let (dst_y, dst_uv) = out.split_at_mut(dw * dh);
    let (src_y, src_uv) = src.split_at(sw * sh);

    let xmap: Vec<usize> = (0..dw).map(|x| x * sw / dw).collect();
    for y in 0..dh {
        let sy = y * sh / dh;
        let (s, d) = (&src_y[sy * sw..], &mut dst_y[y * dw..(y + 1) * dw]);
        for (x, px) in d.iter_mut().enumerate() {
            *px = s[xmap[x]];
        }
    }
    let (sw2, sh2, dw2, dh2) = (sw / 2, sh / 2, dw / 2, dh / 2);
    for y in 0..dh2 {
        let sy = y * sh2 / dh2;
        for x in 0..dw2 {
            let sx = x * sw2 / dw2;
            dst_uv[y * dw + 2 * x] = src_uv[sy * sw + 2 * sx];
            dst_uv[y * dw + 2 * x + 1] = src_uv[sy * sw + 2 * sx + 1];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_identity_and_upscale() {
        // 2x2 frame: Y = [10,20,30,40], UV = [100,200]
        let src = [10, 20, 30, 40, 100, 200];
        assert_eq!(scale_nv12(&src, 2, 2, 2, 2), src);
        let up = scale_nv12(&src, 2, 2, 4, 4);
        assert_eq!(up.len(), 4 * 4 * 3 / 2);
        assert_eq!(&up[..4], &[10, 10, 20, 20]);
        assert_eq!(&up[12..16], &[30, 30, 40, 40]);
        assert!(up[16..].chunks(2).all(|uv| uv == [100, 200]));
    }

    #[test]
    fn scale_down_keeps_nv12_size() {
        let src = vec![7u8; 8 * 6 * 3 / 2];
        assert_eq!(scale_nv12(&src, 8, 6, 4, 2).len(), 4 * 2 * 3 / 2);
    }
}
