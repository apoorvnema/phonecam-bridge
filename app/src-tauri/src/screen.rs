//! "Show screen": the phone's screen in a scrcpy window (ADR 0010), with an optional toolbar of
//! phone buttons docked to its right edge, like an emulator's side bar. The toolbar also takes
//! screenshots (`adb exec-out screencap`) and records the screen (ADR 0012).
//!
//! Recording uses the screen view's own scrcpy: it is restarted in place with `--record`, and
//! restarted without it to stop. A second scrcpy would need a second hardware video encoder,
//! which phones often refuse at full size (scrcpy then retries smaller and the file won't play).
//! scrcpy finishes the `.mp4` only when it quits normally: its window is closed (what we do), or
//! Ctrl+C (the fallback). Killed, it leaves a file without its index that won't play.
//!
//! Every change to a view (record, stop, close) runs on that view's own thread, the one that docks
//! the toolbar, because the toolbar must let go of the scrcpy window before it closes: Windows
//! destroys owned windows with their owner.
//!
//! scrcpy is bundled (third_party/scrcpy) and pointed at our pinned adb through the `ADB`
//! environment variable, so two adb versions never fight over the adb server.

use crate::captures::{self, Kind};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const TOOLBAR_WIDTH: f64 = 40.0;
const TOOLBAR_HEIGHT: f64 = 524.0;
/// How long a stopped screen recording may take to finish its file before it is killed.
const RECORD_STOP_WAIT: Duration = Duration::from_secs(10);
/// How long scrcpy may take to close after its window is asked to, before Ctrl+C is tried.
const CLOSE_WAIT: Duration = Duration::from_secs(3);
/// How long a caller waits for a view's thread to carry out a request.
const REQUEST_WAIT: Duration = Duration::from_secs(30);
/// The argument that makes the app exe the Ctrl+C helper (see [`send_ctrl_c`]).
pub const CTRL_C_ARG: &str = "--send-ctrl-c";

/// Sent to the toolbar as the `screen-recording` event.
#[derive(Debug, Clone, Serialize)]
struct ScreenRecording {
    serial: String,
    recording: bool,
}

/// Where the scrcpy window's picture sits on screen (client area, physical pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placement {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

enum Request {
    StartRecording(PathBuf),
    StopRecording,
    SetOptions(ViewOptions),
    Close,
}

/// How a screen view runs; chosen in the window, switched from the phone-buttons bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ViewOptions {
    /// The phone's own screen stays dark while it is shown on the PC (scrcpy turns it back on
    /// when the view closes).
    pub screen_off: bool,
    /// The view stays above other windows.
    pub on_top: bool,
}

/// Sent to the toolbar as the `screen-options` event.
#[derive(Debug, Clone, Serialize)]
struct ScreenOptions {
    serial: String,
    options: ViewOptions,
}

type Reply = mpsc::SyncSender<Result<(), String>>;

/// One phone's open screen view.
struct View {
    child: Child,
    title: String,
    /// The file being recorded into.
    recording: Option<PathBuf>,
    options: ViewOptions,
    requests: Sender<(Request, Reply)>,
}

#[derive(Clone)]
pub struct Screens {
    scrcpy: Option<PathBuf>,
    adb: PathBuf,
    running: Arc<Mutex<HashMap<String, View>>>,
}

impl Screens {
    pub fn new(scrcpy: Option<PathBuf>, adb: PathBuf) -> Self {
        Self {
            scrcpy,
            adb,
            running: Arc::default(),
        }
    }

    pub fn available(&self) -> bool {
        self.scrcpy.is_some()
    }

    fn exe(&self) -> Result<&Path, String> {
        self.scrcpy
            .as_deref()
            .ok_or_else(|| "Screen view isn't included in this build.".to_owned())
    }

    /// Opens the phone's screen. If it's already open, does nothing.
    pub fn show(
        &self,
        app: &AppHandle,
        serial: &str,
        name: &str,
        toolbar: bool,
        options: ViewOptions,
    ) -> Result<(), String> {
        let exe = self.exe()?;
        {
            let mut running = self.running.lock().unwrap();
            if let Some(v) = running.get_mut(serial) {
                if matches!(v.child.try_wait(), Ok(None)) {
                    return Ok(());
                }
                running.remove(serial);
            }
        }

        let title = format!("{name} - PhoneCam Bridge");
        let args = view_args(serial, &title, None, None, options);
        let child = self.spawn(exe, &args, "screen view")?;
        let (requests, inbox) = mpsc::channel();
        self.running.lock().unwrap().insert(
            serial.to_owned(),
            View {
                child,
                title,
                recording: None,
                options,
                requests,
            },
        );

        let toolbar_window = if toolbar {
            open_toolbar(app, serial)
                .inspect_err(|e| tracing::warn!(error = %e, "could not open the phone toolbar"))
                .ok()
        } else {
            None
        };
        let this = self.clone();
        let serial = serial.to_owned();
        let app = app.clone();
        std::thread::spawn(move || this.follow(&app, &serial, &inbox, toolbar_window));
        Ok(())
    }

    /// Starts scrcpy and waits briefly: it fails fast (no device, unsupported phone), and its
    /// last error line explains why.
    fn spawn(&self, exe: &Path, args: &[String], what: &str) -> Result<Child, String> {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .env("ADB", &self.adb)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Couldn't start the {what}: {e}"))?;

        // Keep the last lines of scrcpy's output to explain an early failure.
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        if let Some(err) = child.stderr.take() {
            let log = Arc::clone(&log);
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let mut l = log.lock().unwrap();
                    l.push(line);
                    if l.len() > 20 {
                        l.remove(0);
                    }
                }
            });
        }

        for _ in 0..15 {
            std::thread::sleep(Duration::from_millis(100));
            if let Ok(Some(status)) = child.try_wait() {
                let lines = log.lock().unwrap().join("\n");
                let why = lines
                    .lines()
                    .rev()
                    .find(|l| l.contains("ERROR"))
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                return Err(format!(
                    "The {what} stopped ({status}). {why}",
                    why = if why.is_empty() { lines } else { why }
                ));
            }
        }
        Ok(child)
    }

    /// Saves the phone's screen as a PNG (`adb exec-out screencap -p`).
    pub fn screenshot(&self, serial: &str, file: &Path) -> Result<(), String> {
        let mut cmd = Command::new(&self.adb);
        cmd.args(["-s", serial, "exec-out", "screencap", "-p"])
            .stdin(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd
            .output()
            .map_err(|e| format!("Couldn't take the screenshot: {e}"))?;
        if !out.status.success() || !out.stdout.starts_with(b"\x89PNG") {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            return Err(format!("The phone didn't send a screenshot. {why}"));
        }
        std::fs::write(file, &out.stdout).map_err(|e| format!("Couldn't save the screenshot: {e}"))
    }

    pub fn any_recording(&self) -> bool {
        let running = self.running.lock().unwrap();
        running.values().any(|v| v.recording.is_some())
    }

    pub fn is_recording(&self, serial: &str) -> bool {
        let running = self.running.lock().unwrap();
        running.get(serial).is_some_and(|v| v.recording.is_some())
    }

    /// Records the phone's screen (and its sound on Android 11+) into `file`. The screen view
    /// reopens in the same place, recording.
    pub fn start_recording(&self, serial: &str, file: &Path) -> Result<(), String> {
        self.request(serial, Request::StartRecording(file.to_path_buf()))
    }

    /// Stops the screen recording; returns once the file is finished and the view is back.
    pub fn stop_recording(&self, serial: &str) -> Result<(), String> {
        self.request(serial, Request::StopRecording)
    }

    /// The options of the phone's open screen view.
    pub fn options(&self, serial: &str) -> Option<ViewOptions> {
        self.running.lock().unwrap().get(serial).map(|v| v.options)
    }

    /// Changes how the open screen view runs (the `screen-options` event follows). Keeping it on
    /// top switches at once; turning the phone's screen off or on reopens the view in place.
    pub fn set_options(&self, serial: &str, options: ViewOptions) -> Result<(), String> {
        self.request(serial, Request::SetOptions(options))
    }

    /// Closes the screen view of one phone, finishing its recording first.
    pub fn hide(&self, serial: &str) {
        let _ = self.request(serial, Request::Close);
    }

    pub fn close_all(&self) {
        let serials: Vec<String> = self.running.lock().unwrap().keys().cloned().collect();
        for serial in serials {
            self.hide(&serial);
        }
    }

    /// Hands `request` to the view's thread and waits for it to be done.
    fn request(&self, serial: &str, request: Request) -> Result<(), String> {
        let requests = {
            let running = self.running.lock().unwrap();
            let v = running
                .get(serial)
                .ok_or("The screen view isn't open. Click Show screen first.")?;
            v.requests.clone()
        };
        let (reply, done) = mpsc::sync_channel(1);
        requests
            .send((request, reply))
            .map_err(|_| "The screen view just closed.".to_owned())?;
        done.recv_timeout(REQUEST_WAIT)
            .unwrap_or_else(|_| Err("The screen view didn't respond.".into()))
    }

    /// A phone button pressed on the toolbar.
    pub fn press(&self, serial: &str, key: &str) -> Result<(), String> {
        let command = match key {
            "back" => "input keyevent 4",
            "home" => "input keyevent 3",
            "recents" => "input keyevent 187",
            "power" => "input keyevent 26",
            "volume_up" => "input keyevent 24",
            "volume_down" => "input keyevent 25",
            "notifications" => "cmd statusbar expand-notifications",
            _ => return Err(format!("unknown button {key}")),
        };
        phonecam_adb::Adb::with_path(&self.adb)
            .device(serial)
            .shell(command)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The view's thread: keeps the toolbar docked to the scrcpy window, carries out requests,
    /// and closes the toolbar when scrcpy exits (window closed, phone gone).
    fn follow(
        &self,
        app: &AppHandle,
        serial: &str,
        inbox: &Receiver<(Request, Reply)>,
        toolbar: Option<tauri::WebviewWindow>,
    ) {
        #[cfg(windows)]
        let mut dock = Dock::default();
        let ended = loop {
            if let Ok((request, reply)) = inbox.try_recv() {
                #[cfg(windows)]
                if let Some(t) = &toolbar {
                    dock.release(t); // before scrcpy's window goes away
                }
                let close = matches!(request, Request::Close);
                let _ = reply.send(self.handle(app, serial, request));
                if close {
                    break None;
                }
            }
            let pid = {
                let mut running = self.running.lock().unwrap();
                let Some(v) = running.get_mut(serial) else {
                    break None;
                };
                if !matches!(v.child.try_wait(), Ok(None)) {
                    // Window closed or phone gone: scrcpy finished its recording itself.
                    break running.remove(serial).and_then(|v| v.recording);
                }
                (v.child.id(), v.options.on_top)
            };
            #[cfg(windows)]
            if let Some(t) = &toolbar {
                dock.update(pid.0, pid.1, t);
            }
            #[cfg(not(windows))]
            let _ = pid;
            std::thread::sleep(Duration::from_millis(80));
        };
        if let Some(t) = toolbar {
            let _ = t.destroy();
        }
        if let Some(file) = ended {
            recording_ended(app, serial, &file);
        }
    }

    fn handle(&self, app: &AppHandle, serial: &str, request: Request) -> Result<(), String> {
        let (pid, title, recording, options) = {
            let running = self.running.lock().unwrap();
            let v = running.get(serial).ok_or("The screen view closed.")?;
            (
                v.child.id(),
                v.title.clone(),
                v.recording.clone(),
                v.options,
            )
        };
        match request {
            Request::SetOptions(new) if new == options => Ok(()),
            Request::SetOptions(new) => {
                if new.screen_off != options.screen_off && recording.is_some() {
                    return Err(
                        "Stop the screen recording first: turning the phone's screen off or on reopens the view."
                            .into(),
                    );
                }
                let at = placement_of(pid);
                if let Some(v) = self.running.lock().unwrap().get_mut(serial) {
                    v.options = new;
                }
                let done = if new.screen_off != options.screen_off {
                    self.end_view(serial, false);
                    self.reopen(serial, &title, None, at)
                } else {
                    set_topmost(pid, new.on_top);
                    Ok(())
                };
                if done.is_err() {
                    if let Some(v) = self.running.lock().unwrap().get_mut(serial) {
                        v.options = options;
                    }
                }
                let now = self.options(serial).unwrap_or(options);
                let _ = app.emit(
                    "screen-options",
                    ScreenOptions {
                        serial: serial.to_owned(),
                        options: now,
                    },
                );
                done
            }
            Request::StartRecording(_) if recording.is_some() => Ok(()),
            Request::StartRecording(file) => {
                let at = placement_of(pid);
                self.end_view(serial, false); // nothing recorded yet: just close it
                match self.reopen(serial, &title, Some(&file), at) {
                    Ok(()) => {
                        tracing::info!(file = %file.display(), "screen recording started");
                        notify_recording(app, serial, true);
                        Ok(())
                    }
                    Err(e) => {
                        // Put the plain view back so the user keeps their screen.
                        let _ = self.reopen(serial, &title, None, at);
                        Err(e)
                    }
                }
            }
            Request::StopRecording => {
                let Some(file) = recording else {
                    return Ok(());
                };
                let at = placement_of(pid);
                let clean = self.end_view(serial, true);
                if let Some(v) = self.running.lock().unwrap().get_mut(serial) {
                    v.recording = None;
                }
                recording_ended(app, serial, &file);
                let back = self.reopen(serial, &title, None, at);
                if !clean {
                    return Err("The screen recording didn't stop cleanly; it may not play.".into());
                }
                back
            }
            Request::Close => {
                let clean = self.end_view(serial, recording.is_some());
                self.running.lock().unwrap().remove(serial);
                if let Some(file) = recording {
                    recording_ended(app, serial, &file);
                }
                if clean {
                    Ok(())
                } else {
                    Err("The screen recording didn't stop cleanly; it may not play.".into())
                }
            }
        }
    }

    /// Ends the view's scrcpy: when it records, by closing its window (scrcpy then finishes the
    /// file), then with Ctrl+C, then by force; otherwise at once. True if it ended cleanly.
    fn end_view(&self, serial: &str, gracefully: bool) -> bool {
        let pid = {
            let mut running = self.running.lock().unwrap();
            let Some(v) = running.get_mut(serial) else {
                return true;
            };
            if !matches!(v.child.try_wait(), Ok(None)) {
                return true; // already gone; scrcpy finished its file itself
            }
            if !gracefully {
                let _ = v.child.kill();
                let _ = v.child.wait();
                return true;
            }
            v.child.id()
        };
        // Closing the window is what the user's own click does, and works however the app was
        // started. Ctrl+C can be switched off for scrcpy by whatever started this app.
        let closing = close_window(pid);
        if !closing {
            ask_ctrl_c(pid);
        }
        let start = Instant::now();
        let mut ctrl_c_sent = !closing;
        loop {
            {
                let mut running = self.running.lock().unwrap();
                let Some(v) = running.get_mut(serial) else {
                    return true;
                };
                if matches!(v.child.try_wait(), Ok(Some(_))) {
                    return true;
                }
                if !ctrl_c_sent && start.elapsed() >= CLOSE_WAIT {
                    ctrl_c_sent = true;
                    ask_ctrl_c(pid);
                }
                if start.elapsed() >= RECORD_STOP_WAIT {
                    tracing::warn!("scrcpy didn't stop; killing it");
                    let _ = v.child.kill();
                    let _ = v.child.wait();
                    return false;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Starts the view's scrcpy again (recording into `file`, if given) at `at`.
    fn reopen(
        &self,
        serial: &str,
        title: &str,
        file: Option<&Path>,
        at: Option<Placement>,
    ) -> Result<(), String> {
        let what = if file.is_some() {
            "screen recording"
        } else {
            "screen view"
        };
        let options = self.options(serial).unwrap_or_default();
        let args = view_args(serial, title, file, at, options);
        let child = self.spawn(self.exe()?, &args, what)?;
        let mut running = self.running.lock().unwrap();
        let v = running.get_mut(serial).ok_or("The screen view closed.")?;
        v.child = child;
        v.recording = file.map(Path::to_path_buf);
        Ok(())
    }
}

/// scrcpy's arguments for a screen view, recording into `record` if given, placed at `at`.
fn view_args(
    serial: &str,
    title: &str,
    record: Option<&Path>,
    at: Option<Placement>,
    options: ViewOptions,
) -> Vec<String> {
    let mut args: Vec<String> = ["-s", serial, "--window-title", title]
        .map(String::from)
        .to_vec();
    if options.screen_off {
        // Kept awake too, or the phone may lock itself while its screen is dark.
        args.push("--turn-screen-off".into());
        args.push("--stay-awake".into());
    }
    if options.on_top {
        args.push("--always-on-top".into());
    }
    match record {
        // Record the phone's sound (Android 11+) without playing it on the PC.
        Some(file) => {
            args.push("--no-audio-playback".into());
            args.push(format!("--record={}", file.display()));
        }
        None => args.push("--no-audio".into()),
    }
    if let Some(p) = at {
        args.push(format!("--window-x={}", p.x));
        args.push(format!("--window-y={}", p.y));
        args.push(format!("--window-width={}", p.width));
        args.push(format!("--window-height={}", p.height));
    }
    args
}

fn recording_ended(app: &AppHandle, serial: &str, file: &Path) {
    notify_recording(app, serial, false);
    if file.is_file() {
        captures::saved(app, file, Kind::ScreenVideo);
    }
}

fn notify_recording(app: &AppHandle, serial: &str, recording: bool) {
    let _ = app.emit(
        "screen-recording",
        ScreenRecording {
            serial: serial.to_owned(),
            recording,
        },
    );
    crate::refresh_tray_icon(app);
}

fn ask_ctrl_c(pid: u32) {
    if let Err(e) = send_ctrl_c(pid) {
        tracing::warn!(error = %e, "could not send Ctrl+C to scrcpy");
    }
}

/// Asks scrcpy's window (process `pid`) to close, as its own close button does. False if it has
/// no window to ask.
#[cfg(windows)]
fn close_window(pid: u32) -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let Some(h) = main_window_of(pid) else {
        return false;
    };
    unsafe { PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
}

#[cfg(not(windows))]
fn close_window(_pid: u32) -> bool {
    false
}

/// Sends Ctrl+C to the console program `pid`. A process can only do that from that program's
/// console, so a copy of this exe (`--send-ctrl-c <pid>`) attaches to it and sends it; this
/// process keeps its own console (in development builds) untouched.
#[cfg(windows)]
fn send_ctrl_c(pid: u32) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = Command::new(exe)
        .args([CTRL_C_ARG, &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("helper failed ({status})"))
    }
}

#[cfg(not(windows))]
fn send_ctrl_c(pid: u32) -> Result<(), String> {
    Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .status()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The `--send-ctrl-c <pid>` helper: joins `pid`'s console and sends Ctrl+C to it. Returns the
/// exit code.
#[cfg(windows)]
pub fn ctrl_c_helper(pid: Option<&str>) -> i32 {
    use windows::Win32::System::Console::{
        AttachConsole, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler, CTRL_C_EVENT,
    };
    let Some(pid) = pid.and_then(|p| p.parse::<u32>().ok()) else {
        return 2;
    };
    unsafe {
        let _ = FreeConsole();
        if AttachConsole(pid).is_err() {
            return 1;
        }
        // Ctrl+C reaches every process on that console, this one too: ignore it here.
        let _ = SetConsoleCtrlHandler(None, true);
        let sent = GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0).is_ok();
        let _ = FreeConsole();
        if sent {
            0
        } else {
            1
        }
    }
}

fn toolbar_label(serial: &str) -> String {
    let safe: String = serial
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("toolbar-{safe}")
}

fn open_toolbar(app: &AppHandle, serial: &str) -> tauri::Result<tauri::WebviewWindow> {
    let label = toolbar_label(serial);
    if let Some(w) = app.get_webview_window(&label) {
        return Ok(w);
    }
    let url = format!("index.html?toolbar={serial}");
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
        .title("Phone buttons")
        .inner_size(TOOLBAR_WIDTH, TOOLBAR_HEIGHT)
        .resizable(false)
        .decorations(false)
        .shadow(false)
        .skip_taskbar(true)
        .visible(false) // shown once it's docked
        .focused(false)
        .build()
}

/// Docks the toolbar to the right edge of the scrcpy window and makes scrcpy its owner, so it
/// stays just above scrcpy, and hides and minimizes with it. The window is found by scrcpy's
/// process id (looking it up by title proved unreliable).
#[cfg(windows)]
#[derive(Default)]
struct Dock {
    scrcpy: Option<isize>,
    owned: bool,
    last: Option<(i32, i32, bool)>,
    /// Whether the toolbar was last made topmost, matching the view.
    on_top: Option<bool>,
}

#[cfg(windows)]
impl Dock {
    /// Lets go of the scrcpy window (it is about to close) so the toolbar survives; the next
    /// `update` finds the new window.
    fn release(&mut self, toolbar: &tauri::WebviewWindow) {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_HWNDPARENT};
        if self.owned {
            if let Ok(t) = toolbar.hwnd() {
                unsafe {
                    SetWindowLongPtrW(HWND(t.0), GWLP_HWNDPARENT, 0);
                }
            }
        }
        *self = Self::default();
    }

    fn update(&mut self, pid: u32, on_top: bool, toolbar: &tauri::WebviewWindow) {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, IsIconic, IsWindow, IsWindowVisible, SetWindowLongPtrW, GWLP_HWNDPARENT,
        };

        let alive = self
            .scrcpy
            .is_some_and(|h| unsafe { IsWindow(Some(HWND(h as *mut _))).as_bool() });
        if !alive {
            self.scrcpy = main_window_of(pid);
            self.owned = false;
        }
        let Some(h) = self.scrcpy else {
            return; // not created yet
        };
        let scrcpy = HWND(h as *mut _);
        if !self.owned {
            if let Ok(t) = toolbar.hwnd() {
                unsafe {
                    SetWindowLongPtrW(HWND(t.0), GWLP_HWNDPARENT, h);
                }
                self.owned = true;
                self.on_top = None;
            }
        }
        // The toolbar follows the view above other windows, or not.
        if self.owned && self.on_top != Some(on_top) {
            if let Ok(t) = toolbar.hwnd() {
                set_window_topmost(HWND(t.0), on_top);
                self.on_top = Some(on_top);
            }
        }
        let mut r = RECT::default();
        let visible = unsafe {
            IsWindowVisible(scrcpy).as_bool()
                && !IsIconic(scrcpy).as_bool()
                && GetWindowRect(scrcpy, &mut r).is_ok()
        };
        let now = (r.right, r.top, visible);
        if self.last == Some(now) {
            return;
        }
        self.last = Some(now);
        if visible {
            if !toolbar.is_visible().unwrap_or(false) {
                let _ = toolbar.show();
            }
            if let Ok(t) = toolbar.hwnd() {
                place_as_popup(HWND(t.0), r.right + 2, r.top + 40);
            }
        } else {
            let _ = toolbar.hide();
        }
    }
}

/// Moves the toolbar and sizes it exactly (logical size × the window's DPI scale). Tauri gives even borderless windows a caption style
/// (measured: 0x14CB0000), and Windows won't let a captioned window be narrower than ~136 px,
/// so the caption/frame bits are dropped first (Tauri may add them back when showing).
#[cfg(windows)]
fn place_as_popup(h: windows::Win32::Foundation::HWND, x: i32, y: i32) {
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOZORDER, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
        WS_SYSMENU, WS_THICKFRAME,
    };
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE);
        let frame =
            (WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX).0 as isize;
        if style & frame != 0 {
            SetWindowLongPtrW(h, GWL_STYLE, (style & !frame) | WS_POPUP.0 as isize);
        }
        // Tauri's scale factor proved unreliable here (1.0 on a 125% screen); ask Windows.
        let scale = match GetDpiForWindow(h) {
            0 => 1.0,
            dpi => f64::from(dpi) / 96.0,
        };
        let _ = SetWindowPos(
            h,
            None,
            x,
            y,
            (TOOLBAR_WIDTH * scale).round() as i32,
            (TOOLBAR_HEIGHT * scale).round() as i32,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Where the picture of scrcpy's window (process `pid`) is, to reopen it in the same place.
#[cfg(windows)]
fn placement_of(pid: u32) -> Option<Placement> {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic};
    let h = HWND(main_window_of(pid)? as *mut _);
    let mut r = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        if IsIconic(h).as_bool() || GetClientRect(h, &mut r).is_err() {
            return None;
        }
        if !ClientToScreen(h, &mut origin).as_bool() {
            return None;
        }
    }
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    (width > 0 && height > 0).then_some(Placement {
        x: origin.x,
        y: origin.y,
        width: width as u32,
        height: height as u32,
    })
}

#[cfg(not(windows))]
fn placement_of(_pid: u32) -> Option<Placement> {
    None
}

/// Keeps scrcpy's window above other windows, or lets it go back among them.
#[cfg(windows)]
fn set_topmost(pid: u32, on: bool) {
    if let Some(h) = main_window_of(pid) {
        set_window_topmost(windows::Win32::Foundation::HWND(h as *mut _), on);
    }
}

#[cfg(windows)]
fn set_window_topmost(h: windows::Win32::Foundation::HWND, on: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(
            h,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
fn set_topmost(_pid: u32, _on: bool) {}

/// The visible, titled top-level window that belongs to process `pid`.
#[cfg(windows)]
fn main_window_of(pid: u32) -> Option<isize> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
        GW_OWNER,
    };

    struct Search {
        pid: u32,
        found: Option<isize>,
    }
    unsafe extern "system" fn visit(h: HWND, lparam: LPARAM) -> BOOL {
        let search = &mut *(lparam.0 as *mut Search);
        let mut owner_pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut owner_pid));
        let top_level = GetWindow(h, GW_OWNER).is_err();
        if owner_pid == search.pid
            && top_level
            && IsWindowVisible(h).as_bool()
            && GetWindowTextLengthW(h) > 0
        {
            search.found = Some(h.0 as isize);
            return BOOL(0); // stop
        }
        BOOL(1)
    }

    let mut search = Search { pid, found: None };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_args_record_in_place() {
        let plain = view_args(
            "abc",
            "Phone - PhoneCam Bridge",
            None,
            None,
            ViewOptions::default(),
        );
        assert_eq!(
            plain,
            [
                "-s",
                "abc",
                "--window-title",
                "Phone - PhoneCam Bridge",
                "--no-audio"
            ]
        );
        let at = Placement {
            x: -10,
            y: 20,
            width: 300,
            height: 600,
        };
        let rec = view_args(
            "abc",
            "t",
            Some(Path::new("C:/v/a b.mp4")),
            Some(at),
            ViewOptions::default(),
        );
        assert!(rec.contains(&"--record=C:/v/a b.mp4".to_owned()));
        assert!(rec.contains(&"--no-audio-playback".to_owned()));
        assert!(!rec.contains(&"--no-audio".to_owned()));
        assert!(rec.ends_with(&[
            "--window-x=-10".to_owned(),
            "--window-y=20".to_owned(),
            "--window-width=300".to_owned(),
            "--window-height=600".to_owned(),
        ]));
    }

    #[test]
    fn view_args_options() {
        let both = ViewOptions {
            screen_off: true,
            on_top: true,
        };
        let args = view_args("abc", "t", None, None, both);
        for flag in ["--turn-screen-off", "--stay-awake", "--always-on-top"] {
            assert!(args.contains(&flag.to_owned()), "{flag}");
        }
        let plain = view_args("abc", "t", None, None, ViewOptions::default());
        assert!(!plain
            .iter()
            .any(|a| a == "--turn-screen-off" || a == "--always-on-top"));
    }

    #[test]
    fn toolbar_labels_are_valid_window_labels() {
        assert_eq!(
            toolbar_label("192.168.1.5:5555"),
            "toolbar-192_168_1_5_5555"
        );
        assert_eq!(
            toolbar_label("adb-X._adb-tls-connect._tcp"),
            "toolbar-adb_X__adb_tls_connect__tcp"
        );
    }
}
