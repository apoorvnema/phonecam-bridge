//! Where captures go: photos and screenshots to the OS Pictures folder, recordings to Videos, or
//! to folders the user picked in the window (kept in `captures.json` in the app's config folder).
//! Files are named `PhoneCam_<date>_<time>` (screen captures `PhoneCam_Screen_…`). Also remembers
//! the last one for "Show last capture".

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    CameraPhoto,
    CameraVideo,
    ScreenPhoto,
    ScreenVideo,
}

/// A file the user just captured, sent to the window as the `captured` event.
#[derive(Debug, Clone, Serialize)]
pub struct Captured {
    pub file: String,
    /// "photo", "video", "screenshot" or "screen recording", for the window's notice.
    pub what: &'static str,
}

#[derive(Default)]
pub struct LastCapture(pub Mutex<Option<PathBuf>>);

/// The two capture folders: photos and screenshots, and recordings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Folder {
    Photos,
    Videos,
}

impl Kind {
    fn folder(self) -> Folder {
        match self {
            Kind::CameraPhoto | Kind::ScreenPhoto => Folder::Photos,
            Kind::CameraVideo | Kind::ScreenVideo => Folder::Videos,
        }
    }
}

/// Folders the user picked; `None` means the OS default (Pictures / Videos).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub photos: Option<PathBuf>,
    pub videos: Option<PathBuf>,
}

/// The chosen folders, kept in app state and saved to `captures.json`.
pub struct Folders {
    file: Option<PathBuf>,
    chosen: Mutex<Chosen>,
}

/// What the window shows in its "Saving" section.
#[derive(Debug, Clone, Serialize)]
pub struct FolderInfo {
    pub photos: String,
    pub videos: String,
    pub photos_custom: bool,
    pub videos_custom: bool,
}

impl Folders {
    pub fn load(app: &AppHandle) -> Self {
        let file = app
            .path()
            .app_config_dir()
            .ok()
            .map(|d| d.join("captures.json"));
        let chosen = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            file,
            chosen: Mutex::new(chosen),
        }
    }

    /// Sets (or with `None`, resets to the OS default) one folder and saves the choice.
    pub fn set(&self, which: Folder, dir: Option<PathBuf>) -> Result<(), String> {
        let mut chosen = self.chosen.lock().unwrap();
        match which {
            Folder::Photos => chosen.photos = dir,
            Folder::Videos => chosen.videos = dir,
        }
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = serde_json::to_string_pretty(&*chosen).map_err(|e| e.to_string())?;
        std::fs::write(file, text).map_err(|e| format!("Couldn't save the setting: {e}"))
    }

    fn chosen(&self, which: Folder) -> Option<PathBuf> {
        let chosen = self.chosen.lock().unwrap();
        match which {
            Folder::Photos => chosen.photos.clone(),
            Folder::Videos => chosen.videos.clone(),
        }
    }
}

/// The folder captures of `which` go to: the user's choice, else the OS default.
pub fn folder(app: &AppHandle, which: Folder) -> Result<PathBuf, String> {
    if let Some(dir) = app.try_state::<Folders>().and_then(|f| f.chosen(which)) {
        return Ok(dir);
    }
    let paths = app.path();
    match which {
        Folder::Photos => paths.picture_dir(),
        Folder::Videos => paths.video_dir(),
    }
    .map_err(|e| format!("No folder to save to: {e}"))
}

pub fn folder_info(app: &AppHandle) -> FolderInfo {
    let shown = |w| folder(app, w).map_or_else(|e| e, |d| d.display().to_string());
    let custom = |w| {
        app.try_state::<Folders>()
            .is_some_and(|f| f.chosen(w).is_some())
    };
    FolderInfo {
        photos: shown(Folder::Photos),
        videos: shown(Folder::Videos),
        photos_custom: custom(Folder::Photos),
        videos_custom: custom(Folder::Videos),
    }
}

/// A new, unused file name for `kind`, in the folder for it.
pub fn new_file(app: &AppHandle, kind: Kind) -> Result<PathBuf, String> {
    let ext = match kind.folder() {
        Folder::Photos => "png",
        Folder::Videos => "mp4",
    };
    let dir = folder(app, kind.folder())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Can't use {}: {e}", dir.display()))?;
    let prefix = match kind {
        Kind::CameraPhoto | Kind::CameraVideo => "PhoneCam",
        Kind::ScreenPhoto | Kind::ScreenVideo => "PhoneCam_Screen",
    };
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    Ok(free_name(&dir, prefix, &stamp, ext))
}

/// `<prefix>_<stamp>.<ext>`, or with `_2`, `_3`… if that file exists (two captures in a second).
fn free_name(dir: &Path, prefix: &str, stamp: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{prefix}_{stamp}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{prefix}_{stamp}_{n}.{ext}"));
        n += 1;
    }
    path
}

/// Remembers a finished capture and tells the window.
pub fn saved(app: &AppHandle, file: &Path, kind: Kind) {
    tracing::info!(file = %file.display(), "capture saved");
    if let Some(last) = app.try_state::<LastCapture>() {
        *last.0.lock().unwrap() = Some(file.to_path_buf());
    }
    // Posted, not waited for: this can run while the main thread waits for a recording to end.
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.try_state::<crate::TrayItems>() {
            tray.render_last_capture(true);
        }
    });
    let what = match kind {
        Kind::CameraPhoto => "photo",
        Kind::CameraVideo => "video",
        Kind::ScreenPhoto => "screenshot",
        Kind::ScreenVideo => "screen recording",
    };
    let _ = app.emit(
        "captured",
        Captured {
            file: file.display().to_string(),
            what,
        },
    );
}

/// Opens a folder in the file manager.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Can't open {}: {e}", dir.display()))?;
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Asks the user for a folder (Windows' own folder picker, over `owner`). `None`: cancelled.
#[cfg(windows)]
pub fn pick_folder(owner: Option<isize>, start: Option<&Path>) -> Result<Option<PathBuf>, String> {
    Ok(pick(owner, start, Pick::Folder)?.into_iter().next())
}

#[cfg(not(windows))]
pub fn pick_folder(
    _owner: Option<isize>,
    _start: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    Err("Choosing a folder isn't available on this system yet.".into())
}

/// What the system file dialog picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Folder,
    Files,
}

/// Shows the system Open dialog; an empty list means the user cancelled.
#[cfg(windows)]
pub fn pick(
    owner: Option<isize>,
    start: Option<&Path>,
    what: Pick,
) -> Result<Vec<PathBuf>, String> {
    let start = start.map(Path::to_path_buf);
    // The dialog needs a single-threaded COM apartment: give it its own thread.
    std::thread::spawn(move || unsafe { pick_sta(owner, start.as_deref(), what) })
        .join()
        .map_err(|_| "The file picker failed.".to_owned())?
        .map_err(|e| format!("The file picker failed: {e}"))
}

#[cfg(not(windows))]
pub fn pick(
    _owner: Option<isize>,
    _start: Option<&Path>,
    _what: Pick,
) -> Result<Vec<PathBuf>, String> {
    Err("Choosing files isn't available on this system yet.".into())
}

#[cfg(windows)]
unsafe fn pick_sta(
    owner: Option<isize>,
    start: Option<&Path>,
    what: Pick,
) -> windows::core::Result<Vec<PathBuf>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
        FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    let kind = match what {
        Pick::Folder => FOS_PICKFOLDERS,
        Pick::Files => FOS_ALLOWMULTISELECT,
    };
    dialog.SetOptions(dialog.GetOptions()? | kind | FOS_FORCEFILESYSTEM)?;
    if let Some(dir) = start.filter(|d| d.is_dir()) {
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        if let Ok(item) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
        {
            let _ = dialog.SetFolder(&item);
        }
    }
    match dialog.Show(owner.map(|h| HWND(h as *mut _))) {
        Ok(()) => {}
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(Vec::new()),
        Err(e) => return Err(e),
    }
    let items = dialog.GetResults()?;
    let mut paths = Vec::new();
    for i in 0..items.GetCount()? {
        let name = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
        paths.push(PathBuf::from(name.to_string()?));
        CoTaskMemFree(Some(name.0 as *const _));
    }
    Ok(paths)
}

/// Opens the folder with the file selected.
pub fn reveal(file: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer wants `/select,"path"` as one argument, quoted its own way.
        std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", file.display()))
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let dir = file.parent().unwrap_or(file);
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener)
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("pcb-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = free_name(&dir, "PhoneCam", "2026-12-10_10-00-00", "png");
        assert!(first.ends_with("PhoneCam_2026-12-10_10-00-00.png"));
        std::fs::write(&first, b"x").unwrap();
        let second = free_name(&dir, "PhoneCam", "2026-12-10_10-00-00", "png");
        assert!(second.ends_with("PhoneCam_2026-12-10_10-00-00_2.png"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
