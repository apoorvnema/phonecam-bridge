//! `phonecam-cli`: developer tool for Phase 0.
//!
//! - `phonecam-cli devices` lists phones adb can see.
//! - `phonecam-cli stream` connects to the companion app, streams for a few seconds, and prints
//!   statistics. Everything stays **in memory**: no video is written to disk.
//! - `phonecam-cli webcam` streams the phone into the "PhoneCam Bridge" virtual camera (Windows).
//! - `phonecam-cli wifi` switches a USB-connected Android 10 phone to Wi-Fi mode (ADR 0007).

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use phonecam_adb::{Adb, DeviceState};
use phonecam_stream::h264::{self, nal};
use phonecam_stream::{Control, Message, Session, SessionOptions};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Device serial (from `devices`). Defaults to the only connected device.
    #[arg(short, long, global = true)]
    serial: Option<String>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List devices adb can see.
    Devices,
    /// Stream the phone camera for a while and print stats (nothing is saved).
    Stream {
        /// Companion APK to install if missing or outdated.
        #[arg(long, default_value = default_apk())]
        apk: PathBuf,
        /// "back", "front", or a camera id.
        #[arg(long, default_value = "back")]
        camera: String,
        /// Requested size, e.g. 1280x720 or 1920x1080.
        #[arg(long, default_value = "1280x720")]
        size: String,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        /// Bits per second.
        #[arg(long, default_value_t = 6_000_000)]
        bitrate: u32,
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        /// Switch to the other camera halfway through (tests SwitchCamera).
        #[arg(long)]
        switch: bool,
    },
    /// Register the "PhoneCam Bridge" virtual camera and feed it a moving test pattern (Windows).
    /// The camera exists while this runs; open it in the Camera app, Teams, Zoom or OBS.
    Vcam {
        #[arg(long, default_value_t = 60)]
        seconds: u64,
        /// Don't feed frames: apps then see the camera's built-in placeholder.
        #[arg(long)]
        no_feed: bool,
    },
    /// Use the phone as the "PhoneCam Bridge" webcam (Windows): phone → decode → virtual camera.
    Webcam {
        #[arg(long, default_value = default_apk())]
        apk: PathBuf,
        /// "back", "front", or a camera id.
        #[arg(long, default_value = "back")]
        camera: String,
        /// Size requested from the phone. Frames are scaled to whatever the app asks for.
        #[arg(long, default_value = "1280x720")]
        size: String,
        #[arg(long, default_value_t = 6_000_000)]
        bitrate: u32,
        /// How long to run.
        #[arg(long, default_value_t = 300)]
        seconds: u64,
    },
    /// Run the full bridge (the same core the tray app uses) without a window: on-demand camera,
    /// reconnects, live setting changes. `--at 10=camera:front` changes a setting 10 s in;
    /// keys: camera, size (1920x1080), rotation (auto/0/90/180/270).
    Bridge {
        #[arg(long, default_value = default_apk())]
        apk: PathBuf,
        #[arg(long, default_value_t = 60)]
        seconds: u64,
        #[arg(long = "at")]
        changes: Vec<String>,
    },
    /// Switch a USB-connected phone to Wi-Fi (`adb tcpip`), then connect to it over the network.
    /// Unplug the cable afterwards. Lasts until the phone reboots. `--off` switches back to USB.
    Wifi {
        #[arg(long, default_value_t = 5555)]
        port: u16,
        #[arg(long)]
        off: bool,
    },
    /// Open the virtual camera like an app would and report what it shows (Windows).
    VcamProbe {
        #[arg(long, default_value = "1280x720")]
        size: String,
        #[arg(long, default_value_t = 60)]
        frames: u32,
    },
}

const fn default_apk() -> &'static str {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../android/app/build/outputs/apk/debug/app-debug.apk"
    )
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let adb = Adb::new();
    match cli.command {
        Cmd::Devices => devices(&adb),
        Cmd::Stream {
            apk,
            camera,
            size,
            fps,
            bitrate,
            seconds,
            switch,
        } => {
            let device = pick_device(&adb, cli.serial.as_deref())?;
            let (width, height) = parse_size(&size)?;
            stream(
                &device,
                StreamArgs {
                    apk,
                    camera,
                    width,
                    height,
                    fps,
                    bitrate,
                    seconds,
                    switch,
                },
            )
        }
        Cmd::Webcam {
            apk,
            camera,
            size,
            bitrate,
            seconds,
        } => {
            let device = pick_device(&adb, cli.serial.as_deref())?;
            let (width, height) = parse_size(&size)?;
            vcam::webcam(
                &device,
                StreamArgs {
                    apk,
                    camera,
                    width,
                    height,
                    fps: 30,
                    bitrate,
                    seconds,
                    switch: false,
                },
            )
        }
        Cmd::Bridge {
            apk,
            seconds,
            changes,
        } => {
            let device = pick_device(&adb, cli.serial.as_deref())?;
            bridge(
                adb,
                device.serial().unwrap_or_default(),
                apk,
                seconds,
                &changes,
            )
        }
        Cmd::Wifi { port, off } => {
            let device = pick_device(&adb, cli.serial.as_deref())?;
            wifi(&adb, &device, port, off)
        }
        Cmd::Vcam { seconds, no_feed } => vcam::host(seconds, !no_feed),
        Cmd::VcamProbe { size, frames } => {
            let (w, h) = parse_size(&size)?;
            vcam::probe(w, h, frames)
        }
    }
}

#[cfg(windows)]
mod vcam {
    use anyhow::{bail, Result};
    use phonecam_vcam::pattern::{test_pattern, FEED_SIGNATURE};
    use phonecam_vcam::shared::PLACEHOLDER_SIGNATURE;
    use phonecam_vcam::win::{self, WindowsVirtualCamera};
    use phonecam_vcam::{ConsumerState, Nv12Frame};
    use std::time::{Duration, Instant};

    pub fn host(seconds: u64, feed: bool) -> Result<()> {
        let mut cam = WindowsVirtualCamera::start()?;
        println!(
            "Camera {:?} is available for {seconds}s{}. Open it in any camera app.",
            win::FRIENDLY_NAME,
            if feed {
                " with a test pattern"
            } else {
                " (placeholder only)"
            }
        );
        let start = Instant::now();
        let frame_time = Duration::from_millis(33);
        let (mut frame, mut pushed) = (0u64, 0u64);
        let mut last: Option<ConsumerState> = None;
        while start.elapsed() < Duration::from_secs(seconds) {
            let tick = Instant::now();
            let consumer = cam.consumer();
            if consumer != last {
                match consumer {
                    None => println!("  waiting for an app to open the camera…"),
                    Some(c) if c.active => {
                        println!("  app is streaming at {}x{}", c.width, c.height)
                    }
                    Some(_) => println!("  app stopped streaming"),
                }
                last = consumer;
            }
            if let (true, Some(c)) = (feed, consumer) {
                if c.active && c.width > 0 && c.height > 0 {
                    let data = test_pattern(c.width, c.height, frame);
                    if cam.push_frame(&Nv12Frame {
                        width: c.width,
                        height: c.height,
                        data: &data,
                    })? {
                        pushed += 1;
                    }
                }
            }
            frame += 1;
            std::thread::sleep(frame_time.saturating_sub(tick.elapsed()));
        }
        println!(
            "Done: pushed {pushed} frames in {:.0}s. Removing the camera.",
            start.elapsed().as_secs_f32()
        );
        Ok(())
    }

    /// Phone → H.264 decode (Media Foundation) → shared memory → virtual camera.
    pub fn webcam(adb: &phonecam_adb::Adb, a: super::StreamArgs) -> Result<()> {
        use phonecam_stream::decode::scale_nv12;
        use phonecam_stream::{new_decoder, Control, Message, Session, SessionOptions};

        let mut cam = WindowsVirtualCamera::start()?;
        let opts = SessionOptions {
            apk: a.apk.is_file().then_some(a.apk.clone()),
            ..Default::default()
        };
        let mut session = Session::connect(adb, &opts)?;
        let camera = session
            .find_camera(&a.camera)
            .ok_or_else(|| anyhow::anyhow!("no camera matching {:?}", a.camera))?
            .clone();
        session.send(&Control::StartVideo {
            camera_id: camera.id.clone(),
            width: a.width,
            height: a.height,
            fps: a.fps,
            bitrate: a.bitrate,
        })?;
        session.set_read_timeout(Some(Duration::from_secs(5)))?;
        println!(
            "Phone connected (companion v{}). {:?} shows the {} camera for {}s. Open it in any app.",
            session.app_version,
            win::FRIENDLY_NAME,
            camera.facing,
            a.seconds
        );

        let mut decoder = None;
        let start = Instant::now();
        let (mut decoded, mut pushed, mut window) = (0u64, 0u64, 0u64);
        let mut last_report = Instant::now();
        let mut last_consumer: Option<ConsumerState> = None;
        while start.elapsed() < Duration::from_secs(a.seconds) {
            match session.recv()? {
                Message::Control(Control::StreamInfo {
                    width,
                    height,
                    rotation,
                    facing,
                }) => {
                    println!("  phone streams {width}x{height} {facing}, rotation {rotation}°");
                    decoder = Some(new_decoder(width, height)?);
                }
                Message::Control(Control::Error { code, message }) => {
                    bail!("phone error {code}: {message}")
                }
                Message::Control(_) | Message::Unknown(_) => {}
                Message::Video(p) => {
                    let Some(dec) = decoder.as_mut() else {
                        continue;
                    };
                    let frames = dec.decode(&p)?;
                    decoded += frames.len() as u64;
                    let consumer = cam.consumer();
                    if consumer != last_consumer {
                        match consumer {
                            Some(c) if c.active => {
                                println!("  app is streaming at {}x{}", c.width, c.height)
                            }
                            Some(_) => println!("  app stopped streaming"),
                            None => {}
                        }
                        last_consumer = consumer;
                    }
                    let (Some(f), Some(c)) = (frames.last(), consumer) else {
                        continue;
                    };
                    if !c.active || c.width == 0 || c.height == 0 {
                        continue;
                    }
                    let data = scale_nv12(&f.data, f.width, f.height, c.width, c.height);
                    if cam.push_frame(&Nv12Frame {
                        width: c.width,
                        height: c.height,
                        data: &data,
                    })? {
                        pushed += 1;
                        window += 1;
                    }
                }
            }
            if last_report.elapsed() >= Duration::from_secs(5) {
                println!(
                    "  {:.1} fps into the camera ({decoded} decoded so far)",
                    window as f64 / last_report.elapsed().as_secs_f64()
                );
                window = 0;
                last_report = Instant::now();
            }
        }
        println!(
            "Done: decoded {decoded}, delivered {pushed} frames. Nothing was written to disk."
        );
        Ok(())
    }

    pub fn probe(width: u32, height: u32, frames: u32) -> Result<()> {
        let r = win::probe(win::FRIENDLY_NAME, width, height, frames)?;
        println!("Video capture devices: {:?}", r.device_names);
        println!(
            "Opened {:?} at {}x{}",
            win::FRIENDLY_NAME,
            r.width,
            r.height
        );
        let feed = r
            .signatures
            .iter()
            .filter(|s| **s == FEED_SIGNATURE)
            .count();
        let placeholder = r
            .signatures
            .iter()
            .filter(|s| **s == PLACEHOLDER_SIGNATURE)
            .count();
        let other = r.signatures.len() - feed - placeholder;
        println!(
            "Read {} frames in {:.2}s ({:.1} fps): {feed} test-pattern, {placeholder} placeholder, {other} other (live video)",
            r.frames,
            r.seconds,
            r.frames as f64 / r.seconds.max(0.001)
        );
        if feed + placeholder == 0 {
            bail!("frames arrived but none carried a known signature (format conversion in the pipeline?)");
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod vcam {
    use anyhow::{bail, Result};
    pub fn host(_: u64, _: bool) -> Result<()> {
        bail!("the virtual camera is Windows-only for now (Linux and macOS are phases 2 and 3)")
    }
    pub fn probe(_: u32, _: u32, _: u32) -> Result<()> {
        host(0, false)
    }
    pub fn webcam(_: &phonecam_adb::Adb, _: super::StreamArgs) -> Result<()> {
        host(0, false)
    }
}

fn devices(adb: &Adb) -> Result<()> {
    let list = adb.devices()?;
    if list.is_empty() {
        println!("No devices. Plug in your phone with USB debugging enabled.");
    }
    for d in list {
        println!(
            "{:<24} {:<14} {:<4} {}",
            d.serial,
            format!("{:?}", d.state),
            format!("{:?}", d.transport),
            d.model.unwrap_or_default()
        );
    }
    Ok(())
}

fn bridge(adb: Adb, serial: &str, apk: PathBuf, seconds: u64, changes: &[String]) -> Result<()> {
    use phonecam_core::{Controller, CoreConfig, Rotation};
    let mut plan: Vec<(u64, String, String)> = changes
        .iter()
        .map(|c| {
            let (t, kv) = c
                .split_once('=')
                .context("--at looks like 10=camera:front")?;
            let (k, v) = kv
                .split_once(':')
                .context("--at looks like 10=camera:front")?;
            Ok((t.parse()?, k.to_owned(), v.to_owned()))
        })
        .collect::<Result<_>>()?;
    plan.sort();

    let camera = phonecam_vcam::start_virtual_camera().map_err(|e| e.to_string());
    let core = Controller::new(
        CoreConfig {
            adb,
            apk: apk.is_file().then_some(apk),
            settings_file: None,
        },
        camera,
    );
    let t0 = Instant::now();
    core.subscribe(move |s| {
        println!(
            "[{:5.1}s] {}: {}",
            t0.elapsed().as_secs_f32(),
            s.state.label(),
            s.detail
        )
    });
    core.start_background(); // device tracking + camera watchdog, as in the app
    core.connect(serial);
    for (at, key, value) in plan {
        std::thread::sleep(Duration::from_secs(at).saturating_sub(t0.elapsed()));
        let mut s = core.settings();
        match key.as_str() {
            "camera" => s.camera = value.clone(),
            "size" => (s.width, s.height) = parse_size(&value)?,
            "rotation" => {
                s.rotation =
                    serde_json_rotation(&value).context("rotation is auto, 0, 90, 180 or 270")?
            }
            other => bail!("unknown setting {other:?}"),
        }
        println!("[{:5.1}s] set {key} = {value}", t0.elapsed().as_secs_f32());
        core.set_settings(s);
    }
    std::thread::sleep(Duration::from_secs(seconds).saturating_sub(t0.elapsed()));
    core.shutdown();
    return Ok(());

    fn serde_json_rotation(v: &str) -> Option<Rotation> {
        Some(match v {
            "auto" => Rotation::Auto,
            "0" => Rotation::R0,
            "90" => Rotation::R90,
            "180" => Rotation::R180,
            "270" => Rotation::R270,
            _ => return None,
        })
    }
}

/// Android 10 Wi-Fi mode (ADR 0007). Running this command is the explicit user action.
fn wifi(adb: &Adb, device: &Adb, port: u16, off: bool) -> Result<()> {
    if off {
        device.usb()?;
        println!("Phone is back in USB-only mode.");
        return Ok(());
    }
    let ip = device.wifi_ip()?.context(
        "the phone is not on Wi-Fi. Turn on Wi-Fi, join the same network as this PC, and retry",
    )?;
    let addr = format!("{ip}:{port}");
    println!("Phone is on Wi-Fi. Enabling adb over Wi-Fi on port {port}…");
    device.tcpip(port)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        match adb.connect(&addr) {
            Ok(()) => break,
            Err(e) if Instant::now() >= deadline => return Err(e.into()),
            Err(_) => {}
        }
    }
    println!("Connected over Wi-Fi as {addr}. You can unplug the USB cable now.");
    println!("Use it with: phonecam-cli --serial {addr} webcam");
    Ok(())
}

fn pick_device(adb: &Adb, serial: Option<&str>) -> Result<Adb> {
    if let Some(s) = serial {
        return Ok(adb.device(s));
    }
    let ready: Vec<_> = adb
        .devices()?
        .into_iter()
        .filter(|d| d.state == DeviceState::Device)
        .collect();
    match ready.as_slice() {
        [one] => Ok(adb.device(&one.serial)),
        [] => bail!("no authorized device. Plug in the phone and accept the USB debugging prompt"),
        _ => bail!("several devices connected; pick one with --serial"),
    }
}

fn parse_size(s: &str) -> Result<(u32, u32)> {
    let (w, h) = s.split_once('x').context("size must look like 1280x720")?;
    Ok((w.parse()?, h.parse()?))
}

pub struct StreamArgs {
    apk: PathBuf,
    camera: String,
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    seconds: u64,
    switch: bool,
}

#[derive(Default)]
struct Stats {
    packets: u64,
    bytes: u64,
    keyframes: u64,
    configs: u64,
    saw_sps: bool,
    saw_pps: bool,
    first_pts: Option<u64>,
    last_pts: u64,
}

fn stream(adb: &Adb, a: StreamArgs) -> Result<()> {
    let opts = SessionOptions {
        apk: a.apk.is_file().then_some(a.apk.clone()),
        ..Default::default()
    };
    let t0 = Instant::now();
    let mut session = Session::connect(adb, &opts)?;
    println!(
        "Connected to companion v{} in {:.1}s",
        session.app_version,
        t0.elapsed().as_secs_f32()
    );
    for c in &session.cameras {
        println!(
            "  camera {:<3} {:<8} sensor {:>3}°  sizes: {}  fps: {:?}",
            c.id,
            c.facing,
            c.sensor_orientation,
            c.sizes
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            c.fps
        );
    }

    let cam = session
        .find_camera(&a.camera)
        .with_context(|| format!("no camera matching {:?}", a.camera))?
        .clone();
    let other = session
        .cameras
        .iter()
        .find(|c| c.id != cam.id && c.facing != cam.facing)
        .cloned();

    session.send(&Control::StartVideo {
        camera_id: cam.id.clone(),
        width: a.width,
        height: a.height,
        fps: a.fps,
        bitrate: a.bitrate,
    })?;
    // A phone that goes silent for 5 s counts as disconnected.
    session.set_read_timeout(Some(Duration::from_secs(5)))?;

    let start = Instant::now();
    let total = Duration::from_secs(a.seconds);
    let mut stats = Stats::default();
    let mut window = Stats::default();
    let mut last_report = Instant::now();
    let mut first_video_at = None;
    let mut switched = false;

    while start.elapsed() < total {
        match session.recv()? {
            Message::Control(Control::StreamInfo {
                width,
                height,
                rotation,
                facing,
            }) => println!("Stream: {width}x{height} {facing} camera, rotation {rotation}°"),
            Message::Control(Control::Error { code, message }) => {
                bail!("phone error {code}: {message}")
            }
            Message::Control(other) => println!("control: {other:?}"),
            Message::Video(p) => {
                first_video_at.get_or_insert_with(|| t0.elapsed());
                for s in [&mut stats, &mut window] {
                    s.packets += 1;
                    s.bytes += p.data.len() as u64;
                    s.keyframes += p.is_keyframe() as u64;
                    s.configs += p.is_config() as u64;
                    if !p.is_config() {
                        s.first_pts.get_or_insert(p.pts_us);
                        s.last_pts = p.pts_us;
                    }
                }
                if p.is_config() {
                    let types = h264::nal_types(&p.data);
                    stats.saw_sps |= types.contains(&nal::SPS);
                    stats.saw_pps |= types.contains(&nal::PPS);
                }
            }
            Message::Unknown(t) => println!("skipping unknown message type {t:#x}"),
        }

        if last_report.elapsed() >= Duration::from_secs(1) {
            let secs = last_report.elapsed().as_secs_f64();
            println!(
                "  {:>5.1} fps  {:>6.0} kbit/s  keyframes {}",
                (window.packets - window.configs) as f64 / secs,
                window.bytes as f64 * 8.0 / 1000.0 / secs,
                window.keyframes
            );
            window = Stats::default();
            last_report = Instant::now();
        }

        if a.switch && !switched && start.elapsed() >= total / 2 {
            if let Some(o) = &other {
                println!("Switching to camera {} ({})", o.id, o.facing);
                session.send(&Control::SwitchCamera {
                    camera_id: o.id.clone(),
                })?;
            }
            switched = true;
        }
    }

    let frames = stats.packets - stats.configs;
    let media_secs = (stats.last_pts.saturating_sub(stats.first_pts.unwrap_or(0))) as f64 / 1e6;
    println!("\nSummary");
    println!(
        "  first frame after : {:.2}s from connect start",
        first_video_at.unwrap_or_default().as_secs_f32()
    );
    println!(
        "  frames            : {frames} ({:.1} fps by timestamps)",
        frames as f64 / media_secs.max(0.001)
    );
    println!(
        "  data              : {:.1} MB ({:.0} kbit/s)",
        stats.bytes as f64 / 1e6,
        stats.bytes as f64 * 8.0 / 1000.0 / start.elapsed().as_secs_f64()
    );
    println!("  keyframes         : {}", stats.keyframes);
    println!(
        "  valid H.264       : SPS {}  PPS {}",
        yes(stats.saw_sps),
        yes(stats.saw_pps)
    );
    println!("  written to disk   : nothing (stream checked in memory)");
    if frames == 0 || !stats.saw_sps {
        bail!("no valid video received");
    }
    Ok(())
}

fn yes(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "NO"
    }
}
