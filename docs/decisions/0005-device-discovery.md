# 0005 — Discover devices via adb track-devices + mDNS

- **Status:** Accepted. Extended by [0007](0007-wifi-on-android-10.md) for Android 10, which has no Wireless debugging.
- **Date:** 2026-12-08

## Context
Users expect phones to "just appear" when plugged in or on the same Wi-Fi.

## Decision
- **USB and already-connected devices:** keep a `host:track-devices` subscription open on the adb server for live add, remove and state-change events.
- **Wi-Fi:** browse mDNS for Android 11+ Wireless debugging services: `_adb-tls-pairing._tcp` (show **Pair**) and `_adb-tls-connect._tcp` (show **Connect**).
- **Pairing:** a 6-digit code (`adb pair`), or a QR code the app generates (`WIFI:T:ADB;S:<name>;P:<password>;;`), after which we wait for that service name to appear and pair automatically.

## Alternatives considered
- **Subnet port scan for 5555** — slow, noisy and only finds legacy `adb tcpip` devices. Not done by default.
- **Polling `adb devices`** — simpler, but laggy and wasteful compared to tracking.

## Consequences
- ➕ Instant USB detection; zero-config Wi-Fi discovery; secure TLS pairing.
- ➖ mDNS can be blocked on some routers or corporate networks. Offer manual `IP:port` entry as a fallback.
- ➖ The wireless debugging port changes after each phone reboot or toggle. Re-resolve through mDNS and don't store ports permanently.
