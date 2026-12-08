# 0004 — Shared memory between app and camera source

- **Status:** Accepted. Verified in spike S3 (2026-12-08).
- **Date:** 2026-12-08

## Context
On Windows, our camera DLL runs inside the **Frame Server** service (LocalService account), not in our app. Decoded frames (about 3 MB each at 1080p, 30 fps) must get from our app into that process with minimal latency and copying.

## Decision
Use a **named shared-memory section** with a small header and **triple buffering**, plus a named event to signal new frames. The latest frame always wins and neither side blocks. The layout is versioned (`v1`); see [platforms/windows.md](../platforms/windows.md#shared-memory-contract-v1).
The camera DLL creates the section with a DACL that lets the interactive user write; the app opens it. **Confirmed in S3.** No event object is needed: the DLL polls `latest` on each 30 fps `RequestSample`.

## Alternatives considered
- **Named pipes / sockets** — extra copies and backpressure handling; fine for control, poor for 90 MB/s of frames.
- **Decode inside the DLL** — puts networking and decoding into a system service process, which is riskier and harder to debug.

## Consequences
- ➕ Very fast, simple and debuggable (you can dump the buffer).
- ➖ Cross-session and privilege details need care. Any layout change requires bumping `version` on both sides.
- The same header idea can be reused for Linux and macOS if needed; macOS prefers the extension's sink stream.
