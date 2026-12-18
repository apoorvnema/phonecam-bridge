# Architecture

> Read this first. It explains the moving parts, how video flows, and who owns what.
> Decisions and their reasoning live in [decisions/](decisions/). OS details live in [platforms/](platforms/).

## 1. Big picture

```mermaid
flowchart LR
    subgraph Phone["Android phone (10+)"]
        subgraph Comp["Companion app (auto-installed via adb)"]
            CAM[Camera2] --> ENC[MediaCodec<br/>H.264 encoder]
            ENC --> SRV[Local socket<br/>phonecam_bridge]
        end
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

**In one sentence:** a small companion app on the phone encodes the camera to H.264 (the desktop installs and starts it over adb), adb carries the stream to the PC (over the cable or Wi-Fi), the app decodes it to raw frames, and an OS-registered virtual camera serves those frames to any app.

## 2. Why this shape (summary)
| Choice | Why | ADR |
|---|---|---|
| Companion Android app, auto-installed over adb | The only way to capture the camera on **Android 10–11**; one path for all versions | [0006](decisions/0006-companion-android-app.md) (supersedes 0001) |
| Rust + Tauri v2 desktop app | One codebase for tray, window and autostart on Win/Linux/mac; small binaries; memory safe | [0002](decisions/0002-rust-and-tauri-desktop-app.md) |
| Windows 11 Media Foundation virtual camera | Official OS API, user-mode, no kernel driver, visible to all apps | [0003](decisions/0003-windows-media-foundation-virtual-camera.md) |
| Shared-memory frame transport | The camera component runs inside an OS service process, not our app | [0004](decisions/0004-shared-memory-frame-transport.md) |
| Discovery via adb + mDNS | Reuses Android's own Wireless debugging advertisement (Android 11+) | [0005](decisions/0005-device-discovery.md) |
| Wi-Fi on Android 10 via `adb tcpip` | Android 10 has no Wireless debugging; one-time USB setup | [0007](decisions/0007-wifi-on-android-10.md) |

## 3. Components

### 3.1 `crates/adb` — talking to devices
- Starts or reuses the adb server (bundled `adb` from `third_party/`).
- **USB/known devices:** subscribes to `host:track-devices` on the adb server socket (`localhost:5037`) and gets real-time events for added, removed, `unauthorized` and `offline` devices.
- **Wireless discovery (Android 11+):** browses mDNS for `_adb-tls-connect._tcp` (ready to connect) and `_adb-tls-pairing._tcp` (waiting for pairing).
- **Wi-Fi mode (Android 10, or fallback):** `enable_tcpip(serial)` over USB, then remembered-IP probing, manual entry, and an opt-in subnet scan. See [ADR 0007](decisions/0007-wifi-on-android-10.md).
- **Actions:** `pair(host:port, code)`, `connect(host:port)`, `install(apk)`, `forward(local, remote)`, `shell(cmd)`.
- **Files** (`files.rs`, [ADR 0013](decisions/0013-phone-files-over-adb.md)): `list_dir` (toybox `ls -lAL`), `pull`, `push`, `paste` (`cp -r` / `mv`), `rename`, `make_dir`, `remove`. Phone paths are shell-quoted; nothing is overwritten (` (2)` names). Transfers report bytes by measuring the copy as it grows (`remote_size`, `local_size`).
- Exposes a single `DeviceEvent` stream to `core`. Callers never parse adb text output; this crate does.

### 3.2 `crates/stream` — getting frames
Full spec: [platforms/android.md](platforms/android.md).
1. Ensure the companion app is installed and current (`adb install -r -g` with the bundled APK if missing or older).
2. Start it via `am start` (a transparent activity starts the camera foreground service).
3. `adb forward tcp:<free port> localabstract:phonecam_bridge`.
4. Handshake (`Hello` / `HelloAck` with protocol version + camera list), then `StartVideo`. Read `[type][len][payload]` messages; video payloads are `[flags][pts][H.264]`.
5. Decode H.264 to **NV12** frames, applying the `rotation` from `StreamInfo`. Decoding uses the **OS built-in decoder** (Windows: Media Foundation; macOS: VideoToolbox; Linux: bundled FFmpeg), hardware-accelerated, behind a `Decoder` trait. See [ADR 0008](decisions/0008-self-contained-release-and-no-disk-writes.md).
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

### 3.3b `android/` — the phone side
- Kotlin companion app, `minSdk 29` (Android 10). Camera2 → MediaCodec → local socket, running in a camera foreground service with a visible notification.
- Controlled entirely by the desktop. It has no settings of its own.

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
- Other windows are the same page with a query: the phone-buttons bar (`?toolbar=<serial>`) and a phone's **Files** window (`?files=<serial>`, `app/src-tauri/src/files.rs`), which calls `crates/adb` directly: files don't involve the camera session.

## 4. Data flow and threads
```
[adb socket reader] ──packets──▶ [decoder → rotate → fit] ──NV12──▶ [vcam writer] ──shm──▶ OS camera
   (reader thread)    channel(16)    └──── session thread (crates/core): also follows the app ────┘
                                          using the webcam and live settings
                          │
                          └──(only for a photo / while Recording)──▶ [capture: upright NV12 → .png / H.264 .mp4]
```
- **Memory only by default.** Nothing in the streaming path touches the disk. Photos and the recorder are the only video writers, and they run only when the user asks.
- Today one worker thread reads, decodes and publishes. Decoding keeps up at 30 fps, and the shared memory always holds only the newest frame, so latency can't build up. Split it into threads with bounded channels of size 1–2 (**drop frames, never build latency**) if profiling asks for it.
- `disconnect` closes the session socket from the UI thread, so the worker never blocks shutdown.
- Formats: H.264 on the wire → NV12 internally (the native format for Media Foundation and VideoToolbox). Linux may convert to YUYV for v4l2loopback.

## 5. Connection states (single source of truth)

```mermaid
stateDiagram-v2
    [*] --> NotConnected
    NotConnected --> Pairing: user pairs new wireless device
    Pairing --> NotConnected: paired / failed
    NotConnected --> Connecting: user clicks Connect / auto-connect
    Connecting --> Connected: session ready (camera on demand)
    Connecting --> Error: unauthorized / install blocked / camera busy
    Connected --> Reconnecting: stream lost / device offline
    Reconnecting --> Connected: recovered
    Reconnecting --> Disconnected: retries exhausted
    Connected --> NotConnected: user clicks Disconnect / Stop on the phone
    Disconnected --> Connecting: device seen again (auto) / user retry
    Error --> NotConnected: user dismisses / fixes cause
```

| State | Meaning for the user | Tray icon |
|---|---|---|
| **Not connected** | App is idle; devices may be listed | grey |
| **Pairing** | Waiting for a wireless pairing to finish | blue (pulsing) |
| **Connecting** | Installing/starting the companion app and the camera | yellow |
| **Connected** | Camera is live; apps can use it | green |
| **Reconnecting** | Lost the link; retrying automatically | yellow (pulsing) |
| **Disconnected** | Was connected, lost the phone, gave up retrying | orange |
| **Error** | Needs user action; the message explains what to do | red |

Rules:
- Only `core` changes state. UI and tray subscribe and render.
- Every state carries a human-readable `detail` (e.g. *"Accept the USB debugging prompt on your phone"*).
- Reconnect backoff: 1s, 2s, 4s, 8s, then 15s (max 2 min), and immediately when `track-devices` reports the device back.

## 6. Virtual camera behavior
- The camera is registered **while the app runs**, using a session lifetime on Windows. Quitting removes it, which avoids ghost cameras. A watchdog re-registers it if the OS drops it (seen after sleep on Windows).
- When no phone frames are available, the camera serves a **placeholder** image ("PhoneCam Bridge – phone not connected"). Video apps never hang or error.
- Advertised formats: 1280×720 and 1920×1080 at 30 fps, NV12. Phone frames are scaled or letterboxed if they don't match.
- **On demand ([ADR 0009](decisions/0009-camera-on-demand.md)):** the camera source reports `consumer_active`. `core` sends `StartVideo` when an app opens the webcam, and `StopVideo` 5 s after the last app closes it. Connected but unused, the phone camera and encoder are off. The status detail says which ("Ready" / "Camera on").
- **Live settings:** lens (`SwitchCamera`), quality (`StartVideo` again) and rotation (desktop-side) change without reconnecting.
- **No blank gaps:** `core` keeps the last frame it sent. If no new frame comes for 250 ms (during a lens switch or an encoder restart), it sends that frame again, so apps see a still picture instead of the placeholder. When the session ends, the frame is dropped and the placeholder returns.
- **Pause:** a user flag in `core`, alongside the connection state (not a state itself), and not saved. While paused the phone camera is off (`StopVideo` right away, with no 5 s grace) and apps keep getting the held frame. It stays paused across reconnects until the user resumes. The Pause control is in the window and the tray.
- Frames are rotated (Auto from the phone's sensor and orientation, or a fixed 0/90/180/270) and **letterboxed**, never stretched, into the size the app asked for.

## 6b. Photos and recording ([ADR 0012](decisions/0012-captures-camera-and-screen.md))
- **Camera** (tray menu and window, while connected): *Take photo* saves the upright picture as PNG; *Record* encodes it to H.264 `.mp4`. `crates/core/src/capture.rs` gets each upright frame from the session (before it's fitted to the app's size) and keeps the phone camera on while a photo or recording waits for frames. A photo while paused uses the held frame.
- `Recorder` trait in `crates/stream/src/record`: Windows Media Foundation Sink Writer (hardware encoder when there is one); macOS AVAssetWriter and Linux FFmpeg later. It runs on its own thread behind a 2-frame channel (late frames are dropped). The first frame fixes the size; frames from another lens or rotation are letterboxed into it.
- **Phone screen** (the phone-buttons bar: 📷 screenshot, ⏺ record, 📁 open folder): *Screenshot* is `adb exec-out screencap -p`. *Record* restarts the screen view's scrcpy in place with `--record`, and stops it by closing its window (Ctrl+C as a fallback), so scrcpy finishes the file, then reopens the plain view. Only one scrcpy (one phone encoder) ever runs per phone. Every change to a view runs on that view's docking thread, which first lets the toolbar go of the scrcpy window.
- Recording is a flag **alongside** the connection state, not a state itself. The tray shows a red dot while the camera or a screen is recording. *Show last capture* in the tray opens the folder with the file selected.
- It is user-started only. Videos go to the OS Videos folder and photos and screenshots to Pictures, or to folders picked under **Saving** in the window (`captures.json` in the app config folder), as `PhoneCam_YYYY-MM-DD_HH-MM-SS.*` (screen: `PhoneCam_Screen_…`).
- It auto-stops if free disk space drops below 1 GB or the connection is lost. The file is always finalized.

## 6b2. Start at sign-in and updates (app shell)
- **Start with Windows** (opt-in checkbox, `tauri-plugin-autostart`): adds a per-user sign-in entry that runs the app with `--hidden --connect`. The app then starts in the tray and connects if exactly one phone becomes ready within 60 s.
- **Updates** ([ADR 0011](decisions/0011-app-updates-from-github-releases.md)): checks `latest.json` on the latest GitHub release. Installing happens only after the user clicks.

## 6c. What ships in the release
Everything needed is inside the installer. Nothing else is installed on the PC ([ADR 0008](decisions/0008-self-contained-release-and-no-disk-writes.md)):
the desktop app, `adb` (pinned), the companion APK, the virtual camera component, and scrcpy for the optional screen view ([ADR 0010](decisions/0010-screen-view-with-bundled-scrcpy.md)). Codecs come from the OS (Linux bundles FFmpeg in the AppImage).

## 6d. Screen view and camera preview
- **Show screen** (app shell, `app/src-tauri/src/screen.rs`): runs bundled scrcpy for one phone with `ADB` set to our adb, plus an optional phone-buttons window docked to the scrcpy window. Not part of the connection state machine: it works for any listed phone, connected or not.
- **View options** (`ViewOptions`): *phone screen off* (`--turn-screen-off --stay-awake`; scrcpy's helper on the phone restores the screen and the stay-awake setting when the view ends, even if it is killed) and *always on top* (`--always-on-top`). The window's settings choose them for new views and switch open ones; 📴 and 📌 on the phone-buttons bar switch them too, and the settings follow. On top switches at once (`SetWindowPos`, the toolbar follows); screen off reopens the view in place, so it is refused while the screen is recording.
- **Preview camera** (UI): opens the "PhoneCam Bridge" camera with getUserMedia, exactly as another app would, so it also wakes the phone camera (on demand). It closes when the window is hidden.

## 7. Errors users will hit (and what we say)
| Cause | Detection | Message |
|---|---|---|
| USB debugging not authorized | device state `unauthorized` | "Tap **Allow** on your phone's USB debugging prompt." |
| Android < 10 | `getprop ro.build.version.sdk` < 29 | "PhoneCam Bridge needs Android 10 or newer." |
| App install blocked (Xiaomi/Oppo/Vivo) | `INSTALL_FAILED_USER_RESTRICTED` | "Turn on **Install via USB** in Developer options, then retry." |
| Camera in use on phone | companion `Error{camera_busy}` | "Another app on the phone is using the camera." |
| Companion can't start the camera (locked phone, Android 11+) | no `HelloAck` / `Error{camera_denied}` | "Unlock your phone and try again." |
| Android 10 Wi-Fi mode lost after phone reboot | remembered IP refuses on 5555 | "Phone restarted — plug in USB once and click **Enable Wi-Fi mode**." |
| Another adb version running | adb server version mismatch | "Another adb (e.g. Android Studio) is running…" and an option to reuse it |
| Windows 10 | OS build < 22000 | "Virtual camera needs Windows 11." |
| Windows "N" edition | Media Foundation missing | "Install the free Media Feature Pack from Windows Settings → Optional features." |
| Low disk while recording | free space < 1 GB | "Recording stopped: the disk is almost full." (the file is kept; *Show in folder*) |

## 8. Security and privacy
- Everything stays local: adb over USB, or the LAN (Wireless debugging with TLS pairing on Android 11+; `adb tcpip` on Android 10).
- We never enable `adb tcpip 5555` silently. It is an explicit **Enable Wi-Fi mode** action with a trusted-network warning, and it can be turned off (`adb usb`).
- The companion app opens **no network port**. It is reachable only through adb, and it shows a persistent notification while the camera is on.
- The APK signing key is never committed.
- The adb RSA key stays in the user's standard adb key location. We don't copy or upload it.
- The shared memory section's ACL allows only the current user and the camera service.
- No telemetry. Logs are local text (`<data dir>/logs`), rotated and capped at 5 MB, and reachable via tray → *Open logs*. Video frames are never logged.

## 9. Testing strategy
- **Unit:** state machine transitions, packet demuxer, settings, backoff. All use fakes for adb and vcam.
- **Android:** unit tests for protocol framing; instrumented tests on an emulator for the service lifecycle.
- **Fixture replay:** a recorded companion stream file served by a fake TCP "device", so tests run in CI without a phone.
- **Integration (manual matrix):** Windows Camera app, Teams, Zoom, Chrome (Meet), OBS × USB / Wi-Fi × 720p / 1080p × **Android 10, 12, 14+**.
- **Soak:** 1-hour stream, plus a sleep/resume cycle and a Wi-Fi toggle.

## 10. Glossary
- **adb** — Android Debug Bridge. A PC-side server that talks to phones over USB or TCP.
- **Wireless debugging** — Android 11+ feature: adb over Wi-Fi with TLS pairing and mDNS advertisement.
- **Wi-Fi mode / `adb tcpip`** — older way to run adb over Wi-Fi. Must be enabled over USB, and is turned off when the phone reboots. Our Android 10 path.
- **Companion app** — our small Android app that captures and encodes the camera. Installed and controlled by the desktop over adb.
- **Foreground service** — an Android background task with a visible notification. Required for camera use when no screen is shown.
- **NV12** — a common raw YUV 4:2:0 frame format used by cameras and video APIs.
- **Frame Server** — the Windows service that hosts camera sources and shares them among apps.
- **Media source** — a COM component that produces video for Media Foundation. Our Windows "camera".
