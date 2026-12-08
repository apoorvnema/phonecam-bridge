# 0007 — Wi-Fi on Android 10: adb tcpip set up over USB

- **Status:** Accepted (extends [0005](0005-device-discovery.md))
- **Date:** 2026-12-08

## Context
Android 10 has **no Wireless debugging**. It has no TLS pairing and no `_adb-tls-*` mDNS, since those arrived in Android 11. The only built-in way to run adb over Wi-Fi is legacy `adb tcpip 5555`, which must be started over USB and is turned off again when the phone reboots.

## Decision
- When a device is connected over **USB**, the device row offers **"Enable Wi-Fi mode"**. It is an explicit user action, per AGENTS.md rule 4.
  1. `adb shell ip -f inet addr show wlan0` → phone IP.
  2. `adb -s <serial> tcpip 5555`.
  3. `adb connect <ip>:5555`, then remember `{serial, model, ip}` in settings.
- The user can then unplug. Next time, the app tries remembered IPs with `adb connect <ip>:5555` (a cheap probe every 15 s while the app runs).
- **Fallbacks:** manual `IP:port` entry, or an opt-in **"Scan my network"** button that probes port 5555 on the local /24.
- Android 11+ phones keep using Wireless debugging (ADR 0005), which is the preferred and more secure option. Wi-Fi mode is offered there only as a fallback.

## Alternatives considered
- **Companion app streams directly over Wi-Fi (its own TCP server)** — works without adb, but the user asked for adb as the transport. It also adds a network listener to secure. Possible later.
- **Automatic background subnet scanning** — noisy on shared networks. Kept opt-in only.

## Consequences
- ➕ Wi-Fi works on Android 10 after a one-time USB plug-in.
- ➖ After every **phone reboot**, the user must plug in USB once and re-enable it. The UI must say this clearly.
- ➖ Port 5555 is reachable on the LAN while enabled. adb still requires the PC's RSA key to be authorized on the phone, but we warn the user to use it only on trusted networks and offer **"Disable Wi-Fi mode"** (`adb usb`).
- ➖ If the phone's IP changes (DHCP), the user may need to re-run setup over USB or use Scan or manual entry.
