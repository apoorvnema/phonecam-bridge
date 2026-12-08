# Architecture

> Read this first. It explains the moving parts, how video flows, and who owns what.
> Decisions and their reasoning live in [decisions/](decisions/). OS details live in [platforms/](platforms/).

## 1. Big picture

```mermaid
flowchart LR
    subgraph Phone["Android phone (12+)"]
        CAM[Camera] --> ENC[MediaCodec<br/>H.264 encoder]
        ENC --> SRV[scrcpy-server<br/>pushed via adb]
    end

    subgraph PC["Computer"]
        ADB[adb server]
        subgraph App["PhoneCam Bridge app (Rust + Tauri)"]
            DISC[Discovery<br/>crates/adb]
            CORE[Session + State machine<br/>crates/core]
            STR[Stream: demux + decode<br/>crates/stream]
            VC[VirtualCamera backend<br/>crates/vcam]
            UI[Tray + Window<br/>app/]
        end
        OSCAM["OS virtual camera<br/>(Windows: MF media source DLL)"]
        APPS[Zoom / Teams / OBS / Browser]
    end

    SRV -- "USB or Wi-Fi (adb transport)" --> ADB
    ADB -- "adb forward → localhost TCP" --> STR
    DISC <--> ADB
    CORE --> DISC
    CORE --> STR
    STR -- "NV12 frames" --> VC
    VC -- "shared memory" --> OSCAM
    OSCAM --> APPS
    CORE -- "status events" --> UI
    UI -- "user commands" --> CORE
```

**In one sentence:** the phone encodes its camera to H.264, adb carries the stream to the PC (over the cable or Wi-Fi), the app decodes it to raw frames, and an OS-registered virtual camera serves those frames to any app.

## 2. Why this shape (summary)
| Choice | Why | ADR |
|---|---|---|
| No phone app; push `scrcpy-server` over adb | Zero install on the phone, proven open-source camera capture (Android 12+) | [0001](decisions/0001-use-scrcpy-server-on-phone.md) |
| Rust + Tauri v2 desktop app | One codebase for tray, window and autostart on Win/Linux/mac; small binaries; memory safe | [0002](decisions/0002-rust-and-tauri-desktop-app.md) |
| Windows 11 Media Foundation virtual camera | Official OS API, user-mode, no kernel driver, visible to all apps | [0003](decisions/0003-windows-media-foundation-virtual-camera.md) |
| Shared-memory frame transport | The camera component runs inside an OS service process, not our app | [0004](decisions/0004-shared-memory-frame-transport.md) |
| Discovery via adb + mDNS | Reuses Android's own Wireless debugging advertisement | [0005](decisions/0005-device-discovery.md) |

## 3. Components

### 3.1 `crates/adb` — talking to devices
- Starts or reuses the adb server (bundled `adb` from `third_party/`).
- **USB/known devices:** subscribes to `host:track-devices` on the adb server socket (`localhost:5037`) and gets real-time events for added, removed, `unauthorized` and `offline` devices.
- **Wireless discovery:** browses mDNS for `_adb-tls-connect._tcp` (ready to connect) and `_adb-tls-pairing._tcp` (waiting for pairing).
- **Actions:** `pair(host:port, code)`, `connect(host:port)`, `push(file)`, `forward(local, remote)`, `shell(cmd)`.
- Exposes a single `DeviceEvent` stream to `core`. Callers never parse adb text output; this crate does.

### 3.2 `crates/stream` — getting frames
1. Push `scrcpy-server.jar` to `/data/local/tmp/` (skip if the hash already matches).
2. `adb forward tcp:<free port> localabstract:scrcpy_<scid>`.
3. Start the server with `adb shell CLASSPATH=... app_process / com.genymobile.scrcpy.Server <VERSION> video_source=camera camera_facing=back camera_size=1280x720 max_fps=30 audio=false control=false tunnel_forward=true ...`.
4. Read the socket: an optional dummy byte, the codec header (codec id, width, height), then packets of `[8-byte PTS+flags][4-byte size][payload]`.
5. Decode H.264 to **NV12** frames (FFmpeg, hardware-accelerated where available; behind a `Decoder` trait).
6. Output `Frame { width, height, pts, nv12 bytes }` on a bounded channel holding 2 frames. If the consumer is slow, old frames are dropped, never queued, which keeps latency low.

### 3.3 `crates/vcam` — being a camera
```rust
trait VirtualCamera {
    fn start(&mut self, format: VideoFormat) -> Result<()>; // register/announce camera
    fn push_frame(&mut self, frame: &Frame) -> Result<()>;  // latest frame wins
    fn consumer_active(&self) -> bool;                       // is any app reading?
    fn stop(&mut self) -> Result<()>;
}
```
| Backend | Mechanism | Phase |
|---|---|---|
| `windows` | `MFCreateVirtualCamera` + our media source DLL (`native/windows-vcam`) reading shared memory | 1 |
| `linux` | PipeWire video source node and/or v4l2loopback device | 2 |
| `macos` | CoreMediaIO Camera Extension (system extension) fed through its sink stream | 3 |

### 3.4 `crates/core` — the brain
- Owns the **connection state machine** (section 5) and the active `Session`.
- Glues `adb` → `stream` → `vcam` together; handles retries and backoff.
- Persists settings (known devices, preferred camera and resolution, auto-connect) as TOML in the OS config dir.
- Has no OS-specific code and no UI code, so it is fully unit-testable with fakes.

### 3.5 `app/` — what the user sees
- **Tauri v2** shell: system tray icon + menu, a single main window, single-instance, autostart.
- **UI** (`app/ui`, Svelte + TypeScript): device list, Pair / Connect buttons, camera options, status.
- Rust commands (`connect`, `disconnect`, `pair`, `set_camera` …) forward to `core`. A `status` event stream comes back.
- Closing the window **hides** it; only *Quit* exits. Quitting stops the session and removes the virtual camera.

## 4. Data flow and threads
```
[adb socket reader] ──packets──▶ [decoder] ──NV12──▶ [vcam writer] ──shm──▶ OS camera
      (tokio task)            (dedicated thread)     (dedicated thread)
```
- Async (tokio) for I/O and control; dedicated threads for decode and frame copy.
- Bounded channels of size 1–2 everywhere: **drop frames, never build latency.**
- Formats: H.264 on the wire → NV12 internally (the native format for Media Foundation and VideoToolbox). Linux may convert to YUYV for v4l2loopback.

## 5. Connection states (single source of truth)

```mermaid
stateDiagram-v2
    [*] --> NotConnected
    NotConnected --> Pairing: user pairs new wireless device
    Pairing --> NotConnected: paired / failed
    NotConnected --> Connecting: user clicks Connect / auto-connect
    Connecting --> Connected: first frame decoded
    Connecting --> Error: unauthorized / Android < 12 / camera busy
    Connected --> Reconnecting: stream lost / device offline
    Reconnecting --> Connected: recovered
    Reconnecting --> Disconnected: retries exhausted
    Connected --> NotConnected: user clicks Disconnect
    Disconnected --> Connecting: device seen again (auto) / user retry
    Error --> NotConnected: user dismisses / fixes cause
```

| State | Meaning for the user | Tray icon |
|---|---|---|
| **Not connected** | App is idle; devices may be listed | grey |
| **Pairing** | Waiting for a wireless pairing to finish | blue (pulsing) |
| **Connecting** | Starting the camera on the phone | yellow |
| **Connected** | Camera is live; apps can use it | green |
| **Reconnecting** | Lost the link; retrying automatically | yellow (pulsing) |
| **Disconnected** | Was connected, lost the phone, gave up retrying | orange |
| **Error** | Needs user action; the message explains what to do | red |

Rules:
- Only `core` changes state. UI and tray subscribe and render.
- Every state carries a human-readable `detail` (e.g. *"Accept the USB debugging prompt on your phone"*).
- Reconnect backoff: 1s, 2s, 4s, 8s, then 15s (max 2 min), and immediately when `track-devices` reports the device back.

## 6. Virtual camera behavior
- The camera is registered **while the app runs**, using a session lifetime on Windows. Quitting removes it, which avoids ghost cameras.
- When no phone frames are available, the camera serves a **placeholder** image ("PhoneCam Bridge – phone not connected"). Video apps never hang or error.
- Advertised formats: 1280×720 and 1920×1080 at 30 fps, NV12. Phone frames are scaled or letterboxed if they don't match.
- The camera source reports `consumer_active`. Later (F12), `core` can start or stop the phone camera on demand.

## 7. Errors users will hit (and what we say)
| Cause | Detection | Message |
|---|---|---|
| USB debugging not authorized | device state `unauthorized` | "Tap **Allow** on your phone's USB debugging prompt." |
| Android < 12 | `getprop ro.build.version.sdk` < 31 | "Camera streaming needs Android 12 or newer." |
| Camera in use on phone | scrcpy-server error output | "Another app on the phone is using the camera." |
| Another adb version running | adb server version mismatch | "Another adb (e.g. Android Studio) is running…" and an option to reuse it |
| Windows 10 | OS build < 22000 | "Virtual camera needs Windows 11." |

## 8. Security and privacy
- Everything stays local: adb over USB, or the LAN with TLS pairing (Wireless debugging).
- We never enable legacy `adb tcpip 5555` silently. If offered at all, it is opt-in with a warning.
- The adb RSA key stays in the user's standard adb key location. We don't copy or upload it.
- The shared memory section's ACL allows only the current user and the camera service.
- No telemetry. Logs are local (`<data dir>/logs`) and reachable via tray → *Open logs*.

## 9. Testing strategy
- **Unit:** state machine transitions, packet demuxer, settings, backoff. All use fakes for adb and vcam.
- **Fixture replay:** a recorded scrcpy stream file served by a fake TCP "device", so tests run in CI without a phone.
- **Integration (manual matrix):** Windows Camera app, Teams, Zoom, Chrome (Meet), OBS × USB / Wi-Fi × 720p / 1080p.
- **Soak:** 1-hour stream, plus a sleep/resume cycle and a Wi-Fi toggle.

## 10. Glossary
- **adb** — Android Debug Bridge. A PC-side server that talks to phones over USB or TCP.
- **Wireless debugging** — Android 11+ feature: adb over Wi-Fi with TLS pairing and mDNS advertisement.
- **scrcpy-server** — the phone-side half of the open-source scrcpy project (Apache-2.0). It captures the screen or camera and encodes it.
- **NV12** — a common raw YUV 4:2:0 frame format used by cameras and video APIs.
- **Frame Server** — the Windows service that hosts camera sources and shares them among apps.
- **Media source** — a COM component that produces video for Media Foundation. Our Windows "camera".
