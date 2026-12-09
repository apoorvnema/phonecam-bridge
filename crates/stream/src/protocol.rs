//! Desktop <-> phone wire protocol v2.
//!
//! Every message: `[type: u8][length: u32 BE][payload]`.
//! - Control (`0x01`): UTF-8 JSON, tagged by `"t"`.
//! - Video (`0x02`): `[flags: u8][pts_us: u64 BE][H.264 Annex-B bytes]`.
//!
//! Keep in sync with `android/.../Protocol.kt`, and bump [`PROTOCOL_VERSION`] on any change.

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const PROTOCOL_VERSION: u32 = 2;

/// `Error.code` the phone sends when the user taps Stop in its notification. Don't reconnect.
pub const ERROR_STOPPED_BY_USER: &str = "stopped_by_user";
pub const SOCKET_NAME: &str = "phonecam_bridge";

pub const TYPE_CONTROL: u8 = 0x01;
pub const TYPE_VIDEO: u8 = 0x02;

pub const FLAG_CONFIG: u8 = 0x01;
pub const FLAG_KEYFRAME: u8 = 0x02;

/// Upper bound for one message. A 1080p keyframe is well under this; bigger means a broken stream.
pub const MAX_MESSAGE_LEN: u32 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraInfo {
    pub id: String,
    /// `"back"`, `"front"` or `"external"`.
    pub facing: String,
    /// Encoder-compatible sizes like `"1280x720"`, largest first, capped at 1080p.
    pub sizes: Vec<String>,
    pub fps: Vec<u32>,
    pub sensor_orientation: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Control {
    Hello {
        protocol: u32,
        desktop_version: String,
    },
    HelloAck {
        protocol: u32,
        app_version: String,
        cameras: Vec<CameraInfo>,
    },
    StartVideo {
        camera_id: String,
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
    },
    StreamInfo {
        width: u32,
        height: u32,
        rotation: u32,
        facing: String,
    },
    SwitchCamera {
        camera_id: String,
    },
    StopVideo,
    /// Phone → desktop (v2): how the phone is held, as Android's `OrientationEventListener`
    /// reports it, rounded to 0, 90, 180 or 270. Sent on change while streaming.
    Orientation {
        degrees: u32,
    },
    Error {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoPacket {
    pub flags: u8,
    pub pts_us: u64,
    /// H.264 Annex-B bytes (with start codes).
    pub data: Vec<u8>,
}

impl VideoPacket {
    /// Codec configuration (SPS/PPS), not a picture.
    pub fn is_config(&self) -> bool {
        self.flags & FLAG_CONFIG != 0
    }

    pub fn is_keyframe(&self) -> bool {
        self.flags & FLAG_KEYFRAME != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Control(Control),
    Video(VideoPacket),
    /// A type newer than this version understands; skipped.
    Unknown(u8),
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Reads one message. Returns `UnexpectedEof` when the phone closes the connection.
pub fn read_message(r: &mut impl Read) -> io::Result<Message> {
    let mut header = [0u8; 5];
    r.read_exact(&mut header)?;
    let kind = header[0];
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    if len > MAX_MESSAGE_LEN {
        return Err(invalid(format!("message too long: {len} bytes")));
    }
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload)?;

    match kind {
        TYPE_CONTROL => serde_json::from_slice(&payload)
            .map(Message::Control)
            .map_err(|e| invalid(format!("bad control message: {e}"))),
        TYPE_VIDEO => {
            if payload.len() < 9 {
                return Err(invalid("video message shorter than its header"));
            }
            let flags = payload[0];
            let pts_us = u64::from_be_bytes(payload[1..9].try_into().expect("8 bytes"));
            payload.drain(..9);
            Ok(Message::Video(VideoPacket {
                flags,
                pts_us,
                data: payload,
            }))
        }
        other => Ok(Message::Unknown(other)),
    }
}

pub fn write_control(w: &mut impl Write, msg: &Control) -> io::Result<()> {
    let json = serde_json::to_vec(msg).map_err(io::Error::other)?;
    let mut buf = Vec::with_capacity(5 + json.len());
    buf.push(TYPE_CONTROL);
    buf.extend_from_slice(&(json.len() as u32).to_be_bytes());
    buf.extend_from_slice(&json);
    w.write_all(&buf)?;
    w.flush()
}

/// Encodes a video message. The desktop only reads video; this exists for tests and fake phones.
pub fn encode_video(packet: &VideoPacket) -> Vec<u8> {
    let mut buf = Vec::with_capacity(5 + 9 + packet.data.len());
    buf.push(TYPE_VIDEO);
    buf.extend_from_slice(&((9 + packet.data.len()) as u32).to_be_bytes());
    buf.push(packet.flags);
    buf.extend_from_slice(&packet.pts_us.to_be_bytes());
    buf.extend_from_slice(&packet.data);
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn control_round_trip() {
        let msg = Control::StartVideo {
            camera_id: "0".into(),
            width: 1280,
            height: 720,
            fps: 30,
            bitrate: 6_000_000,
        };
        let mut buf = Vec::new();
        write_control(&mut buf, &msg).unwrap();
        assert_eq!(buf[0], TYPE_CONTROL);
        let back = read_message(&mut Cursor::new(buf)).unwrap();
        assert_eq!(back, Message::Control(msg));
    }

    #[test]
    fn json_shape_matches_kotlin_side() {
        let json = serde_json::to_string(&Control::Hello {
            protocol: 1,
            desktop_version: "0.1.0".into(),
        })
        .unwrap();
        assert_eq!(
            json,
            r#"{"t":"Hello","protocol":1,"desktop_version":"0.1.0"}"#
        );
        assert_eq!(
            serde_json::to_string(&Control::StopVideo).unwrap(),
            r#"{"t":"StopVideo"}"#
        );
    }

    #[test]
    fn parses_v2_phone_messages() {
        // Exactly what OrientationReporter.kt and CameraService.stopByUser() send.
        let o: Control = serde_json::from_str(r#"{"t":"Orientation","degrees":90}"#).unwrap();
        assert_eq!(o, Control::Orientation { degrees: 90 });
        let e: Control = serde_json::from_str(
            r#"{"t":"Error","code":"stopped_by_user","message":"Stopped from the phone"}"#,
        )
        .unwrap();
        assert!(matches!(e, Control::Error { code, .. } if code == ERROR_STOPPED_BY_USER));
    }

    #[test]
    fn parses_hello_ack_as_sent_by_phone() {
        let json = r#"{"t":"HelloAck","protocol":1,"app_version":"0.1.0","cameras":[{"id":"0","facing":"back","sizes":["1920x1080","1280x720"],"fps":[15,30],"sensor_orientation":90}]}"#;
        let mut buf = vec![TYPE_CONTROL];
        buf.extend_from_slice(&(json.len() as u32).to_be_bytes());
        buf.extend_from_slice(json.as_bytes());
        match read_message(&mut Cursor::new(buf)).unwrap() {
            Message::Control(Control::HelloAck { cameras, .. }) => {
                assert_eq!(cameras[0].facing, "back");
                assert_eq!(cameras[0].sizes[1], "1280x720");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn video_framing_matches_spec() {
        // Same bytes as ProtocolTest.videoFramingMatchesSpec on the Kotlin side.
        let bytes = [
            0x02, 0, 0, 0, 15, 0x01, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 1, 0x67, 0x42,
        ];
        let msg = read_message(&mut Cursor::new(bytes.to_vec())).unwrap();
        let expected = VideoPacket {
            flags: FLAG_CONFIG,
            pts_us: 0x0102030405060708,
            data: vec![0, 0, 0, 1, 0x67, 0x42],
        };
        assert_eq!(msg, Message::Video(expected.clone()));
        assert_eq!(encode_video(&expected), bytes);
        assert!(expected.is_config() && !expected.is_keyframe());
    }

    #[test]
    fn unknown_types_are_skipped() {
        let bytes = [0x7F, 0, 0, 0, 2, 9, 9];
        assert_eq!(
            read_message(&mut Cursor::new(bytes.to_vec())).unwrap(),
            Message::Unknown(0x7F)
        );
    }

    #[test]
    fn rejects_oversized_and_truncated() {
        let huge = [TYPE_VIDEO, 0xFF, 0xFF, 0xFF, 0xFF];
        assert!(read_message(&mut Cursor::new(huge.to_vec())).is_err());
        let short_video = [TYPE_VIDEO, 0, 0, 0, 2, 1, 2];
        assert!(read_message(&mut Cursor::new(short_video.to_vec())).is_err());
        let eof = read_message(&mut Cursor::new(Vec::new())).unwrap_err();
        assert_eq!(eof.kind(), io::ErrorKind::UnexpectedEof);
    }
}
