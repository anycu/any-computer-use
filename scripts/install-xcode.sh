#!/usr/bin/env bash
# Unpack a downloaded Xcode .xip onto the disk image of dev-env.sh and set it up.
#
#   scripts/install-xcode.sh <path to Xcode_<version>.xip>
#
# Steps that need admin rights (xcode-select, license, first launch) run with sudo.
set -euo pipefail

XIP="${1:?usage: install-xcode.sh <path to Xcode .xip>}"
# shellcheck source=/dev/null
source "$(dirname "$0")/dev-env.sh" >/dev/null
[[ "$ANYCU_DEV_SCRATCH" == "$ANYCU_DEV_VOLUME" ]] || { echo "No disk image here: put Xcode in /Applications instead." >&2; exit 1; }
VOL="$ANYCU_DEV_VOLUME"
DEST="$VOL/xcode"
APP="$DEST/Xcode.app"

[[ -f "$XIP" ]] || { echo "Not found: $XIP"; exit 1; }
[[ -e "$APP" ]] && { echo "$APP already exists. Remove it first to reinstall."; exit 1; }

echo "Checking the Apple signature on $(basename "$XIP")…"
if ! signature="$(pkgutil --check-signature "$XIP")" || ! grep -q "Apple Inc." <<<"$signature"; then
  echo "The .xip is not signed by Apple."; exit 1
fi

echo "Unpacking (this takes a while on a USB drive)…"
WORK="$DEST/.unpack"
rm -rf "$WORK"; mkdir -p "$WORK"
( cd "$WORK" && xip --expand "$XIP" )
UNPACKED="$(find "$WORK" -maxdepth 1 -name 'Xcode*.app' | head -1)"
[[ -n "$UNPACKED" ]] || { echo "No Xcode app found in the archive."; exit 1; }
mv "$UNPACKED" "$APP"
rm -rf "$WORK"

codesign --verify --deep --strict "$APP" 2>/dev/null && echo "Code signature OK" || echo "Warning: signature check failed"

# Keep Xcode's build output on the image too.
defaults write com.apple.dt.Xcode IDECustomDerivedDataLocation "$DEST/DerivedData"

echo "Selecting Xcode and accepting the license (needs your password)…"
sudo xcode-select -s "$APP/Contents/Developer"
sudo xcodebuild -license accept
sudo xcodebuild -runFirstLaunch

xcodebuild -version
echo "Done. Optional: delete $XIP to free space. Only the macOS platform is installed; skip iOS etc."
