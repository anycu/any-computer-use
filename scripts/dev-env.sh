#!/usr/bin/env bash
# Set up this shell to build AnyCU.
#
#   source scripts/dev-env.sh        # in your shell, before building
#
# On most Macs: the Rust toolchain on your PATH, cargo's target/, SwiftPM's app/.build and your Xcode.
#
# With an AnyCUDev disk image (the maintainer's setup), it is mounted and everything lives there: Rust, cargo
# output, the Swift build and every test bench, so tests keep their own Trash (the volume's .Trashes) and never
# touch your files. The image is looked for in ~/.anycu-dev; it grows as needed. Override the locations with
# ANYCU_DEV_IMAGE / ANYCU_DEV_VOLUME, or set them in scripts/dev-env.local.sh, which is read when it exists and is
# not part of the repository. ANYCU_DEV_IMAGE_CREATE=1 makes a missing image (40 GB at most); nothing else ever does.
#
# Either way ANYCU_DEV_SCRATCH is the folder where scripts and tests put their own files.

# shellcheck disable=SC2317  # the `exit` after each `return` is for when the script is run, not sourced

# Half the cores: builds run next to your work and to other checkouts' builds.
if [[ -z "${CARGO_BUILD_JOBS:-}" && -z "${CI:-}" ]]; then
  _jobs=$(($(sysctl -n hw.ncpu) / 2))
  export CARGO_BUILD_JOBS=$((_jobs < 2 ? 2 : _jobs))
  unset _jobs
fi

_local="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)/dev-env.local.sh"
# shellcheck source=/dev/null
[[ -f "$_local" ]] && source "$_local"
unset _local
ANYCU_DEV_IMAGE="${ANYCU_DEV_IMAGE:-$HOME/.anycu-dev/AnyCUDev.sparsebundle}"
ANYCU_DEV_VOLUME="${ANYCU_DEV_VOLUME:-/Volumes/AnyCUDev}"

if [[ ! -d "$ANYCU_DEV_IMAGE" && "${ANYCU_DEV_IMAGE_CREATE:-}" != 1 ]]; then
  # No image: this Mac's own tools and folders.
  _root="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
  export CARGO_TARGET_DIR="${ANYCU_TARGET_DIR:-${CARGO_TARGET_DIR:-$_root/target}}"
  export ANYCU_DEV_SCRATCH="$CARGO_TARGET_DIR/dev"
  mkdir -p "$ANYCU_DEV_SCRATCH"
  # The Command Line Tools can't build the app: use the installed Xcode for this shell when they are selected.
  if [[ -z "${DEVELOPER_DIR:-}" && "$(xcode-select -p 2>/dev/null)" != *.app/* && -d /Applications/Xcode.app ]]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
  fi
  [[ -z "${SDKROOT:-}" ]] && unset SDKROOT
  echo "dev-env: no disk image · $(cd "$_root" && rustc --version 2>/dev/null || echo 'rust missing (https://rustup.rs)') · Xcode: ${DEVELOPER_DIR:-$(xcode-select -p 2>/dev/null || echo 'not installed')}"
  unset _root
  return 0 2>/dev/null || exit 0
fi
export ANYCU_DEV_SCRATCH="$ANYCU_DEV_VOLUME"

if [[ -d "$ANYCU_DEV_VOLUME" ]]; then
  # Make sure the mounted volume is this image, not another one with the same name.
  _img="$(hdiutil info | awk -v vol="$ANYCU_DEV_VOLUME" '
    /^image-path/ { sub(/^image-path *: */, ""); img = $0 }
    index($0, vol) && $NF == vol { print img }' | head -1)"
  if [[ -n "$_img" && "$(cd "$_img" 2>/dev/null && pwd -P)" != "$(cd "$ANYCU_DEV_IMAGE" 2>/dev/null && pwd -P)" ]]; then
    echo "dev-env: $ANYCU_DEV_VOLUME is mounted from $_img, not $ANYCU_DEV_IMAGE. Eject it first." >&2
    unset _img
    return 1 2>/dev/null || exit 1
  fi
  unset _img
else
  if [[ ! -d "$ANYCU_DEV_IMAGE" ]]; then
    mkdir -p "$(dirname "$ANYCU_DEV_IMAGE")"
    hdiutil create -size 40g -type SPARSEBUNDLE -fs APFS -volname "$(basename "$ANYCU_DEV_VOLUME")" \
      "$ANYCU_DEV_IMAGE" >/dev/null || {
      echo "dev-env: could not create $ANYCU_DEV_IMAGE" >&2
      return 1 2>/dev/null || exit 1
    }
  fi
  hdiutil attach "$ANYCU_DEV_IMAGE" -nobrowse -owners on >/dev/null || {
    echo "dev-env: could not mount $ANYCU_DEV_IMAGE" >&2
    return 1 2>/dev/null || exit 1
  }
fi

# The image only grows into the disk's free space: warn before the Mac runs short.
_free_gb=$(df -g "$(dirname "$ANYCU_DEV_IMAGE")" | awk 'NR==2 {print $4}')
if [[ -n "$_free_gb" && "$_free_gb" -lt 3 ]]; then
  echo "dev-env: warning: only ${_free_gb} GB free on the disk holding $ANYCU_DEV_IMAGE" >&2
fi
unset _free_gb

export RUSTUP_HOME="$ANYCU_DEV_VOLUME/rust/rustup"
export CARGO_HOME="$ANYCU_DEV_VOLUME/rust/cargo"
# A second checkout (git worktree) must build elsewhere: with one folder, cargo takes the other tree's
# build of a crate for this one (same crate, older file dates) and links stale code. A linked worktree (its
# .git is a file) gets folders named after it, unless they are set. (What this script set for another
# checkout earlier in the same shell doesn't count.)
if [[ -n "${ANYCU_AUTO_TARGET_DIR:-}" && "${ANYCU_TARGET_DIR:-}" == "$ANYCU_AUTO_TARGET_DIR" ]]; then
  [[ "${ANYCU_SWIFT_BUILD:-}" == "${ANYCU_AUTO_SWIFT_BUILD:-}" ]] && unset ANYCU_SWIFT_BUILD
  unset ANYCU_TARGET_DIR
fi
unset ANYCU_AUTO_TARGET_DIR ANYCU_AUTO_SWIFT_BUILD
_root="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
if [[ -z "${ANYCU_TARGET_DIR:-}" && -f "$_root/.git" ]]; then
  export ANYCU_TARGET_DIR="$ANYCU_DEV_VOLUME/cargo-target/${_root##*/}"
  export ANYCU_AUTO_TARGET_DIR="$ANYCU_TARGET_DIR"
  if [[ -z "${ANYCU_SWIFT_BUILD:-}" ]]; then
    export ANYCU_SWIFT_BUILD="$ANYCU_DEV_VOLUME/xcode/app-build-${_root##*/}"
    export ANYCU_AUTO_SWIFT_BUILD="$ANYCU_SWIFT_BUILD"
  fi
fi
unset _root
export CARGO_TARGET_DIR="${ANYCU_TARGET_DIR:-$ANYCU_DEV_VOLUME/cargo-target/anycu}"
case ":$PATH:" in *":$CARGO_HOME/bin:"*) ;; *) export PATH="$CARGO_HOME/bin:$PATH" ;; esac

# Use full Xcode for this shell only (no sudo / xcode-select needed).
# Prefer a copy on the image, else /Applications/Xcode.app.
for _x in "$ANYCU_DEV_VOLUME/xcode/Xcode.app" "/Applications/Xcode.app"; do
  if [[ -d "$_x" ]]; then export DEVELOPER_DIR="$_x/Contents/Developer"; break; fi
done
unset _x
# An empty SDKROOT makes xcrun fall back to the Command Line Tools SDK.
[[ -z "${SDKROOT:-}" ]] && unset SDKROOT

echo "dev-env: $(rustc --version 2>/dev/null || echo 'rust missing (scripts/install-rust.sh)') · Xcode: ${DEVELOPER_DIR:-not installed (Command Line Tools)}"
