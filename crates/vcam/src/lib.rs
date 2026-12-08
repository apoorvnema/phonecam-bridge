//! Being a camera: hand decoded NV12 frames to the OS virtual camera.
//!
//! - [`shared`]: the shared-memory frame contract (producer side), portable and unit-tested.
//! - [`pattern`]: synthetic test frames.
//! - `win` (Windows only): registers the camera with `MFCreateVirtualCamera` and feeds it.
//!
//! See `docs/platforms/windows.md`. Frames only ever live in memory.

pub mod pattern;
pub mod shared;
#[cfg(windows)]
pub mod win;

pub use shared::{ConsumerState, Nv12Frame, SharedError};
