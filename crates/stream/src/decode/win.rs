//! Windows H.264 decoder: the Microsoft H.264 decoder MFT that ships with Windows.
//! Software path for now; D3D11 hardware decoding is a later optimization.

use super::{DecodeError, DecodedFrame, Decoder};
use crate::protocol::VideoPacket;
use std::mem::ManuallyDrop;
use windows::core::Interface;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

fn pack(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

pub struct MfH264Decoder {
    mft: IMFTransform,
    /// Size the phone announced (what we output).
    display: (u32, u32),
    /// Size of the decoder's buffers (coded size, e.g. 1920x1088).
    coded: (u32, u32),
    out_buffer_size: u32,
    decoder_allocates: bool,
    pending_config: Vec<u8>,
}

// The MFT is created in the multithreaded apartment and used from one thread at a time.
unsafe impl Send for MfH264Decoder {}

impl MfH264Decoder {
    pub fn new(width: u32, height: u32) -> Result<Self, DecodeError> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let mft: IMFTransform =
                CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(attrs) = mft.GetAttributes() {
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1); // output each frame as soon as it's decoded
            }

            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
            input.SetUINT64(&MF_MT_FRAME_RATE, pack(30, 1))?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            mft.SetInputType(0, &input, 0)?;

            let mut d = Self {
                mft,
                display: (width, height),
                coded: (width, height),
                out_buffer_size: 0,
                decoder_allocates: false,
                pending_config: Vec::new(),
            };
            d.select_nv12_output()?;
            d.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            tracing::info!(width, height, "H.264 decoder ready (Media Foundation)");
            Ok(d)
        }
    }

    /// Picks NV12 among the decoder's output types. Called at start and on every format change.
    fn select_nv12_output(&mut self) -> Result<(), DecodeError> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.mft.SetOutputType(0, &t, 0)?;
                let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
                self.coded = ((size >> 32) as u32, size as u32);
                let info = self.mft.GetOutputStreamInfo(0)?;
                self.out_buffer_size = info.cbSize;
                self.decoder_allocates =
                    info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
                tracing::debug!(coded = ?self.coded, "decoder output NV12");
                return Ok(());
            }
            unreachable!()
        }
    }

    fn feed(&mut self, data: &[u8], pts_us: u64) -> Result<(), DecodeError> {
        unsafe {
            let sample = MFCreateSample()?;
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime((pts_us * 10) as i64)?;
            self.mft.ProcessInput(0, &sample, 0)?;
        }
        Ok(())
    }

    fn drain(&mut self, out: &mut Vec<DecodedFrame>) -> Result<(), DecodeError> {
        loop {
            let provided = if self.decoder_allocates {
                None
            } else {
                unsafe {
                    let s = MFCreateSample()?;
                    s.AddBuffer(&MFCreateMemoryBuffer(self.out_buffer_size)?)?;
                    Some(s)
                }
            };
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(provided),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            let result = unsafe { self.mft.ProcessOutput(0, &mut buffers, &mut status) };
            let sample = unsafe { ManuallyDrop::take(&mut buffers[0].pSample) };
            drop(unsafe { ManuallyDrop::take(&mut buffers[0].pEvents) });

            match result {
                Ok(()) => {
                    if let Some(s) = sample {
                        out.push(self.copy_out(&s)?);
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.select_nv12_output()?,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Copies the visible area out of the decoder's (possibly padded) buffer into tight NV12.
    fn copy_out(&self, sample: &IMFSample) -> Result<DecodedFrame, DecodeError> {
        let (w, h) = (
            self.display.0.min(self.coded.0) as usize,
            self.display.1.min(self.coded.1) as usize,
        );
        let coded_h = self.coded.1 as usize;
        let mut data = vec![0u8; w * h * 3 / 2];
        unsafe {
            let pts_us = (sample.GetSampleTime().unwrap_or(0).max(0) / 10) as u64;
            let buffer = sample.ConvertToContiguousBuffer()?;
            if let Ok(b2d) = buffer.cast::<IMF2DBuffer>() {
                let mut scan0 = std::ptr::null_mut();
                let mut pitch = 0i32;
                b2d.Lock2D(&mut scan0, &mut pitch)?;
                let result = copy_planes(scan0, pitch as isize, coded_h, w, h, &mut data);
                b2d.Unlock2D()?;
                result?;
            } else {
                let mut ptr = std::ptr::null_mut();
                let mut len = 0u32;
                buffer.Lock(&mut ptr, None, Some(&mut len))?;
                let stride = self.coded.0 as usize;
                let result = if (len as usize) < stride * coded_h * 3 / 2 {
                    Err(DecodeError::BadOutput(format!(
                        "buffer of {len} bytes too small"
                    )))
                } else {
                    copy_planes(ptr, stride as isize, coded_h, w, h, &mut data)
                };
                buffer.Unlock()?;
                result?;
            }
            Ok(DecodedFrame {
                width: w as u32,
                height: h as u32,
                pts_us,
                data,
            })
        }
    }
}

/// # Safety
/// `scan0` must point to an NV12 image with `pitch`-byte rows and `coded_h` luma rows.
unsafe fn copy_planes(
    scan0: *const u8,
    pitch: isize,
    coded_h: usize,
    w: usize,
    h: usize,
    dst: &mut [u8],
) -> Result<(), DecodeError> {
    if pitch < w as isize {
        return Err(DecodeError::BadOutput(format!("pitch {pitch} < width {w}")));
    }
    let (dst_y, dst_uv) = dst.split_at_mut(w * h);
    for y in 0..h {
        let src = scan0.offset(pitch * y as isize);
        std::ptr::copy_nonoverlapping(src, dst_y[y * w..].as_mut_ptr(), w);
    }
    let uv = scan0.offset(pitch * coded_h as isize);
    for y in 0..h / 2 {
        let src = uv.offset(pitch * y as isize);
        std::ptr::copy_nonoverlapping(src, dst_uv[y * w..].as_mut_ptr(), w);
    }
    Ok(())
}

impl Decoder for MfH264Decoder {
    fn decode(&mut self, packet: &VideoPacket) -> Result<Vec<DecodedFrame>, DecodeError> {
        if packet.is_config() {
            self.pending_config = packet.data.clone();
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let data = if self.pending_config.is_empty() {
            std::borrow::Cow::Borrowed(&packet.data[..])
        } else {
            let mut d = std::mem::take(&mut self.pending_config);
            d.extend_from_slice(&packet.data);
            std::borrow::Cow::Owned(d)
        };
        match self.feed(&data, packet.pts_us) {
            Err(DecodeError::Win(e)) if e.code() == MF_E_NOTACCEPTING => {
                self.drain(&mut out)?;
                self.feed(&data, packet.pts_us)?;
            }
            other => other?,
        }
        self.drain(&mut out)?;
        Ok(out)
    }
}

impl Drop for MfH264Decoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}
