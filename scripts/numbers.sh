#!/usr/bin/env bash
# The numbers AnyCU is described with, measured on this Mac: how long reads, clicks and typing take, memory, size, code.
# What each one means and leaves out: docs/numbers.md.
#
#   scripts/numbers.sh                 measures (about four minutes) and prints one table
#   scripts/numbers.sh --md            the table as Markdown, for docs/numbers.md
#   scripts/numbers.sh --json <file>   also writes the figures to a file
#   ANYCU_APP=<copy of the dev build>  measure that copy instead of dist/AnyCU.app
#
# Builds nothing. Works in the background, only in windows it opens itself, and closes them. TextEdit, Calculator,
# Excel, Word and PowerPoint are measured only when they aren't running: a running one is yours, and is left alone.
# Exit code: 0 every row was measured, 3 some were skipped (the output says why), 1 something failed.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
[[ "${1:-}" == -h || "${1:-}" == --help ]] && { sed -n '2,13p' "$0"; exit 0; }
# shellcheck source=/dev/null
source "$ROOT/scripts/dev-env.sh" >/dev/null || exit 1

APP="${ANYCU_APP:-$ROOT/dist/AnyCU.app}"
[[ -d "$APP" ]] || { echo "numbers: no app at $APP. Build one with scripts/build-app.sh, or set ANYCU_APP." >&2; exit 1; }
ANYCU_APP="$(cd "$APP" && pwd)"; export ANYCU_APP
# A release build has no dev CLI: asked for one, it would start as the app itself.
if LC_ALL=C grep -aqF "The dev CLI is only in dev builds" "$ANYCU_APP/Contents/MacOS/AnyCU"; then
  echo "numbers: $ANYCU_APP is a release build; this needs a dev build (scripts/build-app.sh)." >&2; exit 1
fi

# shellcheck source=/dev/null
source "$ROOT/scripts/window-lock.sh"
trap window_lock_drop EXIT
waited=0
until window_lock_take; do
  [[ $waited -eq 0 ]] && echo "waiting for the window lock (pid $(window_lock_holder))…" >&2
  [[ $waited -ge 3600 ]] && { echo "numbers: the window lock was held for an hour; giving up." >&2; exit 1; }
  sleep 5; waited=$((waited + 5))
done
python3 "$ROOT/tests/e2e/measure.py" "$@"
