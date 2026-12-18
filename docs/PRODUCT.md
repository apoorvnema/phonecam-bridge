# Product

## Problem
Phone cameras are much better than most laptop webcams. Existing "phone as webcam" tools usually make you install an app on the phone yourself and a third-party driver on the PC, and some show ads or watermarks. We want a simple, open tool with **no manual phone setup beyond enabling USB debugging** and **no third-party PC driver**. It must work on **Android 10 and newer**.

## Goal
A small desktop app that lives in the system tray. It finds your Android phone (USB or Wi-Fi) and connects with one click. Your phone then shows up as a normal camera in every app on the computer.

## Users
- **Primary:** someone joining video calls who wants better video quality without buying a webcam.
- **Secondary:** streamers and recorders using OBS who want a second camera angle.

## Core user flows

### 1. First-time USB connect
1. User enables USB debugging on the phone and plugs it in.
2. The app lists the phone as **Not connected**. The phone may show an "Allow USB debugging?" prompt, and the app tells the user to accept it.
3. User clicks **Connect**. The first time, the app installs the small companion app on the phone automatically. The status goes **Connecting → Connected**, and the phone shows a "camera in use" notification.
4. User opens Teams or Zoom and picks the camera **"PhoneCam Bridge"**.

### 2a. Wireless on Android 10 (one-time USB setup)
1. With the phone plugged in over USB and on the same Wi-Fi as the PC, the user clicks **Enable Wi-Fi mode** on the device.
2. The app switches the phone to adb-over-Wi-Fi and remembers its IP. The user unplugs the cable.
3. From now on the phone connects over Wi-Fi, **until the phone restarts**. After a restart, plug in USB once and repeat step 1.

### 2b. Wireless debugging (Android 11+)
1. User turns on **Wireless debugging** on the phone, with the phone and PC on the same network.
2. The app discovers the phone through mDNS and lists it.
3. First time only: the user pairs by typing the 6-digit pairing code (and, if the phone isn't discovered, its IP:port).
4. User clicks **Connect**. Later sessions reconnect without pairing.

### 3. Photos and recording (optional)
1. While connected, the user clicks **Take photo** or **Record** in the window or the tray menu (camera), or the 📷 / ⏺ buttons on the phone-buttons bar next to the screen view (phone screen; 📁 opens the folder).
2. While recording, the tray icon shows a red dot. Photos and screenshots are saved as `.png` to Pictures, videos as `.mp4` to Videos. Both folders can be changed under **Saving** in the window.
3. **Stop recording** finishes the file. Nothing is captured on its own. *Show last capture* opens the folder.

### 3b. Phone files (optional)
1. With the phone ready (USB or Wi-Fi), the user clicks **Files** in the device list, or 🗂 on the phone-buttons bar.
2. The Files window shows the phone's storage. **Copy to PC** / **Move to PC** save the selection in a PC folder the user picks; **Upload** (or dragging files in from Explorer) copies PC files into the folder on show. Cut, Copy, Paste, Rename, New folder and Delete work on the phone. Nothing is overwritten; Delete asks first.

### 4. Background use
- Closing the window hides it to the tray; the camera keeps working.
- The tray icon and tooltip always show the current status.
- The tray menu offers: Show window, Connect/Disconnect, Front/Back camera, Pause, Take camera photo, Record/Stop camera recording, Show last capture, Updates, Quit.

## Functional requirements
| ID | Requirement | Phase |
|---|---|---|
| F1 | Detect USB-connected devices in real time (plug/unplug) | 1 |
| F2 | Discover Wireless-debugging devices on the local network (mDNS, Android 11+) | 1 |
| F2b | Wi-Fi mode for Android 10 (`adb tcpip` via USB, remembered IPs, manual IP, opt-in scan) | 1 |
| F3 | Pair new wireless devices (pairing code) | 1 |
| F4 | Connect/disconnect a device; stream its camera (**Android 10 → latest**) | 1 |
| F4b | Auto-install and auto-update the companion app over adb | 1 |
| F5 | Register an OS-level virtual camera that any app can use, without a third-party driver | 1 (Win) |
| F6 | Tray icon with status: Not connected / Connecting / Connected / Reconnecting / Disconnected / Error | 1 |
| F7 | Hide to tray and restore from tray; single instance | 1 |
| F8 | Choose front/back camera and resolution (720p / 1080p) | 1 |
| F9 | Auto-reconnect after Wi-Fi drop, cable replug, or PC sleep/resume | 1 |
| F10 | Remember devices; optional auto-connect and start at login | 1 |
| F11 | Show a "not connected" placeholder image in apps while the phone is away | 1 |
| F12 | Turn on the phone camera only while an app is actually using the webcam | 1.x |
| F13 | Live preview in the app window (opens the virtual camera like any app) | 1.x |
| F17 | **Pause**: freeze the webcam on the last frame with the phone camera off; no blank flash when switching lens or quality | 1.x |
| F18 | Check for app updates and install them with one click | 1.x |
| F16 | **Screen view**: see and control the phone screen (bundled scrcpy), with an optional docked bar of phone buttons; optionally with the phone's own screen off, and kept on top of other windows | 1.x |
| F14 | Phone microphone as a virtual mic | out of scope for now |
| F19 | **Phone files**: browse the phone's storage; copy or move files to the PC, copy PC files to the phone, and copy, move, rename, delete on the phone, over adb ([ADR 0013](decisions/0013-phone-files-over-adb.md)) | 1.x |
| F15 | **Photos and recording**: user-started camera photo/MP4 and phone-screen screenshot/MP4; the only features that write video or pictures to disk ([ADR 0012](decisions/0012-captures-camera-and-screen.md)) | 1 |

## Non-functional requirements
- **Latency:** < 150 ms glass-to-glass over USB; < 250 ms over good Wi-Fi.
- **Resource use:** < 10% CPU on a mid-range laptop at 1080p30 with hardware decoding.
- **Reliability:** 1-hour call with no drops on USB; survives a brief Wi-Fi blip through auto-reconnect.
- **Privacy:** no telemetry, no cloud. Video never leaves the local machine or network. The only request to the internet is the update check (a plain GET of the release's `latest.json`).
- **Install:** one installer containing **everything**: adb, the companion APK and the camera component. The user installs **no other app** on the PC. Admin rights are needed once at install (to register the camera component), never at runtime.
- **Disk:** streaming writes **no video to disk**. Only Recording mode (F15) does. Logs are capped at 5 MB.

## Out of scope (for now)
- iPhone support (iOS has no adb equivalent)
- Audio
- Phones older than Android 10.
- Internet / remote (non-LAN) connections
