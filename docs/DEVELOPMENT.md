# Development

> **Works today:** the companion app (`android/`), the Rust crates `adb`, `stream` and `vcam`, the Windows camera DLL (`native/windows-vcam`), and the dev CLI (`crates/cli`). The Tauri app and `core` are still planned (Roadmap M1+).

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
| Node.js LTS + pnpm | UI (Svelte) build |
| Tauri v2 prerequisites | WebView2 (Windows), webkit2gtk (Linux) |
| Visual Studio 2022 Build Tools ("Desktop development with C++") + Windows SDK | MSVC linker for Rust; C++ camera DLL; Media Foundation headers. Install: `winget install Microsoft.VisualStudio.2022.BuildTools --override "--passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"` |
| FFmpeg dev libraries (Linux only) | H.264 decoding on Linux. Windows and macOS use built-in OS codecs. |
| JDK 17 + Android SDK (`ANDROID_HOME` set; platform 35) | Companion app (`android/`). Gradle comes from the wrapper. |
| An Android 10+ phone with Developer options enabled | Testing (the reference device is Android 10) |

## Full app (planned, M1+)
```sh
scripts/fetch-third-party      # downloads pinned adb into third_party/
(cd android && ./gradlew assembleDebug)   # companion APK, bundled by the desktop build
pnpm install --dir app/ui
cargo build
cargo tauri dev                # run the app with hot reload
```
On Windows, register the camera DLL once from an **admin** terminal:
```powershell
regsvr32 native\windows-vcam\build\Release\phonecam_bridge_vcam.dll
```

## Tests and checks
```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test --workspace
```
Android: `cd android && ./gradlew testDebugUnitTest lint`.
Tests must not need a phone. Use the fakes in `crates/*/tests/` and the recorded stream fixtures.

## Conventions
- **Crate boundaries are the architecture.** `core` depends on traits, not on OS code. If you need OS code in `core`, add a trait instead.
- **Errors:** `thiserror` in libraries, `anyhow` only in the app binary. User-facing messages are written in `core`, not in the UI.
- **Logging:** `tracing`. Use `info` for state changes, `debug` for protocol detail, and never log frame data. Rotate logs, capped at 5 MB.
- **Disk:** only the `Recorder` may write video. Streaming code and spikes must never write video files.
- **Async:** tokio for I/O; CPU-heavy work (decode, copy) on dedicated threads.
- **Versions:** third-party versions and hashes live in `third_party/versions.toml`, the single place to bump them.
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
