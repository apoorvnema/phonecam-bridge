# Development

> Commands below are the **planned** setup. Update this file when the scaffold (Roadmap M1) lands.

## Prerequisites
| Tool | Why |
|---|---|
| Rust (stable, via rustup) | App and crates |
| Node.js LTS + pnpm | UI (Svelte) build |
| Tauri v2 prerequisites | WebView2 (Windows), webkit2gtk (Linux) |
| Visual Studio 2022 Build Tools + Windows SDK | C++ camera DLL, Media Foundation headers |
| FFmpeg dev libraries | H.264 decoding |
| An Android 12+ phone with Developer options enabled | Testing |

## First run (planned)
```sh
scripts/fetch-third-party      # downloads pinned scrcpy-server + adb into third_party/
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
Tests must not need a phone. Use the fakes in `crates/*/tests/` and the recorded stream fixtures.

## Conventions
- **Crate boundaries are the architecture.** `core` depends on traits, not on OS code. If you need OS code in `core`, add a trait instead.
- **Errors:** `thiserror` in libraries, `anyhow` only in the app binary. User-facing messages are written in `core`, not in the UI.
- **Logging:** `tracing`. Use `info` for state changes, `debug` for protocol detail, and never log frame data.
- **Async:** tokio for I/O; CPU-heavy work (decode, copy) on dedicated threads.
- **Versions:** third-party versions and hashes live in `third_party/versions.toml`, the single place to bump them.
- **Commits:** Conventional Commits (`feat:`, `fix:`, `docs:` …). Keep them small.

## Documentation rules
- Docs are for **both humans and agents**: short sections, tables, plain words, one idea per heading.
- Change behavior → update the doc in the same PR.
- Make a decision that's hard to reverse → add an ADR in `docs/decisions/` (copy the template).
- Keep `AGENTS.md` under ~50 lines. It points to docs and doesn't duplicate them.
- Tick boxes in `ROADMAP.md` as milestones complete.

## Testing with a phone
1. Phone: Settings → About phone → tap **Build number** 7×, which enables Developer options.
2. Developer options → enable **USB debugging** (and/or **Wireless debugging**).
3. Plug in USB and accept the RSA prompt. Or, for wireless, use *Pair device with pairing code* or a QR code.
4. `third_party/adb devices` should list the phone as `device`.
