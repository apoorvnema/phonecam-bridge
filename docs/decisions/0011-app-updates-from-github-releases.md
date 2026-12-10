# 0011 — App updates from GitHub releases, installed on a click

- **Status:** Accepted
- **Date:** 2026-12-10

## Context
Users install from GitHub releases and had no way to learn about a new version. The app usually
sits in the tray, often during calls. An update replaces the camera DLL, and to do that the
installer stops the Windows Frame Server, so every app using the camera loses it for a moment.
The installer is per machine, so installing needs a UAC prompt.

## Decision
Use `tauri-plugin-updater`. The release workflow signs the NSIS installer with a minisign key that
is kept out of the repo (repo secret `TAURI_SIGNING_PRIVATE_KEY`) and publishes `latest.json` with
the release. The app checks 15 s after it starts and then every 12 h, and also when the user
clicks *Check for updates*. When it finds a newer version it shows a banner in the window and
changes the tray item to *Update to X…*. It **never installs on its own**: the user clicks
*Install and restart*. The app then releases the phone and the camera, runs the installer in
passive mode (progress bar plus the UAC prompt), and the installer restarts the app.
The portable exe can't replace itself, so its button opens the release page.

## Alternatives considered
- Silent automatic install: it would cut off a call without warning and show a UAC prompt at a
  random moment.
- Our own GitHub API check that downloads the installer: we would have to build signature checks
  ourselves.
- Notify only, with no install: this leaves the user to download and run the installer by hand.

## Consequences
- The update check is the app's only request to the internet. It sends a plain HTTPS GET for
  `latest.json` with no identifiers.
- Losing the private key means existing installs can't verify later updates. Keep a backup.
- `npm run bundle` signs the installer, so it needs the key in the environment (see DEVELOPMENT.md).
- Installs older than v0.4.0 have no updater; those users update by hand once.
