//! Windows recorder: Media Foundation Sink Writer, NV12 in, H.264 in an `.mp4` out. Windows picks
//! the encoder (the GPU's when there is one, otherwise Microsoft's software encoder).

use super::{RecordError, RecordFormat, Recorder};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

fn pack(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

pub struct MfRecorder {
    writer: IMFSinkWriter,
    stream: u32,
    frame_len: usize,
    frame_duration: i64,
    last_time: i64,
}

// The Sink Writer is created in the multithreaded apartment and used from one thread at a time.
unsafe impl Send for MfRecorder {}

impl MfRecorder {
    pub fn new(path: &Path, f: RecordFormat) -> Result<Self, RecordError> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;

            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.expect("MFCreateAttributes returned no attributes");
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let url = wide(path);
            let writer = MFCreateSinkWriterFromURL(PCWSTR(url.as_ptr()), None, &attrs)?;

            let video =
                |t: &IMFMediaType, subtype: &windows::core::GUID| -> windows::core::Result<()> {
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                    t.SetUINT64(&MF_MT_FRAME_SIZE, pack(f.width, f.height))?;
                    t.SetUINT64(&MF_MT_FRAME_RATE, pack(f.fps, 1))?;
                    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                };
            let out = MFCreateMediaType()?;
            video(&out, &MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, f.bitrate)?;
            let stream = writer.AddStream(&out)?;

            let input = MFCreateMediaType()?;
            video(&input, &MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, f.width)?;
            writer.SetInputMediaType(stream, &input, None)?;
            writer.BeginWriting()?;
            tracing::info!(
                width = f.width,
                height = f.height,
                "recording started (Media Foundation)"
            );
            Ok(Self {
                writer,
                stream,
                frame_len: (f.width * f.height * 3 / 2) as usize,
                frame_duration: 10_000_000 / i64::from(f.fps.max(1)),
                last_time: -1,
            })
        }
    }
}

impl Recorder for MfRecorder {
    fn write(&mut self, nv12: &[u8], time_us: u64) -> Result<(), RecordError> {
        if nv12.len() != self.frame_len {
            return Err(RecordError::BadFrame {
                got: nv12.len(),
                expected: self.frame_len,
            });
        }
        // Times in 100 ns units, always increasing.
        let time = (time_us as i64 * 10).max(self.last_time + 1);
        self.last_time = time;
        unsafe {
            let buffer = MFCreateMemoryBuffer(nv12.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), ptr, nv12.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(nv12.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(self.frame_duration)?;
            self.writer.WriteSample(self.stream, &sample)?;
        }
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<(), RecordError> {
        unsafe { self.writer.Finalize()? };
        tracing::info!("recording finished");
        Ok(())
    }
}

pub fn free_space(dir: &Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let dir = wide(dir);
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(dir.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}
