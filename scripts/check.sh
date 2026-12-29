#!/usr/bin/env bash
# Runs every check and prints one table: fmt, clippy, unit tests, the dev build, and the
# end-to-end suites against dist/AnyCU.app.
#
#   scripts/check.sh                 everything; suites that put a window in front wait for an idle Mac
#   scripts/check.sh --quick         fmt, rules, clippy, unit tests, the app's launch rules and the installer's wait only
#   scripts/check.sh --smoke         about a minute and a half, before an install: the quick checks, the dev build and the
#                                    engine suite (real clicks, typing and menus in scratch apps); it needs the
#                                    Mac untouched for 5 s first and about 30 s while it runs
#   scripts/check.sh --no-wait       skip (don't wait for) the suites that need an idle Mac
#   scripts/check.sh --release       the release gate: every suite is mandatory. It builds first, records what
#                                    was tested (revision, working-tree fingerprint, artifact hashes, macOS), and
#                                    writes the attempt to tests/e2e/results/release/ (one file per attempt, never
#                                    overwritten). A suite that is skipped, or skips a check inside, fails it.
#   scripts/check.sh engine finder   only these (names: fmt rules clippy unit app settle build engine finder faults windows
#                                    session chrome studio unseen electron coexist-chrome coexist-finder keyroute
#                                    extension tabs appshot office install update)
#   ANYCU_APP=<copy of the dev build>   test that copy instead of dist/ (e.g. while dist/ is rebuilt)
#
# Exit code: 0 only when every suite asked for ran and passed. 1: something failed. 3: nothing failed but a
# suite was skipped (the Mac was locked or in use, the disk was low): the run is incomplete, not green.
# "3 slow" in the table: speed limits a slow Mac (ANYCU_SLOW_MAC=1, GitHub's only) missed by little. They count as passed.
#
# Suites that bring a window to the front (session/preview, Chrome, Electron, coexistence) run only when the Mac
# is unlocked, nobody has touched the keyboard or mouse for CHECK_IDLE_SECS (default 180) and no film is playing.
# Before each one the script waits up to CHECK_IDLE_WAIT seconds (default 3600) for that, and
# skips the suite if someone keeps using the Mac. Each suite is checked again right before it starts.
# Only one of them runs at a time on this Mac, whatever checkout it is from (scripts/window-lock.sh); a run that
# finds the lock held waits in the same wait, and its table says so.
# `unseen` needs Google Chrome; it covers the screen with a full-screen window for about 20 seconds.
# `office` needs Microsoft Excel, licensed and not running (else it skips): it starts it in the background with two
# scratch workbooks, closes them without saving and ends it.
# Free disk space is checked before the build and before each suite (3 GB minimum).
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT" || exit 1
# shellcheck source=/dev/null
source "$ROOT/scripts/dev-env.sh" >/dev/null || exit 1

IDLE_SECS="${CHECK_IDLE_SECS:-180}"
IDLE_WAIT="${CHECK_IDLE_WAIT:-3600}"
MIN_FREE_GB="${CHECK_MIN_FREE_GB:-3}"
ALL=(fmt rules clippy unit app settle build engine finder faults windows session chrome studio unseen electron coexist-chrome coexist-finder keyroute extension tabs appshot office install update)
# Suites that put a window in front or post keys to a background app: only on an idle Mac.
GATED=" engine session chrome studio unseen electron coexist-chrome coexist-finder keyroute extension tabs appshot office update "
WAIT=1
RELEASE=0
SUITES=()
for a in "$@"; do
  case "$a" in
    --quick) SUITES=(fmt rules clippy unit app settle) ;;
    --smoke) SUITES=(fmt rules clippy unit app settle build engine); IDLE_SECS="${CHECK_IDLE_SECS:-5}" ;;
    --no-wait) WAIT=0 ;;
    --release) RELEASE=1 ;;
    -h|--help) sed -n '2,33p' "$0"; exit 0 ;;
    *) SUITES+=("$a") ;;
  esac
done
[[ ${#SUITES[@]} -eq 0 ]] && SUITES=("${ALL[@]}")

# shellcheck source=/dev/null
source "$ROOT/scripts/window-lock.sh"
trap window_lock_drop EXIT

LOGDIR="$(mktemp -d -t us-check)"
ROWS=()
FAILED=0
SKIPPED=0
STARTED=""  # a suite ran that starts programs of the dev build
[[ $RELEASE -eq 1 ]] && SUITES=("${ALL[@]}")

# Seconds since the user typed, moved the pointer or scrolled (the overall HIDIdleTime is reset
# by AnyCU's own background clicks, so it can't tell the user from a test).
DEV="$ANYCU_DEV_SCRATCH"
OWNER_IDLE="$DEV/parity/bin/owner-idle"
[[ -x "$OWNER_IDLE" ]] || mkdir -p "$(dirname "$OWNER_IDLE")"
[[ -x "$OWNER_IDLE" ]] || swiftc -O "$ROOT/tests/tools/owner-idle.swift" -o "$OWNER_IDLE" 2>/dev/null
idle_secs() { "$OWNER_IDLE" 2>/dev/null | awk '{print int($1); exit}'; }
# The session's own screen-lock flag (IOConsoleLocked stays false for a lock after display sleep).
LOCKED_BIN="$DEV/parity/bin/screen-locked"
locked() {
    [[ -x "$LOCKED_BIN" ]] || { mkdir -p "$(dirname "$LOCKED_BIN")"; swiftc -O "$ROOT/tests/tools/screen-locked.swift" -o "$LOCKED_BIN" >/dev/null 2>&1; }
    "$LOCKED_BIN" >/dev/null 2>&1
}
# A film keeps the display awake while nobody touches anything: someone may be watching it. (Seen 2026-12-26:
# the suites started in front of one.) By the names WebKit and Chromium give their assertions.
watching() {
  grep -qiE '(PreventUserIdleDisplaySleep|NoDisplaySleepAssertion) named: "[^"]*(playback|video wake lock)' \
    <<<"$(pmset -g assertions 2>/dev/null)"
}
free_gb() { df -g "$1" | awk 'NR==2 {print $4}'; }

disk_ok() {
  local d
  for d in / "$DEV"; do
    if [[ "$(free_gb "$d")" -lt "$MIN_FREE_GB" ]]; then
      echo "only $(free_gb "$d") GB free on $d (minimum $MIN_FREE_GB)"
      return 1
    fi
  done
}

# Waits for an unlocked Mac idle for IDLE_SECS and for the window lock, which it then holds. Returns 1 if that
# doesn't happen in time. NOTE: what the table says about the wait for the lock; WHY: what was missing last.
wait_idle() {
  local waited=0 for_lock=0 holder=""
  while true; do
    # (Not before an install, where the person at the Mac asked for the run: `--smoke` waits 5 s only.)
    if locked || [[ "$(idle_secs)" -lt "$IDLE_SECS" ]] || { [[ "$IDLE_SECS" -gt 30 ]] && watching; }; then WHY="Mac not idle"
    elif window_lock_take; then return 0
    else
      WHY="window lock held"; holder="$(window_lock_holder)"; for_lock=$((for_lock + 15))
      [[ $for_lock -eq 15 ]] && echo "  another run (pid $holder) holds the window lock: waiting for it…" >&2
      NOTE="waited about ${for_lock}s for the window lock (pid $holder)"
    fi
    [[ $WAIT -eq 0 || $waited -ge $IDLE_WAIT ]] && return 1
    sleep 15; waited=$((waited + 15))
  done
}

row() { ROWS+=("$(printf '%-15s %-8s %-22s %5ss  %s' "$1" "$2" "$3" "$4" "$5${NOTE:+${5:+ · }$NOTE}")"); }

run_suite() {
  local name="$1"; shift
  local log="$LOGDIR/$name.log" t0 rc passed
  t0=$(date +%s)
  "$@" >"$log" 2>&1; rc=$?
  passed="$(grep -Eo '^[0-9]+/[0-9]+ passed' "$log" | tail -1)"
  # Checks a suite skipped inside (a missing app, Low Power Mode): shown, and in a release run a failure.
  local inner; inner="$(grep -c '^SKIP' "$log" || true)"
  local slow; slow="$(grep -c '^SLOW ' "$log" || true)"
  [[ -n "$passed" && "$slow" -gt 0 ]] && passed+=", $slow slow"
  if [[ $rc -ne 0 || -z "$passed" ]] || grep -q '^FAIL ' "$log"; then
    [[ -z "$passed" ]] && passed="exit $rc"
    row "$name" FAIL "$passed" $(($(date +%s) - t0)) "$log"; FAILED=1
  elif [[ "$inner" -gt 0 && $RELEASE -eq 1 ]]; then
    row "$name" FAIL "$passed, $inner skipped" $(($(date +%s) - t0)) "$log"; FAILED=1
  elif [[ "$inner" -gt 0 ]]; then
    row "$name" ok "$passed, $inner skipped" $(($(date +%s) - t0)) "$log"; SKIPPED=1
  else
    row "$name" ok "$passed" $(($(date +%s) - t0)) "$([[ "$slow" -eq 0 ]] || echo "$log")"
  fi
}

# The self-contained checks in tests/e2e/scratch print PASS/FAIL lines: count them for the table.
# shellcheck disable=SC2329  # run_suite calls it
scratch() {
  local out rc p f
  out="$(python3 "tests/e2e/scratch/${1//-/_}_check.py" 2>&1)"; rc=$?
  echo "$out"
  p="$(grep -c '^PASS ' <<<"$out")"; f="$(grep -c '^FAIL ' <<<"$out")"
  echo "$p/$((p + f)) passed"
  [[ $rc -eq 0 && $f -eq 0 && $p -gt 0 ]]
}

run_cmd() {
  local name="$1"; shift
  local log="$LOGDIR/$name.log" t0
  t0=$(date +%s)
  if "$@" >"$log" 2>&1; then
    row "$name" ok "" $(($(date +%s) - t0)) ""
  else
    row "$name" FAIL "" $(($(date +%s) - t0)) "$log"; FAILED=1
  fi
}

for s in "${SUITES[@]}"; do
  NOTE=""
  if [[ " fmt rules clippy unit app settle " != *" $s "* ]] && ! why="$(disk_ok)"; then
    row "$s" SKIP "low disk" 0 "$why"; FAILED=1; continue
  fi
  # Tests in other suites start their own copies of these apps and target them by pid; the release
  # suites are told so (a skipped mandatory check must fail, not pass quietly).
  export ANYCU_RELEASE="$RELEASE"
  # Every suite that drives apps needs an unlocked Mac (AnyCU refuses to act while it is locked).
  if [[ " fmt rules clippy unit app settle build " != *" $s "* ]] && locked; then
    echo "· $s: waiting for the Mac to be unlocked…" >&2
    waited=0
    while locked && [[ $waited -lt $IDLE_WAIT ]]; do sleep 15; waited=$((waited + 15)); done
    if locked; then row "$s" SKIP "Mac locked" 0 ""; SKIPPED=1; continue; fi
  fi
  if [[ "$GATED" == *" $s "* ]]; then
    echo "· $s: waiting for an unlocked Mac idle ${IDLE_SECS}s…" >&2
    if ! wait_idle; then row "$s" SKIP "$WHY" 0 ""; SKIPPED=1; continue; fi
  fi
  echo "· $s" >&2
  [[ " fmt rules clippy unit app settle build " == *" $s "* ]] || STARTED=1
  case "$s" in
    fmt) run_cmd fmt cargo fmt --all --check ;;
    # Written rules a grep can hold. Raw FFI only in anycu-sys; input to one process only, and never the user's pointer:
    rules) run_cmd rules bash -c '! git grep -n "extern \"C\" {" -- crates ":!crates/anycu-sys" &&
      ! git grep -nE "CGEventPost *\(|post\(tap:|HIDEventTap|CGWarpMouse|CGDisplayMoveCursor|CGAssociateMouse" -- crates app' ;;
    clippy) run_cmd clippy cargo clippy --workspace --all-targets --quiet -- -D warnings ;;
    unit) run_cmd unit cargo test --workspace --quiet --no-fail-fast ;;
    app) run_cmd app bash -c 'swiftc -parse-as-library app/Sources/AnyCU/LaunchRules.swift tests/app/launch_rules.swift -o "$0/launch-rules" && "$0/launch-rules"' "$LOGDIR" ;;
    # The installer's wait before it replaces a program, with a simulated ps and clock:
    settle) run_cmd settle tests/install/test_settle.sh ;;
    build) run_cmd build scripts/build-app.sh ;;
    engine) run_suite engine python3 tests/e2e/test_engine.py ;;
    finder) run_suite finder bash -c 'scripts/finder-fixture.sh up >/dev/null && python3 tests/e2e/test_finder.py' ;;
    faults) run_suite faults python3 tests/e2e/test_faults.py ;;
    windows) run_suite windows python3 tests/e2e/test_windows.py ;;
    studio) run_suite studio python3 tests/e2e/test_studio.py ;;
    unseen) run_suite unseen python3 tests/e2e/test_unseen.py ;;
    keyroute) run_suite keyroute python3 tests/e2e/test_keyroute.py ;;
    session) run_suite session python3 tests/e2e/test_session.py ;;
    chrome) run_suite chrome python3 tests/e2e/test_chrome.py ;;
    electron) run_suite electron bash -c 'scripts/electron-fixture.sh >/dev/null && python3 tests/e2e/test_electron.py' ;;
    coexist-chrome) run_suite coexist-chrome python3 tests/e2e/test_coexist.py chrome ;;
    coexist-finder) run_suite coexist-finder python3 tests/e2e/test_coexist.py finder ;;
    extension|tabs|appshot) run_suite "$s" scratch "$s" ;;
    office) run_suite office python3 tests/e2e/test_office.py ;;
    update) run_suite update python3 tests/e2e/test_update.py ;;
    install) run_suite install tests/install/test_install.sh ;;
    *) row "$s" "?" "unknown suite" 0 ""; FAILED=1 ;;
  esac
  window_lock_drop
done

echo
printf '%-15s %-8s %-22s %6s  %s\n' suite result passed time log
for r in "${ROWS[@]}"; do echo "$r"; done
echo "logs: $LOGDIR"

# What was tested: the source revision plus a fingerprint of everything not committed, and the
# hashes of the binaries the suites ran.
APP="${ANYCU_APP:-$ROOT/dist/AnyCU.app}"
REV="$(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
TREE="$( { git diff HEAD 2>/dev/null; git ls-files --others --exclude-standard 2>/dev/null | sort | while IFS= read -r f; do [[ -f "$f" ]] && { echo "== $f"; cat "$f"; }; done; } | shasum -a 256 | cut -c1-16)"
BIN_SHA="$(shasum -a 256 "$APP/Contents/MacOS/AnyCU" 2>/dev/null | cut -c1-16)"
MCP_SHA="$(shasum -a 256 "$APP/Contents/MacOS/anycu-mcp" 2>/dev/null | cut -c1-16)"
BUILD="$(defaults read "$APP/Contents/Info.plist" CFBundleVersion 2>/dev/null || echo unknown)"
echo "tested: revision $REV · working tree $TREE · app $BIN_SHA (build $BUILD) · bridge $MCP_SHA · macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion))"

VERDICT=0
if [[ $FAILED -ne 0 ]]; then
  VERDICT=1
elif [[ $SKIPPED -ne 0 ]]; then
  # Skipped is not passed: in a release run it fails; otherwise the run is marked incomplete.
  [[ $RELEASE -eq 1 ]] && VERDICT=1 || VERDICT=3
  echo "INCOMPLETE: at least one suite (or a check inside one) was skipped. This run is not green."
fi

if [[ $RELEASE -eq 1 ]]; then
  OUT="$ROOT/tests/e2e/results/release"
  mkdir -p "$OUT"
  FILE="$OUT/$(date +%Y%m%d-%H%M%S)-$REV-$TREE.json"
  {
    printf '{\n "revision": "%s", "working_tree": "%s", "app_sha256_16": "%s", "bridge_sha256_16": "%s", "build": "%s",\n' "$REV" "$TREE" "$BIN_SHA" "$MCP_SHA" "$BUILD"
    printf ' "macos": "%s", "macos_build": "%s", "rustc": "%s", "at": "%s", "verdict": "%s",\n' \
      "$(sw_vers -productVersion)" "$(sw_vers -buildVersion)" "$(rustc --version 2>/dev/null)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
      "$([[ $VERDICT -eq 0 ]] && echo pass || echo fail)"
    printf ' "suites": [\n'
    n=0
    for r in "${ROWS[@]}"; do
      # shellcheck disable=SC2086  # split into words, on purpose
      set -- $r
      [[ $n -gt 0 ]] && printf ',\n'
      printf '  {"suite": "%s", "result": "%s", "row": "%s"}' "$1" "$2" "$(echo "$r" | sed 's/\\/\\\\/g; s/"/\\"/g')"
      n=$((n + 1))
    done
    printf '\n ]\n}\n'
  } > "$FILE"
  echo "release attempt: $FILE ($([[ $VERDICT -eq 0 ]] && echo PASS || echo FAIL))"
fi
# A dev build has the app's permissions without its rules (the dev CLI, auto-approve). The one this run
# built is not left on disk; scripts/build-app.sh makes one again for single suites. The last suite started it seconds
# ago, and a program's file must not go within 30 s of its start (AGENTS.md, Verify).
if [[ " ${SUITES[*]} " == *" build "* && -z "${ANYCU_APP:-}" ]]; then
  [[ -z "$STARTED" ]] || sleep 30
  rm -rf "$ROOT/dist/AnyCU.app"
fi
exit $VERDICT
