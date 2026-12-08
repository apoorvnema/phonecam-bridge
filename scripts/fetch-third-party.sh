#!/usr/bin/env sh
# Downloads the pinned Android platform-tools and puts adb in third_party/adb/ (Linux, macOS).
# See fetch-third-party.ps1 for Windows. Update VERSION and the SHA-256 values together.
set -eu
VERSION=37.0.4
case "$(uname -s)" in
  Linux)  OS=linux;  SHA256=dc3b78d8707b2163a510bc6a4715315e7735df71282d5112544fceeb96ad9ec8 ;;
  Darwin) OS=darwin; SHA256=afc79bd65189cd57bbd55ee86cecbf5ceac7df986eb44c089fe20b2797112045 ;;
  *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;;
esac
URL="https://dl.google.com/android/repository/platform-tools_r${VERSION}-${OS}.zip"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/third_party/adb"
if [ -f "$DEST/VERSION" ] && [ "$(cat "$DEST/VERSION")" = "$VERSION" ]; then
  echo "adb $VERSION already in $DEST"; exit 0
fi
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
echo "Downloading $URL"
curl -fsSL "$URL" -o "$TMP/pt.zip"
if command -v sha256sum >/dev/null; then ACTUAL=$(sha256sum "$TMP/pt.zip" | cut -d' ' -f1)
else ACTUAL=$(shasum -a 256 "$TMP/pt.zip" | cut -d' ' -f1); fi
[ "$ACTUAL" = "$SHA256" ] || { echo "SHA-256 mismatch: expected $SHA256, got $ACTUAL" >&2; exit 1; }
unzip -q "$TMP/pt.zip" -d "$TMP"
mkdir -p "$DEST"
cp "$TMP/platform-tools/adb" "$TMP/platform-tools/NOTICE.txt" "$DEST/"
echo "$VERSION" > "$DEST/VERSION"
echo "adb $VERSION -> $DEST"
