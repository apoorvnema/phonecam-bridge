# PhoneCam Bridge

Use your Android phone as a webcam on your computer — over a USB cable or Wi-Fi.

- **Nothing to install on the phone.** It uses Android's built-in developer tools (adb).
- **Shows up as a real camera.** Zoom, Teams, Meet, OBS and the Windows Camera app can pick it like any webcam. You don't install any third-party driver.
- **Lives in the system tray.** Close the window and it keeps running. The tray icon shows whether the phone is connected.

> **Status:** planning. See [docs/ROADMAP.md](docs/ROADMAP.md).

## How it works (one paragraph)
The app finds your phone over USB or on your Wi-Fi network using adb. When you click **Connect**, it copies a small open-source helper (`scrcpy-server`) to the phone and starts it. The helper streams the phone camera as compressed video. The app decodes the video and hands the frames to a **virtual camera** that the operating system registers through its own official API. Other apps then see that camera as an ordinary webcam.

## Requirements
| | Minimum |
|---|---|
| Phone | Android 12+ with **Developer options → USB debugging** (or **Wireless debugging**, Android 11+) |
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
| [docs/platforms/](docs/platforms/) | Windows / Linux / macOS virtual camera details |
| [docs/decisions/](docs/decisions/) | Architecture Decision Records (the "why") |
| [AGENTS.md](AGENTS.md) | Short orientation for AI coding agents |

## License
[MIT](LICENSE). Bundled third-party components (scrcpy-server, adb, FFmpeg) keep their own licenses.
