#!/usr/bin/env bash
# Run the built app (dist/AnyCU.app) in a test mode, through LaunchServices
# so macOS applies the app's own permissions.
#
#   scripts/anycu.sh cli <command…>   dev CLI: status, perm, apps, tree, shot, bgclick…
#   scripts/anycu.sh headless         runtime + agent socket, no UI (Ctrl-C to stop)
#     ANYCU_AUTO_APPROVE=allow_once|allow_always|deny  answers approvals (tests)
#     ANYCU_DIR / ANYCU_SOCKET                    isolate state and socket
#     ANYCU_SCOPE_PIDS=1,2 / ANYCU_SCOPE_ROOTS=/a:/b  only these processes / Finder folders
#     ANYCU_EXIT_WITH_PID=<pid>   exit once that process is gone (test harnesses pass their own)
#   scripts/anycu.sh app              open the app normally
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="${ANYCU_APP:-$ROOT/dist/AnyCU.app}"   # ANYCU_APP: another copy of the dev build
[[ -d "$APP" ]] || { echo "Build first: scripts/build-app.sh"; exit 1; }
mode="${1:-app}"; shift || true

case "$mode" in
  cli)
    OUT="$(mktemp -t us-out)"; ERR="$(mktemp -t us-err)"
    trap 'rm -f "$OUT" "$ERR"' EXIT
    open -W -n -g --stdout "$OUT" --stderr "$ERR" \
      --env ANYCU_NO_PRUNE="${ANYCU_NO_PRUNE:-}" --env ANYCU_PUBLIC_KEYS="${ANYCU_PUBLIC_KEYS:-}" \
      --env ANYCU_DEV_TYPIST_STAMP="${ANYCU_DEV_TYPIST_STAMP:-}" \
      "$APP" --args --cli "$@" 2> >(grep -v "Unable to block on application" >&2) || true
    cat "$OUT"
    if [[ -s "$ERR" ]]; then cat "$ERR" >&2; exit 1; fi
    ;;
  headless)
    LOG="${ANYCU_LOG:-$(mktemp -t us-headless)}"
    echo "log: $LOG"
    exec open -W -n -g --stdout "$LOG" --stderr "$LOG" \
      --env ANYCU_AUTO_APPROVE="${ANYCU_AUTO_APPROVE:-}" \
      --env ANYCU_DIR="${ANYCU_DIR:-}" \
      --env ANYCU_SOCKET="${ANYCU_SOCKET:-}" \
      --env ANYCU_PUBLIC_KEYS="${ANYCU_PUBLIC_KEYS:-}" \
      --env ANYCU_SCOPE_PIDS="${ANYCU_SCOPE_PIDS:-}" \
      --env ANYCU_SCOPE_ROOTS="${ANYCU_SCOPE_ROOTS:-}" \
      --env ANYCU_TRACE="${ANYCU_TRACE:-}" \
      --env ANYCU_DEV_TYPIST_STAMP="${ANYCU_DEV_TYPIST_STAMP:-}" \
      --env ANYCU_EXIT_WITH_PID="${ANYCU_EXIT_WITH_PID:-}" \
      "$APP" --args --headless
    ;;
  app) open "$APP" ;;
  *) echo "usage: $0 cli|headless|app"; exit 2 ;;
esac
