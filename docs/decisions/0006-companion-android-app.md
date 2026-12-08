# 0006 — Companion Android app, installed automatically over adb

- **Status:** Accepted (supersedes [0001](0001-use-scrcpy-server-on-phone.md))
- **Date:** 2026-12-08

## Context
**Android 10 support is mandatory**, because the owner's own test phone runs Android 10. scrcpy's camera mode (ADR 0001) only works on Android 12+, since older Android doesn't let an adb-shell process open the camera. Only a real app with the `CAMERA` permission can do it on Android 10 and 11.

**Verified on the reference device** (Android 10 / API 29) on 2026-12-08. A probe run through `app_process` as the shell user (uid 2000) tried to open camera 0 and was rejected by the camera service:
`E CameraService: Permission Denial: can't use the camera pid=…, uid=2000`, using both the `com.android.shell` and `android` package names.
The shell package holds `MANAGE_CAMERA` but not `CAMERA`, so a no-app approach can't open the camera on this phone.

## Decision
Build a small **Kotlin companion app** (`android/`, `minSdk 29`) that captures with Camera2, encodes H.264 with MediaCodec, and serves the stream on an abstract local socket. The desktop app **installs, updates (`adb install -r -g`), starts and controls it over adb**, so the user never installs it by hand. We use this **one path on every Android version**. Spec: [platforms/android.md](../platforms/android.md).

## Alternatives considered
- **Hybrid: scrcpy on 12+, companion on 10–11** — two pipelines, two protocols, twice the testing. No user benefit, because the companion works on 12+ too.
- **Distribute via Play Store** — slower iteration, store policies, and the user must install manually. It might be added later as an *extra* channel.
- **Screen-capture the phone's built-in camera app (no install; display capture from the shell is allowed on Android 10)** — the phone screen must stay on and unlocked, the camera UI, notifications and pop-ups end up in the video, resolution is capped by the screen's viewfinder area, and OEM camera apps time out. Rejected as the main path. Could be an opt-in "no-install mode" later.

## Consequences
- ➕ Works on Android 10 → latest with one code path.
- ➕ We own the protocol: live camera switching, start/stop on demand (F12), and clear error codes.
- ➖ An app is installed on the phone, though automatically. Some OEMs block `adb install` until "Install via USB" is enabled.
- ➖ We maintain Android code and must handle foreground-service rules across versions.
- ➖ We need an APK signing key, kept out of the repo.
- No scrcpy dependency, and no scrcpy license to ship.
