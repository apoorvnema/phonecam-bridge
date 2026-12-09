//! "Show screen": the phone's screen in a scrcpy window (ADR 0010), with an optional toolbar of
//! phone buttons docked to its right edge, like an emulator's side bar.
//!
//! scrcpy is bundled (third_party/scrcpy) and pointed at our pinned adb through the `ADB`
//! environment variable, so two adb versions never fight over the adb server.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const TOOLBAR_WIDTH: f64 = 40.0;
const TOOLBAR_HEIGHT: f64 = 300.0;

#[derive(Clone)]
pub struct Screens {
    scrcpy: Option<PathBuf>,
    adb: PathBuf,
    running: Arc<Mutex<HashMap<String, Child>>>,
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

    /// Opens the phone's screen. If it's already open, does nothing.
    pub fn show(
        &self,
        app: &AppHandle,
        serial: &str,
        name: &str,
        toolbar: bool,
    ) -> Result<(), String> {
        let exe = self
            .scrcpy
            .as_ref()
            .ok_or("Screen view isn't included in this build.")?;
        {
            let mut running = self.running.lock().unwrap();
            if let Some(child) = running.get_mut(serial) {
                if matches!(child.try_wait(), Ok(None)) {
                    return Ok(());
                }
                running.remove(serial);
            }
        }

        let title = format!("{name} - PhoneCam Bridge");
        let mut cmd = Command::new(exe);
        cmd.args(["-s", serial, "--window-title", &title, "--no-audio"])
            .env("ADB", &self.adb)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Couldn't start the screen view: {e}"))?;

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

        // scrcpy fails fast (no device, unsupported phone); give it a moment to say so.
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
                    "The screen view stopped ({status}). {why}",
                    why = if why.is_empty() { lines } else { why }
                ));
            }
        }
        self.running
            .lock()
            .unwrap()
            .insert(serial.to_owned(), child);

        let toolbar_window = if toolbar {
            open_toolbar(app, serial)
                .inspect_err(|e| tracing::warn!(error = %e, "could not open the phone toolbar"))
                .ok()
        } else {
            None
        };
        let this = self.clone();
        let serial = serial.to_owned();
        let pid = {
            let running = self.running.lock().unwrap();
            running.get(&serial.to_owned()).map(Child::id).unwrap_or(0)
        };
        std::thread::spawn(move || this.follow(&serial, pid, toolbar_window));
        Ok(())
    }

    /// Closes the screen view of one phone.
    pub fn hide(&self, serial: &str) {
        if let Some(mut c) = self.running.lock().unwrap().remove(serial) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    pub fn close_all(&self) {
        for (_, mut c) in self.running.lock().unwrap().drain() {
            let _ = c.kill();
            let _ = c.wait();
        }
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

    /// Keeps the toolbar docked to the scrcpy window until scrcpy exits, then closes it.
    fn follow(&self, serial: &str, pid: u32, toolbar: Option<tauri::WebviewWindow>) {
        #[cfg(windows)]
        let mut dock = Dock::default();
        #[cfg(not(windows))]
        let _ = pid;
        loop {
            {
                let mut running = self.running.lock().unwrap();
                let alive = running
                    .get_mut(serial)
                    .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                if !alive {
                    running.remove(serial);
                    break;
                }
            }
            #[cfg(windows)]
            if let Some(t) = &toolbar {
                dock.update(pid, t);
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        if let Some(t) = toolbar {
            let _ = t.destroy();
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
}

#[cfg(windows)]
impl Dock {
    fn update(&mut self, pid: u32, toolbar: &tauri::WebviewWindow) {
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
