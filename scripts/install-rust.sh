#!/usr/bin/env bash
# Install Rust (minimal profile + clippy + rustfmt) onto the disk image of dev-env.sh.
# Nothing goes into ~/.rustup or ~/.cargo, and shell profiles are left alone.
#
#   scripts/install-rust.sh
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=/dev/null
source "$ROOT/scripts/dev-env.sh" >/dev/null
[[ "$ANYCU_DEV_SCRATCH" == "$ANYCU_DEV_VOLUME" ]] || { echo "No disk image here: install Rust from https://rustup.rs instead." >&2; exit 1; }
if command -v rustc >/dev/null && [[ "$(command -v rustc)" == "$CARGO_HOME"/* ]]; then
  echo "Rust is already installed: $(rustc --version)"
  exit 0
fi
mkdir -p "$RUSTUP_HOME" "$CARGO_HOME"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
  sh -s -- -y --no-modify-path --profile minimal --default-toolchain stable -c clippy -c rustfmt
echo "Installed: $("$CARGO_HOME/bin/rustc" --version)"
