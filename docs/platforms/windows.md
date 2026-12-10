# Windows (Phase 1)

**Target:** Windows 11 (build 22000+). Windows 10 is not supported because it lacks the virtual camera API.

## How the camera is "official" without a driver
Windows 11 added `MFCreateVirtualCamera` (`mfvirtualcamera.h`). An app registers a **software camera** backed by a **media source**, a user-mode COM DLL that we write. Windows' **Frame Server** service loads the DLL and exposes it to every app like a physical webcam. Media Foundation, DirectShow-based apps via the Frame Server bridge, browsers and UWP all see it.

No kernel driver and no test-signing. The installer only registers a COM DLL once, with admin rights.

```mermaid
sequenceDiagram
    participant App as PhoneCam Bridge app
    participant MF as Media Foundation
    participant FS as Frame Server service (LocalService)
    participant DLL as Our media source DLL
    participant Zoom as Zoom / Teams

    App->>MF: MFCreateVirtualCamera(Software, Session lifetime, CLSID)
    App->>MF: IMFVirtualCamera::Start()
    Zoom->>FS: open camera "PhoneCam Bridge"
    FS->>DLL: CoCreateInstance(CLSID), start stream
    DLL->>DLL: create shared memory + events
    App->>DLL: write NV12 frames into shared memory
    DLL->>FS: IMFSample per frame (or placeholder)
    FS->>Zoom: video
```

## Key settings
| Setting | Value | Why |
|---|---|---|
| Type | `MFVirtualCameraType_SoftwareCameraSource` | The only type available |
| Lifetime | `MFVirtualCameraLifetime_Session` | The camera exists only while the app runs, so no ghost cameras |
| Access | `MFVirtualCameraAccess_CurrentUser` | No admin needed at runtime |
| Friendly name | `PhoneCam Bridge` | What users see in camera pickers |
| Formats | NV12 1280×720@30, 1920×1080@30 | NV12 is native; avoids conversions |

## The media source DLL (`native/windows-vcam`, C++)
| File | Role |
|---|---|
| `dllmain.cpp` | COM exports, `regsvr32` registration (HKLM), the `IMFActivate` Frame Server creates, diagnostics log |
| `MediaSource.*` | `IMFMediaSourceEx` + `IMFGetService` + `IKsControl` (stub) + `IMFSampleAllocatorControl`. Live source with one stream, NV12 **1280×720** (default) or **1920×1080** at 30 fps |
| `MediaStream.*` | `IMFMediaStream2`: one sample per `RequestSample`, **paced to 30 fps**, filled from shared memory or the placeholder |
| `FrameChannel.*` | Creates and reads the shared section; draws the placeholder (dark slate with a sweeping bar) |
| `SharedFrames.h` | The shared-memory contract (mirrored in `crates/vcam/src/shared.rs`) |

- Runs **inside the Frame Server service process** (LocalService), not in our app. Hence the shared memory ([ADR 0004](../decisions/0004-shared-memory-frame-transport.md)).
- Uses **Frame Server's sample allocator** (`IMFSampleAllocatorControl`) and falls back to its own.
- Static C runtime: it depends only on system DLLs (`mfplat`, `advapi32`, `ole32`, `shell32`, `kernel32`).
- Keep it **small and dumb**: no networking, no decoding, no adb. All logic stays in Rust.
- Windows shows it to apps as **"PhoneCam Bridge (Windows Virtual Camera)"**; it adds the suffix itself.

## Shared memory contract (v1)
Name: `Global\PhoneCamBridge.Frames.v1`. Size: 64-byte header + 3 × 3,110,400 bytes (1080p NV12).

| Offset | Field | Written by | Notes |
|---|---|---|---|
| 0 | `magic` u32 = `"PCBR"` | DLL | set when the DLL creates the section |
| 4 | `version` u32 = 1 | DLL | bump on any layout change |
| 8 / 12 | `width` / `height` u32 | app | size of the published frame |
| 16 | `format` u32 (1 = NV12) | app | tightly packed: Y plane, then interleaved UV |
| 20 | `latest` u32 | app | index (0..2) of the newest complete buffer |
| 24 | `seq` u64 | app | frames published so far |
| 32 | `producer_heartbeat_ms` u64 | app | `GetTickCount64()` at the last publish |
| 40 | `consumer_active` u32 | DLL | 1 while an app streams the camera |
| 44 / 48 | `consumer_width` / `consumer_height` u32 | DLL | the size the app asked for; the producer sends frames at this size |
| 64 | 3 × frame buffers | app | triple buffering |

- **Producer (app):** writes into buffer `(latest + 1) % 3`, then publishes `latest`, `seq` and the heartbeat with release ordering.
- **Consumer (DLL):** on each `RequestSample`, copies `latest` if the heartbeat is under 1 s old and the size matches the stream. Otherwise it draws the placeholder. If `seq` advanced by 2 or more during the copy, the frame is discarded.
- No events or locks: neither side ever waits for the other.
- **Who creates it (verified in S3):** the **DLL** creates the section, because Frame Server holds `SeCreateGlobalPrivilege` and a normal user process doesn't. The app opens it and retries until it exists, which is once an app has opened the camera. DACL: `SY`, `LS`, `BA` and `IU` (interactive users).

## S2 / S3 results
Tested 2026-12-08 on Windows 11 build 26300 with `phonecam-cli vcam` (host) + `phonecam-cli vcam-probe` (opens the camera through a Source Reader, like apps do):
| Check | Result |
|---|---|
| Camera registered by `MFCreateVirtualCamera` (session lifetime, current user, no admin) | ✅ listed as "PhoneCam Bridge (Windows Virtual Camera)"; removed when the host exits |
| Frame Server loads the DLL and starts the stream | ✅ uses Frame Server's allocator |
| S2: no producer | ✅ 60/60 frames are the placeholder, **30.3 fps** |
| S3: producer feeding a test pattern, 720p | ✅ 88/90 frames from our process (the first 2 are the placeholder until the host notices the app) |
| S3: 1080p request | ✅ 56/60 frames from our process; the host saw the size change through `consumer_width/height` |
| Pacing | Before the fix, the source served ~760 fps on demand. `RequestSample` now waits for each 1/30 s slot. |

## Developer workflow
```powershell
cmake -S native/windows-vcam -B native/windows-vcam/build -G "Visual Studio 17 2022" -A x64
cmake --build native/windows-vcam/build --config Release
scripts/dev-register-vcam.ps1                    # UAC prompt; copies to Program Files, regsvr32, enables log
cargo run -p phonecam-cli -- vcam --seconds 120  # camera exists while this runs; open the Camera app
cargo run -p phonecam-cli -- vcam-probe          # automated check (run while `vcam` is running)
```
- **Frame Server keeps the DLL loaded.** The register script stops the `FrameServer` service before replacing the file. Re-run it after every DLL rebuild.
- Diagnostics: `%ProgramData%\PhoneCamBridge\logs\vcam.log` (only written if that folder exists, capped at 1 MB). Undo everything with `scripts/dev-register-vcam.ps1 -Unregister`.
- `cmake` ships with the VS Build Tools: `…\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe`.

## Install / uninstall
- **Installer** (NSIS, per machine, admin once; `app/src-tauri/windows/installer-hooks.nsh`): stops Frame Server (it keeps the DLL loaded, which blocks upgrades), installs the DLL as `$INSTDIR\vcam\phonecam_bridge_vcam.dll` in Program Files, and runs `regsvr32` (HKLM COM registration, so Frame Server can find the CLSID).
- **Uninstaller:** stops Frame Server, `regsvr32 /u`, deletes files.
- **Portable exe** (one file, `--features portable`, `app/src-tauri/src/portable.rs`): adb, the companion APK and the DLL are embedded and unpacked to `%LOCALAPPDATA%\PhoneCamBridge\portable\<version>\`. If the camera CLSID isn't registered (or its DLL is missing), the app relaunches itself elevated (one UAC prompt) to copy the DLL to `%ProgramFiles%\PhoneCam Bridge\camera\` and `regsvr32` it. `phonecam-bridge.exe --unregister-camera` removes it. A DLL in a user folder may not be readable by Frame Server (LocalService).
- The app itself always runs unelevated.

## Decode and record with built-in Windows components
- **Decode:** Media Foundation H.264 decoder MFT, output NV12 (`crates/stream/src/decode/win.rs`). It runs in software today, with low-latency mode on; D3D11 hardware decoding is a later optimization. No FFmpeg. The decoder's padded coded size (e.g. 1088 rows) is cropped to the size the phone announced.
- **Record:** `IMFSinkWriter` to `.mp4`, NV12 in, H.264 out, with `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` so the GPU encoder is used when present (`crates/stream/src/record/win.rs`). Used only while the user records ([ADR 0012](../decisions/0012-captures-camera-and-screen.md)).
- **Stopping a screen recording:** scrcpy finishes its `.mp4` only when it quits normally. Killed, it leaves the video data without the index (`moov`), and the file won't play. The app posts `WM_CLOSE` to scrcpy's window (what its close button does). Ctrl+C is only the fallback: the app runs itself as `--send-ctrl-c <pid>` to attach to scrcpy's hidden console. This isn't reliable, because Ctrl+C handling is inherited and can be switched off by whatever launched the app (seen when started from a background shell). scrcpy is killed if it is still running after 10 s.
- **Reopening the screen view in place:** the client area's screen position and size (`GetClientRect` + `ClientToScreen`, physical pixels, because the app is DPI-aware) are passed back as `--window-x/-y/-width/-height`. Before scrcpy restarts, the toolbar's owner is cleared (`GWLP_HWNDPARENT` = 0), because Windows destroys owned windows with their owner.
- **Choosing capture folders:** Windows' own folder picker (`IFileOpenDialog` with `FOS_PICKFOLDERS`), on its own STA thread. No dialog plugin.
- **USB:** adb uses Windows' built-in WinUSB driver, which most modern phones bind to automatically. The Android 10 test phone works over USB.

## Windows-specific gotchas
- **mDNS discovery (the Android 11+ list) can be blocked by Windows Firewall.** Seen 2026-12-09: on a network set to *Public*, Block rules for `adb.exe` stop adb from receiving the phone's mDNS announcements, so `adb mdns services` stays empty. Pairing **with a code** (IP:port + code typed by the user) and connecting by IP don't need mDNS, so the UI always offers them. The app never changes firewall settings; users can set the network to Private instead.
- **The camera can vanish while the app runs.** Seen 2026-12-09: after the PC slept, Windows stopped listing the session-lifetime camera, though the app kept running. `core` checks every 10 s (`VirtualCamera::is_listed`, a device enumeration) and registers a new camera if it's gone. Apps have to reopen the camera after that.
- **Windows N editions** have no Media Foundation until the free *Media Feature Pack* is installed. Detect it and explain this.
- Some apps cache the camera list at launch. Tell users to restart the app if the camera doesn't appear.
- Windows camera privacy settings (*Settings → Privacy → Camera*) apply to virtual cameras too.
- Antivirus may flag new unsigned DLLs. Code signing is strongly recommended for M7.
- `adb.exe` from Android Studio may be running with a different version. Detect it and offer to reuse that server.
