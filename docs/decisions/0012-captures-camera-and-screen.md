# 0012 — Photos and recordings of the camera and the phone screen

- **Status:** Accepted (supersedes the "remux, no re-encode" recorder of 0008 and the "screen view records nothing" note of 0010)
- **Date:** 2026-12-10

## Context
Users want to save what they see: a photo or a video of the camera, and a screenshot or a video
of the phone's screen. Camera controls belong in the tray menu (and the window); screen controls
belong on the phone-buttons bar next to the screen view. ADR 0008 planned camera recording as a
remux of the phone's H.264 into `.mp4`. But the camera picture is turned on the desktop (rotation
is a live setting), the lens and quality can change mid-recording (new SPS, new size), and a pause
sends no packets at all, so a remux would record a sideways, broken or gappy file.

## Decision
- **Camera photo and recording** take the same upright frames the session makes for the virtual
  camera (`crates/core/src/capture.rs`). A photo is saved as PNG (`crates/stream/src/picture.rs`).
  A recording **re-encodes** those frames to H.264 `.mp4` with the OS encoder: Media Foundation's
  Sink Writer on Windows, hardware when available (`crates/stream/src/record`). The first frame
  fixes the size; later frames (another lens or rotation) are letterboxed into it. While either
  waits for frames, the phone camera stays on, as if an app used the webcam.
- **Screenshot** is `adb exec-out screencap -p`. **Screen recording** uses the screen view's own
  scrcpy: it is restarted in place (same position and size) with `--record`, and restarted
  without it to stop. To stop, its window is asked to close (`WM_CLOSE`), so scrcpy finishes the
  file. Ctrl+C from a copy of the app exe (`--send-ctrl-c <pid>`) is the fallback; it alone
  proved unreliable, because a parent process can switch Ctrl+C off for its children.
- Photos and screenshots go to the OS Pictures folder and videos to Videos, unless the user picks
  other folders in the window (saved in `captures.json`). Files are named `PhoneCam_<date>_<time>`
  (screen captures: `PhoneCam_Screen_…`). Nothing is captured unless the user clicks.

## Alternatives considered
- **Remux the phone's H.264 (ADR 0008):** no CPU cost, but wrong orientation, and lens or quality
  changes and pauses break it.
- **scrcpy `--video-source=camera`:** Android 12+ only, and it would fight the companion app for the camera.
- **`adb shell screenrecord`:** 3-minute limit, and the file is first written on the phone.
- **Killing scrcpy to stop it:** leaves an `.mp4` with no index that won't play.
- **A second, windowless scrcpy for recording** (tried first): it needs a second hardware
  encoder while the screen view holds one. The test phone refused it at full size, scrcpy retried
  at smaller sizes, and the file wouldn't open.

## Consequences
- Recording costs one H.264 encode (usually on the GPU). Frames the recorder can't keep up with are dropped, never queued.
- A recording stops, and its file is finished, when the user stops it, the phone disconnects,
  the app quits, or free disk space falls below 1 GB.
- Starting and stopping a screen recording makes the screen view blink once, because scrcpy restarts.
  The toolbar first lets go of the scrcpy window, because Windows destroys owned windows with
  their owner.
- Closing the screen view, or losing the phone, ends a screen recording and its file is finished.
  It includes the phone's sound on Android 11+, which isn't played on the PC.
- Camera capture works on Windows only for now. Other platforms need their own `Recorder`.
