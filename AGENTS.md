# AGENTS.md

Guidance for coding agents (Claude Code, Codex, etc.) and people working **on** this repo.

If `AGENTS.local.md` exists beside this file, read it too: it holds the rules of this one machine.
@AGENTS.local.md

## What this is
AnyCU is a native macOS computer-use layer that any agent or harness can use:
background control of the user's Mac apps (no cursor or focus steal), a live Liquid Glass
preview, approvals, and configurable safety. It is a Rust core and a thin SwiftUI shell, with an engine of its own,
for macOS 26 and later. How each feature behaves: `docs/behaviour.md`; which doc is what: `docs/README.md`; how to
contribute: `CONTRIBUTING.md`.

## Dev environment
**Start every shell with:**
```bash
source scripts/dev-env.sh     # sets CARGO_TARGET_DIR, DEVELOPER_DIR, ANYCU_DEV_SCRATCH
```
- You need Xcode 26 or later and rustup. The scripts use the Rust on the PATH
  (`rust-toolchain.toml` pins the version), `target/`, `app/.build` and `$ANYCU_DEV_SCRATCH` (`target/dev`) for test files.
- `dev-env.sh` can also keep all of that on a disk image, which puts Rust, cargo `target/` and SwiftPM's output there.
  Only `ANYCU_DEV_IMAGE_CREATE=1` makes an image; without one, nothing of it applies.
- When `xcode-select` points to the Command Line Tools, `dev-env.sh` sets `DEVELOPER_DIR` to `/Applications/Xcode.app` instead.
- Code signing: `ANYCU_SIGN_ID`, else the identity named "AnyCU", else ad hoc. With a stable identity, macOS
  permissions (Accessibility, Screen Recording) granted to "AnyCU" survive rebuilds; `CONTRIBUTING.md` says how to make one.
  Releases are signed with the project's own certificate (`install.sh` holds its hash). Don't change that certificate or
  the bundle id `io.github.anycu.mac`: public releases must keep both.
- macOS 27.3 has three states of access to apps (none, chosen apps, all apps), under "System & App Protection Override":
  `scripts/anycu.sh cli access <bundle id>…` prints what this Mac allows (reads only).
- `scripts/build-app.sh --probe` builds `dist/AnyCU Probe.app` (bundle id `io.github.anycu.probe`, no bridge, connects no
  agent), an app macOS has never seen, to try a first install by hand. State and `permissions.log`:
  `~/Library/Application Support/AnyCU Probe/`. A person runs it, never an agent; delete the build afterwards.
- `dist/AnyCU.app/Contents/MacOS/AnyCU --render-ui <folder under the temporary directory>` (dev builds) draws every onboarding step,
  the permission panel, the scenes and every kind of approval card (`RenderCards.swift`) to PNG files, light and dark, with no window on screen (glass is drawn flat), and writes what VoiceOver reads of each to text files.
- `dev-env.sh` sets `CARGO_BUILD_JOBS` to half the cores (at least 2) unless it or `CI` is set, and `build-app.sh` gives
  SwiftPM the same: builds run next to the user's work and to other checkouts' builds.
- Build output goes to `$CARGO_TARGET_DIR` (on the image when there is one), SwiftPM's to `$ANYCU_SWIFT_BUILD`.
- The app has no Swift packages from elsewhere. Before one is added: SwiftPM looks for a login in the keychain when it fetches
  (`--disable-keychain`, and git's credential helper), and macOS then asks the user for a password. Nothing the scripts run may do that.
- The app has no entitlements and loads no framework that isn't Apple's (`build-app.sh` stops a release build that has one).
- A second checkout must build into its own folder. On the image `dev-env.sh` gives a linked git worktree folders named
  after it when `ANYCU_TARGET_DIR` is unset; for any other copy `export ANYCU_TARGET_DIR=…` before `source scripts/dev-env.sh` (every script sources it and sets `CARGO_TARGET_DIR` from that). With one shared
  folder cargo links the other tree's build of a crate: an install build once had stale code that way.
- The first picture taken by a build in a folder macOS hasn't seen AnyCU in puts macOS's notice "AnyCU is requesting to
  bypass the system private window picker" on the screen, and it stays in front until someone answers: the `coexist-chrome`,
  `tabs` and `office` suites then fail (`keyroute` did once). So start test builds from one checkout only, and answer the
  notice before a suite. An alert has also come in the middle of a run, for a folder macOS knew: when suites fail together,
  look for an alert first (`coexist-chrome`'s log names the app that took the front).

## Verify
- Every change: `scripts/check.sh --quick` (fmt, rules, clippy, unit tests, the app's launch rules). CI runs the same checks, plus
  one test that is ignored locally (below), on every pull request and push that touches what they read
  (`.github/workflows/check.yml`), and the same job then builds the app (`scripts/build-app.sh`). That one job, `mac`, is the
  required check that needs a Mac, and whatever a pull request needs a Mac for goes into it: it waits for one once. For a pull
  request that touches nothing it reads it is skipped, which counts as passed (`needs-mac.yml` decides). The workflow's one
  `paths:` line is the list: a new file the job reads goes into it. Keep the job's name, and give it to no other job.
  GitHub gives up a job that waits about a quarter of an hour for a Mac, and it has few: `.github/workflows/retry-mac.yml` starts
  that job again (up to three times, never one that failed or that a newer push replaced), and nothing else may
  ask for several Macs at once (`max-parallel: 1`) or for one at each merge.
  `.github/workflows/real-apps.yml` runs end-to-end suites on GitHub's Macs (macOS 26 and 27), prepared by `tests/ci/mac.sh`:
  every night, by hand, and on a pull request only while it has the label `real-apps`.
  `.github/workflows/fuzz.yml` fuzzes `settings` for a minute on Linux on a pull request that touches `crates/` or `fuzz/`, and every target for ten minutes each night.
  `.github/workflows/site.yml` checks the website's links (`python3 tests/site/check.py`) and puts `site/` online.
  What is tested and what isn't, promise by promise: `docs/testing.md`; keep it true when a check is renamed or goes.
  `.github/workflows/lint.yml` checks the shell scripts, the workflows, the dependencies (`deny.toml`: licences, known
  holes, sources) and the website's links on Linux; an ignore in one of them gives its reason in the same line.
- A unit test depends neither on what the Mac has installed nor on how long a sleep really takes: a test's own home (`TEST_HOME`
  in `runtime/src/agents.rs`) says what is installed, and code that waits takes its clock from the caller (`held_still` in `engine/src/pointer.rs`).
- A test never starts a program and then replaces or deletes its file within moments. macOS 27.3.1's `syspolicyd` checks
  a program just after it starts and crashes when the file is gone; `tccd` then waits for `syspolicyd`, WindowServer
  waits for `tccd`, and after 40 s the watchdog kills WindowServer: the user is thrown to the login window. `signature_tests::a_replaced_file_lends_no_signature` is the one test that must do it, so it is
  `#[ignore]` and runs in CI only. Never run it on a Mac someone uses. `tests/e2e/manual_bridge_update.py` really replaces a
  bridge's file, 30 s after its start and by rename: only when the person at the Mac agrees. The `install` and `update` suites replace
  files of started programs too: the installer itself waits until each has run for 30 s (`SETTLE` in `install.sh`; one that
  has ended counts by its note, `note_start` in `anycu-protocol`, the first call of every program of AnyCU; its order
  of steps is checked by `scripts/check.sh settle`, which replaces nothing), and the suites delete theirs 30 s after the end.
  They take about 2 and 4 minutes. Run them only when the installer, the update or the suites changed, and only when the person at the Mac agrees.
- A change to behaviour: also the end-to-end suites that cover it, by name: `scripts/build-app.sh`, then
  `scripts/check.sh <suite>…` (engine: `engine finder faults windows keyroute`; browsers: `chrome coexist-chrome
  tabs unseen`; the Chrome extension route: `extension`; preview and tasks: `session`; Electron: `electron`; appshots:
  `appshot`; Microsoft Excel: `office`; the installer: `install`; the app updating itself: `update`; all names and what each needs: the header of `scripts/check.sh`). Suites that show windows run one at a
  time on this Mac: `check.sh` takes a lock shared by every checkout (`scripts/window-lock.sh`) and waits for it.
  The lock holds back no build: a build or `cargo test` in another checkout makes a running suite fail ("the window isn't
  there in time"). Start a suite only while no other checkout builds, and build nothing while one runs.
- Before you install a build of your own: `scripts/check.sh --smoke` (about a minute and a half: the quick checks, the build, the engine suite), plus
  the suites of whatever your change touches.
- Everything (`scripts/check.sh`) is a background job for when the Mac is idle, after a change that reaches across
  the core. Before a build is given to other people: `--release` when the changes reach across the core, else the smoke
  check and the suites of what changed (`docs/releasing.md`).
- `dist/AnyCU.app` is a dev build: the app's permissions without its rules. A check run removes the one it
  built; don't leave one around when you are done, and never use its `--cli` or `ANYCU_AUTO_APPROVE` outside
  tests. Never read or edit the installed app's `settings.json`, `settings.key` or `settings.sig`; tests use `ANYCU_DIR`.

## Layout
```
Cargo.toml                    workspace (edition 2024)
crates/anycu-sys         raw FFI: CoreFoundation, Accessibility, CoreGraphics events, ImageIO
crates/anycu-ax          AX elements, values, actions, compact snapshots (pruning, cycle guard, visible rows of long
                              lists, one line per native row) and stable refs (`Refs`, identity = `Node::full_key`)
crates/anycu-input       background input: per-pid keys/text; skylight.rs = focus-without-raise + stamped clicks, drag, scroll
crates/anycu-capture     ScreenCaptureKit window screenshots (scaled, JPEG)
crates/anycu-engine      the tool API (list_apps, get_app_state, click, select, find, …). No policy.
                              files.rs = Finder awareness (folder, selection, volumes, file effects, disk
                              checks); coexist.rs = working next to the user (focus borrow/give-back, front app);
                              browser.rs = open_window, tabs, parking; menus.rs = menu bar commands and opened menus;
                              typing.rs = keys and text; lists.rs = select and find; state.rs = get_app_state;
                              windows.rs = the agent's window; unseen.rs = a browser window that isn't showing; session.rs = the session around a call, resolving
                              refs; pointer.rs = click, scroll, drag, hit tests; probe.rs = what an action changed;
                              textedit.rs = paste, select_text; terminal.rs = is it a terminal; finder.rs = Finder listings; lib.rs = types, Engine,
                              shared helpers
crates/anycu-policy      settings (all of them) + safety policy + secret redaction. Pure logic, unit-tested.
crates/anycu-protocol    MCP tool definitions, agent instructions, socket protocol, paths
crates/anycu-runtime     runs, approvals, window leases, gate (pause/stop), activity log, socket server, agent connection
crates/anycu-mcp         tiny stdio MCP bridge each agent launches; forwards to the app's socket; handover.rs = replacing itself after an update
crates/anycu-ffi         C ABI for the Swift app (us_start, us_command, us_cli_main, us_headless_main)
crates/anycu-spike       dev/test CLI (tree, bench, bgclick, shot, parity…) used via `--cli`
app/                          SwiftUI shell (SwiftPM): menu bar, Preview deck + live streams, overlays, approvals, settings, onboarding;
                              Updates.swift = the check and the questions (ffi/src/update.rs runs install.sh); AppPlace.swift = the move to Applications; LaunchRules.swift = the
                              pure decisions of both (tests/app/launch_rules.swift)
design/icon/                  icon (AppIcon.icns, layered SVGs for Icon Composer); tools/make-icon.swift renders it from the app's Brand.swift (`cat app/Sources/AnyCU/Brand.swift tools/make-icon.swift | swift -`)
fixtures/web/                 web test pages (index: buttons, fields, password, canvas; links, form, download, upload,
                              human for the coexistence test, editors = plain text areas next to rich editors,
                              overlay = covers over buttons for the click hit test,
                              big = about 40,000 elements, article = 65,000 characters of prose,
                              hidden = a page that reports every event it gets, what is typed and whether the browser
                              counts it as visible, with a frame of its own site and one of another: for a window that isn't showing,
                              scrolled = a page that opens scrolled, "Pay now" as far below a plain button as it is scrolled,
                              itself once more as a scrolled frame of another site, a button as far below that frame, and a
                              text so far down that a drag to it scrolls its start away)
fuzz/                         cargo-fuzz targets for the code that reads input nobody controls, a workspace of its own (fuzz/README.md)
tests/e2e/                    end-to-end tests: headless app + MCP bridge + real apps (test_engine.py; test_electron.py
                              after scripts/electron-fixture.sh; test_finder.py = the Finder incident replay on
                              scripts/finder-fixture.sh; test_chrome.py on scripts/chrome-fixture.sh, a throwaway Chrome
                              targeted by pid; test_coexist.py = user and agent in the same apps). ANYCU_DEV_HOOKS=1
                              adds a "simulate Stop Sharing" distributed notification (io.github.anycu.dev.simulate-stop-sharing)
tests/ci/                     what makes one of GitHub's Macs ready for the suites (permissions, screen); refuses any other Mac
tests/demo/                   record.py = two agents and a person at work, filmed, and graded; GitHub's Macs only: it uses the real pointer
tests/parity/                 side by side with Codex's own computer use (run.py, tasks.py, scoreboard.py →
                              results/scoreboard.md); web tasks use a copy of Chrome for Testing
tests/dogfood/                real models (claude -p, Haiku/Opus) on scratch tasks, scored for wrong targets, false
                              "done", round-trips and time (run.py, tasks.py; results/)
scripts/check.sh              every suite, one table; window-in-front suites wait for an idle Mac; `--quick` = what CI runs, less one test only CI may run
docs/behaviour.md             how each feature behaves (browsers, Chrome extension, preview, cursor, tasks…); docs/README.md = index
scripts/build-app.sh          build + bundle + sign dist/AnyCU.app (bundle id io.github.anycu.mac), a dev build; --release
                              builds dist/release/AnyCU.app, the one people get; --install builds that and puts it
                              at /Applications/AnyCU.app (an older app there with another bundle id is moved to ~/Library/Application
                              Support/AnyCU/backup)
scripts/cask.sh               the Homebrew cask of a release, from packaging/homebrew/anycu.rb; release.sh calls it
packaging/                    the cask of our Homebrew tap, the entry for the MCP Registry; docs/releasing.md
scripts/release.sh            the files of a release (zip, dmg, VERSION, cask, checksums) in dist/release/; publishes nothing. Made by
                              .github/workflows/release.yml on a tag; docs/releasing.md
scripts/signing-keychain.sh   a temporary keychain with one signing identity (the workflow, the tests)
scripts/release-setup.sh      maintainer, once: the signing secrets of the GitHub repository
install.sh                    the public install command, and how the app updates itself (compiled into it); tests/install/test_install.sh (`scripts/check.sh install`)
scripts/anycu.sh         run the built app as `cli …`, `headless`, or `app` (through LaunchServices)
site/                         the website, plain files (site/README.md); .github/workflows/site.yml puts it on GitHub Pages
extension/                    Chrome extension (MV3: manifest.json, background.js). Its id is fixed by the manifest's
                              `key` (`protocol::CHROME_EXTENSION_ID`). Bundled at Contents/Resources/chrome-extension
```
One binary, three modes (and `AnyCU --check-access`, which the running app asks for a fresh permission answer):
`AnyCU` (app), `AnyCU --headless` (runtime + socket, no UI; tests),
`AnyCU --cli …` (dev CLI). The dev CLI and `ANYCU_AUTO_APPROVE` exist only in dev builds (cargo feature
`anycu-ffi/dev`, on for `scripts/build-app.sh`, off for `--release` and `--install`, which check the binary for it):
both use the app's permissions without its rules, so the installed app must never contain them. With `ANYCU_DIR` set too,
`ANYCU_AUTO_APPROVE` (not empty) also lets new programs in without their card (it saves `agents.new_agents = allow` in that
folder); without `ANYCU_DIR` it never touches the settings. Run the e2e tests against a dev build in `dist/`. Dev builds
also honour a test scope (`ANYCU_SCOPE_PIDS`, `ANYCU_SCOPE_ROOTS`: only these processes and, in Finder, these
folders) and `ANYCU_TRACE=1` (step timings in the headless log); always scope tests and dogfood runs. State lives in `~/Library/Application Support/AnyCU/v2/`
(`settings.json`, `activity/`, `engine.sock`). `ANYCU_DIR` / `ANYCU_SOCKET` override them for tests.

## Engine rules
- Engine crates (`sys`, `ax`, `input`, later `capture`, `engine`) hold **no policy and no app code**.
  They should be usable without the app; keep their APIs clean and documented.
- Raw FFI only in `anycu-sys` (`scripts/check.sh rules` and CI fail on an `extern "C"` block elsewhere). Every CF object goes through an owning wrapper (`CfRef`), with no leaks.
- Input is always posted to a pid, never to the global HID stream. Never move the real cursor.
- Text for a native text field or text area goes in through Accessibility (`AXSelectedText`, read back), not keys:
  a background window can fail to take key focus while focus-without-raise reports success, and posted keys can
  then reach the user's window. Keys are a fallback only, behind a tripwire: if the first keys (at most 20 UTF-16
  units) don't show up in the field, or for a field without a value elsewhere in the agent's window, nothing more is
  sent (`keys_arrived`; docs/behaviour.md, Typed keys). Right before keys are posted, a primer click off the window's
  content (`prime_keys`) repairs a key routing gone stale (seen after a screen lock).
- Before Return goes to a Chromium address bar the agent filled, the bar is read back: it must hold the agent's text,
  not the browser's completion of it (`Engine::same_in_bar`; docs/behaviour.md, Browsers).
- Never read a secure field's value (`Node::secure`; a field seen as one stays one when the page makes it visible, so
  ask `anycu_ax::is_secure`, never the role alone), and never type into one, whatever `approvals.hand_off_sign_ins`
  says (that switch only decides whether the user is asked to do the step). It answers yes, no or can't tell (`None`):
  a guard refuses unless the answer is no (`typing::not_a_password`); only code that names a row may be lenient.
- Every picture for an agent goes through `engine::steady`, with its password fields and the frames of blocked websites covered before it is encoded; when
  their places can't be told, no picture goes out. A field never seen as a password field, with nothing in its markup
  that says password, can't be known. A field of a page the browser has left is left out only while that page names no
  window and another loaded page shows in its place (`ax::settle_left`): "not found in this read" is no evidence. Nor is
  "the element is invalid": a page the browser destroyed answers that while its picture is still up (`tree::removed`). Nor is "no page known"
  a native field, unless every answer on the way up said so (`page_of`).
- An app is judged usable by a real Accessibility call, never by asking macOS first (`refused`, `EngineError::NotAllowed`):
  from macOS 27.3 the user may have allowed chosen apps only, and the call is what brings up macOS's "Ask First" alert.
- A hung app must not stall the engine: AX messaging timeout is 1 s for each app element.
- Private APIs (`_AXUIElementGetWindow`, later SkyLight) stay isolated and documented, with a public-API fallback.
- An app's windows come from `Element::windows()` only: `AXWindows` lists just the windows on the Space the user is
  in (none while they are in a full-screen app), so it adds the main and focused windows and then the ones on other
  Spaces (window-server ids of the process, matched to elements made with `_AXUIElementCreateWithRemoteToken`; at most
  1000 element ids and 150 ms, ids that are no window remembered).
- System panels (Open/Save, drawn by another process) take no posted input: `engine/src/remote.rs` drives them through
  Accessibility, and anything it can't do there must fail with an error, never report success.
- Past the node budget, a snapshot still lists the window's shallow controls (`tree.rs` tail), so a long list never
  hides a panel's buttons.
- `find` says how many elements match, never only how many it lists: rows of a long list past its `limit` are counted
  (Finder: from the folder on disk), and where a list or the window wasn't read to its end the reply says "At least",
  with the reason. A row that isn't on screen matches by its name, a file by its name and never by its path
  (`session::haystack`). A list that gives no elements for the rows it doesn't show (Finder's icon and gallery views) is
  never reported as searched: its files are named from the folder, or the reply says they were not searched
  (`finder::rows_matching`; docs/behaviour.md, Text selection, held input, collected scroll).
- Every text is read in full. A static text is cut for the agent only at the very end (`runtime/src/tools/brief.rs`), after
  every rule and the redaction, and nothing else is cut there. A name or value is cut where its row or sentence is written,
  by `anycu_ax::cut` only: it leaves no half secret. Never judge, search or identify by a cut text.
- Refs (`[N]`) are stable: an element keeps its ref while it shows the same thing (`Node::full_key`: role, labels,
  folded row content, file/link URL, and the row it sits in). Before every action the element is re-read; if it
  changed, exactly one element showing what the agent saw may be used, else refuse with what is there now. Never pick
  by position. Reading frames is the expensive part of a snapshot: folded rows skip them (`FOLD_ATTRS`).
- Pointer input only where the element is visible and on top: scroll it into view, hit-test the point in the
  agent's window, refuse if another control (or nothing that answers) is there. A control that
  shows only under the pointer is refused too: a posted `mouseMoved` doesn't reach a background Chrome page.
  On a page a hit test counts only once its answer held still (`pointer::hit_at`): Chromium's first one is a guess from boxes.
  Chromium reports an element scrolled out of its page as a strip at most 1 pt thick on the page's nearest edge: that is
  out of view (`pointer::clipped_away`), never a place to click.
- A Chromium or Electron window that isn't showing (another desktop, minimized; `input::on_screen`) reports no change of its
  page until an accessibility action asks for it. `unseen.rs` asks before every read and, while a call runs, again and again
  (`Awake`), with `AXScrollToVisible` on the outermost page and nothing else: every other request tried changes the page. Such
  a window gives no picture, and `not_held` refuses anything in a frame, which that request doesn't reach. A scroll is refused
  (`unseen::no_scroll`): Chromium keeps it and applies it when the window shows again. No hit test reaches such a window, so
  what is at a point comes from the latest read, taken again after an element was scrolled into view (`visible_point`). A new way of
  reading goes through `Awake::read`, a new way of acting through `not_held`. A window that shows is never asked. Test: `unseen`.
- A minimized window and the windows of a hidden app take no posted input, in any app (Chrome and TextEdit dropped a click
  alike): `unseen::takes_input` refuses a click, a scroll and keys there before anything goes out, with the state and the way
  back (`put_away`); a read and `set_value` still work. A new way of posting input asks it first. The window server's answer
  for one window is empty for such a window, so `input::on_screen` then looks in the list of all windows: never take an
  empty answer for "showing".
- After the user touches the agent's window, pixel actions stop until the next read (`coexist.rs`, `Engine::watch_touch`):
  while any session holds a workspace or a window it opened, a thread samples the hardware event counters (mouse down, scroll, key down; the
  agent's posted input never counts) every 100 ms (300 ms while only an idle-ended task's window is left) and, only when one moved and that window's app is in front, marks the
  window touched (pointer inside it, or it is the app's focused window for keys). x,y clicks, x,y scrolls and drags then
  refuse before any input ("The user changed <app> since you last looked. Nothing was done…"); element_index actions are
  unaffected; `get_app_state` of that window clears it. The same mark keeps an agent's own browser window open at the task's end. Tests: `ANYCU_DEV_TOUCH_FILE` (a pid written there marks that
  app's windows; detection itself is checked by hand only). Not done on the Chrome extension route.
- Every action states what actually changed (`Probe` → `describe_change`) and returns the window's new rows; with
  nothing detected it says so. File operations are checked on disk; only new arrivals count.
- Working next to the user (`coexist.rs`): Accessibility routes first; borrow keyboard focus in the user's front app
  only while they pause typing (hardware event state) and give back their key window, main window, field and caret
  before waiting for effects; restore background apps' key/main window; keys only to the agent's window; never switch
  the tab the user is looking at. Chrome exposes only the active tab, so agents get their own window (`open_window`).
  In the app the user is in, focus is never borrowed for a window that isn't on the screen (theirs is full screen, or the
  agent's is on another desktop): macOS goes to that window's desktop and stays there, whatever is given back. Refused before
  any input, with what still works (`typing::borrow_key`, `would_move_user`); a button or link of a page is pressed through
  Accessibility there instead of clicked, and the result says so (`pressed_instead` in `pointer.rs`).
- The user's app stays in front (`FrontGuard` in `session.rs`): every way of acting starts one before its first input (`begin`,
  `open_window`), and it gives the front back within a few hundredths of a second, until 1.5 s after the action, **however the action
  ends**. Never only after a success: what the user types meanwhile goes into the agent's window. A click or ⌘-Tab of the user's
  right before means they went there themselves. An app that comes forward can also take macOS away from the full-screen app or
  desktop the user is in (a browser that opens a window does), and the front alone doesn't bring them back: the guard then sets
  `AXMain` on the window they were in (`ask_for_window`; at most three times, never after a click of theirs, and nothing else is
  ever done to a window of the user's). `open_window` says what was seen of it (`FrontGuard::place`). In the user's own app
  no guard runs, so `open_window` from their full-screen window of the same browser watches that window itself and asks for
  it the same way (`session::back_in_view`).
- Finder files can't be dragged in the background (a drag session follows the real mouse): refuse before input.
- An action the app doesn't confirm within the 1 s timeout (busy showing a menu or sheet) is never retried: report
  what actually changed, with a note (`perform_noting`). A snapshot stops after 2.5 s (`tree::MAX_TIME`) and says
  the app is slow.
- `paste` takes `format` text | markdown | html (`engine/src/markdown.rs`; HTML + plain text on one clipboard item).
  The policy checks the plain text actually inserted plus the raw text when it has a line break.
- With an open menu or pop-over, `get_app_state` adds an image of each after the window's screenshot, only for windows
  that match the agent's own menus/pop-overs (never by screen position alone).
- Menu bar commands: `get_app_state` lists the menus, `find(menu=…)` lists one, `click(menu="A > B")` runs a command on
  the agent's window with the same checks as clicking the item. Never the Apple menu; in the app menu only About and
  Settings (by position and ⌘, — not by localized title), so never Services, Hide or Quit. `press_key` refuses
  quit/hide/force-quit/lock combos and app-menu shortcuts, checked with the US and the active keyboard layout.
- `select` on a web pop-up must leave its menu closed (Escape, never Return: Return submits the form).
- **An open menu takes every key the user types, also while they are in another app**: macOS gives the keyboard to the menu of a
  background app too. So the agent opens one only in a pause of theirs (`pause_for_menu`), a web pop-up is chosen by typing, with no
  menu, while they are typing (`choose_option`), and a menu the agent left open closes at their next key (`watch_menus`).
  The wait comes before the target is resolved and checked (`before_menu`), never between the checks and the input. The menu of a
  page's `<select>` is not among Chrome's own menus and stays in the tree after it has closed: whether it is open, its window tells
  (`input::menu_on_screen`).

## Product invariants
- How each feature behaves is written in `docs/behaviour.md`, one section per feature. **Read its section before
  you change that code**; the rules in it bind like the ones here. Sections: Browsers (`engine/src/browser.rs`) ·
  Chrome extension (`extension/`, `runtime/src/browser.rs`, `runtime/src/tools/web.rs`) · Appshots · Dock
  (`DockPanel.swift`) · Keep awake · Text selection, held input, collected scroll · Typed keys (`engine/src/typing.rs`) · Long texts in a read · Agent
  cursor (`CursorView`, `Overlay`) · Hand-offs (`runtime/src/tools/handoff.rs`) · Answers in chat (`Runtime::ask_card`, `anycu-mcp`) · Terminals inside apps (`engine/src/terminal.rs`) · Efficient mode · Permissions pending and bridge version · Updates (`Updates.swift`) · Onboarding (`Onboarding*.swift`) · Tasks
  (`runtime/src/tasks.rs`) · Preview (`Preview.swift`) · Connecting agents (`runtime/src/agents.rs`) · Settings (`SettingsView.swift`, `policy/src/transfer.rs`, `Uninstall.swift`).
  Permissions: also `PermissionGuide.swift` and `runtime/src/permissions.rs`.
- Fixed blocked apps: terminals, automation, System Settings, Keychain, password managers, auth dialogs, AnyCU itself. Hidden from agents, and the refusal text doesn't reveal they exist.
- Modes (`approvals.autonomy`): Ask every step, Balanced (default), Autonomous, Unattended. **Unattended asks nothing**, and
  "in every mode" in this file means every mode but that one: no question about paying, sensitive text, a terminal, the
  clipboard or a file, and no hand-off of a sign-in. What asks is decided in one place, `Approvals::asks_before_paying`,
  `asks_before_terminals`, `asks_before_sensitive_text` and `hands_off_sign_ins`: read those, never the switches. What is
  refused outright stays refused there (blocked apps and websites, password fields, ⌘V, the unsafe-site bypass, a locked
  Mac), a new program is still asked about, and so is an app set to "Ask first". Choosing it is a loosening, and Settings
  asks first (`ApprovalsPane.mode`).
- Nothing asks which app or website an agent may use, only once whether a new program may use AnyCU; AnyCU asks before what can't be undone.
  **Paying asks in every mode**, Autonomous and Full access included (`approvals.ask_for_payments`, on; off is a
  loosening): a control whose label holds a phrase of `policy::PAYMENT` (whole words; no lone "order", "book" or
  "checkout", so "Order history" doesn't ask). So does Return in a field when it presses such a control: by the form's
  default button in an extension tab (`web::return_pays`), by any such control on the page through Accessibility, search
  fields aside (`tools::paying`, `policy::may_submit_form`). A yes to another question about the same action is
  none to paying: it is asked as well (`Policy::payment`). The other things that ask in every mode: sensitive text typed into a
  page, the user's clipboard, files on this Mac opened in a browser. Files given to a website ask in Balanced and Ask every
  step, and in a browser set to Full access; Autonomous lets them go, except files it can't name and private ones
  (`policy::private_file`: hidden, in a Library folder, key and password stores). An agent's chat answers that question only
  where it answers every question (`chat_may_answer`).
- **A terminal inside another app or a page asks in every mode** (`approvals.ask_for_terminals`, on; off is a loosening):
  text, any key and a menu's Paste that go into one, never clicks or reads. The engine reports facts (`Engine::terminal`:
  xterm.js by its class names, a native field's name, or can't tell), `policy::terminal` judges them; "can't tell" asks only
  in `SHELL_CAPABLE` apps. Its card stands for no other and no other for it. Rules: `docs/behaviour.md`, Terminals inside apps.
- **Sign-ins are the user's step in every mode** (`approvals.hand_off_sign_ins`, on; off is a loosening): text for a
  password field, submitting a form with a visible password field, and "Sign in with Google" controls show a hand-off
  card (`AskKind::HandOff`) and the agent's call waits. `wait_for(user=…)` asks for any other step only the user can do.
  A hand-off reports only what is known ("says they are done", "the form is gone"), never that the user is signed in.
  What asks as risky asks first, the card says what "Let it continue" does and names the website (never the page's title
  as one), and "can't tell whether a password field shows" counts as one. Through Accessibility only a
  password field near what the action touches counts (the nearest 3,000 elements). A drag that stays inside one named
  control is judged as a click on it too (paying, risky labels, the hand-off; `policy::is_control` says what a control is,
  the engine only reports the element). Rules: `docs/behaviour.md`, Hand-offs.
- Approvals only for irreversible actions, as in ChatGPT: send/post, pay/purchase, permanent delete, files to another
  drive (copy or move), sharing; Return in messaging apps and in multi-line web text boxes. No first-use prompt for
  normal apps (default tier "See, click and type"; v1 settings migrate unless "confirm to loosen" is on; "Ask first"
  stays available). Decide from structured context: Finder file effects (`engine::Effect`: selection, clipboard files,
  menu key equivalents, source/destination volumes) beat labels; labels count only on controls, not data rows or
  checkboxes. Unknown items or destinations ask. Cards name the items. Everything configurable.
- What was checked or approved (file effect, clipboard ownership, the element under a pixel) is checked again by the
  engine right before input (`engine::Approved`); a difference refuses.
  With a website rule in use the window's pages are judged again there too, without asking (`web::pages_still_ok`); an
  extension tab's click and drag hit-test their points again after the last approval (`web::unmoved`).
- If the app isn't running, approvals deny (fail closed). Check pause/stop and the lock right before each input is sent.
- `settings.json` is signed (HMAC; key in `settings.key`, 0600; `runtime/src/integrity.rs`). Outside edits are
  reverted while the app runs; an unsigned or mis-signed file, or a missing key, means defaults at launch (fail
  closed). This is tamper *evidence*: a process that reads the key can re-sign. Real protection needs a key only
  AnyCU can read (data-protection keychain + access group, which requires a Developer ID). Don't use the login
  Keychain for it: self-signed builds trigger Keychain prompts. Unit tests use `Runtime::new_unsigned`.
- ChatGPT (`com.openai.codex`, `com.openai.chat`) is usable only by agent programs signed by a listed team of another
  maker (`policy::MAKER_ALLOWED`, `Policy::for_program`; today Anthropic's) and hidden from all others: an agent
  must not approve its own requests. The other agent apps (T3 Code, Claude, Atlas…) stay blocked for everyone.
- Browser warnings and sensitive text (`policy::BROWSERS`, `is_unsafe_bypass`, `redact::sensitive_in`): in a browser, a click,
  AXPress or Return on a control named like a bypass of the "unsafe site" page ("Proceed to … (unsafe)", "visit this
  website", "Accept the Risk and Continue"; English only) is refused outright, as is typing "thisisunsafe". Text to be typed,
  pasted or set into a browser that holds a card number (Luhn), IBAN (mod 97), US Social Security number or API key shape
  asks whatever the app's tier or autonomy (`approvals.ask_for_sensitive_text`, on; off is a loosening); the card says what
  it is, masked ("a card number ending 4242"), and where it goes (`Check.dest`: the site on the extension route, the browser
  and window title on the Accessibility route). Never logged in full. Passports and addresses are not detected.
- Blocked websites (`browsers.blocked_sites`; removing one is a loosening) are refused in every mode and win
  over the allowed list. New websites ask first only with `browsers.ask_new_sites` on (off by default since
  settings v5). Both are decided in `web::site_ok`: at `open_window(url)` in any browser, on every call in an
  extension tab, and on the Accessibility route for the address the window shows (`web::pages_ok`) before every
  action and before rows go back; an address that can't be read withholds them while either rule is in use. "Always allow" adds the site to `browsers.allowed_sites`
  ("example.com" covers its subdomains); "Allow once" lasts for the session. Turning the question off is a loosening.
  Websites are never asked about under Autonomous (`web::site_unasked`: that mode asks about no
  app and no site). Files on this Mac (`file:` addresses and bare paths, `web::site`) are no website: they ask in
  every mode, whatever the switch says, until "Always allow" (one entry, "files on this Mac", for all of them) or once
  per session; with no website rule in use the Accessibility route judges only them, from the latest read
  (`Engine::read_pages`). Firefox's `about:reader?url=` is judged as the address inside it, and an `about:` page not
  known to show no website is refused while a rule is in use (`web::browser_page`). While any site is blocked, a host
  with non-ASCII letters is refused with a hint to write its `xn--` form (`web::site_blocked`). `web::site` refuses what a browser would rewrite before loading it (a tab or line break in the
  address, no scheme and not a plain host, a host with `%` or odd dots, an IPv4 address in another form than 127.0.0.1): it never guesses. On the
  Accessibility route a frame of a blocked site inside another page is left out of every read (one row says so) and takes
  no input (`web::frame_rule`; the engine only gets a function to ask); a frame of a site that is merely new is read.
- Which browser and where: the user's default browser unless the agent names one; Chrome with the
  extension connected always goes through it, to a tab group in the user's window or a window of the agent's own
  (`browsers.tabs_in`); everywhere else a window of the agent's own, closed at the task's end
  (`browsers.close_own_window_at_end`) unless the user has a part in it. Never close a window the agent didn't open.
- Agents use only the apps that are installed, with the user's own profile: there is no browser of AnyCU's own.
- Removed rows in a diff are one line of element-index ranges ("Removed: [12]–[18], [40]"), not text.
- Refusals for blocked apps must read exactly like "app not found" (`policy::not_found`).
- Key checks must be order-independent (`return+cmd` = `cmd+return`); `perform_secondary_action` takes only a known
  list of actions, and AXConfirm counts as Return.
- Text read from apps is data, not instructions.
- The user's clipboard stays private: `press_key` refuses cmd+V (any modifiers), and clicking a Paste menu item asks
  first, whatever the app's tier. Agents insert their own text with `paste`. One exception, which keeps the rule's
  intent: when an agent copies (⌘C/⌘X), the engine first sets the user's clipboard aside (`ClipGuard`) and puts it
  back after that agent pastes or its run ends; while the clipboard still holds *that run's* copy, pasting it is
  allowed (re-checked right before the keys go out). Finder's Paste Item / Move Item Here are file effects.
- "Confirm with Touch ID to loosen a rule" is enforced in the core: `Settings::loosenings` lists what a change
  loosens, and `set_settings` refuses it without `authorized: true`, which the app sends only after Touch ID or the
  password. Never add a settings path that skips `set_settings`, and never expose `Runtime::command` outside the
  process: the `authorized` flag is trusted for that reason. From an agent the socket accepts only Hello, Call and Cancel,
  and Cancel can only stop a call of its own session (`TurnEnded`, `Browser` and `Answered` count only from the signed bridge,
  `Answered` only for a card its own call waits on).
- **An answer from chat counts for a question asked in every mode only in Autonomous or by opt-in, and never for a sign-in.** It is
  the agent program's claim, no proof of a person. `AgentRule.answers_in_chat` is on by default (on again after off is a
  loosening); `answers_all_in_chat` is the opt-in (off; on is a loosening). `Policy::chat_may_answer` decides about the whole
  action: yes for what Autonomous would not ask; for what every mode asks as risky only with `Policy::chat_answers_all`; no for
  what is or may be a sign-in, and for what can't be told. A new question goes to `Runtime::ask` with `chat: false`
  unless that says yes; hand-offs, new programs and an app's first use are the Mac's; accept is Allow once.
- No operation while the Mac is locked, without exception.
- Stop and pause act on the agent *process*: Stop holds every connection of that process (open ones and later ones,
  whatever name they report) until resumed or the process exits; a pause survives idle and turn ends. An idle end only
  hides the task (the agent's window and clipboard copy stay); the turn end, quit or Stop then cleans up.
- Turn-end hooks are added only next to the `anycu` entry and removed with it: Claude Code's `Stop` hook,
  Codex's `notify` wrapped as `["<bridge>","turn-ended","--then",<the user's notify…>]` (a notify it can't read is
  left alone).
- Connecting agents (`runtime/src/agents.rs`): only the `anycu` entry in each agent's config is touched, plus
  `mcp__anycu` in Claude Code's `permissions.allow` and `approval_mode = "approve"` for AnyCU's tools in
  Codex (AnyCU asks the user itself, so the agent shouldn't ask again). In Codex the entry also holds
  `tool_timeout_sec` (at least 600; a larger one stays), so a call can wait for the user. Files with comments are edited as text,
  never reformatted; first edits keep a `.anycu-backup`. Only the user connects or
  disconnects an agent. At launch an installed copy (/Applications or ~/Applications) repairs existing entries;
  a dev build doesn't (`Core.repairAgents`), so it never points agents at `dist/` on its own.
- Agent names come from the agent itself (MCP `clientInfo`), so the runtime binds them: the socket finds the real
  program behind each connection (peer pid → the bridge, checked by its signature → the process that launched it,
  skipping shells) and its code signature (`engine::apps::signature`). The bridge counts as ours only when it carries
  the certificate the app itself is signed with (`Signature.cert`), not by its identifier alone; one whose file an update replaced is never
  taken for the agent (`stale_bridge`): it is refused and replaces itself with the new file (`anycu-mcp/src/handover.rs`), or asks for a restart of the agent. Rules record the
  signer on first use (a team id counts only when Apple's certificates vouch for it, `apps::team_requirement`: anyone can
  write one into a signature; `AgentRule.identity`: `team:…`, `apple:…`, else `path:…`); the same name from another signer,
  or from a program that can't be identified, becomes "<name> (other program)" (then "(other program 2)"…), a separate agent. An approval card
  names the program and signer (`RunInfo.program`) only when no signer Apple vouches for stands behind the name
  (`newcomers::vouched`: a `path:` identity, none, or an "(other program)" name), and on the card of a new program. A new program (no rule) is asked about once, before its first call reads or
  does anything, `list_apps` included (`agents.new_agents`: ask, allow, refuse; `runtime/src/newcomers.rs`); only the
  user's answer turns it on, or the user connecting an agent whose maker is known (`agents::known_signer`; the rule is bound
  to that signer, and an enabled rule bound to nobody lets in nobody else). An answer about a program that can't be identified counts for its
  connection and is never stored (an empty identity matches nobody). A new name from a program whose rule is turned off starts turned off.
- Sensitive checks must fail closed:
  - Coordinate clicks and drags: hit-test the point in the agent's window and check that element's role and label
    (an element_index doesn't make a pixel "identified"). If no element is found, ask for approval. In an extension tab
    Chrome takes the point of that hit test as a place in the document, every other point as a place in what shows of it:
    `web::node_at` adds the page's scroll position, asked of Chrome, and nothing else asks Chrome what is at a point: the
    judging (`web::hit`) and the choice of the frame a mouse event goes to (`web::frame_at`) both use it. Without it a
    click by x,y on a scrolled page is judged by what stands that far up the page (test page: `fixtures/web/scrolled.html`).
    A frame that gives no answer for a point is nothing found, never the `<iframe>` element judged in its place (with a
    website rule in use `web::point_gate` refuses it, and needs that element for it). A drag whose start is no longer what
    was aimed at, once its end was brought into view, is refused.
  - Line breaks: check every line-break character (`\n`, `\r`, U+2028, U+2029), not only `\n`.
  - Apply the same messaging-app and secure-field checks to `type_text`, `paste` and `set_value`.
  - In a browser (`policy::is_browser`, bundle id prefixes, so beta/dev/nightly builds count), what an agent sends to one
    target over several calls (text, single-key presses) is joined, last 256 characters (`tools::remember`), and the
    sensitive-text and "thisisunsafe" rules judge it whole; a refusal by the policy clears it, and so does the user's yes on the
    Mac to the question about that text. Any other yes, one from the chat above all, clears nothing, and a call that was declined
    leaves the record as it was before.

## Conventions
- Plain product names (no theatre words): Preview, Pause, Stop all, Blocked apps, Activity, Approvals.
- **What people outside read** (release pages, the changelog, the README, the website, titles and texts of pull requests and
  issues, commit messages on `main`) is written for a stranger who wants to use AnyCU, trust it or change it. It says what
  AnyCU does, what changed, what to do and how to check it. It never tells how the work went: no account of what failed on
  the way, no reason that is about the project and not the product (a machine that was busy, a build that was repeated), no
  dates of when something was seen, nobody's own computer. A limit of the product is a fact, said once where people look
  for it (`SECURITY.md`, `docs/`); it is not an apology. A fact people need in order to trust a file is given without its
  story ("from 0.2.0 on, a release carries GitHub's attestation"). Short titles: what changes, in under 70 characters.
  The page of a release: `docs/releasing.md`.
- Settings (`SettingsView.swift`): sidebar panes General, Agents, Apps, Approvals, Browsers, Preview, Privacy, Advanced,
  each a grouped `Form` of native controls with subtitles; a sidebar search over `SettingItem.all` (a new row gets an entry
  there and `.settingRow(id)`). Lists save on Return or +, never per keystroke. Activity is its own window, About the
  standard panel. No UI on purpose (defaults or tests): `preview.style`/`corner`/`fps`, `screenshot_max_edge`/`quality`,
  `max_tree_nodes`, `browsers.pages_in_tabs`, `browsers.keep_windows_drawing`, `hooked_idle_end_seconds`,
  `dock_cursor_keeps_color`, `appshot_shortcut` (empty: Appshots are off). Every key is in `docs/settings.md` (a unit test
  checks it): change it with the code. "Pictures for agents" maps to
  `screenshots_for_agents` + `efficient_mode`. Reset All keeps the agents' rules; their connections live in the
  agents' own files. Export, Import, Uninstall and disabled rows: `docs/behaviour.md`, Settings.
- One AnyCU brand colour, always used through theme tokens (`Theme.swift`).
- Tool surface mirrors ChatGPT's (11 names) plus `open_window`, `select`, `find`, `wait_for`, `batch`: `list_apps`, `get_app_state`, `click`, `set_value`, `type_text`,
  `press_key`, `scroll`, `drag`, `paste`, `select_text`, `perform_secondary_action`.
- Commit verified steps as you go. Never force-push; never commit secrets.
