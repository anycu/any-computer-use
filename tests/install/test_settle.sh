#!/usr/bin/env bash
# When install.sh replaces a copy of AnyCU: never within 30 s of the start of a program from it (AGENTS.md, Verify). The
# whole script runs with a simulated process list and clock, on empty folders; every step is written down with its time.
# No program is started from a bundle and no program's file is replaced, so this is safe on any Mac.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)" || exit 1
T="$(cd "$T" && pwd -P)" || exit 1
trap 'rm -rf "$T"' EXIT
[[ "$(tail -n 1 "$ROOT/install.sh")" == 'main "$@"' ]] || { echo "FAIL the last line of install.sh is not the call of main"; exit 1; }
sed '$d' "$ROOT/install.sh" > "$T/functions.sh"

cat > "$T/simulated.sh" <<'S2'
. "$T/functions.sh"
if [ -n "${NOTE:-}" ] && [ "$NOTE" != ticking ]; then echo $((1000000 + NOTE)) > "$T/noted"; else command rm -f "$T/noted"; fi
getconf() { echo "$T/"; }
stat() { if [ "${NOTE:-}" = ticking ]; then echo "${ASKED:-$NOW}"; else cat "$T/noted" 2>/dev/null; fi; }  # ticking: a helper every second until AnyCU quits
touch() { echo "$NOW" > "$T/noted"; }
NOW=1000000 QUIT=" " ASKED="" SWAPPED="" HALF="" KILLED=""
log() { echo "$((NOW - 1000000)) $*" >> "$T/log"; }
# One line for a program: <pid> <started, seconds from now> <gone at, or -> <path>. It started "asked": when the first one
# was asked to quit; "swapped": in the moment of the swap. "quit" as its end: when it is asked to; "stuck": when killed; "dying": 2 s after that.
ps() {
  while read -r pid at end path; do
    case "$at" in asked) at="${ASKED:-9999999}" ;; swapped) at="${SWAPPED:-9999999}" ;; *) at=$((1000000 + at)) ;; esac
    [ "$at" -le "$NOW" ] || continue
    case "$end" in -) ;; quit) case "$QUIT" in *" $pid "*) continue ;; esac ;; stuck) case "$QUIT" in *" kill $pid "*) continue ;; esac ;; dying) [ "$NOW" -lt $((${KILLED:-9999999} + 2)) ] || continue ;; *) [ "$NOW" -lt $((1000000 + end)) ] || continue ;; esac
    s=$((NOW - at))
    case "$*" in
      "-o comm= -p $pid") echo "$path" ;;
      "-xo pid=,comm=") echo "  $pid $path" ;;
      "-axo etime=,comm=")
        if [ $s -ge 86400 ]; then printf '%02d-%02d:%02d:%02d %s\n' $((s / 86400)) $((s / 3600 % 24)) $((s / 60 % 60)) $((s % 60)) "$path"
        elif [ $s -ge 3600 ]; then printf '%02d:%02d:%02d %s\n' $((s / 3600)) $((s / 60 % 60)) $((s % 60)) "$path"
        else printf '   %02d:%02d %s\n' $((s / 60)) $((s % 60)) "$path"; fi ;;
    esac
  done < "$T/programs"
}
date() { echo "$NOW"; }
sleep() {
  if [ "$1" != 0.5 ]; then NOW=$((NOW + $1)); elif [ -n "$HALF" ]; then HALF="" NOW=$((NOW + 1)); else HALF=1; fi
  [ -z "${INTERRUPT:-}" ] || [ -z "$SWAPPED" ] || { INTERRUPT="" NOW=$((NOW - $1 + 1)); log interrupted; exit 1; }
}
osascript() { pid="${4##*Identifier(}"; pid="${pid%%)*}"; QUIT="$QUIT$pid "; ASKED="${ASKED:-$NOW}"; log "quit $pid"; }
kill() { QUIT="${QUIT}kill $1 "; KILLED="$NOW"; log "kill $1"; }
mv() { log "mv ${1##*/}"; command mv "$1" "$2"; case "$1" in *.new.*) SWAPPED="$NOW" ;; esac; }
rm() { case "$2" in *.old.*) log "delete old" ;; esac; command rm "$@"; }
open() { log open; }
curl() { while [ "$1" != -o ]; do shift; done; echo "sum AnyCU.zip" > "$2"; }
shasum() { echo "sum -"; }
ditto() { case "$2" in *.new.*) mkdir "$2" ;; esac; }
codesign() { :; }
defaults() { case "$3" in CFBundleIdentifier) echo io.github.anycu.mac ;; *) case "$2" in */app/*) echo 2.0 ;; *) echo 1.0 ;; esac ;; esac; }
main
S2

N=0 OK=0
# try <name> <folder> <seconds from the script's start of each step> [VAR=value…], with the programs on standard input
try() {
  cat > "$T/programs"; : > "$T/log"
  rm -rf "$T/old" "$T/empty"; mkdir -p "$T/old/AnyCU.app" "$T/empty"
  env T="$T" ANYCU_RELEASE_BASE=file:///simulated ANYCU_INSTALL_DIR="$T/$2" ANYCU_TEST_MACOS=27.3 ANYCU_TEST_ARM64=1 "${@:4}" \
    sh "$T/simulated.sh" > "$T/out" 2>&1
  local got; got="$(sed "s/ \.AnyCU\.app\.new\..*/ new/; s/ AnyCU\.app$/ old/" "$T/log" | paste -sd, -)"
  verdict "$1" "$got" "$3"
}
verdict() {
  N=$((N + 1))
  if [[ "$2" == "$3" ]]; then OK=$((OK + 1)); echo "PASS $1: ${2:-nothing}"; else echo "FAIL $1: got \"$2\", expected \"$3\""; sed 's/^/     /' "$T/out"; fi
}
APP="$T/old/AnyCU.app/Contents/MacOS"
UPDATE=(ANYCU_UPDATE_PID=7 ANYCU_UPDATE_NOTE="$T/note" ANYCU_VERSION=2.0)
said() { grep -c "started a moment ago" "$T/out"; }

try "an update, the app open for ten minutes: no wait" old "0 quit 7,0 mv old,0 mv new,0 open,0 delete old" "${UPDATE[@]}" <<< "7 -600 quit $APP/AnyCU"
verdict "and nothing about one" "$(said)" 0
try "open for a day and for hours: no wait" old "0 quit 7,0 mv old,0 mv new,0 open,0 delete old" "${UPDATE[@]}" <<< "7 -86405 quit $APP/AnyCU
8 -7203 - $APP/anycu-mcp"
try "an update 5 s after the start: the app stays open for the wait" old "25 quit 7,25 mv old,25 mv new,25 open,25 delete old" "${UPDATE[@]}" <<< "7 -5 quit $APP/AnyCU"
verdict "it says so once" "$(said)" 1
try "the install command, the same" old "25 quit 7,25 mv old,25 mv new,25 open,25 delete old" <<< "7 -5 quit $APP/AnyCU"
try "a bridge an agent started 10 s ago" old "20 quit 7,20 mv old,20 mv new,20 open,20 delete old" "${UPDATE[@]}" <<< "7 -600 quit $APP/AnyCU
8 -10 - $APP/anycu-mcp"
try "a bridge that is gone after 3 s still counts" old "20 quit 7,20 mv old,20 mv new,20 open,20 delete old" "${UPDATE[@]}" <<< "7 -600 quit $APP/AnyCU
8 -10 3 $APP/anycu-mcp"
try "a bridge that starts during the wait" old "30 quit 7,42 mv old,42 mv new,42 open,42 delete old" "${UPDATE[@]}" <<< "7 -5 quit $APP/AnyCU
8 12 - $APP/anycu-mcp"
try "an agent opens the old copy again before the swap" old "0 quit 7,30 mv old,30 mv new,30 quit 9,30 open,30 delete old" "${UPDATE[@]}" <<< "7 -600 quit $APP/AnyCU
9 asked quit $APP/AnyCU"
REOPENED="7 -600 quit $APP/AnyCU
9 swapped quit $APP/AnyCU"
try "in the moment of the swap" old "0 quit 7,0 mv old,0 mv new,0 quit 9,0 open,30 delete old" "${UPDATE[@]}" <<< "$REOPENED"
try "the same with the install command" old "0 quit 7,0 mv old,0 mv new,0 quit 9,0 open,30 delete old" <<< "$REOPENED"
try "Ctrl-C while it waits to delete it" old "0 quit 7,0 mv old,0 mv new,0 quit 9,0 open,1 interrupted,30 delete old" INTERRUPT=1 <<< "$REOPENED"
try "that copy doesn't quit" old "0 quit 7,0 mv old,0 mv new,0 quit 9,30 kill 9,30 open,30 delete old" "${UPDATE[@]}" <<< "${REOPENED/swapped quit/swapped stuck}"
try "it takes 2 s to end after the kill: the new one opens after that" old "0 quit 7,0 mv old,0 mv new,0 quit 9,30 kill 9,32 open,32 delete old" "${UPDATE[@]}" <<< "${REOPENED/swapped quit/swapped dying}"
verdict "and nothing is said" "$(grep -c "still closing" "$T/out")" 0
try "it doesn't end at all: 5 s, then the new one opens" old "0 quit 7,0 mv old,0 mv new,0 quit 9,30 kill 9,35 open,35 delete old" "${UPDATE[@]}" <<< "${REOPENED/swapped quit/swapped -}"
verdict "and it says so" "$(grep -c "still closing" "$T/out")" 1
try "a bridge in the moment of the swap" old "0 quit 7,0 mv old,0 mv new,0 open,30 delete old" "${UPDATE[@]}" <<< "7 -600 quit $APP/AnyCU
9 swapped - $APP/anycu-mcp"
AT_ONCE="0 quit 7,0 mv old,0 mv new,0 open,0 delete old" OPEN="7 -600 quit $APP/AnyCU"
try "a helper that ran 5 s ago and is gone, by its note" old "${AT_ONCE//0 /25 }" "${UPDATE[@]}" NOTE=-5 <<< "$OPEN"
try "a note from an hour ago" old "$AT_ONCE" "${UPDATE[@]}" NOTE=-3600 <<< "$OPEN"
try "a note from the future: 30 s, once" old "${AT_ONCE//0 /30 }" "${UPDATE[@]}" NOTE=3600 <<< "$OPEN"
try "a helper every second while the permission panel is open" old "30 quit 7,60 mv old,60 mv new,60 open,60 delete old" "${UPDATE[@]}" NOTE=ticking <<< "$OPEN"
verdict "it says that it goes on" "$(grep -c "keep starting. Going on" "$T/out")" 1
try "bridges started again and again: it gives up after the quit, the old copy opens again" old "30 quit 7,330 open" "${UPDATE[@]}" < <(echo "7 -600 quit $APP/AnyCU"; for i in $(seq 0 20 500); do echo "$((i + 10)) $i $((i + 5)) $APP/anycu-mcp"; done)
try "another copy that just started is not waited for" old "0 quit 7,0 mv old,0 mv new,0 open,0 delete old" "${UPDATE[@]}" <<< "7 -600 quit $APP/AnyCU
8 -1 - /elsewhere/AnyCU.app/Contents/MacOS/AnyCU"
try "a first install: no wait" empty "0 mv new,0 open" < /dev/null

# The same with macOS's own ps: /bin/sleep under a name inside a bundle that does not exist.
bash -c 'exec -a "$0" /bin/sleep 20' "$T/none/AnyCU.app/Contents/MacOS/AnyCU" & PID=$!
sleep 2
left="$(app="$T/none/AnyCU.app" sh -c '. "$0"; getconf() { echo /nowhere/; }; unsettled' "$T/functions.sh")"
kill "$PID"
verdict "a real program, 2 s after its start" "$([[ "$left" -ge 26 && "$left" -le 29 ]] && echo yes || echo "$left")" yes

echo "$OK/$N passed"
[[ $OK == "$N" ]]
