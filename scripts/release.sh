#!/usr/bin/env bash
# Makes the files of a release in dist/release/: AnyCU.zip (install.sh and the updater), AnyCU.dmg (browsers),
# VERSION (one line, what installed copies ask for), anycu.rb (the Homebrew cask) and SHA256SUMS. It publishes nothing. How a release is made: docs/releasing.md.
#
#   scripts/release.sh 1.2.3
#     --test          a test build: any signature will do, even ad hoc, and every file name says TEST
#     --allow-dirty   with uncommitted changes (tests only)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
die() { echo "release: $1" >&2; exit 1; }

VERSION="" TEST="" DIRTY=""
for a in "$@"; do
  case "$a" in
    --test) TEST=-TEST ;;
    --allow-dirty) DIRTY=1 ;;
    -*) die "unknown option $a" ;;
    *) [[ -z "$VERSION" ]] || die "one version only"; VERSION="$a" ;;
  esac
done
[[ -n "$VERSION" ]] || die "usage: scripts/release.sh <version> [--test] [--allow-dirty]"
CARGO_VERSION="$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)"/\1/')"
[[ "$VERSION" == "${CARGO_VERSION%-dev}" ]] || die "$VERSION is not the version in Cargo.toml ($CARGO_VERSION, so ${CARGO_VERSION%-dev})"
[[ -n "$DIRTY" || -z "$(git status --porcelain)" ]] || die "the tree has uncommitted changes"

OUT="$ROOT/dist/release"
APP="$OUT/AnyCU.app"
rm -rf "$OUT"
ANYCU_VERSION="$VERSION" scripts/build-app.sh --release
codesign --verify --deep --strict "$APP"
# install.sh accepts only this certificate, so a release signed by another one could not be installed.
CERT="$(sed -nE 's/^  cert="([0-9a-f]{40})"$/\1/p' install.sh)"
[[ -n "$TEST" ]] || codesign --verify -R="certificate leaf = H\"$CERT\"" "$APP" 2>/dev/null ||
  die "the build is signed ad hoc or with another certificate than the one in install.sh (--test allows it)"
[[ "$(lipo -archs "$APP/Contents/MacOS/AnyCU")" == arm64 ]] || die "expected a build for Apple silicon only"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
ZIP="AnyCU$TEST.zip" DMG="AnyCU$TEST.dmg" SUMS="SHA256SUMS$TEST" NUMBER="VERSION$TEST" CASK="anycu$TEST.rb"
# No resource forks or extended attributes: the signature needs none, and any unzip tool then gives the same app.
ditto -c -k --norsrc --noextattr --keepParent "$APP" "$OUT/$ZIP"
ditto -x -k "$OUT/$ZIP" "$TMP/unzipped"
codesign --verify --deep --strict "$TMP/unzipped/AnyCU.app"
# The number the app itself shows (a pre-release's without the part after the hyphen), read from the zip.
plutil -extract CFBundleShortVersionString raw "$TMP/unzipped/AnyCU.app/Contents/Info.plist" > "$OUT/$NUMBER"
[[ "$(cat "$OUT/$NUMBER")" == "${VERSION%%-*}" ]] || die "the app in the zip is $(cat "$OUT/$NUMBER"), not $VERSION"

mkdir "$TMP/dmg"
ditto "$APP" "$TMP/dmg/AnyCU.app"
ln -s /Applications "$TMP/dmg/Applications"
hdiutil create -quiet -volname "AnyCU$TEST" -srcfolder "$TMP/dmg" -fs HFS+ -format UDZO "$OUT/$DMG"

scripts/cask.sh "$VERSION" "$OUT/$ZIP" > "$OUT/$CASK"
(cd "$OUT" && shasum -a 256 "$ZIP" "$DMG" "$NUMBER" "$CASK" > "$SUMS")

echo
echo "AnyCU $VERSION${TEST:+ (test build, not for people)}, for Apple silicon only, in $OUT:"
cat "$OUT/$SUMS"
# The certificate every copy of AnyCU must be signed with; install.sh checks the same line.
codesign -d -r- "$APP" 2>/dev/null
