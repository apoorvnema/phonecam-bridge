# Linux (Phase 2)

> Status: **proposed**. Confirm with the Phase 2 spike before building.

Linux has no single "virtual camera" API. There are two realistic paths:

| | **PipeWire camera node** | **v4l2loopback** |
|---|---|---|
| What it is | A PipeWire `Video/Source` node our app creates | Kernel module that creates `/dev/videoN` |
| Driver needed? | No (PipeWire ships with modern distros) | Yes, an out-of-tree kernel module (DKMS); needs root to install and load |
| Who sees it | Apps using PipeWire / the xdg camera portal (Firefox, Chromium with PipeWire camera enabled, GNOME Snapshot, OBS 30+) | Almost every app (V4L2 is the classic API): Zoom, Discord, OBS, browsers |
| Sandboxed (Flatpak) apps | Yes, via the portal | Only with device access |

## Plan
1. **Default:** PipeWire node. It matches the "no third-party driver" goal.
2. **Compatibility mode:** if `v4l2loopback` is loaded, also write to its device so legacy V4L2 apps work. Show a one-line hint on how to install it, and never install it silently.
3. Same `VirtualCamera` trait. The backend is chosen at runtime by what's available.

## Other Linux notes
- **Tray:** Tauri uses AppIndicator (libayatana-appindicator). GNOME needs the AppIndicator extension, so document it.
- **USB permissions:** adb needs udev rules for some phones (`android-udev-rules` package).
- **Decode:** FFmpeg with VA-API when available.
- **Packaging:** AppImage + .deb first; Flatpak only if PipeWire-only mode is good enough.
