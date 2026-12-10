# 0010 — Screen view with a bundled scrcpy

- **Status:** Accepted; screen screenshots and recording were added by [0012](0012-captures-camera-and-screen.md)
- **Date:** 2026-12-09

## Context
Users want to see and control the phone's screen from the PC, with phone buttons (Back, Home,
Recents, Power, Volume) like an emulator's side bar. The feature must be optional, need nothing
extra installed (ADR 0008), and must not disturb the webcam session.

## Decision
Bundle the official **scrcpy** Windows build (pinned version and SHA-256 in
`scripts/fetch-third-party.ps1`, without its own adb) and open its window for the chosen phone.
The app sets `ADB` to our pinned adb, so only one adb version talks to the adb server. A small
Tauri window with phone buttons is docked to the right edge of the scrcpy window (found by process
id, owned by it so it minimizes with it); buttons send `adb shell input keyevent`. A setting turns
the buttons off.

## Alternatives considered
- **Mirror inside our own window** (scrcpy-server + our decoder + input injection): looks more
  built in, but re-implements what scrcpy does well (input, clipboard, keyboard, resizing). Much
  more code to maintain.
- **Ask users to install scrcpy:** breaks the self-contained release rule.

## Consequences
- The release grows by about 10 MB (SDL3, FFmpeg and libusb DLLs). Licences: scrcpy Apache-2.0,
  FFmpeg and libusb LGPL (shipped as separate DLLs, unmodified), SDL zlib. `LICENSE.txt` ships
  with them.
- scrcpy's DLL names change with its version: updating it means updating the embedded file list
  in `app/src-tauri/src/portable.rs` too.
- Screen view works on Windows only for now; Linux/macOS would use their scrcpy packages.
- The screen view doesn't record anything (no `--record`), so ADR 0008's no-disk rule holds.
