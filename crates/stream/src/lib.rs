//! Getting video from the phone: the companion-app session, the wire protocol and H.264 helpers.
//!
//! Spec: `docs/platforms/android.md`. Nothing in this crate writes video to disk.

pub mod h264;
pub mod protocol;
pub mod session;

pub use protocol::{CameraInfo, Control, Message, VideoPacket, PROTOCOL_VERSION};
pub use session::{Session, SessionOptions, StreamError};
