//! The connection state machine: the single source of truth for status (ARCHITECTURE §5).
//! Pure functions only, so every transition is unit-tested.

use serde::Serialize;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    NotConnected,
    Pairing,
    Connecting,
    Connected,
    Reconnecting,
    Disconnected,
    Error,
}

impl ConnectionState {
    /// Short label for the tray and window.
    pub fn label(self) -> &'static str {
        match self {
            Self::NotConnected => "Not connected",
            Self::Pairing => "Pairing",
            Self::Connecting => "Connecting",
            Self::Connected => "Connected",
            Self::Reconnecting => "Reconnecting",
            Self::Disconnected => "Disconnected",
            Self::Error => "Error",
        }
    }
}

/// What the UI renders. `detail` is always a sentence a user can act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub state: ConnectionState,
    pub detail: String,
    /// Serial of the phone this status is about.
    pub device: Option<String>,
}

impl Status {
    pub fn not_connected() -> Self {
        Self {
            state: ConnectionState::NotConnected,
            detail: "Pick a phone and click Connect.".into(),
            device: None,
        }
    }
}

impl Default for Status {
    fn default() -> Self {
        Self::not_connected()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    ConnectRequested {
        device: String,
    },
    /// The session with the phone is up. The phone camera turns on when an app uses the webcam.
    Ready,
    /// The phone camera turned on (an app is using the webcam) or off (no app for a few seconds).
    CameraActive(bool),
    /// The user tapped Stop in the phone's notification: don't reconnect.
    StoppedOnPhone,
    /// A live stream broke (cable pulled, phone locked, app killed…).
    StreamLost {
        reason: String,
    },
    RetryStarted {
        attempt: u32,
    },
    /// The first connect attempt failed: the user has to act.
    ConnectFailed {
        reason: String,
    },
    RetriesExhausted {
        reason: String,
    },
    DisconnectRequested,
    /// The user acknowledged an error or a lost connection.
    Dismissed,
}

/// Applies `event` to `current`. Events that don't apply in the current state are ignored
/// (the status is returned unchanged).
pub fn transition(current: &Status, event: Event) -> Status {
    use ConnectionState::*;
    let device = current.device.clone();
    let to = |state, detail: String, device: Option<String>| Status {
        state,
        detail,
        device,
    };
    match (current.state, event) {
        (NotConnected | Disconnected | Error, Event::ConnectRequested { device }) => to(
            Connecting,
            "Starting the camera on your phone. Unlock it if asked.".into(),
            Some(device),
        ),
        (Connecting | Reconnecting, Event::Ready) | (Connected, Event::CameraActive(false)) => {
            to(Connected, IDLE_DETAIL.into(), device)
        }
        (Connected, Event::CameraActive(true)) => to(Connected, ACTIVE_DETAIL.into(), device),
        (Connecting | Connected | Reconnecting, Event::StoppedOnPhone) => Status {
            detail: "Stopped from the phone. Click Connect to start again.".into(),
            ..Status::not_connected()
        },
        (Connected, Event::StreamLost { reason }) => to(
            Reconnecting,
            format!("Lost the phone ({reason}). Retrying…"),
            device,
        ),
        (Connected | Reconnecting, Event::RetryStarted { attempt }) => to(
            Reconnecting,
            format!("Reconnecting to the phone (attempt {attempt})…"),
            device,
        ),
        (Connecting, Event::ConnectFailed { reason }) => to(Error, reason, device),
        (Reconnecting, Event::RetriesExhausted { reason }) => to(
            Disconnected,
            format!(
                "Gave up reconnecting: {reason}. Check the cable or Wi-Fi, then Connect again."
            ),
            device,
        ),
        (_, Event::DisconnectRequested) => Status::not_connected(),
        (Error | Disconnected, Event::Dismissed) => Status::not_connected(),
        _ => current.clone(),
    }
}

pub const IDLE_DETAIL: &str =
    "Ready. The phone camera turns on when an app uses the \"PhoneCam Bridge\" camera.";
pub const ACTIVE_DETAIL: &str = "Camera on: an app is using \"PhoneCam Bridge\".";

/// How long to wait before reconnect attempt `attempt` (1-based): 1, 2, 4, 8, then 15 s.
pub fn backoff(attempt: u32) -> Duration {
    Duration::from_secs(match attempt {
        0 | 1 => 1,
        2 => 2,
        3 => 4,
        4 => 8,
        _ => 15,
    })
}

/// Stop reconnecting after this long without success.
pub const RETRY_BUDGET: Duration = Duration::from_secs(120);

#[cfg(test)]
mod tests {
    use super::*;
    use ConnectionState::*;

    fn apply(s: &Status, events: impl IntoIterator<Item = Event>) -> Status {
        events.into_iter().fold(s.clone(), |s, e| transition(&s, e))
    }

    fn connect() -> Event {
        Event::ConnectRequested {
            device: "0123abcd".into(),
        }
    }

    #[test]
    fn happy_path() {
        let s = transition(&Status::default(), connect());
        assert_eq!(s.state, Connecting);
        assert_eq!(s.device.as_deref(), Some("0123abcd"));
        let s = transition(&s, Event::Ready);
        assert_eq!(s.state, Connected);
        assert_eq!(s.device.as_deref(), Some("0123abcd"));
        assert_eq!(
            transition(&s, Event::DisconnectRequested),
            Status::not_connected()
        );
    }

    #[test]
    fn first_connect_failure_is_an_error_the_user_dismisses() {
        let s = apply(
            &Status::default(),
            [
                connect(),
                Event::ConnectFailed {
                    reason: "Unlock your phone".into(),
                },
            ],
        );
        assert_eq!(s.state, Error);
        assert_eq!(s.detail, "Unlock your phone");
        assert_eq!(transition(&s, Event::Dismissed).state, NotConnected);
        assert_eq!(transition(&s, connect()).state, Connecting);
    }

    #[test]
    fn lost_stream_reconnects_then_recovers_or_gives_up() {
        let live = apply(&Status::default(), [connect(), Event::Ready]);
        let lost = transition(
            &live,
            Event::StreamLost {
                reason: "cable unplugged".into(),
            },
        );
        assert_eq!(lost.state, Reconnecting);
        assert!(lost.detail.contains("cable unplugged"));
        let retry = transition(&lost, Event::RetryStarted { attempt: 3 });
        assert_eq!(retry.state, Reconnecting);
        assert!(retry.detail.contains("attempt 3"));
        assert_eq!(transition(&retry, Event::Ready).state, Connected);
        let gone = transition(
            &retry,
            Event::RetriesExhausted {
                reason: "no device".into(),
            },
        );
        assert_eq!(gone.state, Disconnected);
        assert_eq!(gone.device.as_deref(), Some("0123abcd"));
        assert_eq!(transition(&gone, connect()).state, Connecting);
    }

    #[test]
    fn events_that_do_not_apply_are_ignored() {
        let idle = Status::default();
        assert_eq!(transition(&idle, Event::Ready), idle);
        assert_eq!(
            transition(&idle, Event::StreamLost { reason: "x".into() }),
            idle
        );
        let live = apply(&idle, [connect(), Event::Ready]);
        assert_eq!(transition(&live, connect()), live, "already connected");
        assert_eq!(transition(&live, Event::Dismissed), live);
    }

    #[test]
    fn camera_activity_only_changes_the_detail() {
        let ready = apply(&Status::default(), [connect(), Event::Ready]);
        assert_eq!(ready.detail, IDLE_DETAIL);
        let on = transition(&ready, Event::CameraActive(true));
        assert_eq!((on.state, on.detail.as_str()), (Connected, ACTIVE_DETAIL));
        assert_eq!(transition(&on, Event::CameraActive(false)), ready);
        assert_eq!(
            transition(&Status::default(), Event::CameraActive(true)),
            Status::default()
        );
    }

    #[test]
    fn stop_on_phone_ends_without_reconnecting() {
        for events in [
            vec![connect()],
            vec![connect(), Event::Ready],
            vec![
                connect(),
                Event::Ready,
                Event::StreamLost { reason: "x".into() },
            ],
        ] {
            let s = transition(&apply(&Status::default(), events), Event::StoppedOnPhone);
            assert_eq!(s.state, NotConnected);
            assert!(s.detail.contains("Stopped from the phone"));
        }
    }

    #[test]
    fn backoff_schedule() {
        let secs: Vec<u64> = (1..=7).map(|a| backoff(a).as_secs()).collect();
        assert_eq!(secs, [1, 2, 4, 8, 15, 15, 15]);
    }
}
