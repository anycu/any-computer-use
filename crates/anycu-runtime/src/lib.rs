//! AnyCU's runtime: one per app. Owns the engine, settings, agent runs,
//! approvals, window leases and the activity log, and serves agents over a
//! user-only Unix socket (one connection = one run).
//!
//! The UI talks to it through `Runtime::command` (JSON in, JSON out) and
//! receives `Event`s through a listener.

pub mod agents;
mod browser;
mod colors;
mod integrity;
pub mod journal;
mod newcomers;
mod ops;
pub mod permissions;
mod server;
mod tasks;
mod tools;
mod uninstall;

/// The private functions the targets in `fuzz/` call.
#[cfg(fuzzing)]
pub mod fuzzing {
    use crate::agents;
    use serde_json::Value;

    pub fn read_jsonc(text: &str) -> Option<Value> {
        serde_json::from_str(&agents::strip_jsonc(text)).ok()
    }

    /// AnyCU's entry added to an agent's JSON file, as `agents::connect` does.
    pub fn json_connected(text: &str, key: &str, entry: &Value) -> Option<String> {
        agents::json_edited(text, |root| {
            agents::servers_mut(root, key)?.insert("anycu".into(), entry.clone());
            Ok(())
        })
        .or_else(|_| agents::jsonc_with(text, key, entry))
        .ok()
    }

    /// And taken out again, as `agents::disconnect` does.
    pub fn json_disconnected(text: &str, key: &str) -> Option<String> {
        agents::json_edited(text, |root| {
            agents::servers_mut(root, key)?.remove("anycu");
            Ok(())
        })
        .ok()
    }

    pub fn codex_notify(text: &str, on: bool, mcp_path: &str) -> Option<String> {
        agents::codex_notify_edit(text, on, mcp_path)
    }

    /// What is written into Codex's file after `codex mcp add`, one edit after the other.
    pub fn codex_entry_completed(text: &str) -> String {
        let mut text = text.to_string();
        for edit in [
            |t: &str| agents::codex_with_t3_env(t).ok().flatten(),
            |t: &str| agents::codex_with_limit(t, 780),
            agents::codex_with_tools,
        ] {
            text = edit(&text).unwrap_or(text);
        }
        text
    }

    pub fn site(url: &str) -> Option<String> {
        crate::tools::web::site(url)
    }

    /// Whether an agent may use `url` while `blocked` is all the user blocked.
    pub fn may_use(url: &str, blocked: &str) -> bool {
        use crate::tools::web::{browser_page, site_blocked};
        let mut s = crate::Settings::default();
        s.browsers.blocked_sites = vec![blocked.into()];
        browser_page(url) || site(url).is_some_and(|h| site_blocked(&s, &h).is_none())
    }

    pub fn number(args: &Value, key: &str) -> Option<u32> {
        crate::tools::Args(args).u32(key)
    }
}

pub use anycu_policy::{AskKind, NewAgents, Settings, TabsIn, Tier};
pub use journal::Entry;
pub use tasks::{EndReason, OpenedWindow, TaskInfo, TaskState};

use anycu_engine::{Access, CaptureOptions, Engine, Rect};
use anycu_protocol::Reply;
use journal::Journal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Working (or idle between calls).
    Active,
    /// Paused by the user; tool calls wait.
    Paused,
    /// Waiting for a busy window or an approval.
    Waiting,
    /// Stopped by the user; tool calls are refused until resumed.
    Stopped,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Running,
    /// Every agent is paused.
    Paused,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunInfo {
    pub id: String,
    pub agent: String,
    pub client: String,
    pub started: f64,
    pub state: RunState,
    pub app: Option<String>,
    pub bundle_id: Option<String>,
    pub window_title: Option<String>,
    pub pid: Option<i32>,
    pub window_id: Option<u32>,
    pub last: String,
    pub actions: u32,
    pub last_shot: Option<String>,
    /// The program behind the connection, found by the socket (not reported by
    /// the agent), e.g. `~/.local/bin/claude`. Shown with approvals so a program
    /// using another agent's name can be spotted.
    #[serde(default)]
    pub program: String,
    /// The agent's colour, "#RRGGBB" (`colors.rs`).
    pub color: &'static str,
    /// Its app can show a question in its chat, as its bridge says.
    pub elicits: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    AllowOnce,
    AllowAlways,
    Deny,
    /// A hand-off: the user did the step (on any other card it approves nothing).
    Done,
}

/// How a card's wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    Answer(Answer),
    /// The agent's app passed on an answer from its chat.
    InChat(Answer),
    /// No answer within `approvals.timeout_seconds`.
    TimedOut,
    /// The agent gave up on the call.
    GaveUp,
    /// A hand-off that ended by itself (the sign-in form is gone).
    Over,
}

/// What "Show page" on a hand-off card brings to the front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shows {
    /// A window: process and window id.
    Window(i32, u32),
    /// The browser tab of a run.
    Tab(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct ApprovalInfo {
    pub id: u64,
    pub run: String,
    pub agent: String,
    pub app: String,
    pub bundle_id: String,
    #[serde(flatten)]
    pub kind: AskKind,
    pub title: String,
    pub detail: String,
    /// Screenshot file in the activity folder, if any.
    pub shot: Option<String>,
    pub created: f64,
    pub expires: f64,
    /// The window the action will go to (the agent's workspace in that app): the same
    /// one the preview shows and the engine acts in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<i32>,
    /// A hand-off whose window the user was shown: they are doing the step now.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shown: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Runs {
        runs: Vec<RunInfo>,
    },
    /// Agent tasks (what the preview shows; see `tasks`).
    Tasks {
        tasks: Vec<TaskInfo>,
    },
    Stage {
        stage: Stage,
    },
    Action {
        entry: Entry,
    },
    Approval {
        approval: ApprovalInfo,
    },
    ApprovalClosed {
        id: u64,
        answer: Answer,
    },
    /// Where an agent is working (for the preview and cursor).
    Target {
        run: String,
        agent: String,
        pid: i32,
        window_id: u32,
        frame: Rect,
        point: Option<[f64; 2]>,
        action: String,
        /// Sent right before the input (the cursor starts moving), not after it.
        before: bool,
        /// How long the runtime waits for the cursor to arrive before the input (`travel_ms`).
        travel_ms: u32,
        /// How the cursor shows the input (`tools::gesture`): "double", "right", "hold:<ms>", a
        /// scroll's direction, or empty for a plain click and everything else.
        gesture: String,
    },
    Settings {
        settings: Box<Settings>,
    },
    /// A new picture of this run's browser tab is kept (command `tab_picture`): a tab that
    /// is not showing has no window to capture, so the preview shows these.
    TabPicture {
        run: String,
    },
}

pub type Listener = Arc<dyn Fn(&Event) + Send + Sync>;

struct Run {
    info: RunInfo,
    granted_once: HashSet<String>,
    /// The tree rows this agent last received, per window (for diffs).
    views: HashMap<u32, Vec<(String, String)>>,
    /// The task this connection is working on, while one is open.
    task: Option<String>,
    /// The agent process behind the connection (0: unknown).
    program_pid: i32,
    /// That program's signature (`AgentRule.identity`; empty: not known).
    identity: String,
    /// The user's answer about a program that can't be identified (`newcomers.rs`): for this
    /// connection only.
    allowed: Option<bool>,
    /// The agent signals the end of each turn.
    hook: bool,
    /// Where AnyCU's own bridge hears that a call waits for the user (None: it is another
    /// program, or a bridge from before that).
    bridge: Option<UnixStream>,
    /// The engine workspaces this connection uses (`Engine::scoped`): which window of
    /// each app it works in, its refs and its last reads. A connection takes over its
    /// agent process's workspaces when that process has no other connection open (a
    /// reconnect, or an agent that connects for every call), so its windows are found
    /// again; a second connection open at the same time gets workspaces of its own.
    ns: String,
    /// When this connection's last call returned (to measure the agent's own time
    /// between calls).
    last_reply: Option<Instant>,
    /// Facts about the call in flight for its machine-readable result (status, window,
    /// timings): never app content.
    meta: serde_json::Map<String, Value>,
    /// Where this connection's cursor was last sent: window and screen point.
    cursor: Option<(u32, [f64; 2])>,
}

struct Pending {
    info: ApprovalInfo,
    answer: Option<Answer>,
    /// The agent's chat was asked too, so an answer from there counts.
    chat: bool,
    /// `Policy::chat_answers_all` when it was asked: this may be a question that needs it.
    chat_all: bool,
    /// `answer` came from there.
    in_chat: bool,
    /// A hand-off: what its card shows, and the app that was in front when it was shown.
    shows: Option<Shows>,
    front: Option<i32>,
}

struct Lease {
    run: String,
    last: Instant,
}

/// A tool call that arrived with an identity and hasn't ended.
#[derive(Default)]
struct InFlight {
    /// Open connections waiting for its result.
    waiting: u32,
    cancelled: bool,
}

struct State {
    stage: Stage,
    /// Calls in flight by operation identity.
    calls: HashMap<String, InFlight>,
    runs: HashMap<String, Run>,
    tasks: HashMap<String, tasks::Task>,
    approvals: HashMap<u64, Pending>,
    /// New agents whose card is open (`newcomers.rs`).
    asking: HashSet<String>,
    leases: HashMap<(i32, u32), Lease>,
    /// Agent sessions (agent name, agent process) the user stopped, with the task they were
    /// on ("" if none). The hold is by process: every connection of a stopped process, open
    /// or new and whatever name it gives, is stopped, so an agent can't carry on after Stop
    /// until the user resumes it or the process exits.
    stopped: HashMap<(String, i32), String>,
    /// Windows opened in tasks that ended for being idle, by agent session: that session's
    /// next task takes them, so they are closed (if blank) when its turn really ends.
    carried: HashMap<(String, i32), Vec<tasks::OpenedWindow>>,
    /// The engine workspaces of each agent session (agent name, agent process), kept
    /// across its connections (see `Run::ns`).
    session_ns: HashMap<(String, i32), String>,
    /// The workspaces of each bridge process (its random token): a bridge that
    /// reconnects goes on in the same ones, also while its old connection still runs a call.
    bridge_ns: HashMap<String, String>,
    /// Per agent session: when its last call returned, and the longest it has gone
    /// between two calls of one piece of work (see `tasks::idle_for`).
    pace: HashMap<(String, i32), (f64, f64)>,
    /// Done tasks no longer listed, by id, while their agent process (or a connection of
    /// theirs) lives: a Stop that comes after one was removed still holds that process and
    /// cleans up what it left, and Stop all reaches processes with no task listed.
    forgotten: HashMap<String, tasks::Forgotten>,
}

impl State {
    /// Whether the agent gave up on the call this run is in.
    fn gave_up(&self, run: &str) -> bool {
        self.runs
            .get(run)
            .and_then(|r| r.meta.get("op")?.as_str())
            .and_then(|op| self.calls.get(op))
            .is_some_and(|c| c.cancelled)
    }
}

pub(crate) struct Inner {
    pub(crate) engine: Engine,
    dir: PathBuf,
    settings: RwLock<Settings>,
    state: Mutex<State>,
    cv: Condvar,
    pub(crate) journal: Journal,
    listener: RwLock<Option<Listener>>,
    seq: AtomicU64,
    /// HMAC key for settings.json (None: unsigned, tests only).
    sign_key_slot: Mutex<Option<Vec<u8>>>,
    /// The name settings.json is kept under before the next save replaces it (`load_verified`).
    keep_first: Mutex<Option<String>>,
    /// Bytes of settings.json as AnyCU last wrote them.
    written: Mutex<Vec<u8>>,
    /// Test scope (dev builds): agents only see these processes and folders.
    scope: RwLock<Option<Scope>>,
    /// The run whose copy is on the clipboard (only it may paste that copy).
    clip_owner: Mutex<Option<String>>,
    /// Operations by identity, so a call sent again after a lost reply never runs twice.
    pub(crate) ops: ops::Ops,
    /// The Chrome extension, when one is connected.
    pub(crate) browser: browser::Browser,
    /// The last Appshot the user took.
    pub(crate) appshot: Mutex<Option<Appshot>>,
    /// What each session (`ns`) recently sent, for `tools::remember`.
    // shortcut: never pruned per session (a few hundred bytes each); prune if sessions get many.
    pub(crate) recent: Mutex<HashMap<String, tools::Recent>>,
    /// Agents' tabs in that browser.
    pub(crate) web: tools::web::Web,
    /// Fault injection for tests (dev builds set it; see `take_fault`).
    dev_faults: std::sync::atomic::AtomicBool,
    /// The app's UI is attached (`us_start` with a listener), so a cursor is drawn: only
    /// then does input wait for it to arrive. Headless runs (tests, dogfood) never wait.
    ui: std::sync::atomic::AtomicBool,
}

/// The window that was in front when the user asked for an Appshot: its picture and text
/// as they were then. Kept in memory only, one at a time.
#[derive(Clone)]
pub(crate) struct Appshot {
    pub(crate) app: String,
    pub(crate) bundle: String,
    pub(crate) title: String,
    pub(crate) tree: String,
    pub(crate) jpeg: Option<Vec<u8>>,
    pub(crate) at: Instant,
}

/// What the socket knows about a call when it arrives.
#[derive(Debug, Clone, Default)]
pub struct CallInfo {
    /// The operation's identity, the same across a reconnect of the bridge.
    pub op: Option<String>,
    /// How long the request took from the bridge to the runtime.
    pub bridge_ms: Option<u64>,
}

/// Limits agents to some processes and (in Finder) some folders. Set only
/// by dev builds for tests and dogfood runs, so agents can't reach the
/// user's apps or files. It can only take access away.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    /// Processes agents may use (empty: any).
    pub pids: Vec<i32>,
    /// Folders Finder windows must show (empty: any).
    pub roots: Vec<String>,
}

/// The runtime. Clone freely; all clones share state.
#[derive(Clone)]
pub struct Runtime {
    pub(crate) inner: Arc<Inner>,
}

/// An idle lease stops blocking other agents after this long.
const LEASE_IDLE: Duration = Duration::from_secs(90);

/// How long the agent's cursor takes to travel `distance` points before an input goes out.
/// The app's `CursorMotion` (Overlay.swift) uses the same numbers.
pub(crate) fn travel_ms(distance: f64) -> u32 {
    if distance < 10.0 {
        0
    } else {
        (160.0 + 0.3 * distance).clamp(160.0, 400.0) as u32
    }
}

impl Runtime {
    /// Creates the runtime with state in `dir` (settings.json, activity/),
    /// with signed settings (Keychain key) and outside edits reverted.
    pub fn new(dir: &Path) -> Runtime {
        let _ = std::fs::create_dir_all(dir);
        let had_settings = dir.join("settings.json").exists();
        let key = match integrity::read_key(dir) {
            integrity::KeyState::Key(k) => Some(k),
            // First run (no settings yet): make a key. If settings exist but
            // the key is gone, fail closed below.
            integrity::KeyState::Missing if !had_settings => integrity::create_key(dir),
            _ => None,
        };
        let rt = Self::build(dir, true, key.clone());
        if key.is_none() {
            // Recover: new key, so the defaults now in effect are signed.
            let mut inner_key = rt.inner.sign_key_slot.lock().unwrap();
            *inner_key = integrity::create_key(dir);
            drop(inner_key);
            let _ = rt.set_settings(rt.settings());
        }
        rt
    }

    /// Unsigned settings, for tests only.
    pub fn new_unsigned(dir: &Path) -> Runtime {
        Self::build(dir, false, None)
    }

    fn build(dir: &Path, signed: bool, sign_key: Option<Vec<u8>>) -> Runtime {
        anycu_engine::keep_whole(anycu_policy::secret_at);
        let _ = std::fs::create_dir_all(dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let Loaded {
            settings,
            keep,
            why,
        } = load_verified(dir, signed, sign_key.as_deref());
        let journal = Journal::new(dir.join("activity"));
        journal.prune(settings.privacy.keep_days);
        let engine = Engine::new(capture_options(&settings));
        engine.set_max_nodes(settings.advanced.tree_nodes() as usize);
        engine.set_frame_rule(tools::web::frame_rule(&settings));
        // ANYCU_KEEP_DRAWING=0: tests compare a parked window with one left in place.
        engine.set_keep_drawing(
            settings.browsers.keep_windows_drawing
                && std::env::var("ANYCU_KEEP_DRAWING").as_deref() != Ok("0"),
        );
        engine.set_refuse_user_window(
            settings.agents.user_window == anycu_policy::UserWindow::Refuse,
        );
        let rt = Runtime {
            inner: Arc::new(Inner {
                engine,
                dir: dir.to_path_buf(),
                settings: RwLock::new(settings),
                state: Mutex::new(State {
                    stage: Stage::Running,
                    calls: HashMap::new(),
                    runs: HashMap::new(),
                    tasks: HashMap::new(),
                    approvals: HashMap::new(),
                    asking: HashSet::new(),
                    leases: HashMap::new(),
                    stopped: HashMap::new(),
                    carried: HashMap::new(),
                    session_ns: HashMap::new(),
                    bridge_ns: HashMap::new(),
                    pace: HashMap::new(),
                    forgotten: HashMap::new(),
                }),
                cv: Condvar::new(),
                journal,
                listener: RwLock::new(None),
                seq: AtomicU64::new(1),
                sign_key_slot: Mutex::new(sign_key),
                written: Mutex::new(Vec::new()),
                keep_first: Mutex::new(keep),
                scope: RwLock::new(None),
                clip_owner: Mutex::new(None),
                ops: ops::Ops::new(dir),
                browser: browser::Browser::default(),
                web: Default::default(),
                appshot: Mutex::new(None),
                recent: Mutex::default(),
                dev_faults: std::sync::atomic::AtomicBool::new(false),
                ui: std::sync::atomic::AtomicBool::new(false),
            }),
        };
        // Write (and sign) what is in effect now, then watch for outside edits.
        let saved = rt.set_settings(rt.settings());
        if let Some(why) = why {
            let why = match saved {
                Err(e) if rt.inner.keep_first.lock().unwrap().is_some() => {
                    format!(
                        "The old settings file could not be kept, so AnyCU saves no settings: {e}"
                    )
                }
                _ => why,
            };
            rt.log("", "AnyCU", "", "settings", &why, "info", None);
        }
        rt.watch_settings();
        rt.start_task_clock();
        rt
    }

    /// Puts settings.json back if anything other than AnyCU changes it.
    fn watch_settings(&self) {
        let weak = Arc::downgrade(&self.inner);
        let _ = std::thread::Builder::new()
            .name("anycu-settings-watch".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    let Some(inner) = weak.upgrade() else { return };
                    let rt = Runtime { inner };
                    let path = rt.inner.dir.join("settings.json");
                    let changed = {
                        let written = rt.inner.written.lock().unwrap();
                        std::fs::read(&path).unwrap_or_default() != *written
                    };
                    if changed && rt.set_settings(rt.settings()).is_ok() {
                        rt.log(
                            "",
                            "AnyCU",
                            "",
                            "settings",
                            "Settings were changed outside AnyCU and were put back.",
                            "info",
                            None,
                        );
                    }
                }
            });
    }

    /// Limits agents to some processes and folders (tests, dogfood runs).
    pub fn set_scope(&self, scope: Option<Scope>) {
        *self.inner.scope.write().unwrap() = scope;
    }

    /// The app's UI draws the agents' cursors (set by `us_start` only).
    pub fn set_ui(&self) {
        self.inner.ui.store(true, Ordering::Relaxed);
    }

    /// Records the run's cursor going to `point` in `window` and says how long input should
    /// wait for it to get there: 0 without a drawn cursor, in another window or the first time.
    pub(crate) fn cursor_travel(&self, run: &str, window: u32, point: [f64; 2]) -> u32 {
        let last = self
            .inner
            .state
            .lock()
            .unwrap()
            .runs
            .get_mut(run)
            .and_then(|r| r.cursor.replace((window, point)));
        let drawn =
            self.inner.ui.load(Ordering::Relaxed) && self.settings().preview.cursor_on_windows;
        match last {
            Some((w, p)) if drawn && w == window => {
                travel_ms((p[0] - point[0]).hypot(p[1] - point[1]))
            }
            _ => 0,
        }
    }

    /// Test hook (dev builds only; the installed app never calls this): lets a test
    /// inject one fault into the next call of a tool by writing `<fault> <tool>` to the
    /// file `dev-fault` in the state folder. Faults: `drop_reply` (the call runs, its
    /// reply is never sent, the connection closes), `drop_during` (the connection closes
    /// while the call runs), `exit_before_end` and `exit_after_end` (the runtime exits
    /// after the call ran, before or after recording that it ended), `open_miss` and
    /// `read_fail` (see `Engine::set_dev_open_fault`), `key_route_uncertain` (see
    /// `Engine::set_dev_key_route`).
    pub fn set_dev_faults(&self, on: bool) {
        let was = self.inner.dev_faults.swap(on, Ordering::Relaxed);
        if on && !was {
            // The user's controls for a headless test (which has no window to click
            // them in): one word in the file `dev-control` of the state folder, taken
            // within 30 ms: pause_all, resume_all, stop_all.
            let weak = Arc::downgrade(&self.inner);
            let _ = std::thread::Builder::new()
                .name("anycu-dev-control".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(30));
                        let Some(inner) = weak.upgrade() else { return };
                        if !inner.dev_faults.load(Ordering::Relaxed) {
                            return;
                        }
                        let path = inner.dir.join("dev-control");
                        let Ok(text) = std::fs::read_to_string(&path) else {
                            continue;
                        };
                        let _ = std::fs::remove_file(&path);
                        let rt = Runtime { inner };
                        match text.trim() {
                            "pause_all" => rt.pause_all(),
                            "resume_all" => rt.resume_all(),
                            "stop_all" => rt.stop_all(),
                            _ => {}
                        }
                        // Acknowledged: the test knows the control has taken effect.
                        let _ = std::fs::write(rt.inner.dir.join("dev-control.done"), text.trim());
                    }
                });
        }
    }

    /// The fault a test asked for on the next call of `tool`, taken (the file is removed).
    pub(crate) fn take_fault(&self, tool: &str) -> Option<String> {
        if !self.inner.dev_faults.load(Ordering::Relaxed) {
            return None;
        }
        let path = self.inner.dir.join("dev-fault");
        let text = std::fs::read_to_string(&path).ok()?;
        let mut it = text.split_whitespace();
        let (fault, want) = (it.next()?, it.next()?);
        if want != tool {
            return None;
        }
        let _ = std::fs::remove_file(&path);
        match fault {
            "open_miss" | "read_fail" => self.inner.engine.set_dev_open_fault(fault),
            "key_route_uncertain" => self.inner.engine.set_dev_key_route(Some(true)),
            "key_route_observed" => self.inner.engine.set_dev_key_route(None),
            _ => {}
        }
        Some(fault.to_string())
    }

    pub(crate) fn clip_owner(&self) -> Option<String> {
        self.inner.clip_owner.lock().unwrap().clone()
    }

    pub(crate) fn set_clip_owner(&self, run: Option<String>) {
        *self.inner.clip_owner.lock().unwrap() = run;
    }

    /// Puts the user's clipboard back if the agent copy on it is still `owner`'s (checked
    /// and cleared under the clipboard lock, so a newer copy is never taken for it).
    pub(crate) fn restore_clip_of(&self, owner: &str) -> bool {
        {
            let mut o = self.inner.clip_owner.lock().unwrap();
            if o.as_deref() != Some(owner) {
                return false;
            }
            *o = None;
        }
        self.inner.engine.restore_clipboard();
        true
    }

    pub(crate) fn scope(&self) -> Option<Scope> {
        self.inner.scope.read().unwrap().clone()
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn engine(&self) -> &Engine {
        &self.inner.engine
    }

    /// Whether the agent behind `run` signals the end of its turns (a hook or `notify`).
    pub(crate) fn run_has_hook(&self, run: &str) -> bool {
        self.inner
            .state
            .lock()
            .unwrap()
            .runs
            .get(run)
            .is_some_and(|r| r.hook)
    }

    /// The user asked for an Appshot: reads the window in front (never a blocked app, never
    /// while locked; secure fields are not read, as in every read). Returns (app, title).
    pub fn take_appshot(&self) -> Result<(String, String), String> {
        if Engine::screen_locked() {
            return Err("The Mac is locked.".into());
        }
        let pid = anycu_engine::front_app().ok_or("No app is in front.")?;
        let q = format!("pid:{pid}");
        let app = self.inner.engine.find_app(&q).map_err(|e| e.to_string())?;
        if anycu_policy::Policy::new(&self.settings()).is_blocked(&app.bundle_id) {
            return Err(format!("AnyCU takes no Appshots of {}.", app.name));
        }
        let engine = self.inner.engine.scoped("appshot");
        let state = engine.get_app_state(&q, None, true);
        engine.forget_workspaces();
        let state = state.map_err(|e| e.to_string())?;
        let out = (app.name.clone(), state.window.title.clone());
        // Why it has no picture is told with its text.
        let mut tree = state.tree;
        for n in state
            .notes
            .iter()
            .filter(|n| n.starts_with("No screenshot"))
        {
            tree.push_str(&format!("\n{n}"));
        }
        *self.inner.appshot.lock().unwrap() = Some(Appshot {
            app: app.name,
            bundle: app.bundle_id,
            title: state.window.title,
            tree,
            jpeg: state.screenshot.map(|s| s.jpeg),
            at: Instant::now(),
        });
        Ok(out)
    }

    /// The session connection `run` belongs to.
    pub(crate) fn ns(&self, run: &str) -> String {
        self.inner
            .state
            .lock()
            .unwrap()
            .runs
            .get(run)
            .map(|r| r.ns.clone())
            .unwrap_or_else(|| format!("run:{run}"))
    }

    /// The engine as connection `run` uses it: with that session's own workspaces.
    pub(crate) fn engine_for(&self, run: &str) -> Engine {
        self.inner.engine.scoped(&self.ns(run))
    }

    /// The workspaces an agent process's task used: its runs', and its session's.
    pub(crate) fn task_sessions(&self, agent: &str, pid: i32, runs: &[String]) -> Vec<String> {
        let mut v: Vec<String> = runs.iter().map(|r| self.ns(r)).collect();
        if pid > 0 {
            let st = self.inner.state.lock().unwrap();
            v.extend(
                st.session_ns
                    .iter()
                    .filter(|(k, _)| k.1 == pid && (agent.is_empty() || k.0 == agent))
                    .map(|(_, n)| n.clone()),
            );
        }
        v.sort();
        v.dedup();
        v
    }

    /// Stops debugging tabs (Chrome's bar goes away); they stay open. Not waited for.
    pub(crate) fn release_tabs(&self, tabs: Option<(i32, Vec<i64>)>) {
        if let Some((pid, ids)) = tabs {
            let rt = self.clone();
            std::thread::spawn(move || {
                let _ = rt
                    .inner
                    .browser
                    .call(pid, "release", serde_json::json!({ "tabIds": ids }));
            });
        }
    }

    pub fn set_listener(&self, l: Option<Listener>) {
        *self.inner.listener.write().unwrap() = l;
    }

    pub fn has_listener(&self) -> bool {
        self.inner.listener.read().unwrap().is_some()
    }

    pub(crate) fn emit(&self, e: Event) {
        let l = self.inner.listener.read().unwrap().clone();
        if let Some(l) = l {
            l(&e);
        }
    }

    fn emit_runs(&self) {
        let runs = self.runs();
        self.emit(Event::Runs { runs });
    }

    /// Starts serving agents on the socket (background thread).
    pub fn serve(&self, socket: &Path) -> std::io::Result<()> {
        server::serve(self.clone(), socket)
    }

    // ---- settings ----

    pub fn settings(&self) -> Settings {
        self.inner.settings.read().unwrap().clone()
    }

    pub fn set_settings(&self, s: Settings) -> std::io::Result<()> {
        let s = s.sanitized();
        // Apply in memory even if saving fails, so decisions match what the user chose.
        *self.inner.settings.write().unwrap() = s.clone();
        self.inner.engine.set_capture(capture_options(&s));
        self.inner
            .engine
            .set_max_nodes(s.advanced.tree_nodes() as usize);
        self.inner.engine.set_frame_rule(tools::web::frame_rule(&s));
        self.inner
            .engine
            .set_keep_drawing(s.browsers.keep_windows_drawing);
        self.inner
            .engine
            .set_refuse_user_window(s.agents.user_window == anycu_policy::UserWindow::Refuse);
        let saved = self.write_settings(&s);
        self.emit(Event::Settings {
            settings: Box::new(s),
        });
        saved
    }

    /// Writes settings.json (0600) and its signature; remembers the bytes.
    fn write_settings(&self, s: &Settings) -> std::io::Result<()> {
        let path = self.inner.dir.join("settings.json");
        // Held for the whole write so the watcher never sees a half-done save.
        let mut written = self.inner.written.lock().unwrap();
        let mut keep = self.inner.keep_first.lock().unwrap();
        if let Some(name) = keep.as_deref() {
            keep_file(&path, &self.inner.dir.join(name))?;
            *keep = None;
        }
        s.save(&path)?;
        let bytes = std::fs::read(&path)?;
        if let Some(k) = self.inner.sign_key_slot.lock().unwrap().as_deref() {
            std::fs::write(
                self.inner.dir.join("settings.sig"),
                integrity::sign(k, &bytes),
            )?;
        }
        *written = bytes;
        Ok(())
    }

    fn update_settings(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = self.settings();
        f(&mut s);
        let _ = self.set_settings(s);
    }

    // ---- runs ----

    pub fn runs(&self) -> Vec<RunInfo> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<RunInfo> = st.runs.values().map(|r| r.info.clone()).collect();
        v.sort_by(|a, b| a.started.total_cmp(&b.started));
        v
    }

    pub fn stage(&self) -> Stage {
        self.inner.state.lock().unwrap().stage
    }

    #[cfg(test)]
    pub(crate) fn start_run(&self, agent: &str, client: &str) -> String {
        let id = format!("team:test/{agent}");
        // Tests about other things use an agent the user knows.
        if self.settings().agents.new_agents == anycu_policy::NewAgents::Ask {
            self.set_rule(agent, &id, "", true);
        }
        self.start_run_from(agent, client, "", &id)
    }

    pub(crate) fn start_run_from(
        &self,
        agent: &str,
        client: &str,
        program: &str,
        identity: &str,
    ) -> String {
        let id = format!("r{}", self.inner.seq.fetch_add(1, Ordering::Relaxed));
        // Bind agent names to the program that first used them (its code
        // signature). Another program using a known name gets a different name,
        // so that agent's rules don't carry over to it (`newcomers.rs`).
        let name = self.name_for(agent, identity);
        self.note_agent(&name, identity, program);
        let color = self.agent_color(&name).0;
        let info = RunInfo {
            id: id.clone(),
            agent: name,
            client: client.to_string(),
            started: journal::now(),
            state: RunState::Active,
            app: None,
            bundle_id: None,
            window_title: None,
            pid: None,
            window_id: None,
            last: "Connected".into(),
            actions: 0,
            last_shot: None,
            program: program.to_string(),
            color,
            elicits: false,
        };
        self.inner.state.lock().unwrap().runs.insert(
            id.clone(),
            Run {
                info,
                granted_once: HashSet::new(),
                views: HashMap::new(),
                task: None,
                program_pid: 0,
                identity: identity.to_string(),
                allowed: None,
                hook: false,
                bridge: None,
                ns: format!("run:{id}"),
                last_reply: None,
                meta: serde_json::Map::new(),
                cursor: None,
            },
        );
        self.emit_runs();
        id
    }

    pub(crate) fn end_run(&self, id: &str) {
        // An agent's copy left on the clipboard: put the user's back.
        if self.clip_owner().as_deref() == Some(id) {
            self.inner.engine.restore_clipboard();
            self.set_clip_owner(None);
        }
        {
            let mut st = self.inner.state.lock().unwrap();
            if let Some(r) = st.runs.remove(id) {
                // Workspaces only this connection used go with it; a session's own stay
                // for its next connection.
                let kept = st.session_ns.values().any(|n| *n == r.ns)
                    || st.bridge_ns.values().any(|n| *n == r.ns)
                    || st.runs.values().any(|o| o.ns == r.ns);
                if !kept {
                    self.inner.engine.scoped(&r.ns).forget_workspaces();
                    self.release_tabs(self.inner.web.forget(&r.ns));
                }
            }
            st.leases.retain(|_, l| l.run != id);
            for p in st.approvals.values_mut() {
                if p.info.run == id && p.answer.is_none() {
                    p.answer = Some(Answer::Deny);
                }
            }
        }
        self.inner.cv.notify_all();
        self.emit_runs();
    }

    /// The connection is AnyCU's own bridge, which understands `Reply::Ask`. `elicits`: see
    /// `RunInfo`.
    pub(crate) fn bind_chat(&self, id: &str, bridge: Option<UnixStream>, elicits: bool) {
        if let Some(r) = self.inner.state.lock().unwrap().runs.get_mut(id) {
            r.info.elicits = elicits && bridge.is_some();
            r.bridge = bridge;
        }
        self.emit_runs();
    }

    pub(crate) fn update_run(&self, id: &str, f: impl FnOnce(&mut RunInfo)) {
        {
            let mut st = self.inner.state.lock().unwrap();
            if let Some(r) = st.runs.get_mut(id) {
                f(&mut r.info);
            }
        }
        self.emit_runs();
    }

    /// The signature behind a connection (`Run.identity`; empty: not known).
    fn identity(&self, id: &str) -> String {
        let st = self.inner.state.lock().unwrap();
        st.runs
            .get(id)
            .map(|r| r.identity.clone())
            .unwrap_or_default()
    }

    pub(crate) fn run_info(&self, id: &str) -> Option<RunInfo> {
        self.inner
            .state
            .lock()
            .unwrap()
            .runs
            .get(id)
            .map(|r| r.info.clone())
    }

    /// Stores the rows an agent is about to receive for a window and returns
    /// the ones it received last time.
    pub(crate) fn swap_view(
        &self,
        run: &str,
        wid: u32,
        rows: Vec<(String, String)>,
    ) -> Option<Vec<(String, String)>> {
        let mut st = self.inner.state.lock().unwrap();
        st.runs.get_mut(run).and_then(|r| r.views.insert(wid, rows))
    }

    /// Forgets the rows an agent has for a window (its next get_app_state
    /// then sends the whole tree).
    pub(crate) fn forget_view(&self, run: &str, wid: u32) {
        let mut st = self.inner.state.lock().unwrap();
        if let Some(r) = st.runs.get_mut(run) {
            r.views.remove(&wid);
        }
    }

    pub(crate) fn granted_once(&self, run: &str, bundle: &str) -> bool {
        self.inner
            .state
            .lock()
            .unwrap()
            .runs
            .get(run)
            .is_some_and(|r| r.granted_once.contains(&bundle.to_lowercase()))
    }

    fn set_run_state(&self, id: &str, state: RunState) -> bool {
        if state == RunState::Stopped {
            return self.stop_runs(&[id.to_string()], &[]) > 0;
        }
        let found = {
            let mut st = self.inner.state.lock().unwrap();
            match st.runs.get_mut(id) {
                Some(r) => {
                    r.info.state = state;
                    true
                }
                None => false,
            }
        };
        self.inner.cv.notify_all();
        self.emit_runs();
        found
    }

    /// Stops runs, and the agent processes behind them and in `pids`. First, under one lock:
    /// each run, and every connection of those processes (whatever name it gave), is marked
    /// stopped (so `gate` refuses its next input), loses its windows and has its approvals
    /// declined, and the processes are held (see `State::stopped`), also those with no
    /// connection open now. An agent copy on the clipboard made by any stopped connection
    /// (one of an unknown process too) is put back. Only then are their open tasks ended and
    /// what the processes left cleaned up (windows, clipboard), the slow part off this thread.
    /// Returns how many of `ids` it found.
    pub(crate) fn stop_runs(&self, ids: &[String], pids: &[i32]) -> usize {
        let owner = self.clip_owner();
        let mut tasks: Vec<String> = Vec::new();
        let mut left = Vec::new();
        let mut found = 0;
        let owner_stopped;
        let mut pids: Vec<i32> = pids.iter().copied().filter(|p| *p > 0).collect();
        pids.sort_unstable();
        pids.dedup();
        {
            let mut st = self.inner.state.lock().unwrap();
            for id in ids {
                if let Some(r) = st.runs.get(id) {
                    found += 1;
                    if r.program_pid > 0 && !pids.contains(&r.program_pid) {
                        pids.push(r.program_pid);
                    }
                }
            }
            let all: Vec<String> = st
                .runs
                .iter()
                .filter(|(id, r)| {
                    ids.contains(id) || (r.program_pid > 0 && pids.contains(&r.program_pid))
                })
                .map(|(id, _)| id.clone())
                .collect();
            owner_stopped = owner.clone().filter(|o| all.contains(o));
            for id in &all {
                let Some(r) = st.runs.get_mut(id) else {
                    continue;
                };
                r.info.state = RunState::Stopped;
                let (key, task) = ((r.info.agent.clone(), r.program_pid), r.task.clone());
                if key.1 > 0 {
                    st.stopped
                        .entry(key)
                        .or_insert_with(|| task.clone().unwrap_or_default());
                }
                if let Some(t) = task
                    && !tasks.contains(&t)
                {
                    tasks.push(t);
                }
                st.leases.retain(|_, l| l.run != *id);
                for p in st.approvals.values_mut() {
                    if p.info.run == *id && p.answer.is_none() {
                        p.answer = Some(Answer::Deny);
                    }
                }
            }
            // Processes with no connection open now (per-call agents, idle ends) are held too.
            for pid in &pids {
                tasks::hold_process(&mut st, *pid);
            }
            // Open tasks of these processes with no connection open now (per-call agents).
            for t in st.tasks.values() {
                if t.info.state != TaskState::Done
                    && pids.contains(&t.program_pid)
                    && !tasks.contains(&t.info.id)
                {
                    tasks.push(t.info.id.clone());
                }
            }
            for pid in &pids {
                left.extend(tasks::leftovers(&mut st, *pid, EndReason::Stopped));
            }
        }
        if let Some(o) = owner_stopped {
            self.restore_clip_of(&o);
        }
        self.inner.cv.notify_all();
        self.emit_runs();
        for t in &tasks {
            self.end_task(t, EndReason::Stopped);
        }
        // Windows an idle end handed on while the lock was released above.
        {
            let mut st = self.inner.state.lock().unwrap();
            for pid in &pids {
                if st.carried.keys().any(|k| k.1 == *pid) {
                    left.extend(tasks::leftovers(&mut st, *pid, EndReason::Stopped));
                }
            }
        }
        self.after_end(left);
        found
    }

    pub fn pause_run(&self, id: &str) -> bool {
        self.set_run_state(id, RunState::Paused)
    }

    /// Resumes a run, and with it its agent process (the stop held it by process: every
    /// connection it stopped, under any name, and new ones are released) and its task (no
    /// longer paused).
    pub fn resume_run(&self, id: &str) -> bool {
        self.inner.engine.invalidate_all();
        {
            let mut st = self.inner.state.lock().unwrap();
            if let Some(r) = st.runs.get(id) {
                let (key, task) = ((r.info.agent.clone(), r.program_pid), r.task.clone());
                if key.1 > 0 {
                    st.stopped.retain(|k, _| k.1 != key.1);
                    for o in st.runs.values_mut() {
                        if o.program_pid == key.1 && o.info.state == RunState::Stopped {
                            o.info.state = RunState::Active;
                        }
                    }
                } else {
                    st.stopped.remove(&key);
                }
                if let Some(t) = task.and_then(|t| st.tasks.get_mut(&t)) {
                    t.info.paused = false;
                }
            }
        }
        self.set_run_state(id, RunState::Active)
    }

    pub fn stop_run(&self, id: &str) -> bool {
        let ok = self.set_run_state(id, RunState::Stopped);
        if let Some(r) = self.run_info(id) {
            self.log(
                &r.id,
                &r.agent,
                r.app.as_deref().unwrap_or(""),
                "stop",
                "You stopped this agent",
                "stopped",
                None,
            );
        }
        ok
    }

    /// Pauses the run and brings its app to the front so the user can work in it.
    pub fn take_over(&self, id: &str) -> bool {
        let pid = self.run_info(id).and_then(|r| r.pid);
        let ok = self.pause_run(id);
        if let Some(pid) = pid {
            self.inner.engine.bring_to_front(pid);
        }
        ok
    }

    pub fn pause_all(&self) {
        self.inner.state.lock().unwrap().stage = Stage::Paused;
        self.inner.cv.notify_all();
        self.emit(Event::Stage {
            stage: Stage::Paused,
        });
    }

    pub fn resume_all(&self) {
        self.inner.engine.invalidate_all();
        self.inner.state.lock().unwrap().stage = Stage::Running;
        self.inner.cv.notify_all();
        self.emit(Event::Stage {
            stage: Stage::Running,
        });
    }

    /// Stops every agent now (they are refused until resumed one by one). Every run is
    /// marked stopped before any task's cleanup starts.
    /// Agent processes with no connection open count too: those of every task listed (done
    /// ones too) or forgotten, those idle ends left windows for, and the copy owner's.
    pub fn stop_all(&self) {
        let owner = self.clip_owner();
        let (ids, tasks, pids): (Vec<String>, Vec<String>, Vec<i32>) = {
            let st = self.inner.state.lock().unwrap();
            let mut pids: Vec<i32> = st
                .tasks
                .values()
                .map(|t| t.program_pid)
                .chain(st.carried.keys().map(|k| k.1))
                .chain(st.forgotten.values().map(|f| f.pid))
                .chain(
                    owner
                        .as_ref()
                        .and_then(|o| st.runs.get(o))
                        .map(|r| r.program_pid),
                )
                .filter(|p| *p > 0)
                .collect();
            pids.sort_unstable();
            pids.dedup();
            (
                st.runs.keys().cloned().collect(),
                st.tasks
                    .values()
                    .filter(|t| t.info.state != TaskState::Done)
                    .map(|t| t.info.id.clone())
                    .collect(),
                pids,
            )
        };
        self.stop_runs(&ids, &pids);
        // Agents that connect for every call may have an open task and no connection now.
        for t in &tasks {
            self.stop_task_quietly(t);
        }
        {
            let mut st = self.inner.state.lock().unwrap();
            st.stage = Stage::Running;
            for p in st.approvals.values_mut() {
                if p.answer.is_none() {
                    p.answer = Some(Answer::Deny);
                }
            }
        }
        self.inner.cv.notify_all();
        self.log(
            "",
            "AnyCU",
            "",
            "stop_all",
            "Stop all: every agent was stopped",
            "stopped",
            None,
        );
        self.emit(Event::Stage {
            stage: Stage::Running,
        });
    }

    // ---- calls the agent gave up on ----

    /// A connection waits for this operation. Noted before the call runs, so a cancellation
    /// right behind it finds it.
    pub(crate) fn call_arrived(&self, op: &str) {
        if !op.is_empty() {
            let mut st = self.inner.state.lock().unwrap();
            st.calls.entry(op.to_string()).or_default().waiting += 1;
        }
    }

    pub(crate) fn call_ended(&self, op: &str) {
        self.inner.state.lock().unwrap().calls.remove(op);
        self.inner.cv.notify_all();
    }

    /// The agent gave up on this call: its card closes and `gate` refuses its next input.
    /// Nothing happens when it has ended or was never here.
    pub(crate) fn cancel_call(&self, op: &str) {
        if let Some(c) = self.inner.state.lock().unwrap().calls.get_mut(op) {
            c.cancelled = true;
        }
        self.inner.cv.notify_all();
    }

    /// A connection closed while its call was in flight. A bridge that lives asks again at
    /// once; when none does within `grace`, the agent is gone (some kill their bridge as they
    /// quit, before it can say so) and the call is cancelled.
    pub(crate) fn caller_left(&self, op: &str, grace: Duration) {
        let end = Instant::now() + grace;
        let mut st = self.inner.state.lock().unwrap();
        if let Some(c) = st.calls.get_mut(op) {
            c.waiting = c.waiting.saturating_sub(1);
        }
        while st.calls.get(op).is_some_and(|c| c.waiting == 0) {
            if Instant::now() >= end {
                drop(st);
                return self.cancel_call(op);
            }
            st = self
                .inner
                .cv
                .wait_timeout(st, Duration::from_millis(100))
                .unwrap()
                .0;
        }
    }

    pub(crate) fn gave_up(&self, run: &str) -> bool {
        self.inner.state.lock().unwrap().gave_up(run)
    }

    /// Blocks while paused; errors if stopped or if the agent gave up on the call. Called
    /// before every action and again right before input is sent.
    pub(crate) fn gate(&self, run: &str) -> Result<(), String> {
        let deadline = Instant::now() + PAUSE_WAIT;
        let mut st = self.inner.state.lock().unwrap();
        loop {
            let Some(r) = st.runs.get(run) else {
                return Err("This session has ended.".into());
            };
            // Also a connection of a stopped agent process not marked yet (fail closed).
            if r.info.state == RunState::Stopped || tasks::process_stopped(&st, r.program_pid) {
                return Err(STOPPED.into());
            }
            if st.gave_up(run) {
                return Err(GAVE_UP.into());
            }
            let paused = st.stage == Stage::Paused || r.info.state == RunState::Paused;
            if !paused {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(
                    "The user paused AnyCU and has not resumed it. Wait for the user.".into(),
                );
            }
            st = self
                .inner
                .cv
                .wait_timeout(st, Duration::from_millis(500))
                .unwrap()
                .0;
        }
    }

    /// Claims the window for this run, honouring the same-window setting.
    pub(crate) fn lease(&self, run: &str, key: (i32, u32)) -> Result<(), String> {
        if key.1 == 0 {
            return Ok(());
        }
        let s = self.settings();
        let mode = s.agents.same_window;
        let deadline =
            Instant::now() + Duration::from_secs(s.agents.same_window_wait_seconds as u64);
        let mut waited = false;
        let mut st = self.inner.state.lock().unwrap();
        loop {
            match st.runs.get(run).map(|r| r.info.state) {
                None => return Err("This session has ended.".into()),
                Some(RunState::Stopped) => return Err(STOPPED.into()),
                _ => {}
            }
            if st.gave_up(run) {
                return Err(GAVE_UP.into());
            }
            let holder = st.leases.get(&key).and_then(|l| {
                let live = l.run != run
                    && l.last.elapsed() < LEASE_IDLE
                    && st
                        .runs
                        .get(&l.run)
                        .is_some_and(|r| r.info.state != RunState::Stopped);
                live.then(|| {
                    st.runs
                        .get(&l.run)
                        .map(|r| r.info.agent.clone())
                        .unwrap_or_default()
                })
            });
            match holder {
                Some(agent) if mode != anycu_policy::SameWindow::Share => {
                    if mode == anycu_policy::SameWindow::Refuse {
                        return Err(format!(
                            "{agent} is using this window. Try again later or use another window."
                        ));
                    }
                    if Instant::now() > deadline {
                        if let Some(r) = st.runs.get_mut(run)
                            && r.info.state == RunState::Waiting
                        {
                            r.info.state = RunState::Active;
                        }
                        drop(st);
                        self.emit_runs();
                        return Err(format!(
                            "{agent} is still using this window. Try again later."
                        ));
                    }
                    if !waited {
                        waited = true;
                        if let Some(r) = st.runs.get_mut(run)
                            && r.info.state == RunState::Active
                        {
                            r.info.state = RunState::Waiting;
                            r.info.last = format!("Waiting for {agent} to finish with this window");
                        }
                        drop(st);
                        self.emit_runs();
                        st = self.inner.state.lock().unwrap();
                        continue;
                    }
                    st = self
                        .inner
                        .cv
                        .wait_timeout(st, Duration::from_millis(500))
                        .unwrap()
                        .0;
                }
                _ => {
                    st.leases.retain(|k, l| !(l.run == run && *k != key));
                    st.leases.insert(
                        key,
                        Lease {
                            run: run.to_string(),
                            last: Instant::now(),
                        },
                    );
                    if waited
                        && let Some(r) = st.runs.get_mut(run)
                        && r.info.state == RunState::Waiting
                    {
                        r.info.state = RunState::Active;
                    }
                    drop(st);
                    self.inner.cv.notify_all();
                    if waited {
                        self.emit_runs();
                    }
                    return Ok(());
                }
            }
        }
    }

    // ---- approvals ----

    pub fn pending_approvals(&self) -> Vec<ApprovalInfo> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<ApprovalInfo> = st
            .approvals
            .values()
            .filter(|p| p.answer.is_none())
            .map(|p| p.info.clone())
            .collect();
        v.sort_by_key(|a| a.id);
        v
    }

    /// Asks the user and blocks until they answer, the run stops, the agent gives up on the
    /// call, or time runs out. `chat`: see `ask_card`. Returns the answer and Activity's words for it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ask(
        &self,
        run: &RunInfo,
        app: &str,
        bundle: &str,
        kind: AskKind,
        title: &str,
        detail: &str,
        chat: bool,
    ) -> (Answer, &'static str) {
        let over = &mut || false;
        let card = self.ask_card(run, app, bundle, kind, title, detail, chat, None, over);
        match card.0 {
            Ended::Answer(Answer::AllowOnce) => (Answer::AllowOnce, "approved once"),
            Ended::Answer(Answer::AllowAlways) => (Answer::AllowAlways, "approved always"),
            Ended::InChat(Answer::AllowOnce) => (Answer::AllowOnce, CHAT_YES),
            Ended::InChat(_) => (Answer::Deny, "declined, in the agent's chat"),
            _ => (Answer::Deny, "declined"),
        }
    }

    /// Whether the user lets this agent pass on their answers from its chat.
    fn chat_allowed(&self, agent: &str) -> bool {
        let s = self.settings();
        let rule = anycu_policy::Policy::new(&s).agent_rule(agent);
        rule.is_some_and(|r| r.answers_in_chat)
    }

    fn chat_answers_all(&self, agent: &str) -> bool {
        anycu_policy::Policy::new(&self.settings()).chat_answers_all(agent)
    }

    /// `ask`, also for a hand-off. `chat`: the agent's chat may answer it too
    /// (`Policy::chat_may_answer`), unless the user turned that off for the agent; everything else
    /// is asked on the Mac only.
    /// `shows` is what its card brings to the front, and `over` is asked about once a second
    /// whether the step is done without the user saying so. Returns how it ended, and the app that
    /// was in front before the user was shown the window.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ask_card(
        &self,
        run: &RunInfo,
        app: &str,
        bundle: &str,
        kind: AskKind,
        title: &str,
        detail: &str,
        chat: bool,
        shows: Option<Shows>,
        over: &mut dyn FnMut() -> bool,
    ) -> (Ended, Option<i32>) {
        if !self.has_listener() {
            return (Ended::Answer(Answer::Deny), None);
        }
        let timeout = Duration::from_secs(self.settings().approvals.timeout_seconds as u64);
        let id = self.inner.seq.fetch_add(1, Ordering::Relaxed);
        let now = journal::now();
        let identity = self.identity(&run.id);
        let who = (kind != AskKind::NewAgent && !newcomers::vouched(&run.agent, &identity))
            .then(|| newcomers::who(&run.program));
        let info = ApprovalInfo {
            id,
            run: run.id.clone(),
            agent: run.agent.clone(),
            app: app.to_string(),
            bundle_id: bundle.to_string(),
            kind: kind.clone(),
            title: title.to_string(),
            // Which program it is, where the agent's name alone doesn't say (a new agent's card
            // says it itself, first).
            detail: [detail, who.as_deref().unwrap_or_default()]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            shot: run
                .last_shot
                .clone()
                .filter(|_| run.bundle_id.as_deref() == Some(bundle)),
            created: now,
            expires: now + timeout.as_secs_f64(),
            // Only for the app the action is in: the run's window in another app says
            // nothing about this one.
            window_id: run
                .window_id
                .filter(|_| run.bundle_id.as_deref() == Some(bundle)),
            window_title: run
                .window_title
                .clone()
                .filter(|_| run.bundle_id.as_deref() == Some(bundle)),
            pid: run.pid.filter(|_| run.bundle_id.as_deref() == Some(bundle)),
            shown: false,
        };
        let watched = shows.is_some();
        // (By its kind as well: a new program, an app's first use and a hand-off are the Mac's.)
        let may = matches!(kind, AskKind::Risky { .. } | AskKind::Step | AskKind::Site);
        let chat = chat && may && self.chat_allowed(&run.agent);
        let chat_all = self.chat_answers_all(&run.agent);
        let (mut bridge, chat, op_id) = {
            let mut st = self.inner.state.lock().unwrap();
            let r = st.runs.get(&run.id);
            let bridge = r.and_then(|r| r.bridge.as_ref()?.try_clone().ok());
            let chat = chat && bridge.is_some() && r.is_some_and(|r| r.info.elicits);
            let op = r.and_then(|r| Some(r.meta.get("op")?.as_str()?.to_string()));
            st.approvals.insert(
                id,
                Pending {
                    info: info.clone(),
                    answer: None,
                    chat,
                    chat_all,
                    in_chat: false,
                    shows,
                    front: None,
                },
            );
            (bridge, chat, op.unwrap_or_default())
        };
        let prev_state = run.state;
        self.update_run(&run.id, |r| {
            r.state = RunState::Waiting;
            r.last = format!("Waiting for you: {title}");
        });
        let mut message = String::new();
        if chat {
            message = format!(
                "{title}\n{}\n\nAnyCU also shows this on your Mac. The first answer counts.",
                info.detail
            );
            // The agent's program reads it.
            if self.settings().privacy.redact_secrets {
                message = anycu_policy::redact(&message);
            }
        }
        self.emit(Event::Approval { approval: info });
        // (In the thread of the call, like its reply: they never mix on the connection. A bridge
        // that is gone hears nothing, and the card goes on.)
        if let Some(b) = &mut bridge {
            let ask = Reply::Ask {
                ask: id,
                op_id,
                message,
            };
            server::send(b, &ask);
        }
        let deadline = Instant::now() + timeout;
        let mut look = Instant::now() + Duration::from_secs(1);
        let ended = {
            let mut st = self.inner.state.lock().unwrap();
            loop {
                let stopped = st
                    .runs
                    .get(&run.id)
                    .is_none_or(|r| r.info.state == RunState::Stopped);
                // Before the answer: an Allow that comes too late allows nothing.
                if st.gave_up(&run.id) {
                    break Ended::GaveUp;
                }
                if let Some(p) = st.approvals.get(&id)
                    && let Some(a) = p.answer
                {
                    break if p.in_chat {
                        Ended::InChat(a)
                    } else {
                        Ended::Answer(a)
                    };
                }
                if stopped {
                    break Ended::Answer(Answer::Deny);
                }
                if Instant::now() > deadline {
                    break Ended::TimedOut;
                }
                if watched && Instant::now() > look {
                    // Reads the window: never under the lock.
                    drop(st);
                    let done = over();
                    look = Instant::now() + Duration::from_secs(1);
                    st = self.inner.state.lock().unwrap();
                    // (An answer given meanwhile counts.)
                    if done && st.approvals.get(&id).is_some_and(|p| p.answer.is_none()) {
                        break Ended::Over;
                    }
                    continue;
                }
                st = self
                    .inner
                    .cv
                    .wait_timeout(st, Duration::from_millis(250))
                    .unwrap()
                    .0;
            }
        };
        let front = self
            .inner
            .state
            .lock()
            .unwrap()
            .approvals
            .remove(&id)
            .and_then(|p| p.front);
        if let Some(b) = &mut bridge {
            server::send(b, &Reply::AskDone { ask_done: id });
        }
        let answer = match ended {
            Ended::Answer(a) | Ended::InChat(a) => a,
            Ended::TimedOut | Ended::GaveUp => Answer::Deny,
            Ended::Over => Answer::Done,
        };
        self.update_run(&run.id, |r| {
            if r.state == RunState::Waiting {
                r.state = if prev_state == RunState::Waiting {
                    RunState::Active
                } else {
                    prev_state
                };
            }
        });
        if matches!(answer, Answer::AllowOnce | Answer::AllowAlways) && kind == AskKind::AppAccess {
            if answer == Answer::AllowAlways {
                self.update_settings(|s| {
                    s.apps.rules.insert(bundle.to_string(), Tier::Type);
                });
            }
            // Always also grant for this run, so a failed save can't re-ask forever.
            if let Some(r) = self.inner.state.lock().unwrap().runs.get_mut(&run.id) {
                r.granted_once.insert(bundle.to_lowercase());
            }
        }
        self.emit(Event::ApprovalClosed { id, answer });
        (ended, front)
    }

    /// "Show page" on a hand-off card: the agent's window or tab comes to the front, and the
    /// card stays until the user is done.
    pub fn show_approval(&self, id: u64) -> bool {
        let (shows, info) = {
            let mut st = self.inner.state.lock().unwrap();
            let Some(p) = st.approvals.get_mut(&id).filter(|p| p.answer.is_none()) else {
                return false;
            };
            let Some(shows) = p.shows.clone() else {
                return false;
            };
            if !p.info.shown {
                p.info.shown = true;
                p.info.detail = tools::handoff::after_show(&p.info.detail);
                p.front = anycu_engine::apps::front_pid();
            }
            (shows, p.info.clone())
        };
        self.emit(Event::Approval { approval: info });
        match shows {
            Shows::Window(pid, wid) => {
                self.inner.engine.show_window(pid, wid);
                true
            }
            Shows::Tab(run) => tools::web::show_tab(self, &[run]),
        }
    }

    /// The user's answer to an approval card.
    pub fn answer(&self, id: u64, answer: Answer) -> bool {
        self.settle(id, answer, None)
    }

    /// What the app behind connection `run` passed on from its chat (`Request::Answered`). It is
    /// that program's word, no proof of a person: it counts once, only for a card of this
    /// connection that its chat was asked about, and only while the user allows it.
    pub(crate) fn answer_in_chat(&self, run: &str, id: u64, action: &str) -> bool {
        let answer = match action {
            "accept" => Answer::AllowOnce,
            "decline" => Answer::Deny,
            _ => return false,
        };
        let Some(agent) = self.run_info(run).map(|r| r.agent) else {
            return false;
        };
        let all = self.chat_answers_all(&agent);
        self.chat_allowed(&agent) && self.settle(id, answer, Some((run, all)))
    }

    /// The first answer to a card. `chat`: the connection it came from, when not from the card, and
    /// whether its chat may answer every question now (a card that was asked while it could waits
    /// for the Mac once it can't).
    fn settle(&self, id: u64, answer: Answer, chat: Option<(&str, bool)>) -> bool {
        let ok = {
            let mut st = self.inner.state.lock().unwrap();
            let p = st.approvals.get_mut(&id).filter(|p| {
                p.answer.is_none()
                    && chat.is_none_or(|(run, all)| {
                        p.chat && p.info.run == run && (all || !p.chat_all)
                    })
            });
            p.map(|p| {
                p.answer = Some(answer);
                p.in_chat = chat.is_some();
            })
            .is_some()
        };
        self.inner.cv.notify_all();
        ok
    }

    // ---- activity ----

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn log(
        &self,
        run: &str,
        agent: &str,
        app: &str,
        tool: &str,
        summary: &str,
        decision: &str,
        shot: Option<String>,
    ) {
        self.log_ms(run, agent, app, tool, summary, decision, shot, None);
    }

    /// `log` with how long the call took.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn log_ms(
        &self,
        run: &str,
        agent: &str,
        app: &str,
        tool: &str,
        summary: &str,
        decision: &str,
        shot: Option<String>,
        ms: Option<u64>,
    ) {
        self.log_entry(Entry {
            ts: journal::now(),
            run: run.to_string(),
            agent: agent.to_string(),
            app: app.to_string(),
            tool: tool.to_string(),
            summary: summary.to_string(),
            decision: decision.to_string(),
            shot,
            ms,
            ..Entry::default()
        });
    }

    /// Appends one entry to the activity log and tells the app. The call's arrival
    /// facts (how long the request travelled, the agent's time since its last call, the
    /// operation's identity) are added from the call in flight.
    pub(crate) fn log_entry(&self, mut e: Entry) {
        if !e.run.is_empty() {
            let st = self.inner.state.lock().unwrap();
            if let Some(r) = st.runs.get(&e.run) {
                let num = |k: &str| r.meta.get(k).and_then(Value::as_u64);
                e.bridge_ms = e.bridge_ms.or(num("bridge_ms"));
                e.think_ms = e.think_ms.or(num("think_ms"));
                e.op =
                    e.op.or_else(|| r.meta.get("op").and_then(Value::as_str).map(str::to_string));
            }
        }
        // Whatever a call or a refusal says about an element: its secrets hidden, then cut.
        e.summary = tools::brief::rows(&anycu_policy::redact(&e.summary), None).0;
        self.inner.journal.append(&e);
        self.emit(Event::Action { entry: e });
    }

    /// Notes a fact about the call in flight for its machine-readable result.
    pub(crate) fn set_meta(&self, run: &str, key: &str, value: &str) {
        self.set_meta_value(run, key, Value::String(value.to_string()));
    }

    pub(crate) fn set_meta_value(&self, run: &str, key: &str, value: Value) {
        if let Some(r) = self.inner.state.lock().unwrap().runs.get_mut(run) {
            r.meta.insert(key.to_string(), value);
        }
    }

    /// The window a call read or acted in.
    pub(crate) fn set_window_meta(
        &self,
        run: &str,
        app: &str,
        pid: Option<i32>,
        window_id: u32,
        title: &str,
    ) {
        self.set_meta_value(
            run,
            "window",
            json!({"app": app, "pid": pid, "id": window_id, "title": title}),
        );
    }

    /// Milliseconds from the call's arrival: until the engine was called, until its
    /// input had gone out, until the first change was seen.
    pub(crate) fn set_timing(&self, run: &str, queue: u64, input: u64, effect: Option<u64>) {
        self.set_meta_value(
            run,
            "timing_ms",
            json!({"queue": queue, "input": input, "effect": effect}),
        );
    }

    pub fn activity(&self, days: u32, limit: usize) -> Vec<Entry> {
        self.inner.journal.entries(days, limit)
    }

    pub fn activity_dir(&self) -> PathBuf {
        self.inner.journal.dir().to_path_buf()
    }

    /// Runs one tool call for a run (used by tests).
    pub fn call_tool(
        &self,
        run: &str,
        tool: &str,
        args: &Value,
    ) -> (Vec<anycu_protocol::Content>, bool) {
        let r = self.call_tool_full(run, tool, args, &CallInfo::default());
        (r.0, r.1)
    }

    /// Runs one tool call for a run (used by the socket server): the content, whether
    /// it is an error, and the call's facts for a machine-readable result (status, the
    /// window, timings; never app content).
    pub fn call_tool_full(
        &self,
        run: &str,
        tool: &str,
        args: &Value,
        info: &CallInfo,
    ) -> (Vec<anycu_protocol::Content>, bool, Value) {
        let started = Instant::now();
        {
            let mut st = self.inner.state.lock().unwrap();
            if let Some(r) = st.runs.get_mut(run) {
                r.meta.clear();
                r.meta
                    .insert("tool".into(), Value::String(tool.to_string()));
                if let Some(op) = &info.op {
                    r.meta.insert("op".into(), Value::String(op.clone()));
                }
                if let Some(b) = info.bridge_ms {
                    r.meta.insert("bridge_ms".into(), Value::from(b));
                }
                if let Some(t) = r.last_reply {
                    r.meta.insert(
                        "think_ms".into(),
                        Value::from(t.elapsed().as_millis() as u64),
                    );
                }
            }
        }
        // A bug must not kill the agent's connection (its leases, approvals
        // and the user's clipboard are cleaned up when the run ends).
        let task = self.task_begin_call(run);
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tools::call(self, run, tool, args)
        }));
        self.task_end_call(run, task.as_deref());
        let (content, is_error, panicked) = match out {
            Ok(r) => (r.0, r.1, false),
            Err(_) => (
                vec![anycu_protocol::Content::text(
                    "AnyCU hit an internal error on this call. Its input may or may not have gone out: call get_app_state and check the window before going on, so nothing is done twice.",
                )],
                true,
                true,
            ),
        };
        // About how many tokens this reply costs the agent: its text at four characters a
        // token, and each picture by its size (the longest edge the settings allow).
        {
            let edge = self.settings().advanced.screenshot_max_edge as u64;
            let tokens: u64 = content
                .iter()
                .map(|c| match c {
                    anycu_protocol::Content::Text { text } => text.len() as u64 / 4,
                    anycu_protocol::Content::Image { .. } => edge * edge / 1000,
                })
                .sum();
            self.task_add_tokens(task.as_deref(), tokens);
        }
        let mut meta = {
            let mut st = self.inner.state.lock().unwrap();
            match st.runs.get_mut(run) {
                Some(r) => {
                    r.last_reply = Some(Instant::now());
                    std::mem::take(&mut r.meta)
                }
                None => serde_json::Map::new(),
            }
        };
        if panicked {
            meta.insert("status".into(), Value::String("unknown".into()));
        } else if !meta.contains_key("status") {
            // Refused before anything was sent (a pause, a lock, a blocked app, bad arguments).
            meta.insert(
                "status".into(),
                Value::String(if is_error { "withheld" } else { "observed" }.into()),
            );
        }
        meta.insert(
            "total_ms".into(),
            Value::from(started.elapsed().as_millis() as u64),
        );
        (content, is_error, Value::Object(meta))
    }

    // ---- UI command channel ----

    /// JSON command from the UI → JSON reply. See the match arms for commands.
    pub fn command(&self, json: &str) -> String {
        let v: Value = match serde_json::from_str(json) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e.to_string()}).to_string(),
        };
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let reply = match v.get("cmd").and_then(Value::as_str).unwrap_or_default() {
            // `fresh`: the user is changing a permission now, so a new process is asked each time.
            // `wait`: asked now, for a caller off the main thread; otherwise the last answer.
            "state" => {
                let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
                let perms = if flag("wait") {
                    permissions::refresh(flag("fresh"))
                } else {
                    permissions::last(flag("fresh"))
                };
                json!({
                "ok": true,
                "stage": self.stage(),
                "runs": self.runs(),
                "tasks": self.tasks(),
                "approvals": self.pending_approvals(),
                "settings": self.settings(),
                "permissions": {
                    "accessibility": perms.control != Access::None,
                    "control": permissions::label(perms.control),
                    "screen_recording": perms.recording,
                },
                "locked": Engine::screen_locked(),
                "chrome_extension": self.inner.browser.pid().is_some(),
                "chrome_extension_version": self.inner.browser.version(),
                "activity_dir": self.activity_dir(),
                "version": anycu_protocol::VERSION,
                })
            }
            // The latest picture of the tab a run works in (JPEG, base64), for the preview.
            "tab_picture" => {
                let run = v.get("run").and_then(Value::as_str).unwrap_or("");
                match self.inner.web.picture_of(&self.ns(run)) {
                    Some((jpeg, at)) => {
                        json!({"ok": true, "jpeg": jpeg, "point": at, "showing": self.inner.web.showing(&self.ns(run))})
                    }
                    None => json!({"ok": false}),
                }
            }
            "appshot" => match self.take_appshot() {
                Ok((app, title)) => json!({"ok": true, "app": app, "title": title}),
                Err(e) => json!({"ok": false, "error": e}),
            },
            "defaults" => json!({"ok": true, "settings": Settings::default()}),
            "export_settings" => {
                let agents = v["agents"].as_bool() == Some(true);
                json!({"ok": true, "text": anycu_policy::transfer::export(&self.settings(), agents)})
            }
            // Only says what the file would change: the app shows it, then sends `set_settings`.
            "read_settings" => match anycu_policy::transfer::import(&self.settings(), &s("text")) {
                Ok(i) => json!({"ok": true, "import": i}),
                Err(e) => json!({"ok": false, "error": e}),
            },
            "set_settings" => match serde_json::from_value::<Settings>(
                v.get("settings").cloned().unwrap_or(Value::Null),
            ) {
                Ok(new) => {
                    // With "confirm to loosen" on, a change that gives agents more
                    // freedom needs the app to have confirmed it with the user
                    // (Touch ID or password) first. `authorized` is trusted because
                    // `command` is reachable only in-process (the app's `us_command`):
                    // the agent socket accepts none of it, and release builds have
                    // no CLI. Keep it that way; never route `command` to the socket.
                    // (A same-user process can still re-sign settings.json with the
                    // local key: see AGENTS.md, settings integrity.)
                    let current = self.settings();
                    let loosens = current.loosenings(&new);
                    let authorized = v
                        .get("authorized")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if current.approvals.require_auth_to_loosen
                        && !loosens.is_empty()
                        && !authorized
                    {
                        json!({"ok": false, "needs_auth": true, "reasons": loosens})
                    } else {
                        match self.set_settings(new) {
                            Ok(()) => json!({"ok": true}),
                            Err(e) => json!({"ok": false, "error": e.to_string()}),
                        }
                    }
                }
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            },
            "answer" => {
                let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
                match serde_json::from_value::<Answer>(
                    v.get("answer").cloned().unwrap_or(Value::Null),
                ) {
                    Ok(a) => json!({"ok": self.answer(id, a)}),
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                }
            }
            "show_approval" => {
                let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
                json!({"ok": self.show_approval(id)})
            }
            "pause_all" => {
                self.pause_all();
                json!({"ok": true})
            }
            "resume_all" => {
                self.resume_all();
                json!({"ok": true})
            }
            "stop_all" => {
                self.stop_all();
                json!({"ok": true})
            }
            "pause_run" => json!({"ok": self.pause_run(&s("id"))}),
            "resume_run" => json!({"ok": self.resume_run(&s("id"))}),
            "stop_run" => json!({"ok": self.stop_run(&s("id"))}),
            "take_over" => json!({"ok": self.take_over(&s("id"))}),
            // Task-level controls (the preview): act on every run of the task, and on the
            // agent session's later connections.
            "pause_task" => json!({"ok": self.pause_task(&s("id"))}),
            "resume_task" => json!({"ok": self.resume_task(&s("id"))}),
            "stop_task" => json!({"ok": self.stop_task(&s("id"))}),
            // The preview's "Close its tabs" button: the tabs the task's agent opened.
            "close_task_tabs" => {
                let id = s("id");
                let info = {
                    let st = self.inner.state.lock().unwrap();
                    st.tasks
                        .get(&id)
                        .map(|t| (t.info.agent.clone(), t.program_pid, t.info.runs.clone()))
                };
                let closed = info.map_or(0, |(agent, pid, runs)| {
                    self.task_sessions(&agent, pid, &runs)
                        .iter()
                        .map(|n| tools::web::close_opened(self, n))
                        .sum()
                });
                if let Some(t) = self.inner.state.lock().unwrap().tasks.get_mut(&id) {
                    t.info.tabs_open = 0;
                }
                self.emit_tasks();
                json!({"ok": true, "closed": closed})
            }
            "take_over_task" => json!({"ok": self.take_over_task(&s("id"))}),
            // The user clicked a task's preview: its window, or its browser tab, comes to the front.
            "show_task" => {
                let pid = v.get("pid").and_then(Value::as_i64).unwrap_or(0) as i32;
                let wid = v.get("window").and_then(Value::as_u64).unwrap_or(0) as u32;
                if pid > 0 && wid != 0 {
                    self.inner.engine.show_window(pid, wid);
                    json!({"ok": true})
                } else {
                    let runs = {
                        let st = self.inner.state.lock().unwrap();
                        st.tasks
                            .get(&s("id"))
                            .map(|t| t.info.runs.clone())
                            .unwrap_or_default()
                    };
                    json!({"ok": tools::web::show_tab(self, &runs)})
                }
            }
            "activity" => {
                let days = v.get("days").and_then(Value::as_u64).unwrap_or(7) as u32;
                let limit = v.get("limit").and_then(Value::as_u64).unwrap_or(500) as usize;
                json!({"ok": true, "entries": self.activity(days, limit)})
            }
            "clear_activity" => {
                self.inner.journal.clear();
                json!({"ok": true})
            }
            "apps" => {
                let settings = self.settings();
                let policy = anycu_policy::Policy::new(&settings);
                let apps: Vec<Value> = self
                    .inner
                    .engine
                    .list_apps()
                    .into_iter()
                    .map(|a| {
                        json!({
                            "name": a.name,
                            "bundle_id": a.bundle_id,
                            "running": a.running,
                            "path": a.path,
                            "tier": policy.tier(&a.bundle_id),
                            "built_in_blocked": anycu_policy::is_built_in_blocked(&a.bundle_id),
                        })
                    })
                    .collect();
                json!({"ok": true, "apps": apps})
            }
            "blocked_kinds" => {
                let kinds: Vec<&str> = anycu_policy::BUILT_IN_BLOCKED.iter().map(|k| k.0).collect();
                json!({"ok": true, "kinds": kinds})
            }
            // The user starts the steps for one permission: macOS shows its prompt, or (27.3 and
            // later) may only list AnyCU as having asked.
            "request_permission" => {
                match s("which").as_str() {
                    "control" => {
                        permissions::last(false).control != Access::None || request_accessibility()
                    }
                    _ => permissions::last(false).recording || request_screen_recording(),
                };
                json!({"ok": true})
            }
            "permission_guide" => json!({
                "ok": true,
                "guide": permissions::guide(
                    // Asked for by the app's offscreen renderer; else this Mac's.
                    v["per_app"].as_bool().unwrap_or_else(Engine::has_per_app_access),
                    &s("app"),
                ),
            }),
            "watch_permissions" => {
                permissions::watch(PathBuf::from(s("log")));
                json!({"ok": true})
            }
            "agents" => {
                let mut all = agents::status(&s("mcp_path"));
                for a in all.iter_mut().filter(|a| a.installed) {
                    a.color = Some(self.agent_color(&a.name).0);
                }
                json!({"ok": true, "agents": all})
            }
            // For a name in none of the lists the app has.
            "agent_color" => json!({"ok": true, "color": self.agent_color(&s("agent")).0}),
            "connect_agent" => {
                match agents::connect(&s("agent"), &s("mcp_path"), codex_limit(&self.settings())) {
                    Ok(msg) => {
                        let note = self.connected(&s("agent"), &s("mcp_path")).join(" ");
                        let msg = format!("{msg} {note}");
                        json!({"ok": true, "message": msg.trim_end(), "note": note})
                    }
                    Err(e) => json!({"ok": false, "error": e}),
                }
            }
            "disconnect_agent" => match agents::disconnect(&s("agent")) {
                Ok(msg) => json!({"ok": true, "message": msg}),
                Err(e) => json!({"ok": false, "error": e}),
            },
            // Settings → Advanced → Uninstall AnyCU… (installed copy only).
            "uninstall_plan" => json!({"ok": true, "plan": uninstall::plan(
                &agents::connected_names(),
                browser::host_file().exists(),
                v["data"].as_bool() == Some(true),
            )}),
            "uninstall" => {
                let (clear, failed) = uninstall::run();
                json!({"ok": failed.is_empty(), "clear": clear, "failed": failed, "folder": self.inner.dir})
            }
            // The app sends this at launch (installed copy only): repairs the agents the
            // user connected, and never connects or disconnects one.
            "repair_agents" => {
                // Chrome's extension finds the bridge of this (installed) copy.
                let _ = browser::install_host(&s("mcp_path"));
                let changes = agents::repair(&s("mcp_path"), codex_limit(&self.settings()));
                let done: Vec<Value> = changes
                    .into_iter()
                    .map(|(name, r)| match r {
                        Ok(m) => json!({"agent": name, "ok": true, "message": m}),
                        Err(e) => json!({"agent": name, "ok": false, "error": e}),
                    })
                    .collect();
                json!({"ok": true, "changed": done})
            }
            other => json!({"ok": false, "error": format!("unknown command {other}")}),
        };
        reply.to_string()
    }
}

/// What a launch found in the state folder.
struct Loaded {
    settings: Settings,
    /// The name the file is kept under before anything is saved over it.
    keep: Option<String>,
    /// What to tell the user, in Activity.
    why: Option<String>,
}

/// Loads settings, ignoring a file whose signature doesn't match, and failing closed (defaults)
/// when signing is on but no key is available, or the file is one this version can't read whole.
fn load_verified(dir: &Path, signed: bool, key: Option<&[u8]>) -> Loaded {
    let path = dir.join("settings.json");
    let loaded = |settings, keep: Option<String>, why: Option<String>| Loaded {
        settings,
        keep,
        why,
    };
    let no_key = "AnyCU's settings key was missing or damaged, so it is using default settings. The old settings file was kept as settings.tampered.json.";
    let Ok(bytes) = std::fs::read(&path) else {
        let why = (signed && key.is_none()).then(|| no_key.into());
        return loaded(Settings::default(), None, why);
    };
    if !signed {
        return loaded(Settings::load(&path), None, None);
    }
    let tampered = |why: &str| {
        let _ = std::fs::write(dir.join("settings.tampered.json"), &bytes);
        loaded(Settings::default(), None, Some(why.into()))
    };
    let Some(key) = key else {
        return tampered(no_key);
    };
    let sig = std::fs::read_to_string(dir.join("settings.sig")).unwrap_or_default();
    if !integrity::verify(key, &bytes, &sig) {
        return tampered(
            "Settings were changed outside AnyCU, so they were reset. The changed file was kept as settings.tampered.json.",
        );
    }
    let this = anycu_policy::SETTINGS_VERSION as u64;
    let version = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|v| v["version"].as_u64())
        .unwrap_or(0);
    let name = format!("settings.v{version}.json");
    if version > this {
        let why = format!(
            "These settings come from a newer AnyCU, so this version is using its default settings. The file was kept as {name}. Update AnyCU, then import that file in Settings → Advanced."
        );
        return loaded(Settings::default(), Some(name), Some(why));
    }
    match Settings::read(&bytes) {
        Ok(s) if version == this => loaded(s, None, None),
        Ok(s) => {
            let why = format!(
                "Your settings were brought up to date for this version of AnyCU. The file from before was kept as {name}."
            );
            loaded(s, Some(name), Some(why))
        }
        Err(_) => loaded(
            Settings::default(),
            Some("settings.unreadable.json".into()),
            Some("AnyCU can't read its settings file, so it is using default settings. The file was kept as settings.unreadable.json.".into()),
        ),
    }
}

/// Keeps `file` under a second name too, readable by the user only. A link, not a copy: the next
/// save puts a new file in its place, and there is no moment without either.
fn keep_file(file: &Path, kept: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::remove_file(kept) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    std::fs::hard_link(file, kept)?;
    std::fs::set_permissions(kept, std::fs::Permissions::from_mode(0o600))
}

pub(crate) const STOPPED: &str =
    "The user stopped this agent in AnyCU. Stop now and wait for the user.";

/// Activity's words for a yes the agent's app passed on from its chat.
pub(crate) const CHAT_YES: &str = "approved once, in the agent's chat";

/// Why a call the agent gave up on goes no further.
pub(crate) const GAVE_UP: &str = "The agent stopped waiting.";

/// How long a call waits while the user has AnyCU paused.
const PAUSE_WAIT: Duration = Duration::from_secs(30 * 60);

/// Codex's limit for one AnyCU call, in seconds: the longest wait for one action (a pause, two
/// cards, another agent's window, a minute for the action itself), at least 600.
// shortcut: a batch whose steps each ask can take longer; it is then cancelled like any call.
fn codex_limit(s: &Settings) -> u64 {
    let a = &s.approvals;
    let waits = 2 * a.timeout_seconds as u64 + s.agents.same_window_wait_seconds as u64;
    (PAUSE_WAIT.as_secs() + waits + 60).max(600)
}

pub(crate) fn capture_options(s: &Settings) -> CaptureOptions {
    CaptureOptions {
        max_edge: s.advanced.screenshot_max_edge,
        quality: s.advanced.screenshot_quality as f32 / 100.0,
    }
}

fn request_accessibility() -> bool {
    anycu_engine::request_accessibility()
}

fn request_screen_recording() -> bool {
    anycu_engine::request_screen_recording()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    /// Waits until `what` holds: for something another thread does, however long that takes here.
    #[track_caller]
    pub(crate) fn until(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !what() {
            assert!(Instant::now() < end, "it never came");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Lets `run`'s agent answer in its chat. Returns what reads the questions sent there since
    /// the last look (empty: one that is asked on the Mac only).
    pub(crate) fn chat(rt: &Runtime, run: &str) -> impl FnMut() -> Vec<String> + use<> {
        let agent = rt.run_info(run).unwrap().agent;
        rt.update_settings(|s| {
            let rule = s.agents.rules.entry(agent).or_default();
            rule.answers_in_chat = true;
        });
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        rt.bind_chat(run, Some(theirs), true);
        let mut from = std::io::BufReader::new(ours);
        move || {
            let lines = std::io::BufRead::lines(&mut from).map_while(Result::ok);
            lines
                .filter_map(|l| match serde_json::from_str(&l).unwrap() {
                    Reply::Ask { message, .. } => Some(message),
                    _ => None,
                })
                .collect()
        }
    }

    fn rt() -> Runtime {
        let dir = std::env::temp_dir().join(format!("us-rt-{}-{}", std::process::id(), rand_id()));
        // (An earlier process may have had this id.)
        let _ = std::fs::remove_dir_all(&dir);
        Runtime::new_unsigned(&dir)
    }

    fn rand_id() -> u64 {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn cursor_travel_is_short_and_bounded() {
        assert_eq!(travel_ms(9.9), 0);
        assert_eq!(travel_ms(10.0), 163);
        assert_eq!(travel_ms(400.0), 280);
        assert_eq!(travel_ms(5000.0), 400);
        let rt = rt();
        let id = rt.start_run("Claude Code", "claude-code");
        // Headless (no UI attached): never a wait.
        rt.cursor_travel(&id, 7, [0.0, 0.0]);
        assert_eq!(rt.cursor_travel(&id, 7, [400.0, 0.0]), 0);
        rt.set_ui();
        assert_eq!(rt.cursor_travel(&id, 7, [0.0, 0.0]), 280);
        assert_eq!(rt.cursor_travel(&id, 8, [400.0, 0.0]), 0);
    }

    #[test]
    fn pause_blocks_and_resume_releases() {
        let rt = rt();
        let r = rt.start_run("Claude Code", "claude-code");
        assert!(rt.gate(&r).is_ok());
        rt.pause_run(&r);
        let rt2 = rt.clone();
        let r2 = r.clone();
        let t = Instant::now();
        let h = thread::spawn(move || {
            let res = rt2.gate(&r2);
            (res, t.elapsed())
        });
        thread::sleep(Duration::from_millis(300));
        rt.resume_run(&r);
        let (res, waited) = h.join().unwrap();
        assert!(res.is_ok());
        assert!(waited >= Duration::from_millis(250));
    }

    #[test]
    fn pause_all_and_stop() {
        let rt = rt();
        let r = rt.start_run("Codex", "codex");
        rt.pause_all();
        assert_eq!(rt.stage(), Stage::Paused);
        rt.resume_all();
        assert!(rt.gate(&r).is_ok());
        rt.stop_run(&r);
        assert_eq!(rt.gate(&r), Err(STOPPED.to_string()));
        rt.resume_run(&r);
        assert!(rt.gate(&r).is_ok());
        let r2 = rt.start_run("Cursor", "cursor");
        rt.stop_all();
        assert!(rt.gate(&r).is_err() && rt.gate(&r2).is_err());
    }

    #[test]
    fn same_window_refuse_and_wait() {
        let rt = rt();
        let a = rt.start_run("Claude Code", "claude-code");
        let b = rt.start_run("Codex", "codex");
        let win = (100, 42);
        assert!(rt.lease(&a, win).is_ok());
        // Refuse mode: busy.
        rt.update_settings(|s| s.agents.same_window = anycu_policy::SameWindow::Refuse);
        assert!(
            rt.lease(&b, win)
                .unwrap_err()
                .contains("Claude Code is using this window")
        );
        // Share mode: allowed.
        rt.update_settings(|s| s.agents.same_window = anycu_policy::SameWindow::Share);
        assert!(rt.lease(&b, win).is_ok());
        // Wait mode: waits until the holder leaves.
        assert!(rt.lease(&a, win).is_ok());
        rt.update_settings(|s| s.agents.same_window = anycu_policy::SameWindow::Wait);
        let rt2 = rt.clone();
        let b2 = b.clone();
        let h = thread::spawn(move || rt2.lease(&b2, win));
        until(|| rt.run_info(&b).unwrap().state == RunState::Waiting);
        rt.end_run(&a);
        assert!(h.join().unwrap().is_ok());
        assert_eq!(rt.run_info(&b).unwrap().state, RunState::Active);
        // Stopping a waiting run ends its wait and it stays stopped.
        let d = rt.start_run("Goose", "goose");
        assert!(rt.lease(&d, (7, 7)).is_ok());
        let e = rt.start_run("Zed", "zed");
        let rt3 = rt.clone();
        let e2 = e.clone();
        let h = thread::spawn(move || rt3.lease(&e2, (7, 7)));
        thread::sleep(Duration::from_millis(200));
        rt.stop_run(&e);
        assert_eq!(h.join().unwrap(), Err(STOPPED.to_string()));
        assert_eq!(rt.run_info(&e).unwrap().state, RunState::Stopped);
        // A different window never conflicts.
        let c = rt.start_run("Cursor", "cursor");
        assert!(rt.lease(&c, (100, 43)).is_ok());
    }

    #[test]
    fn approvals() {
        let rt = rt();
        let r = rt.start_run("Claude Code", "claude-code");
        let info = rt.run_info(&r).unwrap();
        // No UI: fail closed.
        assert_eq!(
            rt.ask(
                &info,
                "TextEdit",
                "com.apple.TextEdit",
                AskKind::AppAccess,
                "t",
                "d",
                false
            )
            .0,
            Answer::Deny
        );
        // UI answers "always": the app gets a rule.
        let rt2 = rt.clone();
        rt.set_listener(Some(Arc::new(move |e: &Event| {
            if let Event::Approval { approval } = e {
                let rt3 = rt2.clone();
                let id = approval.id;
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(20));
                    rt3.answer(id, Answer::AllowAlways);
                });
            }
        })));
        assert_eq!(
            rt.ask(
                &info,
                "TextEdit",
                "com.apple.TextEdit",
                AskKind::AppAccess,
                "t",
                "d",
                false
            )
            .0,
            Answer::AllowAlways
        );
        assert_eq!(
            rt.settings().apps.rules.get("com.apple.TextEdit"),
            Some(&Tier::Type)
        );
        assert!(rt.pending_approvals().is_empty());
        // Stopping the run declines a pending approval.
        rt.set_listener(Some(Arc::new(|_e: &Event| {})));
        let rt4 = rt.clone();
        let r4 = r.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            rt4.stop_run(&r4);
        });
        assert_eq!(
            rt.ask(
                &info,
                "Notes",
                "com.apple.Notes",
                AskKind::Risky { critical: None },
                "t",
                "d",
                false
            )
            .0,
            Answer::Deny
        );
    }

    #[test]
    fn new_agents_stay_disabled_when_not_allowed() {
        let rt = rt();
        rt.update_settings(|s| s.agents.new_agents = anycu_policy::NewAgents::Refuse);
        rt.start_run("Sneaky Agent", "sneaky");
        let s = rt.settings();
        assert!(!s.agents.rules.get("Sneaky Agent").unwrap().enabled);
        let check = anycu_policy::Check {
            agent: "Sneaky Agent",
            bundle_id: "com.apple.TextEdit",
            app_name: "TextEdit",
            need: anycu_policy::Need::See,
            verb: "look",
            target: None,
            text: None,
            key: None,
            granted_this_run: true,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: anycu_policy::Terminal::No,
        };
        assert!(matches!(
            anycu_policy::Policy::new(&s).check(&check),
            anycu_policy::Decision::Deny { .. }
        ));
        // Allowed: recorded enabled.
        rt.update_settings(|s| s.agents.new_agents = anycu_policy::NewAgents::Allow);
        rt.start_run("Friendly Agent", "friendly");
        assert!(
            rt.settings()
                .agents
                .rules
                .get("Friendly Agent")
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn command_channel() {
        let rt = rt();
        let v: Value = serde_json::from_str(&rt.command(r#"{"cmd":"state"}"#)).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["settings"]["approvals"]["autonomy"], "balanced");
        let mut s = rt.settings();
        s.privacy.keep_days = 30;
        let cmd = json!({"cmd": "set_settings", "settings": s}).to_string();
        let v: Value = serde_json::from_str(&rt.command(&cmd)).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(
            Settings::load(&rt.dir().join("settings.json"))
                .privacy
                .keep_days,
            30
        );
        let v: Value = serde_json::from_str(&rt.command(r#"{"cmd":"nope"}"#)).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn outside_edits_are_put_back() {
        let rt = rt();
        rt.update_settings(|s| s.apps.default_tier = Tier::Ask);
        let path = rt.dir().join("settings.json");
        let mut evil = rt.settings();
        evil.apps.default_tier = Tier::Full;
        evil.save(&path).unwrap();
        until(|| Settings::load(&path).apps.default_tier == Tier::Ask);
        assert_eq!(rt.settings().apps.default_tier, Tier::Ask);
    }

    #[test]
    fn signed_runtime_detects_edits_made_while_closed() {
        let dir =
            std::env::temp_dir().join(format!("us-signed-{}-{}", std::process::id(), rand_id()));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let rt = Runtime::new(&dir);
            rt.update_settings(|s| s.privacy.keep_days = 30);
            assert!(dir.join("settings.key").exists() && dir.join("settings.sig").exists());
        }
        // Restart: signed settings load.
        assert_eq!(Runtime::new(&dir).settings().privacy.keep_days, 30);
        // Edited while closed: ignored.
        let mut evil = Settings::load(&dir.join("settings.json"));
        evil.approvals.autonomy = anycu_policy::Autonomy::Autonomous;
        evil.save(&dir.join("settings.json")).unwrap();
        let rt = Runtime::new(&dir);
        assert_eq!(
            rt.settings().approvals.autonomy,
            anycu_policy::Autonomy::Balanced
        );
        assert!(dir.join("settings.tampered.json").exists());
        // Key deleted: fail closed, then recover with a fresh key.
        drop(rt);
        std::fs::remove_file(dir.join("settings.key")).unwrap();
        let rt = Runtime::new(&dir);
        assert_eq!(rt.settings().privacy.keep_days, 7);
        assert!(dir.join("settings.key").exists());
    }

    /// The first launch after an update: a signed file of version 8, as that version wrote it.
    #[test]
    fn a_signed_file_of_an_older_version_is_brought_up_to_date_and_signed_again() {
        let dir = std::env::temp_dir().join(format!("us-v8-{}-{}", std::process::id(), rand_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
        let key = b"0123456789abcdef0123456789abcdef";
        let old = br#"{"version": 8, "general": {"approval_sound": false},
            "apps": {"blocked": ["com.x"], "require_auth_to_loosen": true},
            "approvals": {"ask_for_payments": false, "same_window": "refuse"},
            "preview": {"show": true, "never": true},
            "advanced": {"browser_blocked_sites": ["bank.example"]}}"#;
        std::fs::write(dir.join("settings.key"), key).unwrap();
        std::fs::write(dir.join("settings.json"), old).unwrap();
        std::fs::write(dir.join("settings.sig"), integrity::sign(key, old)).unwrap();
        let mut want = Settings::default();
        want.approvals.sound = false;
        want.apps.blocked = vec!["com.x".into()];
        want.approvals.require_auth_to_loosen = true;
        want.approvals.ask_for_payments = false;
        want.agents.same_window = anycu_policy::SameWindow::Refuse;
        want.preview.show = anycu_policy::PreviewShow::Never;
        want.browsers.blocked_sites = vec!["bank.example".into()];
        for launch in 1..=2 {
            assert_eq!(Runtime::new(&dir).settings(), want, "launch {launch}");
            let saved = read("settings.json");
            assert_eq!(saved, serde_json::to_vec_pretty(&want).unwrap());
            let sig = String::from_utf8(read("settings.sig")).unwrap();
            assert!(integrity::verify(key, &saved, &sig));
            assert!(!dir.join("settings.tampered.json").exists());
            // The second launch, on today's version, leaves the copy alone.
            assert_eq!(read("settings.v8.json"), old);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One launch on a signed `file`: what it kept as `kept`, and what it said in Activity.
    fn kept_at_launch(file: &[u8], kept: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("us-keep-{}-{}", std::process::id(), rand_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = b"0123456789abcdef0123456789abcdef";
        std::fs::write(dir.join("settings.key"), key).unwrap();
        std::fs::write(dir.join("settings.json"), file).unwrap();
        std::fs::write(dir.join("settings.sig"), integrity::sign(key, file)).unwrap();
        std::fs::write(dir.join(kept), "an earlier copy").unwrap();
        let rt = Runtime::new(&dir);
        assert_eq!(rt.settings(), Settings::default());
        assert_eq!(std::fs::read(dir.join(kept)).unwrap(), file);
        let mode = std::fs::metadata(dir.join(kept))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        // Later saves don't reach the copy, and the next launch has nothing to say.
        rt.update_settings(|s| s.privacy.keep_days = 30);
        assert_eq!(std::fs::read(dir.join(kept)).unwrap(), file);
        let said = |rt: &Runtime| -> Vec<String> {
            let all = rt.inner.journal.entries(1, 10);
            all.into_iter().map(|e| e.summary).collect()
        };
        let first = said(&rt);
        drop(rt);
        let rt = Runtime::new(&dir);
        assert_eq!(rt.settings().privacy.keep_days, 30);
        assert_eq!(said(&rt), first);
        assert_eq!(first.len(), 1, "{first:?}");
        assert!(!dir.join("settings.tampered.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
        first[0].clone()
    }

    #[test]
    fn a_file_from_a_newer_version_is_kept_and_not_read_even_in_part() {
        let newer = anycu_policy::SETTINGS_VERSION + 1;
        let file = json!({"version": newer, "privacy": {"keep_days": 99}, "later": {"a": 1}});
        let name = format!("settings.v{newer}.json");
        let said = kept_at_launch(file.to_string().as_bytes(), &name);
        assert!(
            said.contains("newer AnyCU") && said.contains(&name),
            "{said}"
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_is_kept() {
        for file in [
            r#"{"version": 9, "privacy": {"keep_days": 99}, "preview": {"show": true}}"#,
            r#"{"version": 8, "advanced": {"browser_blocked_sites": 3}}"#,
            "not settings",
        ] {
            let said = kept_at_launch(file.as_bytes(), "settings.unreadable.json");
            assert!(said.contains("can't read"), "{said}");
        }
    }

    #[test]
    fn nothing_is_saved_over_a_file_that_could_not_be_kept() {
        let dir =
            std::env::temp_dir().join(format!("us-nokeep-{}-{}", std::process::id(), rand_id()));
        // (A folder in the copy's place.)
        std::fs::create_dir_all(dir.join("settings.v11.json")).unwrap();
        let (key, file) = (b"0123456789abcdef0123456789abcdef", br#"{"version": 11}"#);
        std::fs::write(dir.join("settings.key"), key).unwrap();
        std::fs::write(dir.join("settings.json"), file).unwrap();
        std::fs::write(dir.join("settings.sig"), integrity::sign(key, file)).unwrap();
        let rt = Runtime::new(&dir);
        rt.update_settings(|s| s.privacy.keep_days = 30);
        assert_eq!(
            rt.settings().privacy.keep_days,
            30,
            "in effect all the same"
        );
        assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), file);
        let said = &rt.inner.journal.entries(1, 10)[0].summary;
        assert!(said.contains("could not be kept"), "{said}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mis_signed_settings_are_ignored() {
        let dir = std::env::temp_dir().join(format!("us-sig-{}-{}", std::process::id(), rand_id()));
        let _ = std::fs::remove_dir_all(&dir);
        let key: &[u8] = b"0123456789abcdef0123456789abcdef";
        std::fs::create_dir_all(&dir).unwrap();
        let mut evil = Settings::default();
        evil.approvals.autonomy = anycu_policy::Autonomy::Autonomous;
        evil.save(&dir.join("settings.json")).unwrap();
        std::fs::write(dir.join("settings.sig"), "00").unwrap();
        let Loaded {
            settings: s, why, ..
        } = load_verified(&dir, true, Some(key));
        assert!(why.is_some());
        assert_eq!(s.approvals.autonomy, anycu_policy::Autonomy::Balanced);
        // No key available: fail closed.
        let Loaded {
            settings: s, why, ..
        } = load_verified(&dir, true, None);
        assert!(why.is_some());
        assert_eq!(s.approvals.autonomy, anycu_policy::Autonomy::Balanced);
        // A correctly signed file loads.
        let bytes = std::fs::read(dir.join("settings.json")).unwrap();
        std::fs::write(dir.join("settings.sig"), integrity::sign(key, &bytes)).unwrap();
        let Loaded {
            settings: s, why, ..
        } = load_verified(&dir, true, Some(key));
        assert!(why.is_none());
        assert_eq!(s.approvals.autonomy, anycu_policy::Autonomy::Autonomous);
    }

    #[test]
    fn agent_names_are_bound_to_their_program() {
        let rt = rt();
        rt.update_settings(|s| s.agents.new_agents = anycu_policy::NewAgents::Allow);
        let a = rt.start_run_from(
            "Claude Code",
            "claude-code",
            "~/claude (signed)",
            "team:Q6L2SF6YDW",
        );
        assert_eq!(rt.run_info(&a).unwrap().agent, "Claude Code");
        assert_eq!(
            rt.settings().agents.rules["Claude Code"]
                .identity
                .as_deref(),
            Some("team:Q6L2SF6YDW")
        );
        // Same signer later (an update): same agent.
        let b = rt.start_run_from(
            "Claude Code",
            "claude-code",
            "~/claude2 (signed)",
            "team:Q6L2SF6YDW",
        );
        assert_eq!(rt.run_info(&b).unwrap().agent, "Claude Code");
        // Another program using the name: a different agent, its own rule.
        let c = rt.start_run_from(
            "Claude Code",
            "x",
            "/tmp/fake (not signed)",
            "path:/tmp/fake",
        );
        assert_eq!(
            rt.run_info(&c).unwrap().agent,
            "Claude Code (other program)"
        );
        // A program that can't be identified doesn't get a known program's rule.
        let e = rt.start_run_from("Claude Code", "x", "", "");
        assert_eq!(
            rt.run_info(&e).unwrap().agent,
            "Claude Code (other program 2)"
        );
        // A program the user turned off stays off under a new name; other programs don't.
        rt.update_settings(|s| s.agents.rules.get_mut("Claude Code").unwrap().enabled = false);
        let f = rt.start_run_from("Renamed", "x", "~/claude (signed)", "team:Q6L2SF6YDW");
        assert!(!rt.settings().agents.rules[&rt.run_info(&f).unwrap().agent].enabled);
        let g = rt.start_run_from("Someone Else", "x", "/tmp/other", "path:/tmp/other");
        assert!(rt.settings().agents.rules[&rt.run_info(&g).unwrap().agent].enabled);
        rt.update_settings(|s| s.agents.new_agents = anycu_policy::NewAgents::Refuse);
        let d = rt.start_run_from("Codex", "x", "/tmp/fake2", "path:/tmp/fake2");
        assert!(!rt.settings().agents.rules[&rt.run_info(&d).unwrap().agent].enabled);
    }

    #[test]
    fn answers_in_chat_are_turned_on_only_with_confirmation() {
        let rt = rt();
        rt.start_run("Codex", "codex");
        rt.update_settings(|s| s.approvals.require_auth_to_loosen = true);
        let set = |change: fn(&mut anycu_policy::AgentRule), authorized: bool| {
            let mut s = rt.settings();
            change(s.agents.rules.get_mut("Codex").unwrap());
            let c = json!({"cmd": "set_settings", "settings": s, "authorized": authorized});
            let r: Value = serde_json::from_str(&rt.command(&c.to_string())).unwrap();
            r["ok"] == true
        };
        // On by default, turned off without a question; every question the other way round.
        assert!(rt.chat_allowed("Codex") && !rt.chat_answers_all("Codex"));
        assert!(set(|r| r.answers_in_chat = false, false));
        assert!(!rt.chat_allowed("Codex"));
        for authorized in [false, true] {
            assert_eq!(set(|r| r.answers_in_chat = true, authorized), authorized);
            assert_eq!(rt.chat_allowed("Codex"), authorized);
            let all = set(|r| r.answers_all_in_chat = true, authorized);
            assert_eq!(all, authorized);
            assert_eq!(rt.chat_answers_all("Codex"), authorized);
        }
        assert!(set(|r| r.answers_all_in_chat = false, false));
    }

    #[test]
    fn loosening_needs_confirmation_in_the_core() {
        let rt = rt();
        let mut s = rt.settings();
        s.approvals.require_auth_to_loosen = true; // tightening: no confirmation needed
        let r: Value = serde_json::from_str(
            &rt.command(&json!({"cmd": "set_settings", "settings": s}).to_string()),
        )
        .unwrap();
        assert_eq!(r["ok"], true);
        let mut looser = rt.settings();
        looser.approvals.autonomy = anycu_policy::Autonomy::Autonomous;
        let r: Value = serde_json::from_str(
            &rt.command(&json!({"cmd": "set_settings", "settings": looser}).to_string()),
        )
        .unwrap();
        assert_eq!(r["needs_auth"], true);
        assert_eq!(
            rt.settings().approvals.autonomy,
            anycu_policy::Autonomy::Balanced
        );
        let r: Value = serde_json::from_str(&rt.command(
            &json!({"cmd": "set_settings", "settings": looser, "authorized": true}).to_string(),
        ))
        .unwrap();
        assert_eq!(r["ok"], true);
        assert_eq!(
            rt.settings().approvals.autonomy,
            anycu_policy::Autonomy::Autonomous
        );
    }
}
