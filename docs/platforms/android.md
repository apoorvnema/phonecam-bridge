# Android companion app

**Supports:** Android 10 (API 29) → latest. `minSdk 29`, `targetSdk` = latest stable.
**Lives in:** `android/` (Kotlin, Gradle). Package id: `io.github.apoorvnema.phonecambridge`.
**Why it exists:** [ADR 0006](../decisions/0006-companion-android-app.md). Before Android 12, a process started from the adb shell can't open the camera, so a real app has to do it.

## What the user sees
Nothing to set up by hand. The desktop app installs, updates and starts the companion over adb.
While connected, the phone shows a **"PhoneCam Bridge is using the camera"** notification with a **Stop** button. Android requires this, and it's also good for privacy. It uses a silent channel at *default* importance (`camera_in_use`), because low-importance notifications get folded away on some phones. On MIUI, the per-app notification filter may still put it in the "unimportant" section.

**Stop** really stops: the phone sends `Error{code:"stopped_by_user"}`, hangs up and releases the camera, and the desktop shows "Stopped from the phone" **without reconnecting**.
The app has no launcher UI beyond a small "connect from your PC" info screen.

## Connect sequence (desktop side, `crates/stream`)
```mermaid
sequenceDiagram
    participant D as Desktop app
    participant A as adb
    participant P as Companion app

    D->>A: pm list packages --show-versioncode io.github.apoorvnema.phonecambridge
    alt missing or older than bundled APK
        D->>A: install -r -g phonecam-bridge.apk   (-g grants CAMERA)
    end
    D->>A: shell am start -n .../.StartActivity   (starts the camera foreground service)
    D->>A: forward tcp:<free port> localabstract:phonecam_bridge
    D->>P: Hello { protocol: 2 }
    P-->>D: HelloAck { protocol: 2, app_version, cameras[] }
    Note over D,P: Connected. Camera stays OFF until an app opens the webcam.
    D->>P: StartVideo { camera_id, 1280x720, 30 fps, 6 Mbps }   (an app opened "PhoneCam Bridge")
    P-->>D: StreamInfo { width, height, rotation, facing } then Video packets, Orientation…
    D->>P: StopVideo   (no app for 5 s: camera off, session stays)
    D->>P: StopVideo + hang up   (Disconnect: the service stops and releases everything)
```

## Inside the app
| Part | Job |
|---|---|
| `StartActivity` | Transparent and closes instantly. Starts `CameraService` from the foreground, which Android 11+ requires for camera access. |
| `CameraService` | Foreground service, `foregroundServiceType="camera"`. Owns the socket and the camera session. |
| Camera | **Camera2** API → encoder input `Surface`. CameraX is avoided because it needs a lifecycle owner and adds weight. |
| Encoder | `MediaCodec` H.264 (Baseline/Main), hardware, low-latency hints where supported, keyframe every 2 s |
| Socket | `LocalServerSocket("phonecam_bridge")` (abstract namespace). Reached through `adb forward` over USB **and** adb-over-Wi-Fi. |

The app never opens a network port itself. All traffic goes through adb.

## Wire protocol v2
Every message: `[type: u8][length: u32 BE][payload]`.

| type | Direction | Payload |
|---|---|---|
| `0x01` Control | both | UTF-8 JSON, e.g. `{"t":"Hello","protocol":1}` |
| `0x02` Video | phone → PC | `[flags: u8][pts_us: u64 BE][H.264 Annex-B bytes]` — flags bit0 = codec config (SPS/PPS), bit1 = keyframe |

Control messages:
| Message | Direction | Fields |
|---|---|---|
| `Hello` | PC → phone | `protocol`, `desktop_version` |
| `HelloAck` | phone → PC | `protocol`, `app_version`, `cameras: [{id, facing, sizes[], fps[]}]` |
| `StartVideo` | PC → phone | `camera_id`, `width`, `height`, `fps`, `bitrate`. Sent again while streaming, it restarts the encoder in place (quality change without reconnecting; ~3–5 s on the test phone). |
| `StreamInfo` | phone → PC | actual `width`, `height`, `rotation` (the sensor orientation: 0/90/180/270), `facing` |
| `SwitchCamera` | PC → phone | `camera_id` (no reconnect needed) |
| `StopVideo` | PC → phone | Camera off; the session stays open |
| `Orientation` (v2) | phone → PC | `degrees`: how the phone is held (0/90/180/270, from `OrientationEventListener`), sent on change while streaming |
| `Error` | phone → PC | `code` (`camera_busy`, `camera_denied`, `encoder_failed`, `stopped_by_user` (v2: don't reconnect)…), `message` |

Rules:
- **`protocol` mismatch** → the desktop reinstalls its bundled APK and retries once.
- Any protocol change: bump `PROTOCOL_VERSION` in both `android/` and `crates/stream`, and update this table.
- The desktop rotates frames (`crates/stream/src/nv12.rs`) and letterboxes them into the size the app asked for. Rotation **Auto** = Android's photo formula: back `(sensor + held) % 360`, front `(sensor − held) % 360`. Manual 0/90/180/270 overrides it.
- v1 → v2 (2026-12-09): added `Orientation`, `facing` in `StreamInfo`, the `stopped_by_user` code, and `StopVideo` keeping the session. The companion `versionCode` went to 3, so the desktop updates older installs automatically.

## Version gotchas (Android 10 → latest)
| Version | Gotcha | Handling |
|---|---|---|
| 10 | No Wireless debugging | Wi-Fi uses `adb tcpip` set up over USB ([ADR 0007](../decisions/0007-wifi-on-android-10.md)) |
| 11+ | Camera in a foreground service needs the service **started while the app is in the foreground** | Start it via `StartActivity` |
| 13+ | Notification permission (`POST_NOTIFICATIONS`) | Granted by `install -g`. A missing notification doesn't block the service. |
| 14+ | `FOREGROUND_SERVICE_CAMERA` permission is required; stricter background-start rules | Declare it; always start through `StartActivity` |
| Locked phone | Starting an activity behind the lock screen may not count as "foreground" | **Spike S1b**: test locked vs unlocked on 10/12/14. Fallback: ask the user to unlock. |
| Xiaomi / Oppo / Vivo | `adb install` is blocked unless "Install via USB" is on; Play Protect may ask to scan | Detect `INSTALL_FAILED_USER_RESTRICTED` and show how to enable it |
| Aggressive OEM battery savers | They may kill the service | Ask the user to exempt the app from battery optimization (link to settings) |

## Security
- `CameraService` only accepts socket clients whose peer uid is **2000 (shell, i.e. adb) or 0 (root)**. Other apps on the phone can connect to the abstract socket, but they are refused.
- `StartActivity` is exported, because `am start` from the shell needs that. Starting it only shows the notification and opens the socket; no camera is used until an adb client sends `StartVideo`.
- One desktop session per service start. When the desktop disconnects, the service stops and releases the camera and notification.

## S1 results (Android 10)
Reference device: an Android 10 / API 29 phone. Tested 2026-12-08.
| Check | Result |
|---|---|
| `adb install -r -g` | Works with no phone prompts. `CAMERA: granted=true`. |
| Cameras reported | `0` back (sensor 90°), `1` front (sensor 270°). Sizes up to 1920×1080; fps 15/20/24/30. |
| 1280×720 @ 30 | Steady **30.0 fps**, about 5.7 Mbit/s, keyframe every 2 s. SPS/PPS arrive in the first config packet. |
| Time to first frame | 0.38 s warm, 1.6 s cold (first launch after install) |
| `SwitchCamera` | Works live; a new `StreamInfo` (rotation 270) is followed by fresh SPS/PPS. |
| Disconnect | Service stops itself; camera and notification released |
| AE fps ranges | `[15,15] [20,20] [24,24] [7,30] [30,30]`. We pick the fixed `[30,30]`. |

Note: frames arrive in **sensor orientation** (landscape for these sensors), and `rotation` tells the desktop how the sensor is mounted. The front camera also needs a horizontal mirror for a natural "selfie" view; the desktop handles that.

## Release signing
- Release APKs are signed with a keystore that is **never committed**. It lives outside the repo or in CI secrets.
- The desktop installer bundles the signed APK. `versionCode` must increase with each desktop release that changes the app.
