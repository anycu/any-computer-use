#!/usr/bin/env bash
# Build AnyCU.app: Rust core (static lib) + MCP bridge + SwiftUI shell,
# assembled into an app bundle and signed.
#
#   scripts/build-app.sh            # dist/AnyCU.app: the dev build the tests use (dev CLI, test auto-approve)
#   scripts/build-app.sh --release  # dist/release/AnyCU.app: the build people use, without those two
#   scripts/build-app.sh --install  # the same build, then installed to /Applications
#   scripts/build-app.sh --probe    # "dist/AnyCU Probe.app": an app macOS has never seen, for trying a first
#                                   # install without touching the real app's permissions
#
# Signed with ANYCU_SIGN_ID, else the identity named "AnyCU" if a keychain has it, else ad hoc.
# ANYCU_SIGN_KEYCHAIN: look for the identity in this keychain file only. ANYCU_VERSION: the version, instead of
# the one in Cargo.toml (scripts/release.sh sets it).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=/dev/null
source "$ROOT/scripts/dev-env.sh" >/dev/null

MODE="${1:-}"
case "$MODE" in ""|--release|--install|--probe) ;; *) echo "build-app: unknown option $MODE" >&2; exit 2 ;; esac
SIGN_ID="${ANYCU_SIGN_ID:-}"
if [[ -z "$SIGN_ID" ]]; then
  SIGN_ID="-"
  # Not `find-identity -v`: a self-signed identity is never "valid" (trusted), and signs all the same.
  [[ "$(security find-identity -p codesigning)" == *'"AnyCU"'* ]] && SIGN_ID="AnyCU"
fi
BUNDLE_ID="io.github.anycu.mac"
VERSION="${ANYCU_VERSION:-$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed -E 's/.*"(.*)"/\1/')}"
SHORT_VERSION="${VERSION%%-*}"
NAME="AnyCU"
OUT="$ROOT/dist"
[[ "$MODE" == "--release" || "$MODE" == "--install" ]] && OUT="$ROOT/dist/release"
if [[ "$MODE" == "--probe" ]]; then
  BUNDLE_ID="io.github.anycu.probe"
  NAME="AnyCU Probe"
fi
APP="$OUT/$NAME.app"
DEFAULT_SWIFT_BUILD="$ROOT/app/.build"
[[ "$ANYCU_DEV_SCRATCH" == "$ANYCU_DEV_VOLUME" ]] && DEFAULT_SWIFT_BUILD="$ANYCU_DEV_VOLUME/xcode/app-build"  # on the disk image
SWIFT_BUILD="${ANYCU_SWIFT_BUILD:-$DEFAULT_SWIFT_BUILD}"

echo "→ Rust core"
# Only the dev build includes the test CLI and headless auto-approve (they use the app's
# permissions without its rules).
FEATURES=(--locked)
[[ -z "$MODE" ]] && FEATURES=(--features anycu-ffi/dev)
cargo build --release -p anycu-ffi -p anycu-mcp "${FEATURES[@]}" --quiet
RUST_LIB="$CARGO_TARGET_DIR/release"

echo "→ SwiftUI shell"
# SwiftPM does not notice a changed Rust static library; force a relink.
rm -f "$SWIFT_BUILD/release/AnyCU"
(cd "$ROOT/app" && ANYCU_RUST_LIB="$RUST_LIB" swift build -c release ${CARGO_BUILD_JOBS:+-j "$CARGO_BUILD_JOBS"} --scratch-path "$SWIFT_BUILD" 2>&1 | grep -E "error:|warning: unre|Build complete" || true)
SWIFT_BIN="$SWIFT_BUILD/release/AnyCU"
[[ -x "$SWIFT_BIN" ]] || { echo "Swift build failed"; exit 1; }
# Proof, read from the binary: the refusal that only a build without the dev feature has is there, and nothing of
# the dev feature is (its environment variable, the CLI's symbols).
if [[ -n "$MODE" ]]; then
  if ! LC_ALL=C grep -aqF "The dev CLI is only in dev builds" "$SWIFT_BIN" ||
    LC_ALL=C grep -aqF "ANYCU_EXIT_WITH_PID" "$SWIFT_BIN" ||
    LC_ALL=C grep -aqF "dev release base" "$SWIFT_BIN" ||
    LC_ALL=C grep -aqF "anycu_spike" "$SWIFT_BIN"; then
    echo "build-app: this binary has the dev CLI or another test hook in it (or the check can't tell). Not a release build." >&2
    exit 1
  fi
fi

echo "→ Bundle"
STAGE="$(mktemp -d)/AnyCU.app"
mkdir -p "$STAGE/Contents/MacOS" "$STAGE/Contents/Resources"
cp "$SWIFT_BIN" "$STAGE/Contents/MacOS/AnyCU"
# The probe has no bridge: no agent can be pointed at it.
[[ "$MODE" == "--probe" ]] || cp "$RUST_LIB/anycu-mcp" "$STAGE/Contents/MacOS/anycu-mcp"
# The Chrome extension, loaded by the user from here (Settings shows the folder).
cp -R "$ROOT/extension" "$STAGE/Contents/Resources/chrome-extension"
if [[ -f "$ROOT/design/icon/AppIcon.icns" ]]; then
  cp "$ROOT/design/icon/AppIcon.icns" "$STAGE/Contents/Resources/AppIcon.icns"
fi
if [[ -d "$ROOT/design/icon/Assets.car.d" ]]; then
  cp "$ROOT/design/icon/Assets.car.d/Assets.car" "$STAGE/Contents/Resources/Assets.car" 2>/dev/null || true
fi
cp "$ROOT/LICENSE" "$ROOT/THIRD_PARTY_NOTICES.md" "$STAGE/Contents/Resources/"
cat > "$STAGE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleExecutable</key><string>AnyCU</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleIconName</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$SHORT_VERSION</string>
  <key>CFBundleVersion</key><string>$(date +%Y%m%d%H%M)</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>LSUIElement</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHumanReadableCopyright</key><string>Copyright © 2026 Vansh (vanzsh). MIT License.</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticTermination</key><false/>
  <key>NSSupportsSuddenTermination</key><false/>
  <key>NSScreenCaptureUsageDescription</key><string>AnyCU shows a live preview of the window an agent is using and sends agents a picture of it.</string>
</dict>
</plist>
PLIST

sign() {  # <identifier> <path>
  local out
  out="$(codesign --force --options runtime ${ANYCU_SIGN_KEYCHAIN:+--keychain "$ANYCU_SIGN_KEYCHAIN"} --sign "$SIGN_ID" \
    --identifier "$1" "$2" 2>&1)" || {
    echo "$out" >&2
    echo "build-app: signing failed (is the \"$SIGN_ID\" certificate in a keychain?)" >&2
    exit 1
  }
}
[[ "$MODE" == "--probe" ]] || sign "$BUNDLE_ID.mcp" "$STAGE/Contents/MacOS/anycu-mcp"
sign "$BUNDLE_ID" "$STAGE"
# No entitlement, ever: AnyCU holds the user's Accessibility and Screen Recording, and each one would weaken what macOS
# checks about it (with "disable-library-validation" another program could run its code as AnyCU).
if [[ -n "$MODE" ]]; then
  for f in "$STAGE"/Contents/MacOS/*; do
    [[ -z "$(codesign -d --entitlements - "$f" 2>/dev/null)" ]] || { echo "build-app: $f has entitlements" >&2; exit 1; }
  done
fi

# No program's file goes within 30 s of its start (AGENTS.md, Verify): the installer's own functions see to that. Taken
# by name, so the installer itself never runs here; without them the build stops.
WAIT="$(sed -n '/^SETTLE=[0-9]*$/p' "$ROOT/install.sh")"
for f in fail unsettled let_settle opened_here ask_to_quit retire_old delete_old; do
  part="$(sed -n "/^$f() {\$/,/^}\$/p" "$ROOT/install.sh")"
  [[ "$part" == "$f() {"*$'\n}' ]] || { echo "build-app: $f was not found in install.sh" >&2; exit 1; }
  WAIT+=$'\n'"$part"
done
[[ "$WAIT" == SETTLE=[0-9]* ]] || { echo "build-app: SETTLE was not found in install.sh" >&2; exit 1; }
eval "$WAIT"
mkdir -p "$OUT"
# (Nothing starts from dist/release, so programs of other copies hold that up for a moment only.)
if [[ -e "$APP" ]]; then
  app="$APP"
  if [[ "$OUT" == */release ]]; then let_settle "$SETTLE"; else let_settle; fi
  rm -rf "$APP"
fi
mv "$STAGE" "$APP"
echo "Built $APP ($VERSION)"
if [[ "$SIGN_ID" == "-" ]]; then
  echo "Signed ad hoc: macOS asks for the app's permissions again after every build. To keep them, see \"Build and check\" in CONTRIBUTING.md."
fi

if [[ "$MODE" == "--install" ]]; then
  DEST=/Applications/AnyCU.app
  # shellcheck disable=SC2034  # read by let_settle, which comes out of install.sh through eval
  app="$DEST"; let_settle "$SETTLE"
  osascript -e "tell application id \"$BUNDLE_ID\" to quit" >/dev/null 2>&1 || true
  pkill -f "$DEST/Contents/MacOS/AnyCU" 2>/dev/null || true
  sleep 1
  let_settle
  # An app with another bundle id at the same path is kept as a backup.
  if [[ -d "$DEST" ]]; then
    OLD_ID="$(defaults read "$DEST/Contents/Info.plist" CFBundleIdentifier 2>/dev/null || true)"
    if [[ "$OLD_ID" != "$BUNDLE_ID" ]]; then
      BACKUP="$HOME/Library/Application Support/AnyCU/backup"
      mkdir -p "$BACKUP"
      rm -rf "$BACKUP/AnyCU-$OLD_ID.app"
      mv "$DEST" "$BACKUP/AnyCU-$OLD_ID.app"
      echo "Moved the older AnyCU ($OLD_ID) to $BACKUP"
    fi
  fi
  rm -rf "$DEST.v2-tmp"
  ditto "$APP" "$DEST.v2-tmp"
  let_settle
  if [[ -e "$DEST" ]]; then
    old="$DEST.old-$$"
    mv "$DEST" "$old"
    mv "$DEST.v2-tmp" "$DEST"
    retire_old
    delete_old
  else
    mv "$DEST.v2-tmp" "$DEST"
  fi
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST" >/dev/null 2>&1 || true
  echo "Installed $DEST"
fi
