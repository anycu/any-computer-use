#!/usr/bin/env bash
# One lock for the suites that put windows in front, shared by every checkout on this Mac: a folder on the
# dev volume (without one, in this user's temporary folder) with the pid of the run that holds it. Sourced by
# scripts/check.sh and scripts/numbers.sh.
#   bash scripts/window-lock.sh    tests itself on a scratch folder
_lock_dir="${ANYCU_DEV_VOLUME:-}"
[[ -d "$_lock_dir" ]] || _lock_dir="${TMPDIR:-/tmp}"
WINDOW_LOCK="${CHECK_WINDOW_LOCK:-$_lock_dir/window-suites.lock}"
unset _lock_dir
WINDOW_LOCK_RUN="check[.]sh|window-lock[.]sh|numbers[.]sh"

# The pid of the run that holds the lock; nothing when it is free or its run is gone (also when the pid
# belongs to another program by now).
window_lock_holder() {
  local pid
  pid="$(cat "$WINDOW_LOCK/pid" 2>/dev/null)"
  if [[ -z "$pid" ]]; then
    # Just made, its pid not written yet; after a minute its run died in between.
    [[ -d "$WINDOW_LOCK" && -z "$(find "$WINDOW_LOCK" -maxdepth 0 -mmin +1 2>/dev/null)" ]] && echo "?"
    return 0
  fi
  ps -o command= -p "$pid" 2>/dev/null | grep -qE "$WINDOW_LOCK_RUN" && echo "$pid"
  return 0
}

# Takes the lock, or returns 1 at once while another run holds it.
window_lock_take() {
  local holder
  holder="$(window_lock_holder)"
  [[ "$holder" == "$$" ]] && return 0
  [[ -n "$holder" ]] && return 1
  # Left by a run that is gone.
  [[ -d "$WINDOW_LOCK" ]] && rm -f "$WINDOW_LOCK/pid" && rmdir "$WINDOW_LOCK" 2>/dev/null
  mkdir "$WINDOW_LOCK" 2>/dev/null || return 1
  { echo $$ > "$WINDOW_LOCK/pid"; } 2>/dev/null
  # Two runs that find the same dead lock can each remove the other's new one: the last pid written has it.
  sleep 1
  [[ "$(cat "$WINDOW_LOCK/pid" 2>/dev/null)" == "$$" ]]
}

window_lock_drop() {
  [[ "$(cat "$WINDOW_LOCK/pid" 2>/dev/null)" == "$$" ]] && rm -f "$WINDOW_LOCK/pid" && rmdir "$WINDOW_LOCK"
  return 0
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  set -u
  if [[ "${1:-}" == race ]]; then  # one contender: prints a line when it got the lock, and keeps it a moment
    window_lock_take && { echo got; sleep 3; window_lock_drop; }
    exit 0
  fi
  tmp="$(mktemp -d)"; export CHECK_WINDOW_LOCK="$tmp/lock"; WINDOW_LOCK="$CHECK_WINDOW_LOCK"
  ok() { if [[ "$2" == "$3" ]]; then echo "ok   $1"; else echo "FAIL $1: '$2', not '$3'"; bad=1; fi; }
  bad=0
  window_lock_take; ok "a free lock is taken" $? 0
  window_lock_take; ok "…and taken again by the same run" $? 0
  ok "another run finds it held" "$(bash "$0" race)" ""
  window_lock_drop; ok "dropped, nothing is left" "$(ls "$tmp")" ""
  mkdir "$WINDOW_LOCK"; ok "a lock without a pid yet is held" "$(window_lock_holder)" "?"
  sh -c 'echo $$' > "$WINDOW_LOCK/pid"
  ok "of four runs that find a dead run's lock, one gets it" "$(for _ in 1 2 3 4; do bash "$0" race & done; wait)" "got"
  mkdir "$WINDOW_LOCK"; echo 1 > "$WINDOW_LOCK/pid"
  window_lock_take; ok "a pid that is another program now doesn't hold it" $? 0
  window_lock_drop; rmdir "$tmp"
  exit $bad
fi
