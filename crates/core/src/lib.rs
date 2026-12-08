//! The brain: connection state machine + session orchestration (ARCHITECTURE §3.4, §5).
//!
//! No OS-specific code lives here: adb, the stream and the virtual camera are reached through
//! their crates' portable APIs, so this crate builds and tests on every platform.

pub mod controller;
pub mod pipeline;
pub mod state;

pub use controller::{can_connect, Controller, CoreConfig, DeviceInfo};
pub use pipeline::StreamSettings;
pub use state::{ConnectionState, Event, Status};
