# Roadmap

Each milestone has **acceptance criteria**. It's done when every box is checked.
Tick boxes as work lands so humans and agents can see progress at a glance.

## Phase 0 — Spikes (prove the risky parts first)
Throwaway code goes in `spikes/`. The goal is to learn, not to polish. Write findings back into the docs.

- [ ] **S1 — Phone camera over adb.** Push scrcpy-server, start it with `video_source=camera`, and save the stream to `out.h264`. It plays in VLC/ffplay.
- [ ] **S2 — Windows virtual camera.** A minimal media source DLL + `MFCreateVirtualCamera` shows a test pattern in the Windows Camera app and in Teams/Zoom.
- [ ] **S3 — Frames into the camera.** A separate process writes frames to shared memory and the S2 camera displays them. Confirm the ACL / `Global\` namespace approach (see [ADR 0004](decisions/0004-shared-memory-frame-transport.md)).
- [ ] **S4 — Discovery.** List USB devices via `track-devices` and wireless devices via mDNS. Pair with a code, then connect.

Exit: all four work on one Windows 11 machine with one Android 12+ phone.

## Phase 1 — Windows 11 (MVP)

### M1 — Scaffold
- [ ] Cargo workspace (`crates/*`, `app/src-tauri`) + Tauri v2 + Svelte UI builds.
- [ ] `scripts/fetch-third-party` downloads the pinned `scrcpy-server` and `adb` and verifies their SHA-256.
- [ ] CI: fmt, clippy, tests on Windows (and Linux for platform-agnostic crates).

### M2 — Devices
- [ ] Real-time USB device list (plug/unplug, unauthorized, offline).
- [ ] Wireless devices discovered via mDNS and shown separately.
- [ ] Pair with a 6-digit code; pair with a QR code.
- [ ] Remembered devices persist across restarts.

### M3 — Stream
- [ ] Connect starts scrcpy-server and decodes frames (hardware decode when available).
- [ ] Front/back camera and 720p/1080p selection.
- [ ] Demuxer and session logic unit-tested with recorded fixtures.

### M4 — Virtual camera
- [ ] "PhoneCam Bridge" appears in the Camera app, Teams, Zoom, Chrome and OBS while the app runs.
- [ ] Placeholder image shown when the phone is not connected.
- [ ] Camera disappears cleanly when the app quits (no ghost camera).

### M5 — Tray and states
- [ ] All states from ARCHITECTURE §5 shown in the tray icon, tooltip and window.
- [ ] Close-to-tray, restore from the tray, single instance, start at login (opt-in).
- [ ] Tray menu: Show, Connect/Disconnect, Front/Back, Start at login, Open logs, Quit.

### M6 — Reliability
- [ ] Auto-reconnect on cable replug, Wi-Fi drop, and PC sleep/resume.
- [ ] Clear error messages for every cause in ARCHITECTURE §7.
- [ ] 1-hour soak with no leaks and no drops on USB.

### M7 — Ship
- [ ] Installer (Tauri bundler, NSIS or WiX) that registers the camera DLL (one-time admin) and unregisters it on uninstall.
- [ ] Code-signed binaries (if a certificate is available).
- [ ] User guide: enabling Developer options, USB and Wireless debugging.
- [ ] Third-party licenses (scrcpy Apache-2.0, adb, FFmpeg LGPL) included.

### M1.x — Nice to have
- [ ] On-demand camera: the phone camera runs only while an app uses the webcam (F12).
- [ ] Live preview in the window.

## Phase 2 — Linux
- [ ] Spike: PipeWire camera node vs v4l2loopback. Check which apps see which (see [platforms/linux.md](platforms/linux.md)).
- [ ] `vcam::linux` backend(s) behind the same trait.
- [ ] Tray works on GNOME (AppIndicator) and KDE.
- [ ] Packages: AppImage + .deb (and Flatpak if PipeWire-only works).

## Phase 3 — macOS
- [ ] CoreMediaIO Camera Extension (Swift) + host app activation flow.
- [ ] Apple Developer ID signing + notarization.
- [ ] `vcam::macos` backend feeding the extension's sink stream.
- [ ] Menu bar icon behavior matches the tray.

## Later / maybe
- Optional companion Android app for phones older than Android 12
- Phone microphone as a virtual mic
- Multiple phones at once (multiple virtual cameras)
