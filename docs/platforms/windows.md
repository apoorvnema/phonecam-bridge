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
- Implements `IMFMediaSourceEx`, `IMFMediaStream2`, `IKsControl` (stub) and `IMFGetService`. It is modeled on Microsoft's virtual camera sample and the open-source *VCamSample*.
- Runs **inside the Frame Server process**, not in our app. Hence the shared memory ([ADR 0004](../decisions/0004-shared-memory-frame-transport.md)).
- If no fresh frame has arrived for more than 1 s, it serves the embedded placeholder image.
- Writes `consumer_active = 1` into the shared header while streaming.
- Keep it **small and dumb**: no networking, no decoding, no adb. All logic stays in Rust.

## Shared memory contract (v1)
Name: `Global\PhoneCamBridge.Frames.v1` plus event `Global\PhoneCamBridge.FrameReady.v1`.

| Offset | Field | Notes |
|---|---|---|
| 0 | `magic` u32 = `'PCBR'` | sanity check |
| 4 | `version` u32 = 1 | bump on any layout change |
| 8 | `width`, `height` u32 | current frame size |
| 16 | `format` u32 (1 = NV12) | |
| 20 | `latest` u32 | index (0..2) of the newest complete buffer |
| 24 | `seq` u64 | increments per frame |
| 32 | `producer_heartbeat_ms` u64 | app's last write time |
| 40 | `consumer_active` u32 | set by the DLL |
| 64 | 3 × frame buffers | triple buffering, each sized for max 1920×1080 NV12 |

The producer writes into a buffer that isn't `latest`, then atomically publishes `latest` and signals the event. The consumer always reads `latest`. Neither side blocks the other.

**To verify in spike S3:** whether the Frame Server side must create the `Global\` objects (services hold `SeCreateGlobalPrivilege`; normal user processes may not) with a DACL granting the interactive user write access. The current plan is that the **DLL creates** the section and the app **opens** it, retrying until it exists.

## Install / uninstall
- Installer (admin, once): copy the DLL to `Program Files`, run `regsvr32` (HKLM COM registration, so the Frame Server can find the CLSID).
- Uninstaller: `regsvr32 /u`, delete files.
- The app itself always runs unelevated.

## Decode and record with built-in Windows components
- **Decode:** Media Foundation H.264 decoder MFT (hardware via DXVA/D3D11), output NV12. No FFmpeg.
- **Record:** `IMFSinkWriter` to `.mp4` with the H.264 stream passed through (no re-encode). Used only in Recording mode.
- **USB:** adb uses Windows' built-in WinUSB driver, which most modern phones bind to automatically. The Android 10 test phone works over USB.

## Windows-specific gotchas
- **Windows N editions** have no Media Foundation until the free *Media Feature Pack* is installed. Detect it and explain this.
- Some apps cache the camera list at launch. Tell users to restart the app if the camera doesn't appear.
- Windows camera privacy settings (*Settings → Privacy → Camera*) apply to virtual cameras too.
- Antivirus may flag new unsigned DLLs. Code signing is strongly recommended for M7.
- `adb.exe` from Android Studio may be running with a different version. Detect it and offer to reuse that server.
