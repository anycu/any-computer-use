#!/usr/bin/env bash
# Tests of install.sh: real downloads (file://), checksums and signatures, all in one temporary folder. Two throwaway
# identities in temporary keychains stand in for AnyCU's certificate and for somebody else's; the app is a stub.
# Nothing is opened, nothing is written outside the folder, the login keychain is not used.
#
# The stubs are programs whose files the installer replaces, so the rule in AGENTS.md (Verify) applies: no program's file
# goes within 30 s of its start. The installer waits for that by itself; all stubs start together, so only the first
# update takes that long. Nothing here may write over or delete a stub that was started, but the clean-up, which waits too.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)" || exit 1
T="$(cd "$T" && pwd -P)" || exit 1
cleanup() {
  pkill -9 -f "^$T/"  # the stubs that still run
  security delete-keychain "$T/ours.keychain-db" 2>/dev/null
  security delete-keychain "$T/other.keychain-db" 2>/dev/null
  echo "waiting 30 s before the stubs' files are deleted"
  sleep 30
  rm -rf "$T"
}
trap cleanup EXIT
KEYCHAINS="$(security list-keychains)"
mkdir -p "$T/home/Library/Preferences"
OURS="$("$ROOT/scripts/signing-keychain.sh" "$T/ours.keychain-db")" || exit 1
OTHER="$("$ROOT/scripts/signing-keychain.sh" "$T/other.keychain-db")" || exit 1

# On macOS 26, codesign finds an identity only in a keychain of the search list, even with --keychain. The list
# belongs to a home folder, so signing gets one of its own and the user's stays as it is.
HOME="$T/home" security list-keychains -d user -s "$T/ours.keychain-db" "$T/other.keychain-db"

# The script under test, with the stand-in's certificate instead of AnyCU's. Nothing else in it changes.
sed -E "s/^  cert=\"[0-9a-f]{40}\"$/  cert=\"$OURS\"/" "$ROOT/install.sh" > "$T/install.sh"
[[ "$(diff "$ROOT/install.sh" "$T/install.sh" | grep -c '^>')" == 1 ]] || { echo "FAIL the certificate line of install.sh was not found"; exit 1; }

# A stub app that runs until it is asked to quit.
cat > "$T/stub.swift" <<'S'
import AppKit
NSApplication.shared.setActivationPolicy(.prohibited)
NSApplication.shared.run()
S
swiftc -o "$T/stub" "$T/stub.swift" || exit 1

app() {  # <path of the app> <version> <bundle id>
  mkdir -p "$1/Contents/MacOS"
  cp "$T/stub" "$1/Contents/MacOS/AnyCU"
  plutil -create xml1 "$1/Contents/Info.plist"
  plutil -insert CFBundleIdentifier -string "$3" "$1/Contents/Info.plist"
  plutil -insert CFBundleExecutable -string AnyCU "$1/Contents/Info.plist"
  plutil -insert CFBundleShortVersionString -string "$2" "$1/Contents/Info.plist"
}
sign() { HOME="$T/home" codesign -f --keychain "$T/$1.keychain-db" -s "$2" "$3" 2>/dev/null; }
pack() {  # <release folder> <app>
  mkdir -p "$1"
  ditto -c -k --norsrc --noextattr --keepParent "$2" "$1/AnyCU.zip"
  (cd "$1" && shasum -a 256 AnyCU.zip > SHA256SUMS)
}

app "$T/new/AnyCU.app" 2.0 io.github.anycu.mac && sign ours "$OURS" "$T/new/AnyCU.app" && pack "$T/good" "$T/new/AnyCU.app"
cp -R "$T/good" "$T/badsum" && printf x >> "$T/badsum/AnyCU.zip"
cp -R "$T/good" "$T/nosum" && : > "$T/nosum/SHA256SUMS"
app "$T/theirs/AnyCU.app" 6.6 io.github.anycu.mac && sign other "$OTHER" "$T/theirs/AnyCU.app" && pack "$T/othersigner" "$T/theirs/AnyCU.app"
app "$T/id/AnyCU.app" 6.6 com.example.other && sign ours "$OURS" "$T/id/AnyCU.app" && pack "$T/otherid" "$T/id/AnyCU.app"
cp -R "$T/new" "$T/edited" && plutil -replace CFBundleShortVersionString -string 6.6 "$T/edited/AnyCU.app/Contents/Info.plist" && pack "$T/tampered" "$T/edited/AnyCU.app"

N=0 OK=0
check() {  # <name> <condition…>
  N=$((N + 1))
  if "${@:2}"; then OK=$((OK + 1)); echo "PASS $1"; else echo "FAIL $1"; sed 's/^/     /' "$T/out"; fi
}
# install <release> <folder> [VAR=value…]: runs the script; its exit code is in RC, its words in $T/out.
install() {
  env ANYCU_RELEASE_BASE="file://$T/$1" ANYCU_INSTALL_DIR="$2" ANYCU_NO_OPEN=1 "${@:3}" sh "$T/install.sh" > "$T/out" 2>&1
  RC=$?
}
version() { plutil -extract CFBundleShortVersionString raw "$1/AnyCU.app/Contents/Info.plist" 2>/dev/null; }
installed() { [[ $RC == 0 && "$(version "$1")" == "$2" && "$(ls -A "$1")" == AnyCU.app ]]; }
kept() { refused "$1" AnyCU.app "$2" && [[ "$(version "$1")" == 1.0 ]]; }  # the older copy is untouched
refused() {  # <folder> <what is in it> <words>
  [[ $RC != 0 && "$(ls -A "$1" 2>/dev/null)" == "$2" ]] && grep -q "$3" "$T/out"
}

install good "$T/a"; check "a good install" installed "$T/a" 2.0
says() { grep -q "$1" "$T/out" && ! grep -q "$2" "$T/out"; }
check "a first install says what happens next" says "setup window" Updated

start() {  # <folder> [version]: a copy of AnyCU that runs from there
  app "$T/$1/AnyCU.app" "${2:-1.0}" io.github.anycu.installtest
  "$T/$1/AnyCU.app/Contents/MacOS/AnyCU" & echo $! > "$T/pid-$1"
  disown
}
use() { STUB="$(cat "$T/pid-$1")"; rm -f "$T/opened" "$T/note"; }  # the next case is about that copy
for d in b c i j k l m; do start "$d"; done
for v in 2.0 2.0.0 3.0 1.10 1.9; do start "v$v" "$v"; done
sleep 1
use b
install good "$T/b"; check "an update over an older copy" installed "$T/b" 2.0
quit() { ! kill -0 "$STUB" 2>/dev/null && grep -q "running AnyCU to quit" "$T/out"; }
check "the running older copy was asked to quit" quit
check "but not in its first seconds" grep -q "started a moment ago" "$T/out"
check "an update says so, and nothing about the setup" says "Updated $T/b/AnyCU.app (from 1.0 to 2.0)" "setup window"

# macOS's protection of installed apps answers "Operation not permitted", as the user-immutable flag does.
app "$T/g/AnyCU.app" 1.0 io.github.anycu.installtest
chflags uchg "$T/g/AnyCU.app"
install good "$T/g"
chflags nouchg "$T/g/AnyCU.app"
check "a copy macOS protects: it says what to allow, the old copy stays" kept "$T/g" "App Management"

# `open` fails when nobody is signed in at the screen. This one only fails.
mkdir "$T/bin" && printf '#!/bin/sh\nexit 1\n' > "$T/bin/open" && chmod +x "$T/bin/open"
install good "$T/h" ANYCU_NO_OPEN= PATH="$T/bin:$PATH"
check "an app that can't be opened is installed all the same" installed "$T/h" 2.0
unopened() { [[ "$(grep -n "Installed $T/h" "$T/out" | cut -d: -f1)" -lt "$(grep -n "Open it from $T/h" "$T/out" | cut -d: -f1)" ]]; }
check "and that is said first" unopened

# A copy that doesn't quit (stopped, so it can't answer): the old app stays.
use c; kill -STOP "$STUB"
install good "$T/c" ANYCU_TEST_QUIT_TRIES=2
check "a running copy that does not quit is left alone" kept "$T/c" "still running"
kill -9 "$STUB"

# AnyCU updating itself: it names its own process, its version and a file for the reason. `open` writes down what it got.
# shellcheck disable=SC2016  # the script it writes expands $1
printf '#!/bin/sh\necho "$1" >> "%s/opened"\n' "$T" > "$T/bin/open"
update() {  # <release> <folder> [VAR=value…]
  install "$1" "$2" ANYCU_NO_OPEN= PATH="$T/bin:$PATH" ANYCU_UPDATE_PID="$STUB" ANYCU_UPDATE_NOTE="$T/note" ANYCU_VERSION=2.0 "${@:3}"
}
alive() { kill -0 "$STUB" 2>/dev/null; }
opened() { [[ "$(cat "$T/opened" 2>/dev/null)" == "$1" ]]; }
is_kept() { kept "$T/i" "$1" && alive && [[ ! -e "$T/opened" && ! -e "$T/note" ]]; }

use j; ANOTHER="$STUB"
use i
update good "$T/i" ANYCU_VERSION=2.1; check "an update to another version than the one asked for: refused, AnyCU stays open" is_kept "not 2.1"
update othersigner "$T/i"; check "an update signed by somebody else: refused, AnyCU stays open" is_kept "not signed with"
update badsum "$T/i"; check "an update with a wrong checksum: refused, AnyCU stays open" is_kept "does not match"
kill -STOP "$STUB"
update good "$T/i" ANYCU_TEST_QUIT_TRIES=2; check "an update while AnyCU can't quit: the old copy stays" is_kept "did not close in time"
kill -CONT "$STUB"; sleep 1; alive && kill "$STUB"
use m
update good "$T/m"
done_well() { installed "$T/m" 2.0 && ! alive && opened "$T/m/AnyCU.app" && [[ ! -e "$T/note" ]]; }
check "an update: AnyCU quits, the new copy is opened" done_well
only_that() { kill -0 "$ANOTHER"; }
check "another copy that runs is not asked to quit" only_that
kill "$ANOTHER"

for v in 2.0 2.0.0 3.0 1.10 1.9; do
  use "v$v"
  update good "$T/v$v"
  if [[ $v == 1.* ]]; then
    check "an update from $v to 2.0" installed "$T/v$v" 2.0
  else
    not_older() { [[ $RC != 0 && "$(version "$T/v$v")" == "$v" ]] && alive && grep -q "is not newer" "$T/out"; }
    check "an update from $v to 2.0: refused, nothing changes" not_older
    kill "$STUB"
  fi
done

use k
chflags uchg "$T/k/AnyCU.app"
update good "$T/k"
chflags nouchg "$T/k/AnyCU.app"
back() { kept "$T/k" "App Management" && ! alive && opened "$T/k/AnyCU.app" && [[ "$(wc -l < "$T/note")" -eq 1 ]] && grep -q "App Management" "$T/note"; }
check "a swap that fails after AnyCU quit: the old copy is opened, the reason is kept for it" back

use l; kill "$STUB"; sleep 0.5
update good "$T/l"
closed() { kept "$T/l" "was closed" && [[ ! -e "$T/opened" && ! -e "$T/note" ]]; }
check "AnyCU was quit during the download: nothing is installed or opened" closed

for case in "badsum:a wrong checksum:does not match" "nosum:no checksum for the file:does not match" \
  "othersigner:a file signed by another identity:not signed with" "otherid:another app signed by us:not signed with" \
  "tampered:an app changed after signing:not signed with" "missing:a release that is not there:could not download"; do
  IFS=: read -r release name words <<< "$case"
  install "$release" "$T/c"; check "$name: refused, the old copy stays" kept "$T/c" "$words"
done

mkdir -p "$T/d/AnyCU.app/Contents" && cp "$T/id/AnyCU.app/Contents/Info.plist" "$T/d/AnyCU.app/Contents/"
install good "$T/d"; check "another app in that place: refused" refused "$T/d" AnyCU.app "another app"

install good "$T/e" ANYCU_TEST_ARM64=0; check "an Intel Mac: refused" refused "$T/e" "" "Apple silicon"
install good "$T/e" ANYCU_TEST_MACOS=15.7; check "an old macOS: refused" refused "$T/e" "" "macOS 26"

# Cut off at every tenth line, and inside the last one: nothing may happen.
nothing() { [[ ! -e "$T/f" && ! -s "$T/ran" ]]; }
: > "$T/ran"
LINES_ALL=$(wc -l < "$T/install.sh")
for ((n = 10; n < LINES_ALL; n += 10)); do
  head -n "$n" "$T/install.sh" | env ANYCU_RELEASE_BASE="file://$T/good" ANYCU_INSTALL_DIR="$T/f" ANYCU_NO_OPEN=1 sh 2>/dev/null >> "$T/ran"
done
head -c "$(($(wc -c < "$T/install.sh") - 9))" "$T/install.sh" | env ANYCU_RELEASE_BASE="file://$T/good" ANYCU_INSTALL_DIR="$T/f" ANYCU_NO_OPEN=1 sh 2>/dev/null >> "$T/ran"
check "a cut-off script does nothing" nothing

same() { [[ "$(security list-keychains)" == "$KEYCHAINS" ]]; }
check "the keychain search list is as it was" same

echo "$OK/$N passed"
[[ $OK == "$N" ]]
