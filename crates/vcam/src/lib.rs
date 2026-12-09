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

/// Boxed error so callers don't depend on a platform's error type.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The OS camera that apps see. Registered while the value lives; dropping it removes the camera.
/// While no frames are pushed, apps see the backend's placeholder image.
pub trait VirtualCamera: Send {
    /// What the app using the camera asked for, or `None` if no app has opened it yet.
    fn consumer(&mut self) -> Option<ConsumerState>;
    /// Publishes a frame. Returns `false` if no app has opened the camera yet.
    fn push_frame(&mut self, frame: &Nv12Frame) -> Result<bool, BoxError>;
    /// Whether the OS still lists the camera. Windows can drop it (for example across sleep or a
    /// Frame Server restart); the owner then registers a new one.
    fn is_listed(&mut self) -> bool {
        true
    }
}

/// Registers this platform's virtual camera.
pub fn start_virtual_camera() -> Result<Box<dyn VirtualCamera>, BoxError> {
    #[cfg(windows)]
    {
        Ok(Box::new(win::WindowsVirtualCamera::start()?))
    }
    #[cfg(not(windows))]
    {
        Err("the virtual camera is not available on this platform yet".into())
    }
}
