//! Live device list: `adb track-devices -l` pushes the whole list every time it changes.

use crate::{parse_devices, Adb, AdbError, Device, Result};
use std::io::{BufReader, Read};
use std::process::{Child, Stdio};

/// Keeps `adb track-devices` running. Dropping it stops tracking.
pub struct DeviceTracker {
    child: Child,
}

impl Drop for DeviceTracker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Adb {
    /// Calls `on_change` with the full device list now and on every change, from a background
    /// thread. `on_end` runs if adb exits (for example when its server is killed).
    pub fn track_devices(
        &self,
        mut on_change: impl FnMut(Vec<Device>) + Send + 'static,
        on_end: impl FnOnce() + Send + 'static,
    ) -> Result<DeviceTracker> {
        // Start the server first: track-devices alone prints "daemon started" noise to stdout.
        self.run(&["start-server"])?;
        let mut child = self
            .command(&["track-devices", "-l"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| AdbError::Spawn {
                path: self.path().to_owned(),
                source,
            })?;
        let stdout = child.stdout.take().expect("piped stdout");
        std::thread::Builder::new()
            .name("adb-track-devices".into())
            .spawn(move || {
                let mut r = BufReader::new(stdout);
                while let Some(block) = read_block(&mut r) {
                    on_change(parse_devices(&block));
                }
                on_end();
            })
            .map_err(|source| AdbError::Spawn {
                path: "thread".into(),
                source,
            })?;
        Ok(DeviceTracker { child })
    }
}

/// Reads one `<4 hex digits length><payload>` block. `None` at end of stream or on garbage.
pub fn read_block(r: &mut impl Read) -> Option<String> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).ok()?;
    let len = usize::from_str_radix(std::str::from_utf8(&len).ok()?, 16).ok()?;
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload).ok()?;
    Some(String::from_utf8_lossy(&payload).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceState, Transport};

    #[test]
    fn reads_framed_device_lists() {
        let one = "0123abcd\tdevice product:sample model:Pixel_Test device:sample transport_id:1\n";
        let stream = format!("{:04x}{one}0000", one.len());
        let mut r = stream.as_bytes();
        let first = parse_devices(&read_block(&mut r).unwrap());
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].serial, "0123abcd");
        assert_eq!(first[0].state, DeviceState::Device);
        assert_eq!(first[0].transport, Transport::Usb);
        assert!(
            parse_devices(&read_block(&mut r).unwrap()).is_empty(),
            "empty list"
        );
        assert!(read_block(&mut r).is_none(), "end of stream");
    }

    #[test]
    fn rejects_garbage() {
        assert!(read_block(&mut "zz12abc".as_bytes()).is_none());
    }
}
