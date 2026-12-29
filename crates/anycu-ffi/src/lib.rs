//! C interface for the SwiftUI shell. Everything crosses as UTF-8 JSON.
//!
//! - `us_start(dir, socket, callback, ctx)`: starts the runtime and the agent socket.
//!   `callback(json, ctx)` receives every event on a background thread.
//! - `us_command(json) -> json`: UI commands (see `Runtime::command`). Free the
//!   result with `us_free`.
//! - `us_note_start()`: notes that a program of AnyCU has started; first in every mode.
//! - `us_check_access(bundle_id)`: what macOS allows, asked by a new process.
//! - `us_is_dev()`: whether this is a dev build (dev hooks, dev CLI, test environment).
//! - `us_update(version, folder)`, `us_update_failure()`, `us_update_base()`: the app's updates (`update.rs`).
//! - `us_headless_main()`: runs without UI (tests); never returns.
//! - `us_cli_main(argc, argv)`: the dev/test CLI under the app's identity.

#![allow(clippy::missing_safety_doc)]

mod update;

#[cfg(feature = "dev")]
use anycu_runtime::Answer;
use anycu_runtime::{Event, Runtime};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
/// How long the tests' user takes to answer an approval, in milliseconds.
#[cfg(feature = "dev")]
static ANSWER_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(50);

pub type EventCallback = extern "C" fn(json: *const c_char, ctx: *mut c_void);

struct Ctx(*mut c_void);
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

fn cstr(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .ok()
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
}

fn start(dir: Option<String>, socket: Option<String>) -> Result<&'static Runtime, String> {
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    let dir = dir
        .map(PathBuf::from)
        .unwrap_or_else(anycu_protocol::support_dir);
    let socket = socket
        .map(PathBuf::from)
        .unwrap_or_else(anycu_protocol::socket_path);
    let rt = Runtime::new(&dir);
    rt.serve(&socket)
        .map_err(|e| format!("socket {}: {e}", socket.display()))?;
    let _ = RUNTIME.set(rt);
    Ok(RUNTIME.get().expect("set"))
}

#[unsafe(no_mangle)]
pub extern "C" fn us_start(
    dir: *const c_char,
    socket: *const c_char,
    cb: Option<EventCallback>,
    ctx: *mut c_void,
) -> bool {
    let dir = cstr(dir);
    let socket = cstr(socket);
    let ctx = Arc::new(Ctx(ctx));
    catch_unwind(AssertUnwindSafe(|| match start(dir, socket) {
        Ok(rt) => {
            if let Some(cb) = cb {
                // The app's UI: it draws the agents' cursors.
                rt.set_ui();
                let ctx = ctx.clone();
                rt.set_listener(Some(Arc::new(move |e: &Event| {
                    if let Ok(s) = serde_json::to_string(e)
                        && let Ok(c) = CString::new(s)
                    {
                        cb(c.as_ptr(), ctx.0);
                    }
                })));
            }
            true
        }
        Err(e) => {
            eprintln!("anycu: {e}");
            false
        }
    }))
    .unwrap_or(false)
}

/// See `anycu_protocol::note_start`.
#[unsafe(no_mangle)]
pub extern "C" fn us_note_start() {
    anycu_protocol::note_start();
}

/// `--check-access [bundle id]`: what macOS allows, asked by a new process for the running app
/// (see `anycu_runtime::permissions`). Returns the exit code.
#[unsafe(no_mangle)]
pub extern "C" fn us_check_access(bundle_id: *const c_char) -> c_int {
    anycu_runtime::permissions::check_access_main(cstr(bundle_id).as_deref())
}

/// Whether this is a dev build (cargo feature `dev`, on for `scripts/build-app.sh`, off for
/// `--release`, `--install` and `--probe`). The app honours its test hooks (`ANYCU_DEV_HOOKS`) only when this is
/// true, so an installed copy never takes commands from other processes or skips its login
/// item and shortcuts because of an environment variable.
#[unsafe(no_mangle)]
pub extern "C" fn us_is_dev() -> bool {
    cfg!(feature = "dev")
}

/// The app with dev hooks (UI tests): in dev builds, the test's state folder, socket,
/// scope and exit-with-pid apply, as in headless mode; release builds ignore them.
#[unsafe(no_mangle)]
pub extern "C" fn us_start_dev(cb: Option<EventCallback>, ctx: *mut c_void) -> bool {
    #[cfg(feature = "dev")]
    {
        let dir = std::env::var("ANYCU_DIR")
            .ok()
            .and_then(|d| CString::new(d).ok());
        let sock = std::env::var("ANYCU_SOCKET")
            .ok()
            .and_then(|d| CString::new(d).ok());
        let ok = us_start(
            dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            sock.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            cb,
            ctx,
        );
        if ok && let Some(rt) = RUNTIME.get() {
            apply_test_env(rt, false);
        }
        ok
    }
    #[cfg(not(feature = "dev"))]
    {
        us_start(std::ptr::null(), std::ptr::null(), cb, ctx)
    }
}

/// Dev builds: exit with the test that started us, and limit agents to its scope.
#[cfg(feature = "dev")]
fn apply_test_env(rt: &Runtime, headless: bool) {
    // A test harness passes its own pid, and the runtime exits once that process is
    // gone (a killed test must not leave it running).
    if let Some(parent) = std::env::var("ANYCU_EXIT_WITH_PID")
        .ok()
        .and_then(|p| p.trim().parse::<i32>().ok())
    {
        let _ = std::thread::Builder::new()
            .name("anycu-exit-with".into())
            .spawn(move || {
                while anycu_sys::process_alive(parent) {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                eprintln!("anycu: process {parent} is gone; exiting");
                std::process::exit(0);
            });
    }
    // Limit agents to some processes and folders (tests and dogfood runs must never
    // reach the user's apps or files).
    let pids: Vec<i32> = std::env::var("ANYCU_SCOPE_PIDS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    let roots: Vec<String> = std::env::var("ANYCU_SCOPE_ROOTS")
        .unwrap_or_default()
        .split(':')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_string)
        .collect();
    if !pids.is_empty() || !roots.is_empty() {
        eprintln!("anycu: test scope pids {pids:?} roots {roots:?}");
        rt.set_scope(Some(anycu_runtime::Scope { pids, roots }));
    }
    // A test's agents are always new: no card for them, whatever the approvals are answered.
    // Only in a state folder of the test's own: this is saved, and must never reach the user's settings.
    let set = |k| std::env::var(k).is_ok_and(|v| !v.is_empty());
    if set("ANYCU_AUTO_APPROVE") && set("ANYCU_DIR") {
        let mut s = rt.settings();
        s.agents.new_agents = anycu_runtime::NewAgents::Allow;
        let _ = rt.set_settings(s);
    }
    // Appshots are off by default: a shortcut turns them on (the app registers none in a test).
    if std::env::var("ANYCU_APPSHOTS").as_deref() == Ok("1") {
        let mut s = rt.settings();
        s.general.appshot_shortcut = "ctrl+option+cmd+a".into();
        let _ = rt.set_settings(s);
    }
    // So is the question before a new website.
    if std::env::var("ANYCU_ASK_NEW_SITES").as_deref() == Ok("1") {
        let mut s = rt.settings();
        s.browsers.ask_new_sites = true;
        let _ = rt.set_settings(s);
    }
    // The preview's buttons for tests with no app: a core command JSON written to
    // <state folder>/dev-command.json is run, and its answer put in dev-command.out. Never in the
    // app itself: looking ten times a second would be part of what a test measures there.
    if headless && let Some(dir) = std::env::var_os("ANYCU_DIR") {
        let (rt, input) = (
            rt.clone(),
            std::path::PathBuf::from(dir).join("dev-command.json"),
        );
        let _ = std::thread::Builder::new()
            .name("anycu-dev-command".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    if let Ok(c) = std::fs::read_to_string(&input) {
                        let _ = std::fs::remove_file(&input);
                        // Only what the tests need: never settings, approvals or agents.
                        let v = serde_json::from_str::<serde_json::Value>(&c).unwrap_or_default();
                        let out = match v["cmd"].as_str() {
                            Some("state" | "close_task_tabs") => rt.command(&c),
                            Some("close_tabs_at_end") => {
                                let mut s = rt.settings();
                                s.browsers.close_tabs_at_end = true;
                                let _ = rt.set_settings(s);
                                r#"{"ok":true}"#.into()
                            }
                            Some("tabs_in_own_window") => {
                                let mut s = rt.settings();
                                s.browsers.tabs_in = anycu_runtime::TabsIn::OwnWindow;
                                let _ = rt.set_settings(s);
                                r#"{"ok":true}"#.into()
                            }
                            // A site only the tests' pages use (Chrome resolves *.localhost itself).
                            Some("block_site") => {
                                let mut s = rt.settings();
                                let site = v["site"].as_str().unwrap_or("blocked.localhost");
                                s.browsers.blocked_sites = vec![site.into()];
                                let _ = rt.set_settings(s);
                                r#"{"ok":true}"#.into()
                            }
                            // Every agent known so far may pass on answers from its chat; with
                            // "all", also to what every mode asks.
                            Some("answers_in_chat") => {
                                let mut s = rt.settings();
                                for r in s.agents.rules.values_mut() {
                                    r.answers_in_chat = true;
                                    r.answers_all_in_chat = v["all"] == true;
                                }
                                let _ = rt.set_settings(s);
                                r#"{"ok":true}"#.into()
                            }
                            // A user who thinks for a while, so that a page can change meanwhile.
                            Some("slow_answers") => {
                                ANSWER_MS.store(4000, std::sync::atomic::Ordering::Relaxed);
                                r#"{"ok":true}"#.into()
                            }
                            Some("quick_answers") => {
                                ANSWER_MS.store(50, std::sync::atomic::Ordering::Relaxed);
                                r#"{"ok":true}"#.into()
                            }
                            _ => continue,
                        };
                        let _ = std::fs::write(input.with_extension("out"), out);
                    }
                }
            });
    }
    // The coexistence test's forced collision: a file touched each time keyboard
    // focus is borrowed in the user's front app, and how long focus is then held
    // before the agent's input (so a simulated user can type into that gap).
    let mark = std::env::var_os("ANYCU_DEV_BORROW_MARK")
        .filter(|m| !m.is_empty())
        .map(std::path::PathBuf::from);
    let hold = std::env::var("ANYCU_DEV_BORROW_HOLD")
        .ok()
        .and_then(|ms| ms.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(|ms| std::time::Duration::from_millis(ms.min(5_000)));
    if mark.is_some() || hold.is_some() {
        eprintln!("anycu: dev borrow hooks mark {mark:?} hold {hold:?}");
        rt.engine().set_dev_borrow_hooks(mark, hold);
    }
    // Fault injection for the release tests (a lost reply, a restart mid-call, a window
    // that shows up late): one fault at a time, asked for through a file in the test's
    // state folder (`Runtime::set_dev_faults`).
    if std::env::var_os("ANYCU_DEV_FAULTS").is_some_and(|v| !v.is_empty()) {
        eprintln!("anycu: dev faults on");
        rt.set_dev_faults(true);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn us_command(json: *const c_char) -> *mut c_char {
    let input = cstr(json).unwrap_or_default();
    let out = catch_unwind(AssertUnwindSafe(|| match RUNTIME.get() {
        Some(rt) => rt.command(&input),
        None => r#"{"ok":false,"error":"not started"}"#.to_string(),
    }))
    .unwrap_or_else(|_| r#"{"ok":false,"error":"internal error"}"#.to_string());
    CString::new(out)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn us_free(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}

fn text(s: Option<String>) -> *mut c_char {
    s.and_then(|s| CString::new(s).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Installs that version over the AnyCU.app in that folder. Blocks; returns only when it failed: the reason (free it
/// with `us_free`).
#[unsafe(no_mangle)]
pub extern "C" fn us_update(version: *const c_char, folder: *const c_char) -> *mut c_char {
    let (version, folder) = (cstr(version), cstr(folder));
    text(Some(update::install(
        &version.unwrap_or_default(),
        &folder.unwrap_or_default(),
    )))
}

/// Why the last update failed after the app had quit, once; null when it didn't.
#[unsafe(no_mangle)]
pub extern "C" fn us_update_failure() -> *mut c_char {
    text(update::failure())
}

/// Dev builds: where a test keeps its release. Null: GitHub, always so in a release build.
#[unsafe(no_mangle)]
pub extern "C" fn us_update_base() -> *mut c_char {
    text(update::dev_base())
}

/// Runs with no UI. With `ANYCU_AUTO_APPROVE=allow_once|deny` set, every
/// approval is answered automatically (for automated tests only).
#[unsafe(no_mangle)]
pub extern "C" fn us_headless_main() -> c_int {
    let rt = match start(
        std::env::var("ANYCU_DIR").ok(),
        std::env::var("ANYCU_SOCKET").ok(),
    ) {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("anycu: {e}");
            return 1;
        }
    };
    #[cfg(not(feature = "dev"))]
    let _ = &rt;
    #[cfg(not(feature = "dev"))]
    if std::env::var_os("ANYCU_AUTO_APPROVE").is_some_and(|v| !v.is_empty()) {
        eprintln!(
            "anycu: ANYCU_AUTO_APPROVE is ignored outside dev builds; approvals fail closed."
        );
    }
    #[cfg(feature = "dev")]
    // `scripts/anycu.sh` passes it empty when it isn't set: then nothing is answered.
    if let Ok(mode) = std::env::var("ANYCU_AUTO_APPROVE")
        && !mode.is_empty()
    {
        let answer = match mode.as_str() {
            "allow_always" => Answer::AllowAlways,
            "deny" => Answer::Deny,
            _ => Answer::AllowOnce,
        };
        let r2 = rt.clone();
        rt.set_listener(Some(Arc::new(move |e: &Event| match e {
            Event::Approval { approval } => {
                eprintln!(
                    "[approval] {} | {} → {:?}",
                    approval.title,
                    approval.detail.replace('\n', " "),
                    answer
                );
                let r3 = r2.clone();
                let id = approval.id;
                std::thread::spawn(move || {
                    let ms = ANSWER_MS.load(std::sync::atomic::Ordering::Relaxed);
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    r3.answer(id, answer);
                });
            }
            Event::Action { entry } => eprintln!(
                "[{}] {} · {} · {}",
                entry.agent, entry.app, entry.summary, entry.decision
            ),
            _ => {}
        })));
    }
    #[cfg(feature = "dev")]
    apply_test_env(rt, true);
    eprintln!(
        "anycu: headless, socket {}",
        anycu_protocol::socket_path().display()
    );
    // Run the main run loop (not just park): system notifications such as
    // which app is in front are delivered through it.
    loop {
        let r = unsafe { anycu_sys::CFRunLoopRunInMode(anycu_sys::kCFRunLoopDefaultMode, 1.0, 0) };
        // 1 = finished (no sources yet): don't spin.
        if r == 1 {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn us_cli_main(argc: c_int, argv: *const *const c_char) -> c_int {
    let args: Vec<String> = (1..argc.max(0) as isize)
        .filter_map(|i| cstr(unsafe { *argv.offset(i) }))
        .filter(|a| a != "--cli")
        .collect();
    if std::env::var_os("ANYCU_DEBUG_ARGS").is_some() {
        eprintln!("cli args: {args:?}");
    }
    #[cfg(feature = "dev")]
    {
        catch_unwind(AssertUnwindSafe(|| anycu_spike::run_cli(&args))).unwrap_or(101)
    }
    #[cfg(not(feature = "dev"))]
    {
        let _ = args;
        eprintln!("The dev CLI is only in dev builds (scripts/build-app.sh with no option).");
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_flag_follows_the_build_feature() {
        assert_eq!(us_is_dev(), cfg!(feature = "dev"));
        #[cfg(not(feature = "dev"))]
        assert!(!us_is_dev(), "a release build must never report dev");
    }
}
