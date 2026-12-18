// Typed wrappers around the Rust commands in app/src-tauri/src/main.rs.
// The UI only renders `Status`; it never decides the connection state itself (AGENTS rule 2).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type ConnectionState =
  | "not_connected"
  | "pairing"
  | "connecting"
  | "connected"
  | "reconnecting"
  | "disconnected"
  | "error";

export interface Status {
  state: ConnectionState;
  detail: string;
  device: string | null;
}

export interface DeviceInfo {
  serial: string;
  model: string | null;
  transport: "usb" | "wifi";
  /** "ready" | "unauthorized" | "offline" | "away" | adb's own word */
  state: string;
  remembered: boolean;
}

export type Rotation = "auto" | "0" | "90" | "180" | "270";

export interface StreamSettings {
  camera: string;
  width: number;
  height: number;
  fps: number;
  bitrate: number;
  rotation: Rotation;
}

export interface WirelessService {
  name: string;
  kind: "pairing" | "connect";
  addr: string;
}

export const getStatus = () => invoke<Status>("get_status");
export const listDevices = () => invoke<DeviceInfo[]>("list_devices");
export const getSettings = () => invoke<StreamSettings>("get_settings");
export const setSettings = (settings: StreamSettings) => invoke<void>("set_settings", { settings });
export const connect = (serial: string) => invoke<void>("connect", { serial });
export const disconnect = () => invoke<void>("disconnect");
export const dismiss = () => invoke<void>("dismiss");
export const enableWifi = (serial: string) => invoke<string>("enable_wifi", { serial });
export const disableWifi = (addr: string) => invoke<void>("disable_wifi", { addr });
export const addAddress = (addr: string) => invoke<string>("add_address", { addr });
export const forget = (addr: string) => invoke<void>("forget", { addr });
export const remember = (addr: string) => invoke<void>("remember", { addr });
export const scanNetwork = () => invoke<string[]>("scan_network");
export const wirelessServices = () => invoke<WirelessService[]>("wireless_services");
export const pair = (addr: string, code: string) => invoke<void>("pair", { addr, code });

export const onStatus = (f: (s: Status) => void): Promise<UnlistenFn> =>
  listen<Status>("status", (e) => f(e.payload));
export const onDevices = (f: (d: DeviceInfo[]) => void): Promise<UnlistenFn> =>
  listen<DeviceInfo[]>("devices", (e) => f(e.payload));
export const onSettings = (f: (s: StreamSettings) => void): Promise<UnlistenFn> =>
  listen<StreamSettings>("settings", (e) => f(e.payload));

export const LABELS: Record<ConnectionState, string> = {
  not_connected: "Not connected",
  pairing: "Pairing",
  connecting: "Connecting",
  connected: "Connected",
  reconnecting: "Reconnecting",
  disconnected: "Disconnected",
  error: "Error",
};

export const canConnect = (s: ConnectionState) =>
  s === "not_connected" || s === "disconnected" || s === "error";
export const screenAvailable = () => invoke<boolean>("screen_available");
/** How a screen view runs. */
export interface ViewOptions {
  /** The phone's own screen stays dark while it is shown on the PC. */
  screen_off: boolean;
  /** The view stays above other windows. */
  on_top: boolean;
}
export const showScreen = (serial: string, name: string, toolbar: boolean, options: ViewOptions) =>
  invoke<void>("show_screen", { serial, name, toolbar, options });
/** The open view's options (null if it isn't open). */
export const screenOptions = (serial: string) => invoke<ViewOptions | null>("screen_options", { serial });
/** Switches them while the view is open; turning the phone's screen off or on reopens the view. */
export const setScreenOptions = (serial: string, options: ViewOptions) =>
  invoke<void>("set_screen_options", { serial, options });
export const onScreenOptions = (f: (serial: string, options: ViewOptions) => void): Promise<UnlistenFn> =>
  listen<{ serial: string; options: ViewOptions }>("screen-options", (e) => f(e.payload.serial, e.payload.options));
export const hideScreen = (serial: string) => invoke<void>("hide_screen", { serial });
export const pressButton = (serial: string, key: string) => invoke<void>("press_button", { serial, key });
export const onWindowHidden = (f: () => void): Promise<UnlistenFn> => listen("window-hidden", () => f());

// Pause: phone camera off, apps keep seeing the last frame.
export const getPaused = () => invoke<boolean>("get_paused");
export const setPaused = (paused: boolean) => invoke<void>("set_paused", { paused });
export const onPaused = (f: (p: boolean) => void): Promise<UnlistenFn> =>
  listen<boolean>("paused", (e) => f(e.payload));

// Start with Windows (in the tray, connecting the phone).
export const getAutostart = () => invoke<boolean>("get_autostart");
export const setAutostart = (on: boolean) => invoke<void>("set_autostart", { on });

// Updates from GitHub releases.
export interface UpdateInfo {
  version: string;
  notes: string | null;
  /** False for the portable exe: Install opens the release page instead. */
  can_install: boolean;
}
export const appVersion = () => invoke<string>("app_version");
export const getUpdate = () => invoke<UpdateInfo | null>("get_update");
export const checkUpdate = () => invoke<UpdateInfo | null>("check_update");
export const installUpdate = () => invoke<void>("install_update");
export const onUpdate = (f: (u: UpdateInfo | null) => void): Promise<UnlistenFn> =>
  listen<UpdateInfo | null>("update", (e) => f(e.payload));

// Captures: photos go to Pictures, recordings to Videos (only when the user asks; ADR 0008).
export interface RecordingStatus {
  recording: boolean;
  /** The file being written, or the one just finished. */
  file: string | null;
  /** Why it stopped, when the user didn't stop it. */
  message: string | null;
}
export interface Captured {
  file: string;
  what: "photo" | "video" | "screenshot" | "screen recording";
}
export const takePhoto = () => invoke<string>("take_photo");
export const getRecording = () => invoke<RecordingStatus>("get_recording");
export const setRecording = (on: boolean) => invoke<void>("set_recording", { on });
export const showLastCapture = () => invoke<void>("show_last_capture");
export const onRecording = (f: (r: RecordingStatus) => void): Promise<UnlistenFn> =>
  listen<RecordingStatus>("recording", (e) => f(e.payload));
export const onCaptured = (f: (c: Captured) => void): Promise<UnlistenFn> =>
  listen<Captured>("captured", (e) => f(e.payload));
/** Messages for the notice bar from actions started in the tray. */
export const onNotice = (f: (text: string) => void): Promise<UnlistenFn> =>
  listen<string>("notice", (e) => f(e.payload));

// Screen captures, from the phone-buttons bar next to the screen view.
export const screenScreenshot = (serial: string) => invoke<string>("screen_screenshot", { serial });
export const screenRecording = (serial: string) => invoke<boolean>("screen_recording", { serial });
export const setScreenRecording = (serial: string, on: boolean) =>
  invoke<void>("set_screen_recording", { serial, on });
export const onScreenRecording = (f: (serial: string, recording: boolean) => void): Promise<UnlistenFn> =>
  listen<{ serial: string; recording: boolean }>("screen-recording", (e) =>
    f(e.payload.serial, e.payload.recording),
  );

// Where captures are saved: photos and screenshots ("photos"), recordings ("videos").
export type CaptureFolder = "photos" | "videos";
export interface FolderInfo {
  photos: string;
  videos: string;
  /** False: the OS default (Pictures / Videos). */
  photos_custom: boolean;
  videos_custom: boolean;
}
export const getCaptureFolders = () => invoke<FolderInfo>("get_capture_folders");
export const chooseCaptureFolder = (which: CaptureFolder) =>
  invoke<FolderInfo>("choose_capture_folder", { which });
export const resetCaptureFolder = (which: CaptureFolder) =>
  invoke<FolderInfo>("reset_capture_folder", { which });
export const openCaptureFolder = (which: CaptureFolder) => invoke<void>("open_capture_folder", { which });
/** The last capture, selected in its folder (or the screenshots folder if none yet). */
export const openCaptures = () => invoke<void>("open_captures");

// Files on the phone (the Files window, one per phone; ADR 0013).
export interface PhoneEntry {
  name: string;
  kind: "dir" | "file" | "other";
  size: number;
  /** "YYYY-MM-DD HH:MM", phone time */
  modified: string;
}
export interface FilesProgress {
  serial: string;
  /** Items finished, of `total`; `name` is the one copying. */
  done: number;
  total: number;
  name: string;
  /** Bytes copied of `total_bytes` over all items (`total_bytes` 0: not measured). */
  bytes: number;
  total_bytes: number;
}
/** Opens the phone's Files window; without `name` the phone's model is used. */
export const openFiles = (serial: string, name?: string) =>
  invoke<void>("open_files", { serial, name: name ?? null });
export const filesHome = () => invoke<string>("files_home");
export const filesList = (serial: string, dir: string) => invoke<PhoneEntry[]>("files_list", { serial, dir });
/** Copies (or with `cut`, moves) to a PC folder the user picks; returns the new PC paths. */
export const filesDownload = (serial: string, paths: string[], cut: boolean) =>
  invoke<string[]>("files_download", { serial, paths, cut });
/** Copies PC files into `dir`: the dropped `paths`, or ones the user picks. Returns the count. */
export const filesUpload = (serial: string, dir: string, paths: string[] | null, folder: boolean) =>
  invoke<number>("files_upload", { serial, dir, paths, folder });
export const filesDelete = (serial: string, paths: string[]) => invoke<void>("files_delete", { serial, paths });
export const filesPaste = (serial: string, paths: string[], dir: string, cut: boolean) =>
  invoke<void>("files_paste", { serial, paths, dir, cut });
export const filesRename = (serial: string, path: string, name: string) =>
  invoke<string>("files_rename", { serial, path, name });
export const filesMkdir = (serial: string, dir: string, name: string) =>
  invoke<string>("files_mkdir", { serial, dir, name });
export const filesReveal = (path: string) => invoke<void>("files_reveal", { path });
export const onFilesProgress = (f: (p: FilesProgress) => void): Promise<UnlistenFn> =>
  listen<FilesProgress>("files-progress", (e) => f(e.payload));
