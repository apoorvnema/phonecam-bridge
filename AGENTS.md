# AGENTS.md

Guide for AI agents (and humans) working in this repo. Keep this file short; details live in `docs/`.

## What this is
A desktop tray app that turns an Android phone into a **system webcam** over **adb (USB or Wi-Fi)**.
No phone app install (we push `scrcpy-server`), no third-party kernel driver on the PC.
Platform order: **Windows 11 → Linux → macOS**.

## Read before changing things
| If you are touching…            | Read                                   |
|---------------------------------|----------------------------------------|
| Anything, first time            | `docs/ARCHITECTURE.md`                 |
| Scope / what to build next      | `docs/PRODUCT.md`, `docs/ROADMAP.md`   |
| Build, run, test, code style    | `docs/DEVELOPMENT.md`                  |
| OS-specific camera code         | `docs/platforms/<os>.md`               |
| Why something is the way it is  | `docs/decisions/` (ADRs)               |

## Repo map (target layout)
- `app/` — Tauri app: tray, window, UI (`app/ui`), Rust shell (`app/src-tauri`)
- `crates/core` — connection state machine + session orchestration (no OS code)
- `crates/adb` — talk to adb: list/track devices, mDNS, pair, connect, push, forward
- `crates/stream` — launch scrcpy-server, demux H.264, decode to NV12 frames
- `crates/vcam` — `VirtualCamera` trait + per-OS backends
- `native/windows-vcam` — C++ Media Foundation media source DLL
- `third_party/` — pinned `scrcpy-server` and `adb` (fetched by script, not committed)

## Rules
1. `crates/core` must stay platform-agnostic. OS code goes behind traits in `crates/vcam` / `crates/adb`.
2. Connection status is owned by the state machine in `crates/core`. UI and tray only **render** it, never invent it.
3. The scrcpy-server version is pinned; the client must send the exact same version string. Bump both together.
4. Never enable `adb tcpip` or pair a device without an explicit user action.
5. Behavior or architecture change → update the matching doc in the same change. Significant choice → add an ADR.
6. Prefer small, reviewable changes; run `cargo fmt`, `cargo clippy -D warnings`, `cargo test` before finishing.

## Status
Planning phase — docs only, no code yet. Next step: Phase 0 spikes in `docs/ROADMAP.md`.
