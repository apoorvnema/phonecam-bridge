//! One desktop <-> phone session: make sure the companion app is installed, start it, forward
//! its socket over adb, and handshake. See the "Connect sequence" in `docs/platforms/android.md`.

use crate::protocol::{self, CameraInfo, Control, Message, PROTOCOL_VERSION, SOCKET_NAME};
use phonecam_adb::{Adb, AdbError};
use std::io::{self, BufReader, BufWriter};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const COMPANION_PACKAGE: &str = "io.github.apoorvnema.phonecambridge";
pub const COMPANION_START_ACTIVITY: &str = "io.github.apoorvnema.phonecambridge/.StartActivity";
/// Must equal `versionCode` in `android/app/build.gradle.kts`. A lower installed code triggers an update.
pub const COMPANION_VERSION_CODE: u32 = 3;
/// Android 10.
pub const MIN_SDK: u32 = 29;

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error(transparent)]
    Adb(#[from] AdbError),
    #[error("PhoneCam Bridge needs Android 10 or newer (this phone has API level {0})")]
    AndroidTooOld(u32),
    #[error("companion app is not installed and no APK was provided")]
    NoApk,
    #[error("the companion app did not answer within {0:?}. Unlock the phone and try again")]
    HandshakeTimeout(Duration),
    #[error("protocol version mismatch: phone speaks v{phone}, desktop v{desktop}")]
    VersionMismatch { phone: u32, desktop: u32 },
    #[error("phone reported {code}: {message}")]
    Remote { code: String, message: String },
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("connection error: {0}")]
    Io(#[from] io::Error),
}

pub type Result<T> = std::result::Result<T, StreamError>;

#[derive(Debug, Clone)]
pub struct SessionOptions {
    /// Bundled companion APK. Installed when missing or older than [`COMPANION_VERSION_CODE`].
    pub apk: Option<PathBuf>,
    pub handshake_timeout: Duration,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            apk: None,
            handshake_timeout: Duration::from_secs(10),
        }
    }
}

/// A connected, handshaken session. Dropping it removes the adb port forward.
pub struct Session {
    adb: Adb,
    port: u16,
    reader: BufReader<TcpStream>,
    writer: BufWriter<TcpStream>,
    pub app_version: String,
    pub cameras: Vec<CameraInfo>,
}

impl Session {
    /// Runs the full connect sequence against the device `adb` targets.
    pub fn connect(adb: &Adb, opts: &SessionOptions) -> Result<Self> {
        let sdk = adb.sdk_level()?;
        if sdk < MIN_SDK {
            return Err(StreamError::AndroidTooOld(sdk));
        }
        ensure_companion(adb, opts)?;

        adb.shell(&format!("am start -n {COMPANION_START_ACTIVITY}"))?;
        let port = adb.forward_any_port(&format!("localabstract:{SOCKET_NAME}"))?;
        tracing::info!(port, "forwarded companion socket");

        match handshake(port, opts.handshake_timeout) {
            Ok((stream, app_version, cameras)) => {
                stream.set_read_timeout(None)?;
                Ok(Self {
                    adb: adb.clone(),
                    port,
                    reader: BufReader::with_capacity(512 * 1024, stream.try_clone()?),
                    writer: BufWriter::new(stream),
                    app_version,
                    cameras,
                })
            }
            Err(e) => {
                let _ = adb.forward_remove(port);
                Err(e)
            }
        }
    }

    pub fn send(&mut self, msg: &Control) -> Result<()> {
        protocol::write_control(&mut self.writer, msg)?;
        Ok(())
    }

    /// Blocks until the next message arrives.
    pub fn recv(&mut self) -> Result<Message> {
        Ok(protocol::read_message(&mut self.reader)?)
    }

    /// Sets a read timeout, so a silent phone is noticed instead of blocking forever.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> Result<()> {
        self.reader.get_ref().set_read_timeout(timeout)?;
        Ok(())
    }

    /// A second handle for sending control messages, so one thread can block in [`Session::recv`]
    /// while another sends `StartVideo` / `StopVideo`.
    pub fn sender(&self) -> Result<ControlSender> {
        Ok(ControlSender {
            writer: BufWriter::new(self.reader.get_ref().try_clone()?),
        })
    }

    /// Picks a camera by facing (`"back"` / `"front"`) or by exact id.
    pub fn find_camera(&self, facing_or_id: &str) -> Option<&CameraInfo> {
        self.cameras
            .iter()
            .find(|c| c.id == facing_or_id)
            .or_else(|| self.cameras.iter().find(|c| c.facing == facing_or_id))
    }
}

/// Sends control messages on a session's connection. See [`Session::sender`].
pub struct ControlSender {
    writer: BufWriter<TcpStream>,
}

impl ControlSender {
    pub fn send(&mut self, msg: &Control) -> Result<()> {
        protocol::write_control(&mut self.writer, msg)?;
        Ok(())
    }

    /// Closes the connection, which also ends a [`Session::recv`] blocked on another thread.
    pub fn close(&mut self) {
        let _ = self.writer.get_ref().shutdown(std::net::Shutdown::Both);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = protocol::write_control(&mut self.writer, &Control::StopVideo);
        let _ = self.reader.get_ref().shutdown(std::net::Shutdown::Both);
        let _ = self.adb.forward_remove(self.port);
    }
}

fn ensure_companion(adb: &Adb, opts: &SessionOptions) -> Result<()> {
    let installed = adb.package_version_code(COMPANION_PACKAGE)?;
    if installed.is_some_and(|v| v >= COMPANION_VERSION_CODE) {
        return Ok(());
    }
    let apk = opts.apk.as_ref().ok_or(StreamError::NoApk)?;
    tracing::info!(?installed, apk = %apk.display(), "installing companion app");
    // -g grants CAMERA (and notification) permission so the phone shows no prompts.
    match adb.install(apk, true) {
        // Signed with a different key (e.g. a developer build replaced by a release, or the
        // reverse). The companion keeps no user data, so replacing it loses nothing.
        Err(AdbError::Failed { message, .. })
            if message == "INSTALL_FAILED_UPDATE_INCOMPATIBLE" =>
        {
            tracing::info!("companion signed with another key; reinstalling it");
            adb.shell(&format!("pm uninstall {COMPANION_PACKAGE}"))?;
            adb.install(apk, true)?;
        }
        other => other?,
    }
    Ok(())
}

/// The forwarded port accepts TCP immediately, even before the app listens (adb then closes the
/// connection). So retry Hello until a HelloAck arrives or the deadline passes.
fn handshake(port: u16, timeout: Duration) -> Result<(TcpStream, String, Vec<CameraInfo>)> {
    let deadline = Instant::now() + timeout;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let hello = Control::Hello {
        protocol: PROTOCOL_VERSION,
        desktop_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    loop {
        match try_handshake(&addr, &hello) {
            Ok(done) => return Ok(done),
            Err(StreamError::Io(e)) if Instant::now() < deadline => {
                tracing::debug!(error = %e, "companion not ready yet, retrying");
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(StreamError::Io(_)) => return Err(StreamError::HandshakeTimeout(timeout)),
            Err(other) => return Err(other),
        }
    }
}

fn try_handshake(
    addr: &SocketAddr,
    hello: &Control,
) -> Result<(TcpStream, String, Vec<CameraInfo>)> {
    let mut stream = TcpStream::connect_timeout(addr, Duration::from_secs(2))?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    protocol::write_control(&mut stream, hello)?;
    match protocol::read_message(&mut stream)? {
        Message::Control(Control::HelloAck {
            protocol,
            app_version,
            cameras,
        }) => {
            if protocol != PROTOCOL_VERSION {
                return Err(StreamError::VersionMismatch {
                    phone: protocol,
                    desktop: PROTOCOL_VERSION,
                });
            }
            Ok((stream, app_version, cameras))
        }
        Message::Control(Control::Error { code, message }) => {
            Err(StreamError::Remote { code, message })
        }
        other => Err(StreamError::Protocol(format!(
            "expected HelloAck, got {other:?}"
        ))),
    }
}
