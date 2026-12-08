# 0002 — Rust + Tauri v2 for the desktop app

- **Status:** Accepted
- **Date:** 2026-12-08

## Context
The app needs a tray icon, a small window, autostart and single-instance behavior on Windows, Linux and macOS. It also needs low-latency video handling and calls into native OS APIs.

## Decision
Write the app in **Rust** with **Tauri v2**: Rust backend crates plus a small **Svelte + TypeScript** UI. OS camera components that must be native (the Windows COM DLL in C++, the macOS extension in Swift) stay small, separate and logic-free.

## Alternatives considered
- **C# / .NET (WinForms/WPF)** — great on Windows, weak for Linux/macOS tray and native camera work.
- **Electron** — large binaries and memory use; still needs native modules for video.
- **Qt (C++)** — capable, but brings a heavier toolchain, licensing considerations, and less memory safety.
- **Pure Rust UI (egui/iced)** — viable, but tray and autostart integration is less mature than Tauri's plugins.

## Consequences
- ➕ One codebase; built-in tray, autostart and single-instance plugins; small installer; safe concurrency for the video pipeline.
- ➖ Two languages (Rust + TS) plus small native pieces (C++, Swift).
- ➖ Linux tray depends on AppIndicator support in the desktop environment.
