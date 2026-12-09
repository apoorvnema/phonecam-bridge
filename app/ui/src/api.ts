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
export const showScreen = (serial: string, name: string, toolbar: boolean) =>
  invoke<void>("show_screen", { serial, name, toolbar });
export const hideScreen = (serial: string) => invoke<void>("hide_screen", { serial });
export const pressButton = (serial: string, key: string) => invoke<void>("press_button", { serial, key });
export const onWindowHidden = (f: () => void): Promise<UnlistenFn> => listen("window-hidden", () => f());
