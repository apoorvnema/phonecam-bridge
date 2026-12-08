# 0001 — Use scrcpy-server on the phone (no companion app)

- **Status:** Superseded by [0006](0006-companion-android-app.md), because Android 10 support became mandatory and scrcpy camera capture needs Android 12+.
- **Date:** 2026-12-08

## Context
We need the phone camera as a video stream on the PC. Users shouldn't have to install anything on the phone, and adb is already our transport.

## Decision
Push the open-source **scrcpy-server** (Apache-2.0, by Genymobile) to the phone over adb and start it with `video_source=camera` (supported since scrcpy 2.2). It encodes the camera to H.264 with the phone's hardware encoder and streams it through an adb-forwarded socket. We pin one server version in `third_party/versions.toml`.

## Alternatives considered
- **Our own Android app** — works on older Android and gives full control, but needs a Play Store or APK install, so more friction. Kept as a possible later option.
- **Write our own server jar** — same approach as scrcpy, but we'd re-solve camera, encoder and device quirks it already handles.
- **IP camera apps (RTSP/MJPEG)** — need an app install and are usually Wi-Fi only.

## Consequences
- ➕ Zero phone install; hardware encoding; well-tested on many devices.
- ➖ Requires **Android 12+** for camera capture.
- ➖ The client must match the server version exactly, and its protocol isn't a stable public API. Pin it, and cover the demuxer with fixture tests so version bumps are safe.
- Must ship scrcpy's license and notice.
