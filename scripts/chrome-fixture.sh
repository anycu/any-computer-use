#!/usr/bin/env bash
# Chrome test bench for tests/e2e/test_chrome.py: a local web server and a separate,
# throwaway Google Chrome instance (its own --user-data-dir in a scratch folder).
#
#   scripts/chrome-fixture.sh start [page…]  prints CHROME_PID=, PORT=, URL=, BENCH=, DOWNLOADS=, UPLOAD_FILE=
#                                            (several pages open as tabs of the first window, the first one shown)
#   scripts/chrome-fixture.sh stop           quits only that Chrome (by pid), stops the server, deletes the bench
#
# ANYCU_CHROME_BENCH picks the bench folder (default $ANYCU_DEV_SCRATCH/chrome-bench), so
# several benches can run side by side: each has its own profile, Chrome pid and free port.
#
# Safety: it never touches the user's own Chrome. It never quits Chrome by name, only the
# pid whose command line carries this bench's --user-data-dir. Downloads go to the bench's
# downloads folder, never ~/Downloads. Pages are served from 127.0.0.1 only.
# The Open panel remembers its last folder in Chrome's defaults (com.google.Chrome,
# NSOSPLastRootDirectory and other NSNav* keys), which the user's Chrome shares; `start`
# saves those keys and `stop` puts back any the bench changed.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BENCH="${ANYCU_CHROME_BENCH:-${ANYCU_DEV_SCRATCH:?run: source scripts/dev-env.sh}/chrome-bench}"
# ANYCU_CHROME_APP: another Chromium build (e.g. Google Chrome for Testing, which has its
# own name and bundle id, so an agent that can't be scoped can't mistake it for the user's).
CHROME="${ANYCU_CHROME_APP:-/Applications/Google Chrome.app}"
EXE="$CHROME/Contents/MacOS/$(defaults read "$CHROME/Contents/Info.plist" CFBundleExecutable 2>/dev/null || echo "Google Chrome")"
DOMAIN="$(defaults read "$CHROME/Contents/Info.plist" CFBundleIdentifier 2>/dev/null || echo com.google.Chrome)"
# ANYCU_CHROME_ASK_DOWNLOAD=1: Chrome asks where to save each download (a Save panel).
ASK_DOWNLOAD="${ANYCU_CHROME_ASK_DOWNLOAD:-0}"
PROFILE="$BENCH/profile"
# $PROFILE links to this folder on the internal disk. Chrome keeps profile files mapped: with the profile on the dev
# image, an image that goes away (with its USB drive, say) crashes Chrome and macOS shows "quit unexpectedly".
PROFILE_DISK="${TMPDIR:-/tmp}/anycu-chrome-profile-$(printf %s "$BENCH" | shasum | cut -c1-12)"

# The main Chrome process of this bench only (helpers have other executables).
bench_pid() {
  ps -axo pid=,command= | awk -v exe="$EXE " -v dir="--user-data-dir=$PROFILE" \
    '!found && index($0, exe) && index($0, dir) { sub(/^ +/, ""); split($0, a, " "); print a[1]; found = 1 }'
}

front_pid() { lsappinfo info -only pid "$(lsappinfo front)" 2>/dev/null | grep -o '[0-9]*' | head -1 || true; }

# Gives the front back to the user's app. JXA's ObjC bridge, so no Apple Events (no prompt).
activate() {
  osascript -l JavaScript -e "ObjC.import('AppKit'); \$.NSRunningApplication.runningApplicationWithProcessIdentifier($1).activateWithOptions(0)" >/dev/null 2>&1 || true
}

panel_defaults() {  # save | restore
  python3 -I - "$1" "$BENCH/panel-defaults.plist" "$DOMAIN" <<'PY'
import plistlib, subprocess, sys
mode, path, domain = sys.argv[1], sys.argv[2], sys.argv[3]
PREFIX = ("NSNav", "NSOSP")  # the Open/Save panel's remembered folder, size and view
out = subprocess.run(["defaults", "export", domain, "-"], capture_output=True).stdout
cur = {k: v for k, v in (plistlib.loads(out) if out else {}).items() if k.startswith(PREFIX)}
if mode == "save":
    with open(path, "wb") as f:
        plistlib.dump(cur, f)
    sys.exit(0)
try:
    saved = plistlib.load(open(path, "rb"))
except OSError:
    sys.exit(0)
def write(k, v):
    t = {bytes: "-data", bool: "-bool", int: "-int", float: "-float", str: "-string"}.get(type(v))
    if t is None:
        print(f"can't restore {domain} {k} ({type(v).__name__})", file=sys.stderr)
        return
    val = v.hex() if isinstance(v, bytes) else (str(v).lower() if isinstance(v, bool) else str(v))
    subprocess.run(["defaults", "write", domain, k, t, val], check=True)
for k, v in saved.items():
    if cur.get(k) != v:
        write(k, v)
        print(f"restored {domain} {k}")
# Keys the bench added are left alone (never delete from the user's domain).
for k in sorted(cur.keys() - saved.keys()):
    print(f"note: {domain} {k} was added while the bench ran (left as is)")
PY
}

start() {
  local page="${1:-links.html}"
  local urls=() p
  [[ -d "$CHROME" ]] || { echo "$CHROME is not installed" >&2; exit 1; }
  if [[ -n "$(bench_pid)" ]]; then echo "A bench Chrome is already running; run: $0 stop" >&2; exit 1; fi
  rm -rf "$BENCH" "$PROFILE_DISK"
  mkdir -p "$PROFILE_DISK/Default" "$BENCH/downloads" "$BENCH/www" "$BENCH/upload"
  ln -s "$PROFILE_DISK" "$PROFILE"
  cp "$ROOT"/fixtures/web/*.html "$BENCH/www/"
  printf 'AnyCU Chrome bench download.\n' > "$BENCH/www/bench-download.txt"
  printf 'AnyCU Chrome bench upload.\n' > "$BENCH/upload/anycu-upload.txt"
  panel_defaults save

  # Profile prefs: downloads stay in the bench, no first-run UI, and the Open panel
  # starts in the bench's upload folder.
  python3 -I - "$BENCH" "$ASK_DOWNLOAD" <<'PY'
import json, sys
b, ask = sys.argv[1], sys.argv[2] == "1"
prefs = {
    "download": {"default_directory": f"{b}/downloads", "prompt_for_download": ask, "directory_upgrade": True},
    "savefile": {"default_directory": f"{b}/downloads"},
    "selectfile": {"last_directory": f"{b}/upload"},
    "browser": {"has_seen_welcome_page": True, "check_default_browser": False},
    "profile": {"exit_type": "Normal", "exited_cleanly": True, "password_manager_enabled": False},
    "credentials_enable_service": False,
    "autofill": {"profile_enabled": False, "credit_card_enabled": False},
    "translate": {"enabled": False},
    "sync_promo": {"show_on_first_run_allowed": False},
    "privacy_sandbox": {"m1": {"consent_decision_made": True, "eea_notice_acknowledged": True,
                               "row_notice_acknowledged": True}},
}
json.dump(prefs, open(f"{b}/profile/Default/Preferences", "w"))
json.dump({"browser": {"enabled_labs_experiments": []}}, open(f"{b}/profile/Local State", "w"))
PY
  touch "$PROFILE/First Run"

  local port
  port="$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
  # A page asked for with ?401 is sent with that status, as some sign-in pages are: Chrome doesn't keep it for Back
  # (nor one reached by a POST; it keeps one with Cache-Control: no-store or an unload handler. Chrome 158).
  nohup python3 -I -c '
import http.server, socketserver, sys
class Pages(http.server.SimpleHTTPRequestHandler):
    def send_response(self, code, message=None):
        super().send_response(401 if code == 200 and self.path.endswith("?401") else code, message)
    def __init__(self, *a):
        super().__init__(*a, directory=sys.argv[2])
class Server(http.server.ThreadingHTTPServer):
    # No lookup of a name for the address (getfqdn in HTTPServer.server_bind): a guess at what brings up
    # the alert "Allow Python to find devices on local networks?" on a new Mac (GitHub, 2026-12-28).
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]
Server(("127.0.0.1", int(sys.argv[1])), Pages).serve_forever()
' "$port" "$BENCH/www" > "$BENCH/server.log" 2>&1 &
  for _ in $(seq 50); do curl -fsS "http://127.0.0.1:$port/$page" -o /dev/null 2>/dev/null && break; sleep 0.1; done

  for p in "$page" "${@:2}"; do urls+=("http://127.0.0.1:$port/$p"); done

  # ANYCU_CHROME_EXTENSION=<bridge>: load AnyCU's extension (extension/) with this
  # bridge as its native messaging host, for this profile only.
  local ext=() off="ChromeWhatsNewUI,PrivacySandboxSettings4"
  if [[ -n "${ANYCU_CHROME_EXTENSION:-}" ]]; then
    mkdir -p "$PROFILE/NativeMessagingHosts"
    python3 -I - "$ANYCU_CHROME_EXTENSION" "$ROOT/extension/manifest.json" \
      > "$PROFILE/NativeMessagingHosts/io.github.anycu.chrome.json" <<'HOST'
import base64, hashlib, json, sys
key = base64.b64decode(json.load(open(sys.argv[2]))["key"])
ext = hashlib.sha256(key).hexdigest()[:32].translate(str.maketrans("0123456789abcdef", "abcdefghijklmnop"))
print(json.dumps({"name": "io.github.anycu.chrome", "description": "AnyCU", "path": sys.argv[1],
                  "type": "stdio", "allowed_origins": [f"chrome-extension://{ext}/"]}))
HOST
    ext=(--load-extension="$ROOT/extension")
    off="$off,DisableLoadExtensionCommandLineSwitch"
  fi

  local front; front="$(front_pid)"
  # The extension's host inherits Chrome's environment: the test's socket goes with it.
  open -n -g -a "$CHROME" ${ANYCU_SOCKET:+--env "ANYCU_SOCKET=$ANYCU_SOCKET"} \
    --args --user-data-dir="$PROFILE" --no-first-run --no-default-browser-check \
    --use-mock-keychain --password-store=basic --disable-sync --disable-background-networking \
    --disable-component-update --disable-features="$off" ${ext[@]+"${ext[@]}"} \
    --window-size=1100,800 "${urls[@]}"
  local pid=""
  for _ in $(seq 100); do pid="$(bench_pid)"; [[ -n "$pid" ]] && break; sleep 0.1; done
  [[ -n "$pid" ]] || { echo "the bench Chrome did not start" >&2; exit 1; }
  echo "$pid" > "$BENCH/chrome.pid"
  # Chrome activates itself about a second after launch, even with open -g: give the
  # front back to the user's app whenever the bench takes it in the first few seconds.
  for _ in $(seq 40); do
    if [[ -n "$front" && "$(front_pid)" == "$pid" ]]; then activate "$front"; echo "NOTE=the bench Chrome took the front at launch; gave it back"; fi
    sleep 0.1
  done
  echo "CHROME_PID=$pid"
  echo "PORT=$port"
  echo "URL=http://127.0.0.1:$port/"
  echo "BENCH=$BENCH"
  echo "DOWNLOADS=$BENCH/downloads"
  echo "UPLOAD_FILE=$BENCH/upload/anycu-upload.txt"
}

stop() {
  local pid
  pid="$(bench_pid)"
  if [[ -n "$pid" ]]; then
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    # Still there: it may be showing a quit prompt. Only this pid, never Chrome by name.
    kill -0 "$pid" 2>/dev/null && kill -9 "$pid" 2>/dev/null || true
  fi
  # By its folder, not a pid file: that is gone when the image is.
  pkill -f -- " [0-9]+ $BENCH/www\$" 2>/dev/null || true
  [[ -d "$BENCH" ]] && panel_defaults restore
  sleep 0.5
  rm -rf "$BENCH" "$PROFILE_DISK"
  echo "bench stopped"
}

case "${1:-start}" in
  start) shift || true; start "$@" ;;
  stop) stop ;;
  pid) bench_pid ;;
  *) echo "usage: $0 start [page…]|stop|pid" >&2; exit 2 ;;
esac
