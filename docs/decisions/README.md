# Architecture Decision Records (ADRs)

An ADR is a short note recording **one important decision**: the context, the choice, and the consequences.
They explain *why* the code looks the way it does, so nobody has to re-argue settled questions.

| # | Decision | Status |
|---|---|---|
| [0001](0001-use-scrcpy-server-on-phone.md) | Use scrcpy-server on the phone (no companion app) | Superseded by 0006 |
| [0002](0002-rust-and-tauri-desktop-app.md) | Rust + Tauri v2 for the desktop app | Accepted |
| [0003](0003-windows-media-foundation-virtual-camera.md) | Windows: Media Foundation virtual camera | Accepted |
| [0004](0004-shared-memory-frame-transport.md) | Shared memory between app and camera source | Accepted (verified in S3) |
| [0005](0005-device-discovery.md) | Discover devices via adb track-devices + mDNS | Accepted (extended by 0007) |
| [0006](0006-companion-android-app.md) | Companion Android app, auto-installed over adb (Android 10+) | Accepted |
| [0007](0007-wifi-on-android-10.md) | Wi-Fi on Android 10 via `adb tcpip` set up over USB | Accepted |
| [0008](0008-self-contained-release-and-no-disk-writes.md) | Self-contained release, OS built-in codecs, no disk writes unless recording | Accepted |
| [0009](0009-camera-on-demand.md) | Phone camera on demand; "Connected" means the session is up | Accepted |
| [0010](0010-screen-view-with-bundled-scrcpy.md) | Screen view with a bundled scrcpy and a docked phone-buttons bar | Accepted |
| [0011](0011-app-updates-from-github-releases.md) | App updates from GitHub releases, installed on a click | Accepted |
| [0012](0012-captures-camera-and-screen.md) | Photos and recordings of the camera (re-encoded) and the phone screen (scrcpy) | Accepted |
| [0013](0013-phone-files-over-adb.md) | Phone files over adb: browse, copy to and from the PC, move, rename, delete | Accepted |

## Writing a new ADR
Copy [template.md](template.md) to `NNNN-short-title.md` with the next number. Keep it under one page.
Never edit an accepted ADR's decision. Write a new ADR that **supersedes** it and update both statuses.
