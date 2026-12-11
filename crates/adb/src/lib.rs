//! Typed wrapper around the `adb` binary.
//!
//! Callers never parse adb's text output; this crate does. Pure parsers are separate
//! functions so they can be unit-tested without a phone.
//!
//! Which adb is used (first match wins):
//! 1. `PHONECAM_ADB` environment variable
//! 2. the bundled copy next to the executable, or in `third_party/adb/`
//! 3. `adb` on `PATH` (developer machines)

pub mod files;
pub mod track;
pub mod wireless;

pub use files::{Entry, EntryKind};
pub use track::DeviceTracker;
pub use wireless::{MdnsKind, MdnsService};

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[derive(Debug, thiserror::Error)]
pub enum AdbError {
    #[error("could not run adb at {path}: {source}")]
    Spawn {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("`adb {args}` failed: {message}")]
    Failed { args: String, message: String },
    #[error("the phone blocked installing the companion app ({0}). On Xiaomi/Oppo/Vivo, enable \"Install via USB\" in Developer options")]
    InstallBlocked(String),
    /// A file action refused before running, with a message for the user.
    #[error("{0}")]
    Refused(String),
    #[error("unexpected adb output: {0}")]
    Parse(String),
}

pub type Result<T> = std::result::Result<T, AdbError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceState {
    /// Connected and authorized.
    Device,
    /// The user hasn't accepted the "Allow USB debugging?" prompt yet.
    Unauthorized,
    Offline,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    Usb,
    /// adb over TCP (`ip:port`), i.e. Wi-Fi mode or Wireless debugging.
    Tcp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub state: DeviceState,
    pub model: Option<String>,
    pub transport: Transport,
}

/// A handle to adb, optionally targeting one device (`adb -s <serial>`).
#[derive(Debug, Clone)]
pub struct Adb {
    path: PathBuf,
    serial: Option<String>,
}

impl Adb {
    /// Uses the adb binary found by [`locate`].
    pub fn new() -> Self {
        Self::with_path(locate())
    }

    pub fn with_path(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            serial: None,
        }
    }

    /// Returns a handle whose commands target one device.
    pub fn device(&self, serial: &str) -> Self {
        Self {
            path: self.path.clone(),
            serial: Some(serial.to_owned()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn serial(&self) -> Option<&str> {
        self.serial.as_deref()
    }

    pub(crate) fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.path);
        if let Some(s) = &self.serial {
            cmd.args(["-s", s]);
        }
        cmd.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW); // no console flashes from the tray app
        }
        cmd
    }

    fn output(&self, args: &[&str]) -> Result<Output> {
        tracing::debug!(serial = ?self.serial, ?args, "adb");
        self.command(args)
            .output()
            .map_err(|source| AdbError::Spawn {
                path: self.path.clone(),
                source,
            })
    }

    /// Runs adb and returns stdout. Non-zero exit becomes [`AdbError::Failed`].
    pub fn run(&self, args: &[&str]) -> Result<String> {
        let out = self.output(args)?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if out.status.success() {
            Ok(stdout)
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            Err(AdbError::Failed {
                args: args.join(" "),
                message: first_non_empty(&stderr, &stdout),
            })
        }
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        Ok(parse_devices(&self.run(&["devices", "-l"])?))
    }

    /// Runs a command in the device shell and returns its stdout, trimmed.
    pub fn shell(&self, command: &str) -> Result<String> {
        Ok(self.run(&["shell", command])?.trim().to_owned())
    }

    pub fn getprop(&self, key: &str) -> Result<String> {
        self.shell(&format!("getprop {key}"))
    }

    /// Android API level, e.g. 29 for Android 10.
    pub fn sdk_level(&self) -> Result<u32> {
        let v = self.getprop("ro.build.version.sdk")?;
        v.parse()
            .map_err(|_| AdbError::Parse(format!("sdk level {v:?}")))
    }

    /// Installed `versionCode` of a package, or `None` if it isn't installed.
    pub fn package_version_code(&self, package: &str) -> Result<Option<u32>> {
        let out = self.shell(&format!("pm list packages --show-versioncode {package}"))?;
        Ok(parse_version_code(&out, package))
    }

    /// `adb install -r [-g] <apk>`. `grant_runtime_permissions` grants CAMERA etc. without phone prompts.
    pub fn install(&self, apk: &Path, grant_runtime_permissions: bool) -> Result<()> {
        let apk_str = apk.to_string_lossy();
        let mut args = vec!["install", "-r"];
        if grant_runtime_permissions {
            args.push("-g");
        }
        args.push(&apk_str);
        let out = self.output(&args)?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if out.status.success() && text.contains("Success") {
            return Ok(());
        }
        if let Some(code) = install_failure_code(&text) {
            if code == "INSTALL_FAILED_USER_RESTRICTED" {
                return Err(AdbError::InstallBlocked(code));
            }
            return Err(AdbError::Failed {
                args: args.join(" "),
                message: code,
            });
        }
        Err(AdbError::Failed {
            args: args.join(" "),
            message: first_non_empty(&text, ""),
        })
    }

    /// `adb forward tcp:0 <remote>`: adb picks a free local port and we return it.
    pub fn forward_any_port(&self, remote: &str) -> Result<u16> {
        let out = self.run(&["forward", "tcp:0", remote])?;
        out.trim()
            .parse()
            .map_err(|_| AdbError::Parse(format!("forward port {out:?}")))
    }

    pub fn forward_remove(&self, local_port: u16) -> Result<()> {
        self.run(&["forward", "--remove", &format!("tcp:{local_port}")])
            .map(|_| ())
    }

    // ---- Wi-Fi mode (ADR 0007). Only ever called after an explicit user action. ----

    /// The phone's Wi-Fi IPv4 address, or `None` if Wi-Fi is off or not connected.
    pub fn wifi_ip(&self) -> Result<Option<Ipv4Addr>> {
        Ok(parse_inet(&self.shell("ip -f inet addr show wlan0")?))
    }

    /// `adb tcpip <port>`: restarts adbd on the phone listening on TCP. Lasts until reboot.
    pub fn tcpip(&self, port: u16) -> Result<()> {
        let out = self.run(&["tcpip", &port.to_string()])?;
        if out.contains("error") {
            return Err(AdbError::Failed {
                args: format!("tcpip {port}"),
                message: out.trim().to_owned(),
            });
        }
        Ok(())
    }

    /// `adb connect <host:port>`. adb exits 0 even on failure, so check the message.
    pub fn connect(&self, addr: &str) -> Result<()> {
        let out = self.run(&["connect", addr])?;
        if connect_succeeded(&out) {
            Ok(())
        } else {
            Err(AdbError::Failed {
                args: format!("connect {addr}"),
                message: out.trim().to_owned(),
            })
        }
    }

    pub fn disconnect(&self, addr: &str) -> Result<()> {
        self.run(&["disconnect", addr]).map(|_| ())
    }

    /// `adb usb`: switches the phone back to USB-only mode (closes the Wi-Fi port).
    pub fn usb(&self) -> Result<()> {
        self.run(&["usb"]).map(|_| ())
    }
}

/// Extracts the address from `ip -f inet addr show wlan0` output (`inet 192.168.1.23/24 ...`).
pub fn parse_inet(text: &str) -> Option<Ipv4Addr> {
    text.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("inet ")?;
        rest.split(['/', ' ']).next()?.parse().ok()
    })
}

/// `adb connect` prints "connected to x" or "already connected to x" on success.
pub fn connect_succeeded(output: &str) -> bool {
    let o = output.trim();
    (o.starts_with("connected to") || o.starts_with("already connected to"))
        && !o.contains("failed")
}

impl Default for Adb {
    fn default() -> Self {
        Self::new()
    }
}

/// Finds the adb binary. See the crate docs for the search order.
pub fn locate() -> PathBuf {
    if let Some(p) = std::env::var_os("PHONECAM_ADB") {
        return PathBuf::from(p);
    }
    let exe_name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(exe_name));
            candidates.push(dir.join("adb").join(exe_name));
        }
    }
    candidates.push(PathBuf::from("third_party").join("adb").join(exe_name));
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(exe_name))
}

/// Parses `adb devices -l` output.
pub fn parse_devices(text: &str) -> Vec<Device> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("List of devices") && !l.starts_with('*'))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?.to_owned();
            let state = match parts.next()? {
                "device" => DeviceState::Device,
                "unauthorized" => DeviceState::Unauthorized,
                "offline" => DeviceState::Offline,
                other => DeviceState::Other(other.to_owned()),
            };
            let model = parts
                .find_map(|kv| kv.strip_prefix("model:"))
                .map(|m| m.replace('_', " "));
            // `ip:port` (tcpip / manual connect) or `adb-…._adb-tls-connect._tcp` (mDNS).
            let transport = if serial.contains(':') || serial.contains("._adb-tls-connect.") {
                Transport::Tcp
            } else {
                Transport::Usb
            };
            Some(Device {
                serial,
                state,
                model,
                transport,
            })
        })
        .collect()
}

/// Parses `pm list packages --show-versioncode <pkg>` output for an exact package match.
pub fn parse_version_code(text: &str, package: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("package:")?;
        let mut parts = rest.split_whitespace();
        if parts.next()? != package {
            return None; // `pm list packages foo` also matches foo.bar
        }
        parts
            .find_map(|kv| kv.strip_prefix("versionCode:"))?
            .parse()
            .ok()
    })
}

/// Extracts e.g. `INSTALL_FAILED_USER_RESTRICTED` from `adb install` output.
pub fn install_failure_code(text: &str) -> Option<String> {
    let start = text.find("INSTALL_")?;
    let code: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
        .collect();
    Some(code)
}

fn first_non_empty(a: &str, b: &str) -> String {
    let a = a.trim();
    if a.is_empty() {
        b.trim().to_owned()
    } else {
        a.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_device_list() {
        let text = "List of devices attached\n\
            0123abcd               device product:sample model:Pixel_Test device:sample transport_id:2\n\
            192.168.1.5:5555       device product:x model:Pixel_7 device:panther transport_id:3\n\
            ABC123                 unauthorized usb:1-1 transport_id:4\n\
            DEF456                 offline\n\n";
        let d = parse_devices(text);
        assert_eq!(d.len(), 4);
        assert_eq!(d[0].serial, "0123abcd");
        assert_eq!(d[0].state, DeviceState::Device);
        assert_eq!(d[0].model.as_deref(), Some("Pixel Test"));
        assert_eq!(d[0].transport, Transport::Usb);
        assert_eq!(d[1].transport, Transport::Tcp);
        assert_eq!(d[2].state, DeviceState::Unauthorized);
        assert_eq!(d[2].model, None);
        assert_eq!(d[3].state, DeviceState::Offline);
    }

    #[test]
    fn ignores_daemon_startup_noise() {
        let text = "* daemon not running; starting now at tcp:5037\n* daemon started successfully\nList of devices attached\n";
        assert!(parse_devices(text).is_empty());
    }

    #[test]
    fn parses_version_code_exact_package_only() {
        let text =
            "package:com.example.app.extra versionCode:9\npackage:com.example.app versionCode:3\n";
        assert_eq!(parse_version_code(text, "com.example.app"), Some(3));
        assert_eq!(parse_version_code("", "com.example.app"), None);
    }

    #[test]
    fn parses_wifi_address() {
        let text = "30: wlan0: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc mq state UP group default qlen 3000
    inet 192.168.1.23/24 brd 192.168.1.255 scope global wlan0
       valid_lft forever preferred_lft forever
";
        assert_eq!(parse_inet(text), Some(Ipv4Addr::new(192, 168, 1, 23)));
        assert_eq!(parse_inet("Device \"wlan0\" does not exist."), None);
        assert_eq!(parse_inet(""), None);
    }

    #[test]
    fn recognizes_connect_results() {
        assert!(connect_succeeded(
            "connected to 192.168.1.23:5555
"
        ));
        assert!(connect_succeeded("already connected to 192.168.1.23:5555"));
        assert!(!connect_succeeded(
            "failed to connect to '192.168.1.23:5555': Connection refused"
        ));
        assert!(!connect_succeeded(
            "cannot connect to 192.168.1.23:5555: No route to host (10065)"
        ));
    }

    #[test]
    fn extracts_install_failure_code() {
        let text = "Performing Streamed Install\nadb: failed to install x.apk: Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]";
        assert_eq!(
            install_failure_code(text).as_deref(),
            Some("INSTALL_FAILED_USER_RESTRICTED")
        );
        assert_eq!(install_failure_code("Success"), None);
    }
}
