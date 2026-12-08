//! Shared-memory frame contract v1, producer side.
//!
//! The consumer is the camera DLL (`native/windows-vcam/src/SharedFrames.h`), which runs inside
//! the Windows Frame Server. Keep both in sync and bump [`VERSION`] on any layout change.
//!
//! Layout: a 64-byte header, then [`BUFFER_COUNT`] NV12 buffers of [`BUFFER_SIZE`] bytes.
//! The producer writes into the buffer after `latest`, then publishes `latest`, `seq` and a
//! heartbeat with release ordering. Neither side ever blocks the other.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const SECTION_NAME: &str = r"Global\PhoneCamBridge.Frames.v1";
pub const MAGIC: u32 = 0x5242_4350; // bytes "PCBR"
pub const VERSION: u32 = 1;
pub const FORMAT_NV12: u32 = 1;

pub const MAX_WIDTH: u32 = 1920;
pub const MAX_HEIGHT: u32 = 1080;
pub const BUFFER_COUNT: u32 = 3;
pub const BUFFER_SIZE: usize = (MAX_WIDTH as usize) * (MAX_HEIGHT as usize) * 3 / 2;
pub const HEADER_SIZE: usize = 64;
pub const SECTION_SIZE: usize = HEADER_SIZE + BUFFER_COUNT as usize * BUFFER_SIZE;

/// First 8 luma bytes of frames drawn by the camera DLL when no producer frames are fresh.
pub const PLACEHOLDER_SIGNATURE: [u8; 8] = *b"PCB-PLHD";

mod off {
    pub const MAGIC: usize = 0;
    pub const VERSION: usize = 4;
    pub const WIDTH: usize = 8;
    pub const HEIGHT: usize = 12;
    pub const FORMAT: usize = 16;
    pub const LATEST: usize = 20;
    pub const SEQ: usize = 24;
    pub const HEARTBEAT: usize = 32;
    pub const CONSUMER_ACTIVE: usize = 40;
    pub const CONSUMER_WIDTH: usize = 44;
    pub const CONSUMER_HEIGHT: usize = 48;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SharedError {
    #[error("shared section too small: {0} bytes")]
    TooSmall(usize),
    #[error("shared section not initialized by the camera (magic {magic:#x}, version {version})")]
    NotInitialized { magic: u32, version: u32 },
    #[error("invalid frame {width}x{height} with {len} bytes")]
    BadFrame { width: u32, height: u32, len: usize },
}

/// A tightly packed NV12 frame: `width*height` luma bytes, then `width*height/2` interleaved UV bytes.
#[derive(Debug, Clone, Copy)]
pub struct Nv12Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

impl Nv12Frame<'_> {
    pub fn expected_len(width: u32, height: u32) -> usize {
        width as usize * height as usize * 3 / 2
    }
}

/// What the camera's current user (an app like Zoom) is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsumerState {
    pub active: bool,
    pub width: u32,
    pub height: u32,
}

/// Producer access to a mapped shared section.
pub struct FrameWriter {
    base: *mut u8,
    len: usize,
}

// The section is process-shared memory accessed only through atomics and plain byte copies.
unsafe impl Send for FrameWriter {}

impl FrameWriter {
    /// # Safety
    /// `base` must be 8-byte aligned and valid for reads and writes of `len` bytes for as long as
    /// the writer lives. Other processes may access it only according to the contract above.
    pub unsafe fn new(base: *mut u8, len: usize) -> Result<Self, SharedError> {
        if len < SECTION_SIZE {
            return Err(SharedError::TooSmall(len));
        }
        let w = Self { base, len };
        let (magic, version) = (
            w.u32(off::MAGIC).load(Ordering::Acquire),
            w.u32(off::VERSION).load(Ordering::Acquire),
        );
        if magic != MAGIC || version != VERSION {
            return Err(SharedError::NotInitialized { magic, version });
        }
        Ok(w)
    }

    fn u32(&self, offset: usize) -> &AtomicU32 {
        debug_assert!(offset + 4 <= HEADER_SIZE);
        // SAFETY: in bounds (header), 4-byte aligned (base is 8-aligned, offsets are multiples of 4).
        unsafe { &*(self.base.add(offset) as *const AtomicU32) }
    }

    fn u64(&self, offset: usize) -> &AtomicU64 {
        debug_assert!(offset + 8 <= HEADER_SIZE && offset.is_multiple_of(8));
        // SAFETY: in bounds (header), 8-byte aligned.
        unsafe { &*(self.base.add(offset) as *const AtomicU64) }
    }

    pub fn consumer(&self) -> ConsumerState {
        ConsumerState {
            active: self.u32(off::CONSUMER_ACTIVE).load(Ordering::Acquire) != 0,
            width: self.u32(off::CONSUMER_WIDTH).load(Ordering::Acquire),
            height: self.u32(off::CONSUMER_HEIGHT).load(Ordering::Acquire),
        }
    }

    /// Frames published so far.
    pub fn seq(&self) -> u64 {
        self.u64(off::SEQ).load(Ordering::Acquire)
    }

    /// Copies `frame` into the next buffer and publishes it. `now_ms` must be `GetTickCount64()`
    /// on Windows, which is the same clock the camera uses to decide whether frames are fresh.
    pub fn publish(&mut self, frame: &Nv12Frame, now_ms: u64) -> Result<(), SharedError> {
        let (w, h) = (frame.width, frame.height);
        let len = Nv12Frame::expected_len(w, h);
        if w == 0
            || h == 0
            || w % 2 != 0
            || h % 2 != 0
            || w > MAX_WIDTH
            || h > MAX_HEIGHT
            || frame.data.len() != len
        {
            return Err(SharedError::BadFrame {
                width: w,
                height: h,
                len: frame.data.len(),
            });
        }
        let latest = self.u32(off::LATEST).load(Ordering::Acquire) % BUFFER_COUNT;
        let target = (latest + 1) % BUFFER_COUNT;
        let start = HEADER_SIZE + target as usize * BUFFER_SIZE;
        debug_assert!(start + len <= self.len);
        // SAFETY: in bounds; the consumer reads `latest`, never `target`, until we publish it.
        unsafe { std::ptr::copy_nonoverlapping(frame.data.as_ptr(), self.base.add(start), len) };

        self.u32(off::WIDTH).store(w, Ordering::Relaxed);
        self.u32(off::HEIGHT).store(h, Ordering::Relaxed);
        self.u32(off::FORMAT).store(FORMAT_NV12, Ordering::Relaxed);
        self.u32(off::LATEST).store(target, Ordering::Release);
        self.u64(off::SEQ).fetch_add(1, Ordering::Release);
        self.u64(off::HEARTBEAT).store(now_ms, Ordering::Release);
        Ok(())
    }

    /// Reads back a published buffer (tests and diagnostics).
    pub fn buffer(&self, index: u32) -> &[u8] {
        let start = HEADER_SIZE + (index % BUFFER_COUNT) as usize * BUFFER_SIZE;
        // SAFETY: in bounds.
        unsafe { std::slice::from_raw_parts(self.base.add(start), BUFFER_SIZE) }
    }

    pub fn latest(&self) -> u32 {
        self.u32(off::LATEST).load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A u64-backed (so 8-byte aligned) fake section, initialized the way the camera DLL does it.
    fn section() -> Vec<u64> {
        let mut mem = vec![0u64; SECTION_SIZE.div_ceil(8)];
        let bytes = mem.as_mut_ptr() as *mut u8;
        unsafe {
            (bytes as *mut u32).write(MAGIC);
            (bytes.add(4) as *mut u32).write(VERSION);
        }
        mem
    }

    fn writer(mem: &mut [u64]) -> FrameWriter {
        unsafe { FrameWriter::new(mem.as_mut_ptr() as *mut u8, mem.len() * 8) }.unwrap()
    }

    #[test]
    fn header_layout_matches_cpp() {
        // Mirrors static_assert(sizeof(SharedHeader) == 64) and field offsets in SharedFrames.h.
        assert_eq!(HEADER_SIZE, 64);
        assert_eq!(
            (off::SEQ, off::HEARTBEAT, off::CONSUMER_HEIGHT),
            (24, 32, 48)
        );
        assert_eq!(&MAGIC.to_le_bytes(), b"PCBR");
    }

    #[test]
    fn publishes_into_rotating_buffers() {
        let mut mem = section();
        let mut w = writer(&mut mem);
        let (width, height) = (4, 2);
        for i in 0..4u8 {
            let data = vec![i; Nv12Frame::expected_len(width, height)];
            w.publish(
                &Nv12Frame {
                    width,
                    height,
                    data: &data,
                },
                1000 + i as u64,
            )
            .unwrap();
            assert_eq!(w.latest(), (i as u32 + 1) % BUFFER_COUNT);
            assert_eq!(&w.buffer(w.latest())[..12], &data[..]);
        }
        assert_eq!(w.seq(), 4);
    }

    #[test]
    fn reads_consumer_state() {
        let mut mem = section();
        unsafe {
            let b = mem.as_mut_ptr() as *mut u8;
            (b.add(40) as *mut u32).write(1);
            (b.add(44) as *mut u32).write(1280);
            (b.add(48) as *mut u32).write(720);
        }
        let w = writer(&mut mem);
        assert_eq!(
            w.consumer(),
            ConsumerState {
                active: true,
                width: 1280,
                height: 720
            }
        );
    }

    #[test]
    fn rejects_bad_frames_and_uninitialized_sections() {
        let mut mem = section();
        let mut w = writer(&mut mem);
        let short = [0u8; 5];
        assert!(w
            .publish(
                &Nv12Frame {
                    width: 4,
                    height: 2,
                    data: &short
                },
                1
            )
            .is_err());
        let odd = [0u8; 4];
        assert!(w
            .publish(
                &Nv12Frame {
                    width: 3,
                    height: 1,
                    data: &odd
                },
                1
            )
            .is_err());

        let mut blank = vec![0u64; SECTION_SIZE.div_ceil(8)];
        let err = unsafe { FrameWriter::new(blank.as_mut_ptr() as *mut u8, blank.len() * 8) }.err();
        assert_eq!(
            err,
            Some(SharedError::NotInitialized {
                magic: 0,
                version: 0
            })
        );
        assert_eq!(
            unsafe { FrameWriter::new(blank.as_mut_ptr() as *mut u8, 100) }.err(),
            Some(SharedError::TooSmall(100))
        );
    }
}
