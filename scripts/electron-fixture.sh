#!/usr/bin/env bash
# Sets up the Electron test fixture (fixtures/electron + an Electron runtime) on the
# dev disk, for tests/e2e/test_electron.py. Uses Electron's download cache when present.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${ANYCU_ELECTRON_DIR:-${ANYCU_DEV_SCRATCH:?run: source scripts/dev-env.sh}/electron-fixture}"
mkdir -p "$DEST/app"
cp "$ROOT/fixtures/electron/main.js" "$ROOT/fixtures/electron/package.json" "$DEST/app/"
if [[ ! -d "$DEST/Electron.app" ]]; then
  # shellcheck disable=SC2012  # the file names are Electron's own
  ZIP="$(ls ~/Library/Caches/electron/*/electron-v*-darwin-arm64.zip 2>/dev/null | head -1 || true)"
  if [[ -z "$ZIP" ]]; then
    VER="$(npm view electron version)"
    ZIP="$DEST/electron.zip"
    curl -fsSL -o "$ZIP" "https://github.com/electron/electron/releases/download/v$VER/electron-v$VER-darwin-arm64.zip"
  fi
  ditto -x -k "$ZIP" "$DEST"
fi
echo "Electron fixture ready in $DEST"
