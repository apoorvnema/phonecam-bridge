# macOS (Phase 3)

> Status: **proposed**.

## Mechanism: CoreMediaIO Camera Extension
Since macOS 12.3, Apple's official way to add a virtual camera is a **Camera Extension**: a system extension bundled inside the app. It replaces the old DAL plug-ins, which are deprecated and blocked in modern apps. No kernel extension is involved.

- Written in **Swift** (`native/macos-camera-extension`), embedded in the `.app` bundle.
- The app activates it with `OSSystemExtensionRequest`. The first time, the user approves it in *System Settings → Privacy & Security* (or *General → Login Items & Extensions*).
- The extension exposes a **source stream** (what Zoom sees) and a **sink stream**. Our app pushes frames into the sink stream through CoreMediaIO APIs. This is Apple's recommended app-to-extension frame path, so no custom IPC is needed.
- Frames: `CVPixelBuffer` in `420v` (NV12), the same internal format as Windows.

## Requirements
- Target macOS 13+ (simpler APIs, wide adoption).
- Apple Developer ID certificate, plus the `com.apple.developer.system-extension.install` entitlement and app groups.
- Signing + **notarization** are mandatory. Unsigned system extensions won't load on normal user machines.
- The app must live in `/Applications` to activate the extension.

## Other macOS notes
- Tray → **menu bar** icon (Tauri supports this). Hide the Dock icon while in background mode.
- Decode with VideoToolbox (hardware) behind the same `Decoder` trait.
- adb over USB works without extra drivers on macOS.
