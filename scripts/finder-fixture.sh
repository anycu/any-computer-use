#!/usr/bin/env bash
# Scratch Finder bench for tests/e2e/test_finder.py and dogfood runs: a folder of
# ~800 dummy files shaped like a Downloads folder (.flac, .opus, .png) on the dev
# disk, and a small disk image mounted as "another drive". Only touches what it
# creates.
#
#   scripts/finder-fixture.sh up      # create (idempotent); prints SRC=… and DEST=…
#   scripts/finder-fixture.sh reset   # fresh files, empty drive
#   scripts/finder-fixture.sh down    # close its Finder windows, eject, delete
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="${ANYCU_FINDER_BENCH:-${ANYCU_DEV_SCRATCH:?run: source scripts/dev-env.sh}/finder-bench}"
SRC="$BASE/${ANYCU_FINDER_FOLDER:-Bench Downloads}"
IMG="$BASE/drive.dmg"
VOL_NAME="${ANYCU_FINDER_DRIVE:-US-Bench-Drive}"
DEST="/Volumes/$VOL_NAME"

songs=(
  "Zara Sa" "Midnight Rain" "Blue Hour" "Paper Planes" "Northern Lights" "Slow Burn"
  "Glass Houses" "Golden Mile" "Satellite Heart" "River Song" "Low Tide" "Velvet Sky"
)

make_files() {
  rm -rf "$SRC"; mkdir -p "$SRC"
  local i
  # The named songs the tests select (.flac), plus look-alike PNGs that sort right
  # next to them (the incident: rows showing other files at the old position).
  for s in "${songs[@]}"; do
    printf 'fLaC dummy %s\n' "$s" > "$SRC/$s.flac"
    printf 'PNG dummy %s\n' "$s" > "$SRC/$s.png"
  done
  for i in $(seq -w 1 260); do printf 'fLaC %s\n' "$i" > "$SRC/Track $i.flac"; done
  for i in $(seq -w 1 260); do printf 'OggS %s\n' "$i" > "$SRC/Voice memo $i.opus"; done
  for i in $(seq -w 1 256); do printf 'PNG %s\n' "$i" > "$SRC/IMG_$i.png"; done
}

mount_drive() {
  if [[ ! -d "$DEST" ]]; then
    [[ -f "$IMG" ]] || hdiutil create -quiet -size 40m -fs APFS -volname "$VOL_NAME" "$IMG"
    hdiutil attach -quiet -noautoopen "$IMG" >/dev/null
  fi
}

close_windows() {
  # Close the bench's Finder windows *before* deleting anything: Finder sends a
  # window whose folder disappears to another folder (the user's Downloads),
  # where it would stay open. Uses the dev CLI (no AppleScript: that would ask
  # for Automation access). Never quits Finder.
  local cli="$ROOT/scripts/anycu.sh"
  [[ -d "${ANYCU_APP:-$ROOT/dist/AnyCU.app}" ]] || return 0
  local t i wid
  local titles=("$(basename "$SRC")" "$VOL_NAME" "$(basename "$BASE")")
  if [[ -d "$SRC" ]]; then
    while IFS= read -r d; do titles+=("$(basename "$d")"); done < <(find "$SRC" -mindepth 1 -maxdepth 1 -type d)
  fi
  # Windows whose title is exactly a bench folder's name, closed by window id (a title like
  # "Keep" must never match the user's "Keep receipts" window).
  for t in "${titles[@]}"; do
    for _ in 1 2 3; do
      wid=$("$cli" cli wins Finder 2>/dev/null | awk -v t="$t" '
        match($0, /Some\(([0-9]+)\) "/) { id = substr($0, RSTART + 5, RLENGTH - 8)
          rest = substr($0, RSTART + RLENGTH); title = substr(rest, 1, index(rest, "\"") - 1)
          if (title == t) { print id; exit } }')
      [[ -n "$wid" ]] || break
      i=$("$cli" cli tree "Finder@$wid" 400 2>/dev/null | grep -o '\[[0-9]*\] Button(CloseButton)' | head -1 | tr -dc '0-9' || true)
      [[ -n "$i" ]] || break
      "$cli" cli press "Finder@$wid" "$i" >/dev/null 2>&1 || break
      sleep 0.5
    done
  done
}

case "${1:-up}" in
  up)
    mkdir -p "$BASE"
    # shellcheck disable=SC2012  # only a count, of files this script made
    [[ -d "$SRC" && $(ls "$SRC" | wc -l) -ge 800 ]] || make_files
    mount_drive
    echo "SRC=$SRC"; echo "DEST=$DEST"
    ;;
  reset)
    close_windows
    mkdir -p "$BASE"; make_files; mount_drive
    find "$DEST" -mindepth 1 -maxdepth 1 ! -name '.*' -exec rm -rf {} +
    echo "SRC=$SRC"; echo "DEST=$DEST"
    ;;
  down)
    close_windows
    [[ -d "$DEST" ]] && hdiutil detach -quiet "$DEST" || true
    rm -rf "$BASE"
    echo "removed $BASE"
    ;;
  *) echo "usage: $0 up|reset|down"; exit 2 ;;
esac
