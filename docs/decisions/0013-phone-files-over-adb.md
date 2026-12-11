# 0013 — Phone files over adb

- **Status:** Accepted
- **Date:** 2026-12-12

## Context
Users want to move files between the phone and the PC without a cable-mode switch (MTP) or a
cloud app: copy photos off the phone, put files on it, and tidy its folders. The app already holds
an adb connection to the phone (USB or Wi-Fi), and every phone feature must work on Android 10.

## Decision
- A **Files** window per phone (opened from the device list or the 🗂 button on the phone-buttons
  bar) browses the phone's storage, starting at `/sdcard`.
- Everything goes through **adb**, so it works over USB and Wi-Fi with no phone app change and no
  protocol bump: listing is toybox `ls -lAL` (parsed in `crates/adb/src/files.rs`), copies to the
  PC are `adb pull`, copies to the phone are `adb push` (then a media-scanner broadcast so photos
  show in the gallery), and on-phone copy, move, rename, new folder and delete are toybox `cp -r`,
  `mv`, `mkdir` and `rm -rf`. All are in Android 10.
- **Nothing is overwritten**: a name already in use gets ` (2)`, ` (3)`… (moves that would clash
  fail instead). *Move to PC* deletes a phone item only after its copy finished. *Delete* asks
  first and says it can't be undone.
- Phone paths are single-quoted for the phone's shell; transfers pass them as plain adb arguments.
- Files only move when the user asks. This doesn't touch AGENTS rule 7, which is about video the
  app produces: these are the user's own files, copied where the user picks.

## Alternatives considered
- **MTP / Windows Explorer** — needs the phone switched to "File transfer" mode and a cable; no
  Wi-Fi; nothing we can drive from the app.
- **A file service in the companion app** — more code on the phone and a protocol change for what
  adb already does; the shell user can read and write shared storage on every Android version.
- **Drag out of the window into Explorer** — needs the files on disk before the drag starts;
  *Copy to PC* with a folder picker covers it. Dragging *into* the window is supported.

## Consequences
- Works wherever adb works, with no setup. adb prints its own progress only to a terminal, so
  the app measures it: sizes are summed first (`find … stat -c %s` on the phone; `du -b` isn't in
  Android 10's toybox), then every 0.5 s it checks how much has arrived (the PC copy for a
  download, the phone copy for an upload or an on-phone copy) and shows a bar, bytes and speed.
- Only what the adb shell user may see is listed: app-private folders (`Android/data` on 11+)
  stay hidden, as Android intends.
- A transfer can't be cancelled from the window yet.
