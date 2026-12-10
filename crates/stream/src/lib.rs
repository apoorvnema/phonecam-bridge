//! Getting video from the phone: the companion-app session, the wire protocol and H.264 helpers.
//!
//! Spec: `docs/platforms/android.md`. Only `record` and `picture` write to disk, and only while
//! the user records or takes a photo (ADR 0008).

pub mod decode;
pub mod h264;
pub mod nv12;
pub mod picture;
pub mod protocol;
pub mod record;
pub mod session;

pub use decode::{new_decoder, DecodedFrame, Decoder};
pub use protocol::{CameraInfo, Control, Message, VideoPacket, PROTOCOL_VERSION};
pub use record::{new_recorder, RecordError, RecordFormat, Recorder};
pub use session::{ControlSender, Session, SessionOptions, StreamError};
