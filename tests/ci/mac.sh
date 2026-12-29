#!/usr/bin/env bash
# Makes one of GitHub's Macs ready for AnyCU: dist/AnyCU.app from the build job, the two permissions a user would give it,
# a screen with room for windows, and none of the questions a new Mac asks. Works on such a throwaway Mac only.
#
#   tests/ci/mac.sh <AnyCU.tgz>
set -euo pipefail
cd "$(dirname "$0")/../.."

# It writes to the database macOS keeps permissions in. A real Mac protects that one, and it is nobody's to write to.
[[ "${GITHUB_ACTIONS:-}" == true && "$(sysctl -n hw.model)" == VirtualMac* && "$(csrutil status)" == *disabled* ]] ||
  { echo "Only on one of GitHub's throwaway Macs." >&2; exit 1; }

mkdir -p dist
tar -C dist -xzf "$1"
app="$PWD/dist/AnyCU.app" id=io.github.anycu.mac tmp="$(mktemp -d)"
codesign --verify --deep --strict "$app"

# Accessibility and Screen Recording, for this signature only.
codesign -d -r- "$app" 2>/dev/null | sed -n 's/^designated => //p' > "$tmp/requirement"
csreq -r "$tmp/requirement" -b "$tmp/requirement.bin"
hex="$(xxd -p "$tmp/requirement.bin" | tr -d '\n')"
for service in Accessibility ScreenCapture; do
  echo "INSERT OR REPLACE INTO access(service, client, client_type, auth_value, auth_reason, auth_version, csreq, flags, indirect_object_identifier_type, indirect_object_identifier, last_modified) VALUES('kTCCService$service', '$id', 0, 2, 4, 1, X'$hex', 0, 0, 'UNUSED', strftime('%s', 'now'));"
done | sudo sqlite3 -cmd '.timeout 30000' "/Library/Application Support/com.apple.TCC/TCC.db"
sudo killall tccd || true

# A screen of 1920×1080 (it comes with 1024×768), Finder in lists without hidden files, no Dock in the way, Save panels
# opened up, as they stay after somebody has done so once.
swift tests/ci/display.swift
defaults write com.apple.finder FXPreferredViewStyle -string Nlsv
defaults write com.apple.finder AppleShowAllFiles -bool false
defaults write -g AppleShowAllFiles -bool false
defaults write -g NSNavPanelExpandedStateForSaveMode -bool true
defaults write com.apple.finder ShowPathbar -bool false
defaults write com.apple.dock autohide -bool true
killall Finder Dock
# (Chrome came from Homebrew: at its first start macOS would ask whether to open it.)
sudo xattr -dr com.apple.quarantine "/Applications/Google Chrome.app"

# shellcheck source=/dev/null
source scripts/dev-env.sh
scripts/anycu.sh cli status | tee "$tmp/status"
grep -q 'accessibility: true · screen recording: true' "$tmp/status"
# The first picture an app takes of a window brings up macOS's own question, once.
open -g -a Calculator
sleep 2
scripts/anycu.sh cli shot Calculator "$tmp/shot.jpg" || true
sleep 2
at="$(osascript tests/ci/allow.applescript press)"
echo "macOS asked about pictures of windows: ${at:-no}"
killall Calculator
# A shared Mac: a speed limit missed by little is a warning in the steps after this one (`check` in tests/e2e/test_engine.py).
echo ANYCU_SLOW_MAC=1 >> "$GITHUB_ENV"
sw_vers
