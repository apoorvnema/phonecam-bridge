//! Single-file portable build (`--features portable`, Windows): adb, scrcpy, the companion APK
//! and the camera DLL are embedded in the exe. On start they're unpacked to
//! `%LOCALAPPDATA%\PhoneCamBridge\portable\<version>\` (same layout as the installer's resources),
//! and the camera is registered once with a UAC prompt. `--unregister-camera` removes it.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Must match `kClsidString` in `native/windows-vcam/src/Common.h`.
const CLSID: &str = "{8F340886-CEA5-4009-8F4C-B8C657BC1726}";
const DLL_NAME: &str = "phonecam_bridge_vcam.dll";

macro_rules! embed {
    ($rel:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../", $rel)).as_slice()
    };
}

/// (path inside the resource folder, contents)
const FILES: &[(&str, &[u8])] = &[
    ("adb/adb.exe", embed!("third_party/adb/adb.exe")),
    ("adb/AdbWinApi.dll", embed!("third_party/adb/AdbWinApi.dll")),
    (
        "adb/AdbWinUsbApi.dll",
        embed!("third_party/adb/AdbWinUsbApi.dll"),
    ),
    ("adb/NOTICE.txt", embed!("third_party/adb/NOTICE.txt")),
    (
        "companion/phonecam-companion.apk",
        embed!("android/app/build/outputs/apk/debug/app-debug.apk"),
    ),
    (
        "vcam/phonecam_bridge_vcam.dll",
        embed!("native/windows-vcam/build/Release/phonecam_bridge_vcam.dll"),
    ),
    // scrcpy for "Show screen". These names belong to the version pinned in
    // scripts/fetch-third-party.ps1: update both together.
    ("scrcpy/scrcpy.exe", embed!("third_party/scrcpy/scrcpy.exe")),
    (
        "scrcpy/scrcpy-server",
        embed!("third_party/scrcpy/scrcpy-server"),
    ),
    ("scrcpy/SDL3.dll", embed!("third_party/scrcpy/SDL3.dll")),
    (
        "scrcpy/avcodec-63.dll",
        embed!("third_party/scrcpy/avcodec-63.dll"),
    ),
    (
        "scrcpy/avformat-63.dll",
        embed!("third_party/scrcpy/avformat-63.dll"),
    ),
    (
        "scrcpy/avutil-61.dll",
        embed!("third_party/scrcpy/avutil-61.dll"),
    ),
    (
        "scrcpy/swresample-7.dll",
        embed!("third_party/scrcpy/swresample-7.dll"),
    ),
    (
        "scrcpy/libusb-1.0.dll",
        embed!("third_party/scrcpy/libusb-1.0.dll"),
    ),
    ("scrcpy/scrcpy.png", embed!("third_party/scrcpy/scrcpy.png")),
    (
        "scrcpy/disconnected.png",
        embed!("third_party/scrcpy/disconnected.png"),
    ),
    (
        "scrcpy/LICENSE.txt",
        embed!("third_party/scrcpy/LICENSE.txt"),
    ),
];

/// Handles `--register-camera` / `--unregister-camera` (and the elevated `--camera-admin`).
/// Returns the exit code if the process should exit instead of starting the app.
pub fn handle_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--register-camera") => Some(if elevate("register") { 0 } else { 1 }),
        Some("--unregister-camera") => Some(if elevate("unregister") { 0 } else { 1 }),
        Some("--camera-admin") => Some(camera_admin(args.get(1).map(String::as_str))),
        _ => None,
    }
}

/// Unpacks the embedded files (skipping ones already there) and returns the folder.
pub fn unpack() -> std::io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| std::io::Error::other("LOCALAPPDATA is not set"))?;
    let dir = base
        .join("PhoneCamBridge")
        .join("portable")
        .join(env!("CARGO_PKG_VERSION"));
    for (rel, bytes) in FILES {
        let path = dir.join(rel);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64) {
            continue;
        }
        std::fs::create_dir_all(path.parent().expect("has parent"))?;
        let tmp = path.with_extension("part");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(dir)
}

/// Registers the camera (UAC prompt) unless Windows already has it.
pub fn ensure_camera_registered() {
    if camera_registered() {
        return;
    }
    tracing::info!("camera not registered; asking for admin to register it");
    if !elevate("register") {
        tracing::error!("camera registration was cancelled or failed");
    }
}

/// Whether the camera's COM class is registered and its DLL exists.
fn camera_registered() -> bool {
    let key = format!(r"HKLM\SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
    let Ok(out) = Command::new("reg")
        .args(["query", &key, "/ve"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    out.status.success()
        && text
            .lines()
            .filter_map(|l| l.split_once("REG_SZ").map(|(_, p)| p.trim()))
            .any(|p| Path::new(p).is_file())
}

/// Runs this exe elevated with `--camera-admin <action>` and waits. False if cancelled/failed.
fn elevate(action: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = exe.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$p = Start-Process -FilePath '{exe}' -ArgumentList '--camera-admin','{action}' \
         -Verb RunAs -Wait -PassThru; exit $p.ExitCode"
    );
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

/// Elevated part: install the DLL in Program Files (readable by Frame Server) and regsvr32 it.
fn camera_admin(action: Option<&str>) -> i32 {
    let Some(program_files) = std::env::var_os("ProgramFiles").map(PathBuf::from) else {
        return 2;
    };
    let dir = program_files.join("PhoneCam Bridge").join("camera");
    let target = dir.join(DLL_NAME);
    // Frame Server keeps the DLL loaded; Windows restarts it when an app opens a camera.
    for svc in ["FrameServerMonitor", "FrameServer"] {
        let _ = Command::new("sc.exe")
            .args(["stop", svc])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let regsvr = |args: &[&std::ffi::OsStr]| {
        Command::new("regsvr32.exe")
            .args(args)
            .status()
            .map_or(1, |s| s.code().unwrap_or(1))
    };
    match action {
        Some("register") => {
            let dll = FILES
                .iter()
                .find(|(rel, _)| rel.ends_with(DLL_NAME))
                .map(|(_, b)| *b)
                .expect("embedded DLL");
            if std::fs::create_dir_all(&dir).is_err() || std::fs::write(&target, dll).is_err() {
                return 3;
            }
            regsvr(&["/s".as_ref(), target.as_os_str()])
        }
        Some("unregister") => {
            if target.is_file() {
                let _ = regsvr(&["/s".as_ref(), "/u".as_ref(), target.as_os_str()]);
            }
            let _ = std::fs::remove_dir_all(&dir);
            0
        }
        _ => 2,
    }
}
