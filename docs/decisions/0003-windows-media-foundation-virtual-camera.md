# 0003 — Windows: Media Foundation virtual camera

- **Status:** Accepted
- **Date:** 2026-12-08

## Context
The OS must recognize the phone as a real camera in all apps, **without a third-party driver**.

## Decision
Use the Windows 11 **`MFCreateVirtualCamera`** API with our own user-mode **media source DLL**. The Frame Server hosts it, and every camera app sees it. The camera uses **session lifetime**: it exists only while our app runs. Details: [platforms/windows.md](../platforms/windows.md).

## Alternatives considered
- **Kernel-mode AVStream driver** — works on Windows 10, but needs EV signing and WHQL/attestation, and it is exactly the "driver" we want to avoid.
- **DirectShow source filter (OBS-style)** — no driver, but only DirectShow apps see it. Modern Media Foundation and UWP apps, including the Camera app and some browsers, don't. Possible later fallback for Windows 10.

## Consequences
- ➕ Official, user-mode, works with all modern apps; no admin at runtime.
- ➖ **Windows 11 only.**
- ➖ The DLL runs in a service process, so frames need IPC ([ADR 0004](0004-shared-memory-frame-transport.md)).
- ➖ One-time admin install to register the COM DLL.
