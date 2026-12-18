# AGENTS.md

Guide for AI agents (and humans) working in this repo. Keep this file short; details live in `docs/`.

## What this is
A desktop tray app that turns an Android phone into a **system webcam** over **adb (USB or Wi-Fi)**.
Phone: **Android 10 → latest** (mandatory). A small companion app is auto-installed over adb, so there's no manual phone setup.
PC: no third-party kernel driver. Platform order: **Windows 11 → Linux → macOS**.

## Read before changing things
| If you are touching…            | Read                                   |
|---------------------------------|----------------------------------------|
| Anything, first time            | `docs/ARCHITECTURE.md`                 |
| Scope / what to build next      | `docs/PRODUCT.md`, `docs/ROADMAP.md`   |
| Build, run, test, code style    | `docs/DEVELOPMENT.md`                  |
| OS-specific camera code         | `docs/platforms/<os>.md` (Windows: rebuild → `scripts/dev-register-vcam.ps1`) |
| Phone app or desktop↔phone protocol | `docs/platforms/android.md`        |
| Why something is the way it is  | `docs/decisions/` (ADRs)               |

## Repo map
- `app/` — Tauri app: tray, window, UI (`app/ui`), Rust shell (`app/src-tauri`)
- `crates/core` — connection state machine + session orchestration (no OS code)
- `crates/adb` — talk to adb: track devices, mDNS, pair, Wi-Fi mode (tcpip), install, forward
- `crates/stream` — install/start companion, protocol client, decode H.264 to NV12 frames
- `crates/vcam` — `VirtualCamera` trait + per-OS backends
- `android/` — Kotlin companion app (Camera2 → MediaCodec → local socket), `minSdk 29`
- `native/windows-vcam` — C++ Media Foundation media source DLL
- `crates/cli` — developer CLI (`stream`, `webcam`, `wifi`, `vcam`, `vcam-probe`)
- `scripts/` — `fetch-third-party` (pinned adb), `dev-register-vcam.ps1`
- `third_party/` — pinned `adb` and `scrcpy` (fetched by script, not committed)

## Rules
1. `crates/core` must stay platform-agnostic. OS code goes behind traits in `crates/vcam` / `crates/adb`.
2. Connection status is owned by the state machine in `crates/core`. UI and tray only **render** it, never invent it.
3. Desktop ↔ phone protocol is versioned. Change `android/` and `crates/stream` together and bump `PROTOCOL_VERSION`.
4. Never enable `adb tcpip` or pair a device without an explicit user action.
5. Every phone feature must work on **Android 10** (API 29). Guard newer APIs with version checks.
6. Never commit secrets: keystores, `local.properties`, `.env`.
7. No video to disk except in user-started Recording mode. The release must be self-contained, with no extra installs (ADR 0008).
8. Behavior or architecture change → update the matching doc in the same change. Significant choice → add an ADR.
9. Prefer small, reviewable changes. Before finishing, run `cargo fmt`, `cargo clippy -D warnings`, `cargo test` (and `./gradlew test lint` for `android/`, `npm run check` for `app/`).
10. The repo is public: no personal data (emails, device serials, phone models, local paths) in code, docs or commits.

## Status
Released `v0.7.0` (GitHub release: installer, single-file portable exe, companion APK; tag push runs `.github/workflows/release.yml`). Done: M1, M2 (devices, fixed-IP Wi-Fi, code pairing), on-demand camera, live settings, protocol v2, camera DLL in the installer, pause, start with Windows, app updates, camera/screen photos and recording (ADR 0012), phone files window (ADR 0013), screen view with the phone screen off and always on top.
Next: M3 leftovers (Android 12/14 checks), installer check on a clean PC. Progress is tracked in `docs/ROADMAP.md`. How to run: `docs/DEVELOPMENT.md`.
