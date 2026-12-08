//! `phonecam-cli`: developer tool for Phase 0.
//!
//! - `phonecam-cli devices` lists phones adb can see.
//! - `phonecam-cli stream` connects to the companion app, streams for a few seconds, and prints
//!   statistics. Everything stays **in memory**: no video is written to disk.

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

struct StreamArgs {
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
