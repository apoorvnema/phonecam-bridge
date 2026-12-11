//! The Files window: browse the phone's storage and copy or move files between it and the PC
//! over adb (ADR 0013). One window per phone; every command names the phone by its adb serial.
//! Nothing is ever overwritten: a name already in use gets ` (2)`, ` (3)`…

use crate::captures::{self, Pick};
use crate::AppState;
use phonecam_adb::{files, Adb, Entry};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

/// The adb handle the Files windows use, plus the PC folder the last download went to.
pub struct Files {
    adb: Adb,
    last_folder: Mutex<Option<PathBuf>>,
}

impl Files {
    pub fn new(adb: Adb) -> Self {
        Self {
            adb,
            last_folder: Mutex::new(None),
        }
    }
}

/// Sent as `files-progress` while a transfer runs, so the window can say what it is doing.
#[derive(Debug, Clone, Serialize)]
struct Progress {
    serial: String,
    /// Items finished, of `total`; `name` is the one copying.
    done: usize,
    total: usize,
    name: String,
    /// Bytes copied of `total_bytes`, over all items (`total_bytes` 0: not measured).
    bytes: u64,
    total_bytes: u64,
}

pub fn label(serial: &str) -> String {
    let safe: String = serial
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("files-{safe}")
}

/// Percent-encodes a query value (serials hold `:`; phone names may hold anything).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn owner(app: &AppHandle, serial: &str) -> Option<isize> {
    app.get_webview_window(&label(serial))
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
}

/// Reports a transfer of several items, each of a size measured before it starts.
struct Meter<'a> {
    app: &'a AppHandle,
    serial: &'a str,
    names: Vec<String>,
    sizes: Vec<u64>,
}

impl Meter<'_> {
    /// `copied` bytes of item `index` have arrived.
    fn report(&self, index: usize, copied: u64) {
        let before: u64 = self.sizes[..index].iter().sum();
        let _ = self.app.emit_to(
            label(self.serial),
            "files-progress",
            Progress {
                serial: self.serial.to_owned(),
                done: index,
                total: self.names.len(),
                name: self.names[index].clone(),
                bytes: before + copied.min(self.sizes[index]),
                total_bytes: self.sizes.iter().sum(),
            },
        );
    }
}

fn file_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// Runs a blocking adb job off the UI thread.
async fn job<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce(&Files) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<Files>()))
        .await
        .map_err(|e| e.to_string())?
}

/// Opens (or brings forward) the Files window for a phone. Without a name (the phone-buttons bar
/// knows only the serial) the phone's model is looked up.
/// Async on purpose: a window made from a sync command (the main thread) on Windows hangs blank.
#[tauri::command]
pub async fn open_files(
    app: AppHandle,
    state: State<'_, AppState>,
    serial: String,
    name: Option<String>,
) -> Result<(), String> {
    let name = name.unwrap_or_else(|| {
        state
            .core
            .devices()
            .into_iter()
            .find(|d| d.serial == serial)
            .and_then(|d| d.model)
            .unwrap_or_else(|| "Android phone".into())
    });
    let label = label(&serial);
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.unminimize();
        return w.set_focus().map_err(|e| e.to_string());
    }
    let url = format!(
        "index.html?files={}&name={}",
        encode(&serial),
        encode(&name)
    );
    WebviewWindowBuilder::new(&app, label, WebviewUrl::App(url.into()))
        .title(format!("Files on {name}"))
        .inner_size(780.0, 540.0)
        .min_inner_size(520.0, 360.0)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn files_home() -> &'static str {
    files::HOME
}

#[tauri::command]
pub async fn files_list(app: AppHandle, serial: String, dir: String) -> Result<Vec<Entry>, String> {
    job(&app, move |f| {
        f.adb
            .device(&serial)
            .list_dir(&dir)
            .map_err(|e| e.to_string())
    })
    .await
}

/// Copies phone files or folders to a PC folder the user picks; with `cut`, each is deleted from
/// the phone once its copy is complete. Returns the new paths on the PC (empty if cancelled).
#[tauri::command]
pub async fn files_download(
    app: AppHandle,
    serial: String,
    paths: Vec<String>,
    cut: bool,
) -> Result<Vec<String>, String> {
    let owner = owner(&app, &serial);
    let app2 = app.clone();
    job(&app, move |f| {
        let start = f
            .last_folder
            .lock()
            .unwrap()
            .clone()
            .or_else(|| app2.path().download_dir().ok());
        let Some(dir) = captures::pick_folder(owner, start.as_deref())? else {
            return Ok(Vec::new());
        };
        *f.last_folder.lock().unwrap() = Some(dir.clone());
        let adb = f.adb.device(&serial);
        let meter = Meter {
            app: &app2,
            serial: &serial,
            names: paths.iter().map(|p| file_name(p).to_owned()).collect(),
            sizes: paths
                .iter()
                .map(|p| adb.remote_size(p).unwrap_or(0))
                .collect(),
        };
        let mut saved = Vec::new();
        for (i, p) in paths.iter().enumerate() {
            meter.report(i, 0);
            let local = adb
                .pull(p, &dir, |n| meter.report(i, n))
                .map_err(|e| e.to_string())?;
            if cut {
                adb.remove(std::slice::from_ref(p)).map_err(|e| {
                    format!(
                        "{} was copied to the PC but not deleted from the phone: {e}",
                        file_name(p)
                    )
                })?;
            }
            saved.push(local.display().to_string());
        }
        Ok(saved)
    })
    .await
}

/// Copies PC files or folders into a phone folder. `paths` come from a drag and drop; without
/// them the user picks files (or one folder, with `folder`). Returns how many were copied.
#[tauri::command]
pub async fn files_upload(
    app: AppHandle,
    serial: String,
    dir: String,
    paths: Option<Vec<String>>,
    folder: bool,
) -> Result<usize, String> {
    let owner = owner(&app, &serial);
    let app2 = app.clone();
    job(&app, move |f| {
        let local: Vec<PathBuf> = match paths {
            Some(p) => p.into_iter().map(PathBuf::from).collect(),
            None => {
                let what = if folder { Pick::Folder } else { Pick::Files };
                let start = f.last_folder.lock().unwrap().clone();
                captures::pick(owner, start.as_deref(), what)?
            }
        };
        let adb = f.adb.device(&serial);
        let meter = Meter {
            app: &app2,
            serial: &serial,
            names: local
                .iter()
                .map(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect(),
            sizes: local.iter().map(|p| files::local_size(p)).collect(),
        };
        for (i, p) in local.iter().enumerate() {
            meter.report(i, 0);
            adb.push(p, &dir, |n| meter.report(i, n))
                .map_err(|e| e.to_string())?;
        }
        Ok(local.len())
    })
    .await
}

#[tauri::command]
pub async fn files_delete(
    app: AppHandle,
    serial: String,
    paths: Vec<String>,
) -> Result<(), String> {
    job(&app, move |f| {
        f.adb
            .device(&serial)
            .remove(&paths)
            .map_err(|e| e.to_string())
    })
    .await
}

/// Pastes phone files cut or copied in the Files window into `dir`.
#[tauri::command]
pub async fn files_paste(
    app: AppHandle,
    serial: String,
    paths: Vec<String>,
    dir: String,
    cut: bool,
) -> Result<(), String> {
    let app2 = app.clone();
    job(&app, move |f| {
        let adb = f.adb.device(&serial);
        // Moves are instant renames; copies are measured.
        let meter = Meter {
            app: &app2,
            serial: &serial,
            names: paths.iter().map(|p| file_name(p).to_owned()).collect(),
            sizes: paths
                .iter()
                .map(|p| {
                    if cut {
                        0
                    } else {
                        adb.remote_size(p).unwrap_or(0)
                    }
                })
                .collect(),
        };
        adb.paste(&paths, &dir, cut, |i, n| meter.report(i, n))
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn files_rename(
    app: AppHandle,
    serial: String,
    path: String,
    name: String,
) -> Result<String, String> {
    job(&app, move |f| {
        f.adb
            .device(&serial)
            .rename(&path, &name)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn files_mkdir(
    app: AppHandle,
    serial: String,
    dir: String,
    name: String,
) -> Result<String, String> {
    job(&app, move |f| {
        f.adb
            .device(&serial)
            .make_dir(&dir, &name)
            .map_err(|e| e.to_string())
    })
    .await
}

/// Shows a downloaded file selected in its PC folder.
#[tauri::command]
pub fn files_reveal(path: String) -> Result<(), String> {
    captures::reveal(&PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_urls() {
        assert_eq!(label("192.168.1.5:5555"), "files-192_168_1_5_5555");
        assert_eq!(encode("192.168.1.5:5555"), "192.168.1.5%3A5555");
        assert_eq!(encode("My phone & co"), "My%20phone%20%26%20co");
    }
}
