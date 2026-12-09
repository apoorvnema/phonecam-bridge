# 0009 — Phone camera on demand; "Connected" means the session is up

- **Status:** Accepted
- **Date:** 2026-12-09

## Context
Until M1, Connect started the phone camera and kept it streaming as long as the app was connected,
even when no video app was using the webcam. That costs the phone battery and heat for nothing.
The Windows camera DLL already reports `consumer_active`, and users want to change the lens,
quality and rotation without reconnecting.

## Decision
Connect only sets up the session (install, start the service, handshake). The phone camera runs
only while an app uses the "PhoneCam Bridge" webcam: `StartVideo` when `consumer_active` turns on,
`StopVideo` 5 s after it turns off. Settings changes are applied to the running session:
`SwitchCamera` for the lens, `StartVideo` again for quality, and desktop-side rotation.
`Connected` is entered when the session is ready, not at the first frame; its detail says whether
the camera is on.

## Alternatives considered
- Stream whenever connected (M1 behaviour): simplest, but drains the battery while idle.
- Disconnect fully when idle: saves a little more, but every app start would wait for the
  companion to start again (1–2 s) and the tray would flip between states.

## Consequences
- Connected and idle, the phone only keeps a socket open: no camera, no encoder, no sensors.
- The first picture after an app opens the webcam takes ~0.5–1.5 s (camera start). The DLL shows
  its placeholder meanwhile, so apps never hang.
- A silent phone is only detected while streaming (8 s). While idle, a lost link shows up as the
  socket closing, which adb does when the cable is pulled or Wi-Fi drops.
- Protocol v2: `Orientation`, `facing` and `stopped_by_user` were added at the same time.
