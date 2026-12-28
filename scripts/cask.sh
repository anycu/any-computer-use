#!/usr/bin/env bash
# Prints the Homebrew cask of a release: packaging/homebrew/anycu.rb with the version and the checksum of its zip.
#
#   scripts/cask.sh <version> <AnyCU.zip>
set -euo pipefail
die() { echo "cask: $1" >&2; exit 1; }
[[ $# -eq 2 ]] || die "usage: scripts/cask.sh <version> <AnyCU.zip>"
[[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || die "not a version: $1"
[[ -f "$2" ]] || die "no such file: $2"
SUM="$(shasum -a 256 < "$2" | cut -d ' ' -f 1)"
CASK="$(sed -E "s/^  version \".*\"\$/  version \"$1\"/; s/^  sha256 \".*\"\$/  sha256 \"$SUM\"/; /^# /d" "$(dirname "$0")/../packaging/homebrew/anycu.rb")"
[[ "$(grep -cxF -e "  version \"$1\"" -e "  sha256 \"$SUM\"" <<< "$CASK")" -eq 2 ]] || die "packaging/homebrew/anycu.rb has no version or no sha256 line"
printf '%s\n' "$CASK"
