# Roadmap

Each milestone has **acceptance criteria**. It's done when every box is checked.
Tick boxes as work lands so humans and agents can see progress at a glance.

## Phase 0 — Spikes (prove the risky parts first)
Throwaway code goes in `spikes/`. The goal is to learn, not to polish. Write findings back into the docs.

- [x] **S1 — Phone camera over adb (Android 10).** ✅ 2026-12-08 on the Android 10 test phone: 1280×720 H.264 at a steady **30.0 fps**, about 5.7 Mbit/s, first frame 0.4 s after connect (1.6 s cold). Live front/back switch works. Findings are in [platforms/android.md](platforms/android.md#s1-results-android-10). A minimal companion app (Camera2 → MediaCodec → local socket), installed with `adb install -g`, started with `am start`, read through `adb forward`. Verify **in memory** (decode and print resolution and fps, or show the frames live in a window). Write no video files.
- [ ] **S1b — Foreground-service rules.** Start the camera with the phone locked and unlocked on Android 10, 12 and 14+ (emulators are fine for 12/14). Record what works in [platforms/android.md](platforms/android.md).
- [x] **S2 — Windows virtual camera.** ✅ 2026-12-08: registered via `MFCreateVirtualCamera`, loaded by Frame Server, placeholder at 30 fps. Verified with an automated Source Reader probe; still to check by eye in Teams/Zoom.
- [x] **S3 — Frames into the camera.** ✅ 2026-12-08: the app feeds NV12 through shared memory and 97% of frames reach the app (the rest are the placeholder before the first push), at 720p and 1080p. The DLL creates the `Global\` section. Details in [platforms/windows.md](platforms/windows.md#s2--s3-results).
- [ ] **S4 — Discovery.** 🟡 2026-12-08: `phonecam-cli wifi` (tcpip → connect, `--off` to revert) and the adb helpers are written and unit-tested. The live test is waiting on the test phone, which had Wi-Fi turned off. List USB devices via `track-devices`. On Android 10: `adb tcpip` → unplug → `adb connect ip:5555` → stream works. On 11+ (if available): mDNS + pairing.

Exit: all of the above work on one Windows 11 machine with the **Android 10** test phone.

**End to end (2026-12-08):** `phonecam-cli webcam` runs the whole path: phone → H.264 → Windows' built-in decoder → shared memory → "PhoneCam Bridge" camera. On the Android 10 test phone over USB: ~28 fps decoded, live phone video seen by a Source Reader at 720p and 1080p (scaled). Rotation isn't applied yet (M3), so a phone held upright looks sideways.

## Phase 1 — Windows 11 (MVP)

### M1 — Scaffold
- [x] Cargo workspace (`crates/*`, `app/src-tauri`) + Tauri v2 + Svelte UI builds.
- [x] `android/` Gradle project builds a debug APK; the desktop build bundles it.
- [x] `scripts/fetch-third-party` downloads the pinned `adb` (platform-tools 37.0.4) and verifies its SHA-256.
- [x] CI: fmt, clippy, tests on Windows (and Linux for platform-agnostic crates); Android unit tests + lint.
- [x] Beyond the scaffold: `crates/core` holds the state machine (unit-tested), the session worker with reconnect backoff, and the tray and window that render it.

M1 results (2026-12-08, Android 10 test phone, USB): `phonecam-bridge --connect` goes Connecting → Connected in ~2 s, and apps get live video at 30 fps. When the companion app is killed, the state goes Reconnecting → Connected in ~2 s. The NSIS installer is 6 MB with the APK and adb inside; the camera DLL isn't included yet (M4).

### M2 — Devices
- [x] Real-time device list via `adb track-devices` (plug/unplug, unauthorized, offline); a reconnect wait ends early when the phone reappears.
- [x] **Fixed IP mode (`adb tcpip 5555`) for every Android version**, not only 10: "Use fixed IP (Wi-Fi)" works over USB or over a Wireless-debugging link; Turn off fixed IP, remembered IPs auto-reconnect (every 15 s), manual IP entry, opt-in network scan (/24, port 5555). A USB session moves to Wi-Fi when the mode is turned on.
- [x] Android 11+ Wireless-debugging phones found with adb's built-in mDNS and listed in "Add a phone over Wi-Fi".
- [x] Pair with a 6-digit code (from the discovered list, or IP:port typed by hand, which needs no mDNS). QR pairing was removed (needs mDNS, unreliable behind Windows Firewall).
- [x] Forget removes the phone from the list (drops its adb connection too); Remember for Wi-Fi phones connected some other way.
- [x] Remembered devices and camera settings persist across restarts (`settings.json` in the app config folder).
- [ ] **Live test still to do:** Wi-Fi mode on the Android 10 phone (Wi-Fi was off during testing), and mDNS pairing on an Android 11+ phone (none available). Unit tests cover the parsers.

### M3 — Companion app + stream
- [x] Companion app: camera foreground service, notification with Stop (now really stops, no reconnect), protocol v2 ([platforms/android.md](platforms/android.md)).
- [ ] Connect auto-installs or updates the companion, starts it, and decodes frames (hardware decode when available).
- [x] Front/back camera switch without reconnecting; 720p/1080p selection; rotation (Auto + manual), all live. Verified on the Android 10 test phone: 829/900 live frames while switching lens twice, quality and rotation once. Auto rotation needs a by-eye check with the phone turned.
- [ ] Works on Android 10, 12 and 14+.
- [ ] Protocol framing and session logic unit-tested with recorded fixtures (both sides).

### M4 — Virtual camera
- [ ] "PhoneCam Bridge" appears in the Camera app, Teams, Zoom, Chrome and OBS while the app runs.
- [ ] Placeholder image shown when the phone is not connected.
- [ ] Camera disappears cleanly when the app quits (no ghost camera).
- [x] Camera comes back if Windows drops it while the app runs (seen after sleep in `v0.1.0-m1`): 10 s watchdog re-registers it. Needs a by-eye check after a real sleep.

### M5 — Tray and states
- [ ] All states from ARCHITECTURE §5 shown in the tray icon, tooltip and window.
- [ ] Close-to-tray, restore from the tray, single instance, start at login (opt-in).
- [ ] Tray menu: Show, Connect/Disconnect, Front/Back, Start at login, Open logs, Quit.

### M5b — Photos and recording
- [x] Record / Stop recording and Take photo in the window and tray; red-dot tray indicator. Screenshot and Record on the phone-buttons bar for the screen view. ✅ 2026-12-10, checked live (Android 10 test phone over Wi-Fi): camera photo, photo while paused, an 8 s camera recording across a pause, each giving a finished file. Screen recording from the sidebar was checked in the running app: the screen view reopens in place, and the file plays. Capture folders can be changed in the window.
- [x] MP4 via the OS encoder and muxer (re-encoded, so rotation and lens/quality changes are kept; ADR 0012).
- [ ] Auto-stop on low disk (< 1 GB) or disconnect; the file is always finalized. Written and unit-tested; low disk not yet tried for real.
- [ ] Verified: a 1-hour stream with recording **off** writes no video to disk.

### M6 — Reliability
- [ ] Auto-reconnect on cable replug, Wi-Fi drop, and PC sleep/resume.
- [ ] Clear error messages for every cause in ARCHITECTURE §7.
- [ ] 1-hour soak with no leaks and no drops on USB.

### M7 — Ship
- [x] Installer (NSIS) that contains **everything** (app, adb, companion APK, camera DLL), registers the camera DLL (one-time admin), and unregisters it on uninstall. Also a single-file portable exe (embedded resources, registers the camera with one UAC prompt). Published by the release workflow since `v0.2.0` (single-file portable since `v0.2.1`). Needs a check on a clean PC.
- [ ] Tested on a **clean Windows 11 VM with nothing else installed**: install → connect phone → camera works.
- [ ] Code-signed binaries (if a certificate is available); release APK signed with a key kept out of the repo.
- [ ] User guide: enabling Developer options, USB debugging, Wi-Fi mode (Android 10) and Wireless debugging (11+), "Install via USB" on Xiaomi/Oppo/Vivo.
- [ ] Third-party licenses (adb) included; FFmpeg LGPL notice in Linux builds.

### M1.x — Nice to have
- [x] Camera preview in the app window (getUserMedia on the "PhoneCam Bridge" camera; WebView2 camera permission auto-allowed for the main window only).
- [x] Screen view (ADR 0010): "Show screen" per phone opens bundled scrcpy 5.0.1; docked phone-buttons bar (setting to hide it). Tested: scrcpy runs on the Android 10 phone over Wi-Fi with our adb. Docking and buttons need a by-eye check.
- [x] Screen view options: phone's own screen off while shown, and always on top (window settings, 📴 / 📌 on the phone-buttons bar). ✅ 2026-12-18, checked live on the Android 10 test phone: the phone screen goes dark while shown and comes back (with the stay-awake setting restored) when the view closes; on top and the window settings switch an open view.
- [x] On-demand camera: the phone camera runs only while an app uses the webcam (F12, [ADR 0009](decisions/0009-camera-on-demand.md)). Verified: on when an app opens the webcam, off 5 s after it closes.
- [ ] Live preview in the window.
- [x] Phone files (ADR 0013): Files window per phone (device list, 🗂 on the phone-buttons bar): browse, Copy/Move to PC, Upload files/folder and drag-in, Cut/Copy/Paste, Rename, New folder, Delete. ✅ 2026-12-12: listing, push, pull, paste (copy and move), rename, new folder and delete checked live on the Android 10 test phone over Wi-Fi (names with quotes and `$(…)`, no-overwrite names); the window browses the phone in the running app. The file pickers and drag-in need a by-hand check.
- [x] Pause camera: the phone camera turns off and apps keep the last frame (window + tray). Lens switches and quality changes now repeat the last frame instead of flashing the placeholder. Unit-tested; needs a by-eye check in a video app.
- [x] Start with Windows (opt-in; tray, auto-connect) and app updates from GitHub releases (ADR 0011). Updates work from the first release that has the updater.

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
- Companion app on the Play Store as an extra install channel
- Opt-in "no-install mode": screen-capture the phone's built-in camera app (lower quality, screen must stay on; see ADR 0006)
- Phone microphone as a virtual mic
- Multiple phones at once (multiple virtual cameras)
