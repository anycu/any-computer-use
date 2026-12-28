//! AnyCU's two macOS permissions: what is granted now, and the steps the app shows for each.
//!
//! macOS 27.3 split Accessibility: AnyCU belongs in "System & App Protection Override", for all
//! apps or for chosen ones. There a process that is already running can keep the answer it got
//! before the user changed something (AltTab measured it), so after every change a short-lived copy
//! of this program (`--check-access`) is asked instead. tccd posts a notification at each change.

use anycu_engine::{Access, Engine};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A failed capture probe is tried again after this long.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Now {
    pub control: Access,
    pub recording: bool,
}

/// What a new copy of this program answers, packed in its exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fresh {
    control: Access,
    preflight: bool,
    /// Whether the app it was asked about may be controlled.
    app: bool,
}

impl Fresh {
    /// Marks the exit code as an answer, not a crash or a usage error.
    const MARK: i32 = 64;

    fn code(self) -> i32 {
        let control = match self.control {
            Access::None => 0,
            Access::Chosen => 1,
            Access::All => 2,
        };
        Self::MARK | control | i32::from(self.preflight) << 2 | i32::from(self.app) << 3
    }

    fn from_code(c: i32) -> Option<Self> {
        let control = match c & 3 {
            0 => Access::None,
            1 => Access::Chosen,
            2 => Access::All,
            _ => return None,
        };
        (c & !15 == Self::MARK).then_some(Self {
            control,
            preflight: c & 4 != 0,
            app: c & 8 != 0,
        })
    }

    fn here(app: Option<&str>) -> Self {
        Self {
            control: Engine::access(),
            preflight: Engine::screen_recording_granted(),
            app: app.is_some_and(Engine::may_control),
        }
    }

    /// Asks a new copy of this program (it reads and exits). `None`: no answer.
    fn ask(app: Option<&str>) -> Option<Self> {
        let mut child = std::process::Command::new(std::env::current_exe().ok()?)
            .arg("--check-access")
            .args(app)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.code().and_then(Self::from_code),
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    }
}

/// `AnyCU --check-access [bundle id]`: the answers of a new process, as its exit code.
pub fn check_access_main(app: Option<&str>) -> i32 {
    Fresh::here(app).code()
}

struct Seen {
    now: Now,
    /// What this process itself was told, to notice a change without the notification.
    raw: (Access, bool),
    /// Screen Recording as macOS reported it last (a new process's answer after a change).
    preflight: bool,
    /// The last capture probe: its answer and when it was made.
    probe: Option<(bool, Instant)>,
    token: i32,
}

/// What was last seen, for callers that must not wait (the app's main thread).
static LAST: Mutex<Option<Now>> = Mutex::new(None);
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

/// Whether tccd changed any permission of any app since the last call.
fn tcc_changed(token: i32) -> bool {
    let mut posted = 0;
    token >= 0 && unsafe { anycu_sys::notify_check(token, &mut posted) } == 0 && posted != 0
}

/// The permissions now. Takes up to a few seconds after a change: never on the main thread.
/// `force` asks a new process even when nothing seems to have changed.
pub(crate) fn refresh(force: bool) -> Now {
    let mut guard = SEEN.lock().unwrap();
    let raw = (Engine::access(), Engine::screen_recording_granted());
    let seen = guard.get_or_insert_with(|| {
        let mut token = -1;
        let name = c"com.apple.tcc.access.changed";
        if unsafe { anycu_sys::notify_register_check(name.as_ptr(), &mut token) } != 0 {
            token = -1;
        }
        // The first check always says "posted".
        tcc_changed(token);
        Seen {
            now: Now {
                control: raw.0,
                recording: raw.1,
            },
            raw,
            preflight: raw.1,
            probe: None,
            token,
        }
    });
    let changed = tcc_changed(seen.token) || raw != seen.raw;
    if changed || force {
        // Before 27.3 a running process gets the right answer itself.
        let fresh = Engine::has_per_app_access()
            .then(|| Fresh::ask(None))
            .flatten();
        seen.now.control = fresh.map_or(raw.0, |f| f.control);
        seen.preflight = fresh.map_or(raw.1, |f| f.preflight);
        seen.raw = raw;
    }
    let last = seen.probe;
    let recording = capture_works(seen.preflight, Engine::sees_titles, || match last {
        Some((true, _)) if !changed => Some(true),
        Some((false, at)) if !changed && at.elapsed() < RETRY => Some(false),
        _ => {
            let r = Engine::capture_probe();
            seen.probe = r.map(|ok| (ok, Instant::now()));
            r
        }
    });
    if !recording && seen.probe.is_some_and(|p| p.0) {
        seen.probe = None;
    }
    seen.now.recording = recording;
    *LAST.lock().unwrap() = Some(seen.now);
    seen.now
}

/// Screen Recording counts when capture works. The probe can bring up macOS's prompt, so it runs
/// only when macOS says yes or other apps' window titles show (macOS 27 applies a grant at once
/// while the running process is still told no). A probe with no answer leaves what macOS says.
fn capture_works(
    preflight: bool,
    titles: impl FnOnce() -> bool,
    probe: impl FnOnce() -> Option<bool>,
) -> bool {
    (preflight || titles()) && probe().unwrap_or(preflight)
}

/// The permissions as last seen, without waiting; a check runs in the background and its answer
/// is there on the next call.
pub(crate) fn last(force: bool) -> Now {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if !RUNNING.swap(true, Ordering::SeqCst)
        && std::thread::Builder::new()
            .name("anycu-permissions".into())
            .spawn(move || {
                refresh(force);
                RUNNING.store(false, Ordering::SeqCst);
            })
            .is_err()
    {
        RUNNING.store(false, Ordering::SeqCst);
    }
    LAST.lock().unwrap().unwrap_or_else(|| Now {
        control: Engine::access(),
        recording: Engine::screen_recording_granted(),
    })
}

/// Which apps AnyCU may control, for a tool call. "None" is asked again in a new process, so a
/// grant made a moment ago counts.
pub(crate) fn control() -> Access {
    match last(false).control {
        Access::None => refresh(true).control,
        a => a,
    }
}

pub(crate) fn label(a: Access) -> &'static str {
    match a {
        Access::None => "none",
        Access::Chosen => "chosen",
        Access::All => "all",
    }
}

/// The name of the pane where AnyCU gets control of apps.
pub(crate) fn control_pane(per_app: bool) -> &'static str {
    if per_app {
        "System & App Protection Override"
    } else {
        "Accessibility"
    }
}

/// The probe build only: appends every change of the permissions to `log`, with the time, as this
/// process and a new one see them.
pub(crate) fn watch(log: std::path::PathBuf) {
    let _ = std::thread::Builder::new()
        .name("anycu-permission-log".into())
        .spawn(move || {
            const FINDER: &str = "com.apple.finder";
            let yes = |b: bool| if b { "yes" } else { "no" };
            let mut before = String::new();
            loop {
                let here = Fresh::here(Some(FINDER));
                let new = Fresh::ask(Some(FINDER));
                let side = |f: Fresh| {
                    format!(
                        "control={} finder={} recording_preflight={}",
                        label(f.control),
                        yes(f.app),
                        yes(f.preflight)
                    )
                };
                let app = last(false);
                let line = format!(
                    "new process: {} | this process: {} titles={} | app shows: control={} recording_works={}",
                    new.map_or("no answer".into(), side),
                    side(here),
                    yes(Engine::sees_titles()),
                    label(app.control),
                    yes(app.recording)
                );
                if line != before {
                    use std::io::Write;
                    let at = std::process::Command::new("/bin/date")
                        .arg("+%Y-%m-%d %H:%M:%S")
                        .output()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_default();
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
                        let _ = writeln!(f, "{at}  {line}");
                    }
                    before = line;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
}

/// One step. `text` is the row's; `short` and then `draw` make the floating panel's line: `draw` is
/// the control to click, drawn: "+", "switch", or a button with that label ("" for none). The panel
/// draws AnyCU's icon before its name in `short`.
fn step(text: &str, short: &str, draw: &str) -> Value {
    json!({"text": text, "short": short, "draw": draw})
}

/// What the app shows for the two permissions on this macOS (`per_app`: 27.3 and later). `app` is
/// AnyCU's name as macOS shows it. The quoted labels are macOS's own, from the strings of the
/// Privacy & Security extension and Security.framework on 27.3.1.
pub(crate) fn guide(per_app: bool, app: &str) -> Value {
    let url =
        |anchor: &str| format!("x-apple.systempreferences:com.apple.preference.security?{anchor}");
    let asks_first = step(
        "If macOS asks first, click “Open System Settings”.",
        "If macOS asks, click",
        "Open System Settings",
    );
    let password = step(
        "Enter your password if macOS asks for it.",
        "Enter your password if asked",
        "",
    );
    let steps = if per_app {
        vec![
            step("Click + below the list.", "Below the list, click", "+"),
            step(
                &format!(
                    "Choose {app} under “Recently Requested”. If it isn't there, click “Choose App…” and pick it in Applications."
                ),
                &format!("Choose {app}"),
                "",
            ),
            step(
                "Click “Override System Protections”.",
                "Click",
                "Override System Protections",
            ),
            step(
                "Click “OK” beside each of the five warnings.",
                "Beside each of five warnings, click",
                "OK",
            ),
            step(
                "Click “Allow System & App Protection Override”.",
                "Click",
                "Allow System & App Protection Override",
            ),
            step(
                "Enter your password and click “Modify Settings”.",
                "Enter your password, click",
                "Modify Settings",
            ),
        ]
    } else {
        vec![
            asks_first.clone(),
            step(
                &format!("Turn on the switch beside {app}."),
                &format!("Turn on {app}"),
                "switch",
            ),
            password.clone(),
        ]
    };
    let mut control = json!({
        "name": "Control your apps",
        "title": control_pane(per_app),
        "detail": "Lets AnyCU read and operate apps for agents.",
        "url": url("Privacy_Accessibility"),
        "steps": steps,
    });
    if per_app {
        control["warning"] = "macOS will warn you five times, as it does for any app that works in other apps. AnyCU is open source, with no account and no analytics.".into();
        control["careful"] = "Prefer to pick the apps yourself? Click Choose Apps instead. Agents can then use only those apps, and you can change the list in System Settings at any time.".into();
        // With chosen apps only: what the user can change there.
        control["widen"] = json!([
            step(
                &format!("Click {app} in the list."),
                &format!("Click {app} in the list"),
                "",
            ),
            step(
                "To add an app, click + and choose it.",
                "To add an app, click",
                "+",
            ),
            step(
                "To allow every app, turn on “Control Your Entire Mac and All Apps”.",
                "Or allow all apps",
                "switch",
            ),
        ]);
    }
    json!({
        "control": control,
        "recording": {
            "name": "Record your screen",
            "title": "Screen & System Audio Recording",
            "detail": "Lets AnyCU show the live preview and send agents a picture of the window they use. The purple sharing icon shows in the menu bar while it's on.",
            "url": url("Privacy_ScreenCapture"),
            "steps": [
                asks_first,
                step(
                    &format!("In the upper list, turn on {app}. If it isn't there, click + below that list and choose it."),
                    &format!("In the upper list, turn on {app}"),
                    "switch",
                ),
                password,
                step(
                    &format!("If macOS offers “Quit & Reopen”, click “Later”: {app} notices by itself."),
                    "If asked to quit, click",
                    "Later",
                ),
            ],
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_survive_the_exit_code_and_other_codes_are_no_answer() {
        for control in [Access::None, Access::Chosen, Access::All] {
            for (preflight, app) in [(false, false), (true, false), (false, true), (true, true)] {
                let f = Fresh {
                    control,
                    preflight,
                    app,
                };
                assert_eq!(Fresh::from_code(f.code()), Some(f));
            }
        }
        // Success, a usage error, a test binary's or a panic's 101, a kill.
        for c in [0, 1, 2, 101, 134, 67] {
            assert_eq!(Fresh::from_code(c), None, "{c}");
        }
    }

    #[test]
    fn recording_counts_only_when_capture_works() {
        let never = || -> Option<bool> { panic!("the probe could show macOS's prompt") };
        assert!(!capture_works(false, || false, never));
        assert!(capture_works(true, || false, || Some(true)));
        // Granted while running: macOS still says no here, but capture works.
        assert!(capture_works(false, || true, || Some(true)));
        // A grant that no longer works is none.
        assert!(!capture_works(true, || true, || Some(false)));
        // No answer in time: what macOS says.
        assert!(capture_works(true, || false, || None));
        assert!(!capture_works(false, || true, || None));
    }

    #[test]
    fn the_guide_names_the_pane_and_controls_of_this_macos() {
        let text = |v: &Value| {
            v.as_array()
                .unwrap()
                .iter()
                .map(|s| s["text"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let new = guide(true, "AnyCU Probe");
        assert_eq!(new["control"]["title"], "System & App Protection Override");
        let steps = text(&new["control"]["steps"]);
        assert!(steps.starts_with("Click +") && steps.contains("Choose AnyCU Probe under"));
        assert!(steps.contains("“Override System Protections”"));
        assert!(new["control"]["warning"].is_string() && new["control"]["careful"].is_string());

        let old = guide(false, "AnyCU");
        assert_eq!(old["control"]["title"], "Accessibility");
        assert!(text(&old["control"]["steps"]).contains("switch beside AnyCU"));
        assert!(old["control"]["warning"].is_null() && old["control"]["widen"].is_null());

        // The same links open the right pane on both.
        for g in [new, old] {
            assert_eq!(g["control"]["name"], "Control your apps");
            assert_eq!(g["recording"]["name"], "Record your screen");
            for (row, anchor) in [
                ("control", "Privacy_Accessibility"),
                ("recording", "Privacy_ScreenCapture"),
            ] {
                assert_eq!(
                    g[row]["url"],
                    format!("x-apple.systempreferences:com.apple.preference.security?{anchor}")
                );
            }
            assert!(text(&g["recording"]["steps"]).contains("“Later”"));
        }
    }
}
