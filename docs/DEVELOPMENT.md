# Development

> **Works today:** the tray app (`app/`) on Windows, `crates/{core,adb,stream,vcam}`, the companion app (`android/`), the Windows camera DLL (`native/windows-vcam`), and the dev CLI (`crates/cli`).

## Try it now (Phase 0)
```sh
# 1. Build the companion app (the Gradle wrapper downloads Gradle itself; no install needed)
cd android && ./gradlew assembleDebug testDebugUnitTest && cd ..

# 2. Stream the phone camera for 10 s and print stats (nothing is saved to disk)
cargo run -p phonecam-cli -- devices
cargo run -p phonecam-cli -- stream --size 1280x720 --fps 30 --seconds 10
cargo run -p phonecam-cli -- stream --switch      # also tests live front/back switching

# 3. Windows virtual camera (build + register once per DLL change; UAC prompt)
#    Full steps: docs/platforms/windows.md#developer-workflow
scripts/dev-register-vcam.ps1
cargo run -p phonecam-cli -- vcam --seconds 120   # "PhoneCam Bridge" exists while this runs
cargo run -p phonecam-cli -- vcam-probe            # in a second terminal: automated check

# 4. The real thing: your phone as the "PhoneCam Bridge" webcam
cargo run -p phonecam-cli -- webcam --seconds 600

# 4b. The full bridge without a window (same core as the tray app); change settings while live
cargo run -p phonecam-cli -- bridge --seconds 60 --at 10=camera:front --at 20=size:1920x1080 --at 30=rotation:90

# 5. Android 10 Wi-Fi mode (phone plugged in, Wi-Fi on, same network as the PC)
cargo run -p phonecam-cli -- wifi                  # prints the --serial to use, then unplug
cargo run -p phonecam-cli -- --serial <ip>:5555 webcam
cargo run -p phonecam-cli -- wifi --off            # back to USB-only
```
`stream` installs or updates the companion app automatically (from `android/app/build/outputs/apk/debug/`).
It uses `adb` from `PHONECAM_ADB`, then `third_party/adb/`, then `PATH`.

### Windows gotchas for developers
- **Run cargo from PowerShell or a "Developer PowerShell for VS", not Git Bash.** Git Bash's `/usr/bin/link` shadows the MSVC `link.exe`, and the Rust build fails with `link: extra operand`.
- **Git Bash rewrites `/data/...` paths** in `adb shell` arguments. Prefix commands with `MSYS_NO_PATHCONV=1`.
- `android/gradle.properties` forces IPv4 for the Gradle wrapper download, because some networks time out on IPv6.

## Prerequisites
These are for **developers only**. End users install just the release, which bundles everything ([ADR 0008](decisions/0008-self-contained-release-and-no-disk-writes.md)).

| Tool | Why |
|---|---|
| Rust (stable, via rustup) | App and crates |
| Node.js LTS (npm) | UI (Svelte) build and the Tauri CLI (installed by `npm ci`) |
| Tauri v2 prerequisites | WebView2 (Windows), webkit2gtk (Linux) |
| Visual Studio 2022 Build Tools ("Desktop development with C++") + Windows SDK | MSVC linker for Rust; C++ camera DLL; Media Foundation headers. Install: `winget install Microsoft.VisualStudio.2022.BuildTools --override "--passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"` |
| FFmpeg dev libraries (Linux only) | H.264 decoding on Linux. Windows and macOS use built-in OS codecs. |
| JDK 17 + Android SDK (`ANDROID_HOME` set; platform 35) | Companion app (`android/`). Gradle comes from the wrapper. |
| An Android 10+ phone with Developer options enabled | Testing (the reference device is Android 10) |

## The app (Tauri)
```powershell
scripts/fetch-third-party.ps1               # pinned adb + scrcpy -> third_party/ (Linux/macOS: .sh, adb only)
cd android; ./gradlew assembleDebug; cd ..  # companion APK, bundled by the desktop build
scripts/dev-register-vcam.ps1               # Windows camera DLL (once per DLL change, UAC)
cd app
npm ci
npm run tauri dev                           # run the app with hot reload
npm run tauri dev -- -- --connect           # ...and connect to the only plugged-in phone
npm run bundle                              # installer: target/release/bundle/nsis/*-setup.exe
```
- The UI lives in `app/ui` (Svelte 5 + TypeScript, built by Vite into `app/dist`). The Rust side is `app/src-tauri`.
- `app/src-tauri` is a workspace member but not a *default* member: it needs `app/dist` to exist. Plain `cargo build/test/clippy` skip it; use `cargo clippy --workspace` after `npm run build`.
- `npm run bundle` adds the companion APK and `third_party/adb` as resources (`tauri.bundle.conf.json`), so both must exist first. Dev builds find the APK in `android/app/build/…` instead.
- `npm run bundle` also packs the camera DLL (build `native/windows-vcam` first); the installer registers it. For development keep using `scripts/dev-register-vcam.ps1`.
- `npm run bundle` signs the installer for the updater (ADR 0011), so set `TAURI_SIGNING_PRIVATE_KEY` to the key file's contents or path first (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if it has one). The key is never committed. CI reads both from repo secrets. The public half is `plugins.updater.pubkey` in `tauri.conf.json`.
- The app starts hidden with `--hidden` (as autostart runs it). Otherwise it shows its window.

## Releases
1. Bump the version in `Cargo.toml` (workspace), `app/package.json` (+ lockfile) and `versionName` in `android/app/build.gradle.kts`.
2. Write `docs/release-notes/v<version>.md`.
3. Commit, then `git tag v<version>` and push the tag. `.github/workflows/release.yml` builds the installer, the single-file portable exe (`npm run tauri build -- --no-bundle --features portable`) and the companion APK, and publishes them as a GitHub release.

## Tests and checks
```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
(cd app && npm run check && npm run build) && cargo clippy --workspace --all-targets -- -D warnings
```
Android: `cd android && ./gradlew test lint`. CI (`.github/workflows/ci.yml`) runs all of these, plus the camera DLL build.
Tests must not need a phone. Use the fakes in `crates/*/tests/` and the recorded stream fixtures.

## Conventions
- **Crate boundaries are the architecture.** `core` depends on traits, not on OS code. If you need OS code in `core`, add a trait instead.
- **Errors:** `thiserror` in libraries, `anyhow` only in the app binary. User-facing messages are written in `core`, not in the UI.
- **Logging:** `tracing`. Use `info` for state changes, `debug` for protocol detail, and never log frame data. Rotate logs, capped at 5 MB.
- **Disk:** only the capture code (`Recorder`, camera photos, screen screenshots/recordings) may write video or pictures, and only on a user's click. Streaming code and spikes must never write video files.
- **Threads:** the session runs on one dedicated worker thread (blocking I/O, decode, copy). Add async only when a feature needs it.
- **Versions:** the pinned adb and scrcpy versions and SHA-256 values live in `scripts/fetch-third-party.{ps1,sh}` (scrcpy: also update the file list in `app/src-tauri/src/portable.rs`). Bump them together, and cross-check against the SHA-1 in Google's `repository2-3.xml`.
- **Desktop ↔ phone protocol:** defined in `docs/platforms/android.md`. Change both sides in the same PR and bump `PROTOCOL_VERSION`.
- **Secrets:** never commit keystores (`*.jks`, `*.keystore`), `local.properties` or `.env` files. `.gitignore` covers them.
- **Commits:** Conventional Commits (`feat:`, `fix:`, `docs:` …). Keep them small.

## Documentation rules
- Docs are for **both humans and agents**: short sections, tables, plain words, one idea per heading.
- Change behavior → update the doc in the same PR.
- Make a decision that's hard to reverse → add an ADR in `docs/decisions/` (copy the template).
- Keep `AGENTS.md` under ~50 lines. It points to docs and doesn't duplicate them.
- Tick boxes in `ROADMAP.md` as milestones complete.

## Testing with a phone
1. Phone: Settings → About phone → tap **Build number** 7×, which enables Developer options.
2. Developer options → enable **USB debugging**. On Xiaomi/Oppo/Vivo, also enable **Install via USB**.
3. Plug in USB and accept the RSA prompt. `third_party/adb devices` should list the phone as `device`.
4. Wi-Fi on **Android 10**: while plugged in, run `adb tcpip 5555`, then `adb connect <phone-ip>:5555` and unplug. This lasts until the phone reboots.
5. Wi-Fi on **Android 11+**: Developer options → **Wireless debugging** → *Pair device with pairing code*.
