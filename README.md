# PhoneCam Bridge

Use your Android phone as a webcam on your computer — over a USB cable or Wi-Fi.

- **No manual phone setup.** Turn on USB debugging. The app installs its small companion app on the phone automatically over adb.
- **Works on Android 10 and newer.**
- **Shows up as a real camera.** Zoom, Teams, Meet, OBS and the Windows Camera app can pick it like any webcam. You don't install any third-party driver.
- **Lives in the system tray.** Close the window and it keeps running. The tray icon shows whether the phone is connected.
- **One installer, nothing else to install.** adb and everything else ships inside the release.
- **No disk usage while streaming.** Video is saved only when you press **Record**.

> **Status:** early development. On Windows 11 the tray app already turns an Android 10+ phone (USB) into a webcam. See [docs/ROADMAP.md](docs/ROADMAP.md).

## How it works (one paragraph)
The app finds your phone over USB or on your Wi-Fi network using adb. When you click **Connect**, it installs (first time only) and starts a small companion app on the phone. The companion app streams the phone camera as compressed video through adb. The app decodes the video and hands the frames to a **virtual camera** that the operating system registers through its own official API. Other apps then see that camera as an ordinary webcam.

## Requirements
| | Minimum |
|---|---|
| Phone | **Android 10+** with **Developer options → USB debugging**. Wi-Fi: one-time USB setup on Android 10; **Wireless debugging** on 11+ |
| Windows | Windows 11 (phase 1) |
| Linux | Phase 2 — PipeWire or v4l2loopback |
| macOS | Phase 3 — macOS 13+ |

## Documentation
| Doc | What's in it |
|---|---|
| [docs/PRODUCT.md](docs/PRODUCT.md) | What we're building, for whom, and what's out of scope |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | How the pieces fit together, the data flow and the connection states |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Phases, milestones and acceptance criteria |
| [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) | Setup, build, test and conventions |
| [docs/platforms/](docs/platforms/) | Android companion app + protocol; Windows / Linux / macOS virtual camera details |
| [docs/decisions/](docs/decisions/) | Architecture Decision Records (the "why") |
| [AGENTS.md](AGENTS.md) | Short orientation for AI coding agents |

## License
[MIT](LICENSE). Bundled third-party components (adb; FFmpeg in Linux builds) keep their own licenses.
