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
  state: string;
}

export interface StreamSettings {
  camera: string;
  width: number;
  height: number;
  fps: number;
  bitrate: number;
}

export const getStatus = () => invoke<Status>("get_status");
export const listDevices = () => invoke<DeviceInfo[]>("list_devices");
export const connect = (serial: string, settings: StreamSettings) =>
  invoke<void>("connect", { serial, settings });
export const disconnect = () => invoke<void>("disconnect");
export const dismiss = () => invoke<void>("dismiss");
export const onStatus = (f: (s: Status) => void): Promise<UnlistenFn> =>
  listen<Status>("status", (e) => f(e.payload));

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
