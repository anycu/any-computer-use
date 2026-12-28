#!/bin/sh
# Installs AnyCU, or updates it:
#
#   curl -fsSL https://raw.githubusercontent.com/anycu/any-computer-use/main/install.sh | sh
#
# It downloads the latest release, checks its checksum and that it is signed with AnyCU's own certificate, and puts
# AnyCU.app in /Applications (in ~/Applications if you can't write there). It never uses sudo.
#
#   ANYCU_VERSION=v1.2.3       that release instead of the latest
#   ANYCU_INSTALL_DIR=<folder> another folder
#   ANYCU_NO_OPEN=1            don't open AnyCU afterwards
#   ANYCU_RELEASE_BASE=<url>   where the files are (tests)
#
# AnyCU updates itself with this same script. It then sets ANYCU_UPDATE_PID (its own process, the only one that is asked
# to quit) and ANYCU_UPDATE_NOTE (a file for the reason, if something fails after it has quit); the download must then be
# exactly ANYCU_VERSION, and newer than the copy that is there.
#
# This is the recommended way to install: macOS puts a quarantine mark on what a browser downloads, and AnyCU is
# not notarized by Apple, so a browser's copy opens with "Apple could not verify…". curl adds no such mark.

# All of it is a function called on the last line: a download that is cut off does nothing.
main() {
  set -eu
  repo="anycu/any-computer-use"
  # AnyCU's signing certificate (SHA-1). `codesign -d -r- /Applications/AnyCU.app` shows it.
  cert="82aaf162e11dd091f5639e553b9ae6100330290e"

  # The ANYCU_TEST_ variables are for tests/install/test_install.sh only.
  macos="${ANYCU_TEST_MACOS:-$(sw_vers -productVersion 2>/dev/null || echo 0)}"
  # Not `uname -m`: a shell running under Rosetta says x86_64 on Apple silicon.
  arm="${ANYCU_TEST_ARM64:-$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)}"
  [ "$arm" = 1 ] || fail "AnyCU needs a Mac with Apple silicon (M1 or later); this one has an Intel processor."
  [ "${macos%%.*}" -ge 26 ] || fail "AnyCU needs macOS 26 or later; this Mac has $macos."

  if [ -n "${ANYCU_RELEASE_BASE:-}" ]; then
    base="$ANYCU_RELEASE_BASE"
  elif [ -n "${ANYCU_VERSION:-}" ]; then
    base="https://github.com/$repo/releases/download/v${ANYCU_VERSION#v}"
  else
    base="https://github.com/$repo/releases/latest/download"
  fi

  update="${ANYCU_UPDATE_PID:-}"
  # Set while an update has AnyCU closed: only its next launch can then tell the user what went wrong.
  closed="" reason="The new version could not be put in place."
  tmp="$(mktemp -d)"
  app="" new="" old=""
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM

  echo "Downloading AnyCU…"
  for f in SHA256SUMS AnyCU.zip; do
    # An update has no Ctrl-C: it gives up when nothing arrives for a minute.
    curl -fsSL ${update:+--connect-timeout 30 --speed-limit 1 --speed-time 60} --proto '=https,file' --proto-redir '=https' -o "$tmp/$f" "$base/$f" ||
      fail "could not download $base/$f. Nothing was installed."
  done
  want="$(awk '$2 == "AnyCU.zip" { print $1 }' "$tmp/SHA256SUMS")"
  got="$(shasum -a 256 "$tmp/AnyCU.zip" | cut -d ' ' -f 1)"
  if [ -z "$want" ] || [ "$want" != "$got" ]; then
    fail "the download does not match its checksum. It was deleted and nothing was installed."
  fi
  ditto -x -k "$tmp/AnyCU.zip" "$tmp/app" || fail "could not unpack the download. Nothing was installed."
  codesign --verify --deep --strict \
    -R="identifier \"io.github.anycu.mac\" and certificate leaf = H\"$cert\"" "$tmp/app/AnyCU.app" 2>/dev/null ||
    fail "the download is not signed with AnyCU's certificate. It was deleted and nothing was installed."

  if [ -n "${ANYCU_INSTALL_DIR:-}" ]; then
    dir="$ANYCU_INSTALL_DIR"
  elif [ -w /Applications ]; then
    dir=/Applications
  else
    dir="$HOME/Applications"
  fi
  mkdir -p "$dir"
  dir="$(cd "$dir" && pwd -P)"
  app="$dir/AnyCU.app"
  if [ -e "$app" ]; then
    case "$(defaults read "$app/Contents/Info" CFBundleIdentifier 2>/dev/null)" in
      io.github.anycu.*) ;;
      *) fail "$app is another app. Move it away first; nothing was installed." ;;
    esac
  fi

  if [ -n "$update" ]; then
    [ -e "$app" ] || fail "there is no AnyCU.app in $dir. If you renamed it, name it AnyCU again and update once more."
    to="$(version "$tmp/app/AnyCU.app")" from="$(version "$app")"
    [ "$to" = "${ANYCU_VERSION:-}" ] || fail "the download is AnyCU $to, not ${ANYCU_VERSION:-}. Nothing was installed."
    newer "$to" "$from" || fail "the download, AnyCU $to, is not newer than your $from. Nothing was installed."
  fi

  # Copied next to its place first, so the swap below is two renames.
  new="$dir/.AnyCU.app.new.$$"
  old="$dir/.AnyCU.app.old.$$"
  ditto "$tmp/app/AnyCU.app" "$new" || fail "could not write to $dir. Nothing was installed."
  # The wait comes before the quit, so AnyCU is closed only for a moment, and again for what was started since. The first
  # is short: AnyCU itself starts a helper once a second while its permission panel is open, and that ends with the quit.
  let_settle "$SETTLE"
  quit_running
  let_settle
  before=""
  keep=$(($(date +%s) + SETTLE))  # until the swap is done and retire_old knows better
  if [ -e "$app" ]; then
    before="$(version "$app")"
    if ! why="$(mv "$app" "$old" 2>&1)"; then
      case "$why" in
        # macOS's own protection of installed apps, not the folder's permissions.
        *"Operation not permitted"*)
          [ -z "$update" ] || fail "macOS did not let AnyCU be replaced. Allow AnyCU in System Settings > Privacy & Security > App Management, then update again."
          fail "macOS did not let this terminal replace $app. Nothing was installed.
Either allow your terminal app in System Settings > Privacy & Security > App Management and run this again,
or do it by hand: open https://github.com/$repo/releases/latest, download AnyCU.dmg and drag AnyCU into $dir." ;;
        *) fail "could not replace $app ($why). Nothing was installed." ;;
      esac
    fi
  fi
  mv "$new" "$app" || fail "could not write $app. Nothing was installed."
  closed=""

  if [ -e "$old" ]; then
    retire_old
    echo "Updated $app (from $before to $(version "$app"))"
  else
    echo "Installed $app"
    echo "AnyCU opens its setup window, where you choose which agents may use it."
    echo "macOS asks you to allow two things there: Accessibility and Screen Recording."
  fi
  # Nobody signed in at the screen (a remote shell): it is installed all the same.
  [ -n "${ANYCU_NO_OPEN:-}" ] || open "$app" 2>/dev/null || echo "It could not be opened from here. Open it from $dir."
  if [ -e "$old" ]; then delete_old; fi
}

# Also after an error or Ctrl-C: if the new copy is not in place, the one that was there goes back.
cleanup() {
  if [ -n "$old" ] && [ -e "$old" ] && [ ! -e "$app" ]; then mv "$old" "$app"; fi
  rm -rf "$tmp" ${new:+"$new"}
  if [ -n "$old" ] && [ -e "$old" ] && [ -e "$app" ]; then delete_old; fi
  if [ -n "$closed" ]; then
    echo "$reason" > "$ANYCU_UPDATE_NOTE" || true
    [ -n "${ANYCU_NO_OPEN:-}" ] || open "$app" || true
  fi
}

fail() {
  reason="$1"
  echo "AnyCU: $1" >&2
  exit 1
}

version() {
  defaults read "$1/Contents/Info" CFBundleShortVersionString 2>/dev/null || echo "an unknown version"
}

# Whether version $1 is newer than $2, part by part as numbers. Anything that is no version is not.
newer() {
  awk -v a="$1" -v b="$2" 'BEGIN {
    if ((a "\n" b) !~ /^[0-9]+(\.[0-9]+)*\n[0-9]+(\.[0-9]+)*$/) exit 1
    n = split(a, x, "."); m = split(b, y, ".")
    for (i = 1; i <= n || i <= m; i++) if (x[i] + 0 != y[i] + 0) exit !(x[i] + 0 > y[i] + 0)
    exit 1
  }'
}

# The AnyCU that is to quit: exactly this copy, never another one on the Mac.
running() {
  if [ -n "$update" ]; then
    case "$(ps -o comm= -p "$update")" in */AnyCU.app/Contents/MacOS/AnyCU) echo "$update" ;; esac
    return 0
  fi
  opened_here
}

# The processes that run from this copy's path.
opened_here() {
  ps -xo pid=,comm= | exe="$app/Contents/MacOS/AnyCU" awk '{ pid = $1; sub(/^ *[0-9]+ /, "") } $0 == ENVIRON["exe"] { print pid }'
}

quit_running() {
  pids="$(running)"
  if [ -z "$pids" ]; then
    [ -z "$update" ] || fail "AnyCU was closed before the new version was ready. Nothing was installed."
    return 0
  fi
  echo "Asking the running AnyCU to quit…"
  ask_to_quit
  tries=0
  while [ -n "$(running)" ]; do
    tries=$((tries + 1))
    [ "$tries" -le "${ANYCU_TEST_QUIT_TRIES:-60}" ] || [ -z "$update" ] || fail "AnyCU did not close in time. Nothing was installed."
    [ "$tries" -le "${ANYCU_TEST_QUIT_TRIES:-60}" ] || fail "AnyCU is still running. Quit it from its menu bar icon and run this again; nothing was installed."
    sleep 0.5
  done
  closed="$update"
}

# By process id, as the Dock does it: AppleScript's `quit` could reach another copy, and asks for permission.
ask_to_quit() {
  for pid in $pids; do
    osascript -l JavaScript -e "ObjC.import('AppKit'); \$.NSRunningApplication.runningApplicationWithProcessIdentifier($pid).terminate" >/dev/null 2>&1 || true
  done
}

# Right after the swap. An agent's call opens AnyCU when it is closed, so the old copy may run again, now from $old. It
# has to quit, or it would stay the one that runs. What starts from here on has the new files: one look is enough, and
# the new version can open before `delete_old`.
retire_old() {
  keep=$(($(date +%s) + $(unsettled)))
  pids="$(opened_here)"
  if [ -n "$pids" ]; then
    echo "An agent opened the old version again. Asking it to quit…"
    ask_to_quit
    tries=0
    while old_runs; do
      tries=$((tries + 1))
      [ "$tries" -le "${ANYCU_TEST_QUIT_TRIES:-60}" ] || { end_old; break; }
      sleep 0.5
    done
  fi
}

old_runs() { [ -n "$(for pid in $pids; do ps -o comm= -p "$pid"; done)" ]; }

# The user has agreed to a quit and the new version is in place: the old one must not stay. `open` starts nothing while
# macOS still counts the dying copy, so it gets up to 5 s to be gone.
end_old() {
  # shellcheck disable=SC2086  # a list of process ids, one word each
  kill $pids 2>/dev/null || true
  tries=0
  while old_runs; do
    tries=$((tries + 1))
    [ "$tries" -le 10 ] || { echo "The old version is still closing. Opening the new one anyway…"; return 0; }
    sleep 0.5
  done
}

# Deletes the old copy, not before the time in `keep`: until then a program from it may be too young (SETTLE).
delete_old() {
  rest=$((keep - $(date +%s)))
  [ "$rest" -le "$SETTLE" ] || rest="$SETTLE"  # the clock was changed
  if [ "$rest" -gt 0 ]; then
    echo "Waiting $rest seconds before the old version is deleted, so macOS can finish checking it…"
    sleep "$rest"
  fi
  rm -rf "$old"
}

# The seconds a program must have been started before its file may be moved or deleted. macOS checks a program shortly
# after it starts, on its own time. If the file is gone by then, macOS 27.3.1's syspolicyd crashes, and that can end in
# the user being thrown to the login window (seen 2026-12-24; AGENTS.md, Verify). A check takes moments: 30 s is ample.
SETTLE=30

# How many of those seconds the youngest program started from this copy still needs: the app, an agent's bridge. ps shows
# those that still run. Each also notes its start as the time of one file (`note_start` in crates/anycu-protocol), which
# shows the last one of any copy, also when it has ended.
unsettled() {
  note="$(getconf DARWIN_USER_TEMP_DIR)io.github.anycu.started"
  noted="$(PATH=/usr/bin:/bin stat -f %m "$note" 2>/dev/null || echo 0)"
  age=$(($(date +%s) - noted))
  # From the future: the clock was changed. It counts as now, once.
  [ "$age" -ge 0 ] || { touch "$note" || true; age=0; }
  { echo "$age"; LC_ALL=C ps -axo etime=,comm=; } | inside="$app/Contents/" settle="$SETTLE" awk '
    function count(age) { if (ENVIRON["settle"] - age > left) left = ENVIRON["settle"] - age }
    NR == 1 { count($1); next }
    {
      n = split($1, t, /[-:]/)  # [[days-]hours:]minutes:seconds
      age = t[n] + 60 * t[n - 1] + 3600 * t[n - 2] + 86400 * t[n - 3]
      sub(/^ *[^ ]+ +/, "")
      if (index($0, ENVIRON["inside"]) == 1) count(age)
    }
    END { print left + 0 }'
}

# Waits until every one of them is old enough, also one that quits meanwhile. When new ones start again and again it gives
# up after five minutes; with a number of seconds it goes on after those, and the next wait begins with what was left.
let_settle() {
  left="${left:-0}" waited=0
  while true; do
    young="$(unsettled)"
    [ "$young" -le "$left" ] || left="$young"
    [ "$left" -gt 0 ] || return 0
    [ "$waited" -gt 0 ] || echo "AnyCU was started a moment ago. Waiting up to $left seconds until macOS has finished checking it…"
    if [ "$waited" -ge "${1:-300}" ]; then
      [ -n "${1:-}" ] || fail "AnyCU is being started again and again, so it could not be replaced safely. Nothing was installed. Try again later."
      echo "New programs of AnyCU keep starting. Going on without waiting for them now…"
      return 0
    fi
    sleep 1
    left=$((left - 1)) waited=$((waited + 1))
  done
}

main "$@"
