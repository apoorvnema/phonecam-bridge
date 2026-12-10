# 0008 — Self-contained release, OS built-in codecs, no disk writes unless recording

- **Status:** Accepted; the recorder (remux, no re-encode) is superseded by [0012](0012-captures-camera-and-screen.md)
- **Date:** 2026-12-08

## Context
The owner's requirements:
1. **Nothing else to install.** Everything needed comes from this repo and its release. No separate adb, FFmpeg, drivers or apps.
2. **No disk usage while streaming.** Video goes to disk only in an explicit **recording mode**.

## Decision
**Self-contained release.** The installer contains everything:
| Component | Source |
|---|---|
| Desktop app (tray + UI) | built from `app/`, `crates/` |
| `adb` (+ `AdbWinApi.dll`, `AdbWinUsbApi.dll` on Windows) | pinned, SHA-256-verified copy fetched at build time into `third_party/` |
| Companion APK | built from `android/` |
| Virtual camera component | built from `native/windows-vcam` (later: macOS extension) |

**Use the OS's built-in codecs; don't ship FFmpeg where the OS has one:**
| OS | Decode H.264 | Record to MP4 |
|---|---|---|
| Windows 11 | Media Foundation H.264 decoder (hardware via DXVA) | Media Foundation Sink Writer (remux, no re-encode) |
| macOS | VideoToolbox | AVAssetWriter (passthrough) |
| Linux | FFmpeg/libav, bundled inside the AppImage | FFmpeg muxer |

**Disk policy:**
- Streaming is **memory only**. Frames live in small bounded buffers (dropped if late) and shared memory. Nothing is cached or spooled to disk.
- **Recording mode** is the only feature that writes video. It is off by default, started and stopped by the user, and saves the already-compressed H.264 straight into an `.mp4` (no re-encode) in the user's Videos folder. It stops automatically when free space drops below 1 GB.
- Logs are text only, rotated, and capped at 5 × 1 MB.
- Dev spikes also avoid writing video files. They verify streams in memory.

## Alternatives considered
- **Bundle FFmpeg everywhere** — one code path, but adds about 50 MB, LGPL obligations, and duplicates what Windows and macOS already ship.
- **Commit binaries (adb) into git** — "everything in the repo", but it bloats history and is hard to update. A pinned download with a SHA-256 check gives the same reproducibility, and the release still contains everything.
- **Implement the adb protocol in Rust (no adb binary)** — possible later. For now, bundling the official adb is lower risk.

## Consequences
- ➕ The user installs one thing. The app needs no PC installs and no disk usage unless recording.
- ➕ Smaller installer; hardware decoding by default.
- ➖ Platform-specific decoder and recorder code, behind `Decoder` and `Recorder` traits.
- ➖ **Windows "N" editions** lack Media Foundation until the free *Media Feature Pack* is added. Detect this and explain it.
- ➖ **Windows USB:** most modern phones bind to Windows' built-in WinUSB driver automatically. Some older phones need an OEM USB driver for adb. Detect `unauthorized` / missing-device cases and document them; we can't bundle every OEM driver.
