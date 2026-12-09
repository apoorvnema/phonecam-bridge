//! Getting video from the phone: the companion-app session, the wire protocol and H.264 helpers.
//!
//! Spec: `docs/platforms/android.md`. Nothing in this crate writes video to disk.

pub mod decode;
pub mod h264;
pub mod nv12;
pub mod protocol;
pub mod session;

pub use decode::{new_decoder, DecodedFrame, Decoder};
pub use protocol::{CameraInfo, Control, Message, VideoPacket, PROTOCOL_VERSION};
pub use session::{ControlSender, Session, SessionOptions, StreamError};
