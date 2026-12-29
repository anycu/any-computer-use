//! Tasks: what the person sees as "the agent is doing something", and what ends by itself.
//!
//! A run is one connection; a task is one agent session's turn of work. Some agents keep one
//! connection for a whole chat (so a run never ends between turns), others connect for every
//! call (so runs end all the time). A task folds the connections of one agent process
//! together and ends when:
//! - the agent says its turn ended (`anycu-mcp turn-ended`, from its hook or `notify`);
//!   a task with a call in flight ends when that call returns;
//! - nothing was called for a while (`agents.idle_end_seconds`, longer when the agent has a
//!   turn-end hook, since its hook ends the task on time);
//! - the agent process is gone (its calls still waiting are refused); or the user stopped it.
//!
//! When a task ends: its window leases are released and the app hides the preview, which
//! stops the capture and the system's sharing indicator. Unless it ended only for being
//! idle (the model may just be thinking), the user's clipboard is also put back if an agent
//! copy is still on it, and windows the agent opened that show nothing are closed (others
//! are named in the end state); an idle end hands those windows to the session's next task.
//! A turn end, the agent quitting or Stop also put back a copy made by any connection of
//! that agent process that is no longer working (an idle end left it), and close the
//! windows idle ends handed on. That cleanup runs on its own thread, after the task is
//! marked done. A new call starts a new task; so does a call that starts after the task was
//! told to end (it never joins a task that is about to end).
//!
//! The user can pause, resume, stop or take over a task (`pause_task` …): that acts on every
//! run of the task, and pause also holds the connections that join it later. Stop holds the
//! whole agent process: every connection it has open or opens later is stopped, whatever
//! name it gives, until the user resumes it or the process exits. A paused task never ends
//! on a turn end (one already signalled is dropped by the pause).

use crate::{Answer, Event, RunState, Runtime, State, journal};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    /// A call is in flight or just finished.
    Working,
    /// Between calls (the agent is thinking).
    Idle,
    /// Over; shown briefly as the end state, then removed.
    Done,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// The agent's hook said its turn ended.
    TurnEnded,
    /// Nothing was called for the idle time.
    Idle,
    /// The agent process quit.
    AgentQuit,
    /// The user stopped the agent.
    Stopped,
}

/// A window the agent opened (`open_window`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenedWindow {
    pub pid: i32,
    pub window_id: u32,
    pub app: String,
    /// A browser's: closed at the task's end (`browsers.close_own_window_at_end`).
    pub browser: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskInfo {
    pub id: String,
    pub agent: String,
    pub program: String,
    /// `RunInfo.color`.
    pub color: &'static str,
    pub started: f64,
    pub last_call: f64,
    pub state: TaskState,
    /// Connections folded into this task.
    pub runs: Vec<String>,
    pub app: Option<String>,
    pub bundle_id: Option<String>,
    pub window_title: Option<String>,
    pub pid: Option<i32>,
    pub window_id: Option<u32>,
    pub last: String,
    pub actions: u32,
    pub ended: Option<f64>,
    pub end_reason: Option<EndReason>,
    /// Windows the agent opened and left open (they show something), by name.
    pub left_open: Vec<String>,
    /// Blank windows the agent opened, closed at the end.
    pub closed: Vec<String>,
    /// Seconds without a call after which this task ends.
    pub idle_end_seconds: u32,
    /// The user paused the task: its connections, including ones that join later, wait.
    #[serde(default)]
    pub paused: bool,
    /// About how many tokens AnyCU's replies cost the agent in this task.
    #[serde(default)]
    pub tokens: u64,
    /// Tabs the agent opened in the browser that are still open at the end of the task.
    #[serde(default)]
    pub tabs_open: u32,
}

pub(crate) struct Task {
    pub(crate) info: TaskInfo,
    pub(crate) program_pid: i32,
    pub(crate) in_flight: u32,
    pub(crate) opened: Vec<OpenedWindow>,
    /// Ends when the calls in flight return (the turn ended while one was running).
    pub(crate) end_after_call: Option<EndReason>,
}

/// A task just marked done, with what is left to clean up after it.
pub(crate) struct Ended {
    /// Empty for what an agent process left after its tasks already ended (windows carried
    /// over from idle ends, an agent copy on the clipboard).
    id: String,
    why: EndReason,
    /// Runs that were still in this task when it ended.
    runs: Vec<String>,
    opened: Vec<OpenedWindow>,
    agent: String,
    app: String,
    /// The agent process (0: unknown).
    pid: i32,
}

/// A done task no longer listed (`State::forgotten`).
pub(crate) struct Forgotten {
    agent: String,
    /// The agent process (0: unknown).
    pub(crate) pid: i32,
    runs: Vec<String>,
    ended: f64,
}

/// At most this many forgotten tasks are kept (the oldest go first).
const FORGOTTEN_MAX: usize = 256;

/// How long a done task stays listed (the app shows its end state meanwhile).
const LINGER: f64 = 2.5;
const LINGER_TABS: f64 = 30.0;
/// A gap between two calls longer than this is a new piece of work, not thinking time.
const THINK_MAX: f64 = 120.0;
/// The idle time a slow-thinking agent can stretch its task to, at most.
const IDLE_MAX: f64 = 90.0;

/// How long a task of an agent with no turn-end signal may go without a call before it
/// ends: the setting, stretched for a session that has been seen to take longer between
/// its calls (a model thinking for 15 s is not done after 10). `longest_gap` is the
/// longest pause seen between two calls of this session's work. With a turn-end hook
/// the setting is used as it is (the hook ends the task on time).
pub(crate) fn idle_for(setting: u32, longest_gap: f64, hook: bool) -> u32 {
    let base = setting.max(1) as f64;
    if hook || longest_gap <= 0.0 {
        return base as u32;
    }
    base.max((longest_gap * 1.5 + 5.0).min(IDLE_MAX)).ceil() as u32
}
/// Calls closer together than this count as working, not idle.
const BUSY: f64 = 1.5;

fn alive(pid: i32) -> bool {
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

/// Marks a task done, under the state lock: its leases are released and its runs leave it.
/// Returns `None` if it is unknown or already done. An idle end keeps the windows the agent
/// opened for its session's next task (it may still be using them).
fn mark_ended(st: &mut State, id: &str, why: EndReason) -> Option<Ended> {
    let t = st.tasks.get_mut(id)?;
    if t.info.state == TaskState::Done {
        return None;
    }
    t.info.state = TaskState::Done;
    t.info.ended = Some(journal::now());
    t.info.end_reason = Some(why);
    t.end_after_call = None;
    let listed = t.info.runs.clone();
    let mut opened = std::mem::take(&mut t.opened);
    let key = (t.info.agent.clone(), t.program_pid);
    let app = t.info.app.clone().unwrap_or_default();
    if why == EndReason::Idle && key.1 > 0 && !opened.is_empty() {
        st.carried
            .entry(key.clone())
            .or_default()
            .append(&mut opened);
    }
    // A connection that went on to a newer task keeps its windows and its copy.
    let runs: Vec<String> = listed
        .into_iter()
        .filter(|r| {
            st.runs
                .get(r)
                .is_none_or(|run| run.task.as_deref() == Some(id))
        })
        .collect();
    st.leases.retain(|_, l| !runs.contains(&l.run));
    for r in &runs {
        if let Some(run) = st.runs.get_mut(r) {
            run.task = None;
        }
    }
    Some(Ended {
        id: id.to_string(),
        why,
        runs,
        opened,
        agent: key.0,
        app,
        pid: key.1,
    })
}

/// What agent process `pid` left behind after its tasks ended, under the state lock: the
/// windows idle ends handed on (taken here), and always one entry for its clipboard copy.
pub(crate) fn leftovers(st: &mut State, pid: i32, why: EndReason) -> Vec<Ended> {
    if pid <= 0 {
        return Vec::new();
    }
    let keys: Vec<(String, i32)> = st.carried.keys().filter(|k| k.1 == pid).cloned().collect();
    let mut v: Vec<Ended> = keys
        .into_iter()
        .filter_map(|k| {
            let opened = st.carried.remove(&k)?;
            Some(Ended {
                id: String::new(),
                why,
                runs: Vec::new(),
                opened,
                agent: k.0,
                app: String::new(),
                pid,
            })
        })
        .collect();
    if v.is_empty() {
        v.push(Ended {
            id: String::new(),
            why,
            runs: Vec::new(),
            opened: Vec::new(),
            agent: String::new(),
            app: String::new(),
            pid,
        });
    }
    v
}

/// Holds agent process `pid` (under the state lock) if it isn't already: under the name of
/// its latest task and that task's id, so resuming that task releases it.
pub(crate) fn hold_process(st: &mut State, pid: i32) {
    if pid <= 0 || process_stopped(st, pid) {
        return;
    }
    let latest = st
        .tasks
        .values()
        .filter(|t| t.program_pid == pid)
        .max_by(|a, b| a.info.started.total_cmp(&b.info.started))
        .map(|t| (t.info.agent.clone(), t.info.id.clone()));
    let (agent, task) = latest
        .or_else(|| {
            st.forgotten
                .iter()
                .filter(|(_, f)| f.pid == pid)
                .max_by(|a, b| a.1.ended.total_cmp(&b.1.ended))
                .map(|(id, f)| (f.agent.clone(), id.clone()))
        })
        .or_else(|| {
            st.carried
                .keys()
                .find(|k| k.1 == pid)
                .map(|k| (k.0.clone(), String::new()))
        })
        .unwrap_or_default();
    st.stopped.insert((agent, pid), task);
}

/// The agent process `pid` is stopped (held until the user resumes it or it exits).
pub(crate) fn process_stopped(st: &State, pid: i32) -> bool {
    pid > 0 && st.stopped.keys().any(|(_, p)| *p == pid)
}

impl Runtime {
    /// Records which agent process a connection belongs to and whether it signals turn ends.
    /// A connection from an agent session the user stopped starts stopped.
    pub(crate) fn bind_run(&self, run: &str, program_pid: i32, hook: bool) {
        let stopped = {
            let mut st = self.inner.state.lock().unwrap();
            if !st.runs.contains_key(run) {
                return;
            }
            // Held by process, not by the name the agent reports (it could report another).
            let stopped = process_stopped(&st, program_pid);
            // This agent session's workspaces, unless another of its connections is
            // using them right now (then this one works in workspaces of its own).
            let agent = st.runs[run].info.agent.clone();
            let ns = (program_pid > 0).then(|| {
                let key = (agent, program_pid);
                let known = st.session_ns.get(&key).cloned();
                let in_use = known
                    .as_ref()
                    .is_some_and(|n| st.runs.iter().any(|(id, r)| id != run && r.ns == *n));
                match known {
                    Some(n) if !in_use => n,
                    Some(_) => format!("run:{run}"),
                    None => {
                        let n = format!("session:{}:{program_pid}", key.0);
                        st.session_ns.insert(key, n.clone());
                        n
                    }
                }
            });
            if let Some(r) = st.runs.get_mut(run) {
                if let Some(ns) = ns {
                    r.ns = ns;
                }
                r.program_pid = program_pid;
                r.hook = hook;
                if stopped {
                    r.info.state = RunState::Stopped;
                    r.info.last = "Stopped by you".into();
                }
            }
            stopped
        };
        if stopped {
            self.emit_runs();
        }
    }

    /// The bridge process behind a connection (its random token): a bridge that connects
    /// again works in the same workspaces as before.
    pub(crate) fn bind_bridge(&self, run: &str, token: &str) {
        if token.is_empty() {
            return;
        }
        let mut st = self.inner.state.lock().unwrap();
        let known = st.bridge_ns.get(token).cloned();
        let Some(r) = st.runs.get_mut(run) else {
            return;
        };
        match known {
            Some(ns) => r.ns = ns,
            None => {
                let ns = r.ns.clone();
                st.bridge_ns.insert(token.to_string(), ns);
            }
        }
        if st.bridge_ns.len() > 4096 {
            // Tokens of bridges long gone (their workspaces went with their connections).
            let State {
                runs, bridge_ns, ..
            } = &mut *st;
            bridge_ns.retain(|_, n| runs.values().any(|r| r.ns == *n));
        }
    }

    pub fn tasks(&self) -> Vec<TaskInfo> {
        let st = self.inner.state.lock().unwrap();
        let mut v: Vec<TaskInfo> = st.tasks.values().map(|t| t.info.clone()).collect();
        v.sort_by(|a, b| a.started.total_cmp(&b.started));
        v
    }

    pub(crate) fn emit_tasks(&self) {
        let tasks = self.tasks();
        self.emit(Event::Tasks { tasks });
    }

    /// A call starts: the run joins its agent session's open task, or starts one. A run that
    /// joins a paused task is paused too. A task told to end (its turn ended while a call was
    /// in flight) takes no new calls. Returns the task the call belongs to, for
    /// `task_end_call` (none for a stopped run, or a run of a stopped agent process).
    pub(crate) fn task_begin_call(&self, run: &str) -> Option<String> {
        let settings = self.settings();
        let mut paused = false;
        let mut held = false;
        let tid = {
            let mut st = self.inner.state.lock().unwrap();
            let r = st.runs.get(run)?;
            if r.info.state == RunState::Stopped {
                return None;
            }
            // A connection of a stopped agent process (opened before Stop, under any name).
            if process_stopped(&st, r.program_pid) {
                if let Some(r) = st.runs.get_mut(run) {
                    r.info.state = RunState::Stopped;
                    r.info.last = "Stopped by you".into();
                }
                held = true;
                None
            } else {
                Some(self.join_task(&mut st, run, &settings, &mut paused))
            }
        };
        if held {
            self.inner.cv.notify_all();
            self.emit_runs();
            return None;
        }
        if paused {
            self.emit_runs();
        }
        self.emit_tasks();
        tid
    }

    /// `task_begin_call` under the state lock, for a run that may act.
    fn join_task(
        &self,
        st: &mut State,
        run: &str,
        settings: &crate::Settings,
        paused: &mut bool,
    ) -> String {
        let r = &st.runs[run];
        let (agent, program, color, ppid, hook) = (
            r.info.agent.clone(),
            r.info.program.clone(),
            r.info.color,
            r.program_pid,
            r.hook,
        );
        let now = journal::now();
        let open = |t: &Task| t.info.state != TaskState::Done && t.end_after_call.is_none();
        let existing = r.task.clone().filter(|t| st.tasks.get(t).is_some_and(open));
        // Another connection of the same agent process (agents that connect per call).
        let existing = existing.or_else(|| {
            st.tasks
                .values()
                .find(|t| open(t) && t.info.agent == agent && ppid > 0 && t.program_pid == ppid)
                .map(|t| t.info.id.clone())
        });
        // How this session paces its calls: the gap since its last one counts as
        // thinking time when it is short enough to be the same piece of work.
        let setting = if hook {
            settings.agents.hooked_idle_end_seconds
        } else {
            settings.agents.idle_end_seconds
        };
        let longest_gap = if ppid > 0 {
            let p = st.pace.entry((agent.clone(), ppid)).or_insert((0.0, 0.0));
            let gap = now - p.0;
            if p.0 > 0.0 && gap > BUSY && gap < THINK_MAX {
                p.1 = p.1.max(gap);
            }
            p.1
        } else {
            0.0
        };
        let id = match existing {
            Some(id) => {
                if let Some(t) = st.tasks.get_mut(&id) {
                    t.info.idle_end_seconds = idle_for(setting, longest_gap, hook);
                }
                id
            }
            None => {
                let id = format!(
                    "t{}",
                    self.inner
                        .seq
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                );
                let idle = idle_for(setting, longest_gap, hook);
                let opened = if ppid > 0 {
                    st.carried
                        .remove(&(agent.clone(), ppid))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                st.tasks.insert(
                    id.clone(),
                    Task {
                        info: TaskInfo {
                            id: id.clone(),
                            agent,
                            program,
                            color,
                            started: now,
                            last_call: now,
                            state: TaskState::Working,
                            runs: Vec::new(),
                            app: None,
                            bundle_id: None,
                            window_title: None,
                            pid: None,
                            window_id: None,
                            last: "Starting".into(),
                            actions: 0,
                            ended: None,
                            end_reason: None,
                            left_open: Vec::new(),
                            closed: Vec::new(),
                            idle_end_seconds: idle.max(1),
                            paused: false,
                            tokens: 0,
                            tabs_open: 0,
                        },
                        program_pid: ppid,
                        in_flight: 0,
                        opened,
                        end_after_call: None,
                    },
                );
                id
            }
        };
        if let Some(t) = st.tasks.get_mut(&id) {
            t.in_flight += 1;
            t.info.last_call = now;
            t.info.state = TaskState::Working;
            if !t.info.runs.iter().any(|x| x == run) {
                t.info.runs.push(run.to_string());
            }
            *paused = t.info.paused;
        }
        if let Some(r) = st.runs.get_mut(run) {
            r.task = Some(id.clone());
            *paused &= r.info.state == RunState::Active;
            if *paused {
                r.info.state = RunState::Paused;
            }
        }
        id
    }

    /// A call of task `tid` (what `task_begin_call` returned) finished: the task takes the
    /// run's latest window and step. A task whose turn ended meanwhile ends once no call is
    /// in flight, unless the user paused it.
    /// Adds to the task's token estimate (see `TaskInfo::tokens`).
    pub(crate) fn task_add_tokens(&self, tid: Option<&str>, tokens: u64) {
        let Some(tid) = tid else { return };
        if let Some(t) = self.inner.state.lock().unwrap().tasks.get_mut(tid) {
            t.info.tokens += tokens;
        }
    }

    pub(crate) fn task_end_call(&self, run: &str, tid: Option<&str>) {
        let Some(tid) = tid else { return };
        let ended = {
            let mut st = self.inner.state.lock().unwrap();
            let info = st.runs.get(run).map(|r| r.info.clone());
            let mut end = None;
            if let Some(r) = st.runs.get(run)
                && r.program_pid > 0
            {
                let key = (r.info.agent.clone(), r.program_pid);
                st.pace.entry(key).or_insert((0.0, 0.0)).0 = journal::now();
            }
            if let Some(t) = st.tasks.get_mut(tid)
                && t.info.state != TaskState::Done
            {
                t.in_flight = t.in_flight.saturating_sub(1);
                t.info.last_call = journal::now();
                if let Some(info) = info {
                    if info.app.is_some() {
                        t.info.app = info.app;
                        t.info.bundle_id = info.bundle_id;
                        t.info.window_title = info.window_title;
                        t.info.pid = info.pid;
                        t.info.window_id = info.window_id;
                    }
                    t.info.last = info.last;
                    t.info.actions = t.info.actions.max(info.actions);
                }
                if t.in_flight == 0 && !t.info.paused {
                    end = t.end_after_call;
                }
            }
            end.and_then(|why| mark_ended(&mut st, tid, why))
        };
        self.after_end(ended.into_iter().collect());
        self.emit_tasks();
    }

    /// Remembers a window the agent opened, for the end (`clean_up`).
    pub(crate) fn task_opened_window(&self, run: &str, w: OpenedWindow) {
        let mut st = self.inner.state.lock().unwrap();
        let Some(tid) = st.runs.get(run).and_then(|r| r.task.clone()) else {
            return;
        };
        if let Some(t) = st.tasks.get_mut(&tid) {
            t.opened.push(w);
        }
    }

    /// The agent process `pid` says its turn ended: ends its open tasks (a task with a call
    /// in flight ends when that call returns) and cleans up what its tasks that ended idle
    /// left (their windows, an agent copy on the clipboard). Returns how many tasks.
    ///
    /// Tasks are known by agent process, not by session: a host that runs several sessions
    /// in one process ends all of them here, since the hook can't say which session it is.
    /// A session with a call in flight is never cut short.
    pub fn turn_ended(&self, pid: i32) -> u32 {
        if pid <= 0 {
            return 0;
        }
        let mut count = 0;
        let mut ended = Vec::new();
        {
            let mut st = self.inner.state.lock().unwrap();
            let ids: Vec<String> = st
                .tasks
                .values()
                .filter(|t| t.info.state != TaskState::Done && t.program_pid == pid)
                // A paused task stays paused across the agent's turns, until the user resumes it.
                .filter(|t| !t.info.paused)
                .map(|t| t.info.id.clone())
                .collect();
            for id in &ids {
                count += 1;
                if let Some(t) = st.tasks.get_mut(id)
                    && t.in_flight > 0
                {
                    t.end_after_call = Some(EndReason::TurnEnded);
                    continue;
                }
                ended.extend(mark_ended(&mut st, id, EndReason::TurnEnded));
            }
            // Windows and a copy of this process's tasks that ended idle, with no task since.
            ended.extend(leftovers(&mut st, pid, EndReason::TurnEnded));
        }
        self.after_end(ended);
        count
    }

    /// Ends a task and cleans up after it (the cleanup on its own thread).
    pub(crate) fn end_task(&self, id: &str, why: EndReason) {
        let ended = mark_ended(&mut self.inner.state.lock().unwrap(), id, why);
        self.after_end(ended.into_iter().collect());
    }

    /// After tasks were marked done: wakes waiters, tells the app, and cleans up after them
    /// on another thread (window checks can take a second per hung app, and Stop must not wait).
    pub(crate) fn after_end(&self, ended: Vec<Ended>) {
        if ended.is_empty() {
            return;
        }
        self.inner.cv.notify_all();
        self.emit_tasks();
        for e in ended {
            // Its tabs are no longer debugged while it rests (they stay open).
            for r in &e.runs {
                self.release_tabs(self.inner.web.idle(&self.ns(r)));
            }
            let rt = self.clone();
            let _ = std::thread::Builder::new()
                .name("anycu-task-end".into())
                .spawn(move || rt.clean_up(e));
        }
    }

    /// Puts the user's clipboard back, closes the blank windows and the browser windows the agent
    /// opened, names the ones that stay, and logs the end. After an idle end, only logs it.
    fn clean_up(&self, e: Ended) {
        let (mut closed, mut left) = (Vec::new(), Vec::new());
        let mut tabs_open = 0;
        if e.why != EndReason::Idle {
            // Tabs the agent opened: closed when the user chose that, else counted for the preview.
            let close = self.settings().browsers.close_tabs_at_end;
            for n in self.task_sessions(&e.agent, e.pid, &e.runs) {
                if close {
                    crate::tools::web::close_opened(self, &n);
                } else {
                    tabs_open += crate::tools::web::open_count(self, &n) as u32;
                }
            }
            // An agent's copy left on the clipboard: put the user's back.
            self.restore_clip_after(&e);
            // Windows it opened: close the blank ones, name the others.
            let close_blank = self.settings().agents.close_blank_windows;
            let close_own = self.settings().browsers.close_own_window_at_end;
            for w in &e.opened {
                // A window already closed is not listed.
                if let Some((title, blank)) = self.inner.engine.window_summary(w.pid, w.window_id) {
                    let name = if title.is_empty() {
                        w.app.clone()
                    } else {
                        format!("{} — {title}", w.app)
                    };
                    // Only a window `open_window` created (the engine's own record, made
                    // when it appeared): while it shows nothing, or an agent's own browser
                    // window the user has no part in.
                    let created = self.inner.engine.created_window(w.pid, w.window_id);
                    let engine = &self.inner.engine;
                    if (blank && close_blank && created && engine.close_window(w.pid, w.window_id))
                        || (w.browser
                            && close_own
                            && created
                            && engine.close_own_window(w.pid, w.window_id))
                    {
                        closed.push(name);
                    } else {
                        // Left for the user: back where it was, not at the screen edge.
                        if w.browser && close_own {
                            engine.disown(w.pid, w.window_id);
                        } else {
                            engine.unpark(w.pid, w.window_id);
                        }
                        left.push(name);
                    }
                }
            }
        }
        if e.id.is_empty() && closed.is_empty() && left.is_empty() {
            return;
        }
        let mut tokens = 0;
        {
            let mut st = self.inner.state.lock().unwrap();
            if let Some(t) = st.tasks.get_mut(&e.id) {
                t.info.closed = closed;
                t.info.left_open = left.clone();
                t.info.tabs_open = tabs_open;
                tokens = t.info.tokens;
            }
        }
        let why_text = match e.why {
            EndReason::TurnEnded => "its turn ended",
            EndReason::Idle => "no calls for a while",
            EndReason::AgentQuit => "the agent quit",
            EndReason::Stopped => "you stopped it",
        };
        let mut summary = format!("Task ended ({why_text})");
        if !left.is_empty() {
            summary.push_str(&format!("; left open: {}", left.join(", ")));
        }
        if tokens > 0 {
            summary.push_str(&format!(
                "; about {} sent to the agent",
                anycu_engine::counted(tokens, "token")
            ));
        }
        self.log("", &e.agent, &e.app, "task", &summary, "info", None);
        self.emit_tasks();
    }

    /// Puts the user's clipboard back after `e` (not an idle end) if the agent copy on it was
    /// made by a run of that task, or by any connection of that agent process that is stopped
    /// or no longer working (at a turn end, a paused task or a call still in flight keeps it).
    fn restore_clip_after(&self, e: &Ended) {
        let Some(owner) = self.clip_owner() else {
            return;
        };
        let done = e.runs.contains(&owner)
            || (e.pid > 0 && {
                let st = self.inner.state.lock().unwrap();
                st.runs.get(&owner).is_some_and(|r| {
                    r.program_pid == e.pid
                        && (e.why != EndReason::TurnEnded
                            || r.info.state == RunState::Stopped
                            || r.task
                                .as_ref()
                                .and_then(|t| st.tasks.get(t))
                                .is_none_or(|t| t.info.state == TaskState::Done))
                })
            });
        if done {
            self.restore_clip_of(&owner);
        }
    }

    /// One tick of the task clock: tasks of agents that quit end (even mid-call: their calls
    /// still waiting are refused), idle tasks end; done tasks are removed after their end
    /// state was shown. Stopped sessions of processes that are gone are forgotten; what they
    /// left (carried windows, an agent copy on the clipboard) is cleaned up.
    pub(crate) fn tick_tasks(&self) {
        let now = journal::now();
        let mut ended = Vec::new();
        let mut changed = false;
        let mut runs_changed = false;
        let owner = self.clip_owner();
        {
            let mut st = self.inner.state.lock().unwrap();
            self.inner.engine.set_touch_active(
                st.tasks.values().any(|t| t.info.state != TaskState::Done),
                !st.carried.is_empty(),
            );
            // Agent processes that are gone and left something behind.
            let mut gone: Vec<i32> = Vec::new();
            let expired: Vec<String> = st
                .tasks
                .values()
                .filter(|t| {
                    // A task that left tabs open stays longer: its end state has the button that closes them.
                    t.info.state == TaskState::Done
                        && now - t.info.ended.unwrap_or(now)
                            >= if t.info.tabs_open > 0 {
                                LINGER_TABS
                            } else {
                                LINGER
                            }
                })
                .map(|t| t.info.id.clone())
                .collect();
            for id in &expired {
                if let Some(t) = st.tasks.remove(id) {
                    st.forgotten.insert(
                        id.clone(),
                        Forgotten {
                            agent: t.info.agent,
                            pid: t.program_pid,
                            runs: t.info.runs,
                            ended: t.info.ended.unwrap_or(now),
                        },
                    );
                }
            }
            changed |= !expired.is_empty();
            // Forgotten tasks stay while their process or one of their connections lives.
            let State {
                runs, forgotten, ..
            } = &mut *st;
            forgotten.retain(|_, f| alive(f.pid) || f.runs.iter().any(|r| runs.contains_key(r)));
            while st.forgotten.len() > FORGOTTEN_MAX {
                let Some(oldest) = st
                    .forgotten
                    .iter()
                    .min_by(|a, b| a.1.ended.total_cmp(&b.1.ended))
                    .map(|(id, _)| id.clone())
                else {
                    break;
                };
                st.forgotten.remove(&oldest);
            }
            st.stopped.retain(|k, _| alive(k.1));
            st.pace.retain(|k, _| alive(k.1));
            // Workspaces of agent processes that are gone, with no connection left.
            let dead: Vec<(String, i32)> = st
                .session_ns
                .iter()
                .filter(|(k, n)| !alive(k.1) && !st.runs.values().any(|r| r.ns == **n))
                .map(|(k, _)| k.clone())
                .collect();
            for k in dead {
                if let Some(n) = st.session_ns.remove(&k) {
                    self.inner.engine.scoped(&n).forget_workspaces();
                    self.release_tabs(self.inner.web.forget(&n));
                }
            }
            for k in st.carried.keys() {
                if !alive(k.1) && !gone.contains(&k.1) {
                    gone.push(k.1);
                }
            }
            if let Some(r) = owner.as_ref().and_then(|o| st.runs.get(o))
                && r.program_pid > 0
                && !alive(r.program_pid)
                && !gone.contains(&r.program_pid)
            {
                gone.push(r.program_pid);
            }
            let ids: Vec<String> = st.tasks.keys().cloned().collect();
            for id in &ids {
                let t = &st.tasks[id];
                if t.info.state == TaskState::Done {
                    continue;
                }
                let quiet = now - t.info.last_call;
                let t_pid = t.program_pid;
                if t_pid > 0 && !alive(t_pid) {
                    // Nobody is waiting for its calls: those blocked on an approval or a
                    // pause return now, refused, instead of acting later.
                    let runs = t.info.runs.clone();
                    for r in &runs {
                        if let Some(run) = st.runs.get_mut(r) {
                            run.info.state = RunState::Stopped;
                            run.info.last = "The agent quit".into();
                            runs_changed = true;
                        }
                    }
                    for p in st.approvals.values_mut() {
                        if runs.contains(&p.info.run) && p.answer.is_none() {
                            p.answer = Some(Answer::Deny);
                        }
                    }
                    ended.extend(mark_ended(&mut st, id, EndReason::AgentQuit));
                    if !gone.contains(&t_pid) {
                        gone.push(t_pid);
                    }
                } else if t.in_flight > 0 || t.info.paused {
                    // A paused task stays (and stays paused) until the user resumes it.
                    continue;
                } else if quiet >= t.info.idle_end_seconds as f64 {
                    ended.extend(mark_ended(&mut st, id, EndReason::Idle));
                } else if quiet >= BUSY && t.info.state == TaskState::Working {
                    if let Some(t) = st.tasks.get_mut(id) {
                        t.info.state = TaskState::Idle;
                    }
                    changed = true;
                }
            }
            for pid in gone {
                ended.extend(leftovers(&mut st, pid, EndReason::AgentQuit));
            }
        }
        if runs_changed {
            self.inner.cv.notify_all();
            self.emit_runs();
        }
        changed &= ended.is_empty();
        self.after_end(ended);
        if changed {
            self.emit_tasks();
        }
    }

    /// Pauses every run of a task; connections that join it later wait too. A turn end
    /// already signalled is dropped: the task stays until the user resumes it.
    pub fn pause_task(&self, id: &str) -> bool {
        {
            let mut st = self.inner.state.lock().unwrap();
            let Some(t) = st
                .tasks
                .get_mut(id)
                .filter(|t| t.info.state != TaskState::Done)
            else {
                return false;
            };
            t.info.paused = true;
            t.end_after_call = None;
            let runs = t.info.runs.clone();
            for r in &runs {
                if let Some(r) = st.runs.get_mut(r)
                    && r.info.state != RunState::Stopped
                {
                    r.info.state = RunState::Paused;
                }
            }
        }
        self.inner.cv.notify_all();
        self.emit_runs();
        self.emit_tasks();
        true
    }

    /// Resumes a paused or stopped task: its runs, and its agent process (every connection
    /// the stop held, whatever name it gave, and its new ones). Works after a stopped task is
    /// no longer listed (by the id it had).
    pub fn resume_task(&self, id: &str) -> bool {
        self.inner.engine.invalidate_all();
        let found = {
            let mut st = self.inner.state.lock().unwrap();
            let mut pids: Vec<i32> = st
                .stopped
                .iter()
                .filter(|(_, t)| t.as_str() == id)
                .map(|(k, _)| k.1)
                .collect();
            let mut runs = Vec::new();
            let mut found = false;
            if let Some(t) = st.tasks.get_mut(id) {
                found = true;
                t.info.paused = false;
                runs = t.info.runs.clone();
                if t.program_pid > 0 {
                    pids.push(t.program_pid);
                }
            }
            let before = st.stopped.len();
            st.stopped.retain(|k, _| !pids.contains(&k.1));
            found |= st.stopped.len() != before;
            for r in st.runs.values_mut() {
                let resume = if runs.contains(&r.info.id) {
                    matches!(r.info.state, RunState::Paused | RunState::Stopped)
                } else {
                    // Held by the process stop.
                    r.program_pid > 0
                        && pids.contains(&r.program_pid)
                        && r.info.state == RunState::Stopped
                };
                if resume {
                    r.info.state = RunState::Active;
                }
            }
            found
        };
        self.inner.cv.notify_all();
        self.emit_runs();
        self.emit_tasks();
        found
    }

    /// Stops a task: every run of it, and its agent process (every connection it has open or
    /// opens later), until the user resumes it or the agent process exits.
    pub fn stop_task(&self, id: &str) -> bool {
        let Some(agent) = self.stop_task_quietly(id) else {
            return false;
        };
        self.log(
            "",
            &agent,
            "",
            "stop",
            "You stopped this agent",
            "stopped",
            None,
        );
        true
    }

    /// `stop_task` without the log line (Stop all logs once). Returns the task's agent.
    /// Also after the task ended (idle), even once it is no longer listed: the process is
    /// held and what it left is cleaned up.
    pub(crate) fn stop_task_quietly(&self, id: &str) -> Option<String> {
        let (agent, runs, pid) = {
            let mut st = self.inner.state.lock().unwrap();
            let (key, runs) = if let Some(t) = st.tasks.get(id) {
                ((t.info.agent.clone(), t.program_pid), t.info.runs.clone())
            } else {
                let f = st.forgotten.get(id)?;
                ((f.agent.clone(), f.pid), f.runs.clone())
            };
            if key.1 > 0 {
                st.stopped.insert(key.clone(), id.to_string());
            }
            (key.0, runs, key.1)
        };
        let pids: Vec<i32> = (pid > 0).then_some(pid).into_iter().collect();
        self.stop_runs(&runs, &pids);
        // No connection open right now (an agent that connects for every call).
        self.end_task(id, EndReason::Stopped);
        Some(agent)
    }

    /// Pauses the task and brings its app to the front so the user can work in it.
    pub fn take_over_task(&self, id: &str) -> bool {
        let pid = {
            let st = self.inner.state.lock().unwrap();
            st.tasks.get(id).and_then(|t| t.info.pid)
        };
        let ok = self.pause_task(id);
        if ok && let Some(pid) = pid {
            self.inner.engine.bring_to_front(pid);
        }
        ok
    }

    /// Runs the task clock on a background thread for as long as the runtime lives.
    pub(crate) fn start_task_clock(&self) {
        let weak = Arc::downgrade(&self.inner);
        let _ = std::thread::Builder::new()
            .name("anycu-tasks".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(500));
                    let Some(inner) = weak.upgrade() else { return };
                    Runtime { inner }.tick_tasks();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lease;
    use crate::tests::until;
    use std::time::Instant;

    fn rt() -> Runtime {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("us-tasks-{}-{n}", std::process::id()));
        // (An earlier process may have had this id.)
        let _ = std::fs::remove_dir_all(&dir);
        Runtime::new_unsigned(&dir)
    }

    /// A connection from agent process `pid`, with or without a turn-end hook.
    fn connect(rt: &Runtime, agent: &str, pid: i32, hook: bool) -> String {
        let r = rt.start_run(agent, "test");
        rt.bind_run(&r, pid, hook);
        r
    }

    fn call(rt: &Runtime, run: &str) {
        let t = rt.task_begin_call(run);
        rt.task_end_call(run, t.as_deref());
    }

    fn open(rt: &Runtime) -> Vec<TaskInfo> {
        rt.tasks()
            .into_iter()
            .filter(|t| t.state != TaskState::Done)
            .collect()
    }

    /// Lets `secs` pass for every task, without waiting for them.
    fn pass(rt: &Runtime, secs: f64) {
        for t in rt.inner.state.lock().unwrap().tasks.values_mut() {
            t.info.last_call -= secs;
            t.info.ended = t.info.ended.map(|e| e - secs);
        }
    }

    /// A process id that is alive for the test (this test process).
    fn me() -> i32 {
        std::process::id() as i32
    }

    /// A model that thinks longer than the idle setting between calls keeps its task: the
    /// first time it is cut short teaches the session's pace.
    #[test]
    fn idle_end_stretches_to_the_agents_pace() {
        // No pace known, or a hook that ends tasks on time: the setting as it is.
        assert_eq!(idle_for(10, 0.0, false), 10);
        assert_eq!(idle_for(120, 40.0, true), 120);
        // 12 s between calls: 23 s of quiet before the task ends.
        assert_eq!(idle_for(10, 12.0, false), 23);
        // Never shorter than the setting, never longer than the cap.
        assert_eq!(idle_for(10, 2.0, false), 10);
        assert_eq!(idle_for(10, 110.0, false), 90);
        assert_eq!(idle_for(100, 110.0, false), 100);
    }

    #[test]
    fn connections_of_one_agent_process_are_one_task() {
        let rt = rt();
        // An agent that connects for every call (113 runs for one task in the activity log).
        for _ in 0..3 {
            let r = connect(&rt, "Dsh", me(), false);
            call(&rt, &r);
            rt.end_run(&r);
        }
        let t = open(&rt);
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!(t[0].runs.len(), 3);
        // Another agent is another task.
        let other = connect(&rt, "Claude Code", me(), false);
        call(&rt, &other);
        assert_eq!(open(&rt).len(), 2);
    }

    #[test]
    fn turn_end_ends_only_that_agent_process() {
        let rt = rt();
        let codex = connect(&rt, "Codex", me(), true);
        call(&rt, &codex);
        // Another session (another process): spawn one that stays alive meanwhile.
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let claude = connect(&rt, "Claude Code", child.id() as i32, true);
        call(&rt, &claude);
        assert_eq!(rt.turn_ended(me()), 1);
        let t = rt.tasks();
        let c = t.iter().find(|t| t.agent == "Codex").unwrap();
        assert_eq!(
            (c.state, c.end_reason),
            (TaskState::Done, Some(EndReason::TurnEnded))
        );
        assert!(open(&rt).iter().any(|t| t.agent == "Claude Code"));
        // The connection stays open: the next call is a new task.
        call(&rt, &codex);
        let open_now = open(&rt);
        assert_eq!(open_now.iter().filter(|t| t.agent == "Codex").count(), 1);
        assert_ne!(
            open_now.iter().find(|t| t.agent == "Codex").unwrap().id,
            c.id
        );
        // Unknown process: nothing ends.
        assert_eq!(rt.turn_ended(0), 0);
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn idle_end_and_end_state_linger() {
        let rt = rt();
        rt.update_settings(|s| s.agents.idle_end_seconds = 60);
        let r = connect(&rt, "Agent", me(), false);
        call(&rt, &r);
        assert_eq!(open(&rt)[0].idle_end_seconds, 60);
        pass(&rt, 60.0);
        rt.tick_tasks();
        let t = rt.tasks();
        assert_eq!(t.len(), 1);
        assert_eq!(
            (t[0].state, t[0].end_reason),
            (TaskState::Done, Some(EndReason::Idle))
        );
        // Shown as the end state for a moment, then gone.
        pass(&rt, LINGER);
        rt.tick_tasks();
        assert!(rt.tasks().is_empty());
    }

    #[test]
    fn a_call_in_flight_never_idles_out_and_hooks_wait_longer() {
        let rt = rt();
        rt.update_settings(|s| {
            s.agents.idle_end_seconds = 30;
            s.agents.hooked_idle_end_seconds = 60;
        });
        let r = connect(&rt, "Agent", me(), false);
        let t = rt.task_begin_call(&r); // e.g. waiting for an approval
        pass(&rt, 30.0);
        rt.tick_tasks();
        assert_eq!(open(&rt).len(), 1);
        rt.task_end_call(&r, t.as_deref());
        let h = connect(&rt, "Hooked", me(), true);
        call(&rt, &h);
        let hooked = open(&rt).into_iter().find(|t| t.agent == "Hooked").unwrap();
        assert_eq!(hooked.idle_end_seconds, 60);
    }

    #[test]
    fn task_end_releases_leases_and_stop_ends_the_task() {
        let rt = rt();
        let r = connect(&rt, "Agent", me(), false);
        call(&rt, &r);
        rt.inner.state.lock().unwrap().leases.insert(
            (1, 7),
            Lease {
                run: r.clone(),
                last: Instant::now(),
            },
        );
        rt.stop_run(&r);
        let t = rt.tasks();
        assert_eq!(t[0].end_reason, Some(EndReason::Stopped));
        assert!(rt.inner.state.lock().unwrap().leases.is_empty());
        // A stopped connection starts no new task.
        call(&rt, &r);
        assert!(open(&rt).is_empty());
    }

    #[test]
    fn an_agent_that_quit_ends_its_task() {
        let rt = rt();
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id() as i32;
        child.wait().unwrap();
        let r = connect(&rt, "Agent", pid, true);
        call(&rt, &r);
        rt.tick_tasks();
        assert_eq!(rt.tasks()[0].end_reason, Some(EndReason::AgentQuit));
    }

    #[test]
    fn stop_marks_every_run_stopped_before_any_task_ends() {
        let rt = rt();
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let a = connect(&rt, "A", me(), false);
        let b = connect(&rt, "B", child.id() as i32, false);
        call(&rt, &a);
        call(&rt, &b);
        // What the runs looked like whenever a stopped task was announced.
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (rt2, seen2) = (rt.clone(), seen.clone());
        rt.set_listener(Some(Arc::new(move |e: &Event| {
            if let Event::Tasks { tasks } = e
                && tasks
                    .iter()
                    .any(|t| t.end_reason == Some(EndReason::Stopped))
            {
                seen2
                    .lock()
                    .unwrap()
                    .extend(rt2.runs().into_iter().map(|r| r.state));
            }
        })));
        rt.stop_all();
        let seen = seen.lock().unwrap().clone();
        assert!(!seen.is_empty());
        assert!(seen.iter().all(|s| *s == RunState::Stopped), "{seen:?}");
        assert!(rt.gate(&a).is_err() && rt.gate(&b).is_err());
        rt.set_listener(None);
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn an_agent_that_quit_mid_call_ends_its_task_and_its_waiting_call() {
        let rt = rt();
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id() as i32;
        child.wait().unwrap();
        let r = connect(&rt, "Agent", pid, true);
        rt.task_begin_call(&r); // the call waits for an approval
        let (shown, card) = std::sync::mpsc::channel();
        rt.set_listener(Some(Arc::new(move |e: &Event| {
            if let Event::Approval { .. } = e {
                let _ = shown.send(());
            }
        })));
        let info = rt.run_info(&r).unwrap();
        let rt2 = rt.clone();
        let h = std::thread::spawn(move || {
            let t = Instant::now();
            let a = rt2.ask(
                &info,
                "Notes",
                "com.apple.Notes",
                crate::AskKind::Risky { critical: None },
                "t",
                "d",
                false,
            );
            (a.0, t.elapsed())
        });
        card.recv().unwrap();
        rt.tick_tasks();
        let (answer, took) = h.join().unwrap();
        assert_eq!(answer, Answer::Deny);
        // (Unanswered, the card would stay for five minutes.)
        assert!(took < Duration::from_secs(60), "{took:?}");
        assert_eq!(rt.tasks()[0].end_reason, Some(EndReason::AgentQuit));
        assert!(rt.gate(&r).is_err());
        rt.set_listener(None);
    }

    #[test]
    fn turn_end_waits_for_the_call_in_flight() {
        let rt = rt();
        let r = connect(&rt, "Codex", me(), true);
        let tid = rt.task_begin_call(&r);
        rt.inner.state.lock().unwrap().leases.insert(
            (1, 7),
            Lease {
                run: r.clone(),
                last: Instant::now(),
            },
        );
        assert_eq!(rt.turn_ended(me()), 1);
        // The call keeps its task and its window until it returns.
        assert_eq!(open(&rt).len(), 1);
        assert_eq!(rt.inner.state.lock().unwrap().leases.len(), 1);
        rt.task_end_call(&r, tid.as_deref());
        let t = rt.tasks();
        assert_eq!(
            (t[0].state, t[0].end_reason),
            (TaskState::Done, Some(EndReason::TurnEnded))
        );
        assert!(rt.inner.state.lock().unwrap().leases.is_empty());
    }

    #[test]
    fn idle_end_keeps_the_agents_window_and_copy() {
        let rt = rt();
        rt.update_settings(|s| s.agents.idle_end_seconds = 60);
        let r = connect(&rt, "Agent", me(), false);
        let t1 = rt.task_begin_call(&r);
        let w = OpenedWindow {
            pid: 1,
            window_id: 9,
            app: "Chrome".into(),
            browser: true,
        };
        rt.task_opened_window(&r, w.clone());
        rt.set_clip_owner(Some(r.clone())); // the agent copied
        rt.task_end_call(&r, t1.as_deref());
        pass(&rt, 60.0); // the model is thinking
        rt.tick_tasks();
        assert_eq!(rt.tasks()[0].end_reason, Some(EndReason::Idle));
        std::thread::sleep(Duration::from_millis(200)); // cleanup thread
        assert_eq!(rt.clip_owner(), Some(r.clone()));
        // The session's next task takes the window, to close it if blank when its turn ends.
        let t2 = rt.task_begin_call(&r);
        {
            let mut st = rt.inner.state.lock().unwrap();
            let tid = st.runs[&r].task.clone().unwrap();
            let t = st.tasks.get_mut(&tid).unwrap();
            assert_eq!(t.opened, vec![w]);
            t.opened.clear(); // not a real window
        }
        rt.task_end_call(&r, t2.as_deref());
        rt.set_clip_owner(None);
    }

    #[test]
    fn stop_holds_an_agent_that_connects_for_every_call() {
        let rt = rt();
        let r = connect(&rt, "Dsh", me(), false);
        call(&rt, &r);
        rt.end_run(&r);
        let id = open(&rt)[0].id.clone();
        let cmd = |c: &str, id: &str| -> serde_json::Value {
            serde_json::from_str(&rt.command(&serde_json::json!({"cmd": c, "id": id}).to_string()))
                .unwrap()
        };
        assert_eq!(cmd("stop_task", &id)["ok"], true);
        assert_eq!(rt.tasks()[0].end_reason, Some(EndReason::Stopped));
        // Its next connection is stopped and starts no task.
        let r2 = connect(&rt, "Dsh", me(), false);
        assert_eq!(rt.run_info(&r2).unwrap().state, RunState::Stopped);
        assert_eq!(rt.gate(&r2), Err(crate::STOPPED.to_string()));
        call(&rt, &r2);
        assert!(open(&rt).is_empty());
        // Held by process: the same process under another name is held too.
        let o = connect(&rt, "Other", me(), false);
        assert_eq!(rt.gate(&o), Err(crate::STOPPED.to_string()));
        // Resumed by the task's id, also once it is no longer listed.
        pass(&rt, LINGER);
        rt.tick_tasks();
        assert!(rt.tasks().iter().all(|t| t.id != id));
        assert_eq!(cmd("resume_task", &id)["ok"], true);
        assert_eq!(rt.run_info(&r2).unwrap().state, RunState::Active);
        assert!(rt.gate(&o).is_ok());
        let r3 = connect(&rt, "Dsh", me(), false);
        assert!(rt.gate(&r3).is_ok());
        // Stopping a connection also holds its session; resuming that connection frees it.
        rt.stop_run(&r3);
        let r4 = connect(&rt, "Dsh", me(), false);
        assert_eq!(rt.run_info(&r4).unwrap().state, RunState::Stopped);
        rt.resume_run(&r4);
        assert!(rt.gate(&connect(&rt, "Dsh", me(), false)).is_ok());
        assert_eq!(cmd("stop_task", "nope")["ok"], false);
    }

    #[test]
    fn pause_task_holds_runs_that_join_later() {
        let rt = rt();
        let a = connect(&rt, "Dsh", me(), false);
        let ta = rt.task_begin_call(&a);
        let id = open(&rt)[0].id.clone();
        assert!(rt.pause_task(&id));
        assert_eq!(rt.run_info(&a).unwrap().state, RunState::Paused);
        let b = connect(&rt, "Dsh", me(), false);
        let tb = rt.task_begin_call(&b);
        assert_eq!(tb, ta);
        assert_eq!(rt.run_info(&b).unwrap().state, RunState::Paused);
        assert_eq!(open(&rt).len(), 1);
        assert!(open(&rt)[0].paused);
        assert!(rt.resume_task(&id));
        assert!(!open(&rt)[0].paused);
        assert!(rt.gate(&a).is_ok() && rt.gate(&b).is_ok());
        assert!(rt.take_over_task(&id));
        assert_eq!(rt.run_info(&b).unwrap().state, RunState::Paused);
        rt.resume_task(&id);
        rt.task_end_call(&a, ta.as_deref());
        rt.task_end_call(&b, tb.as_deref());
    }

    /// A process that is already gone (its pid is not reused while the test runs).
    fn gone_pid() -> i32 {
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id() as i32;
        child.wait().unwrap();
        pid
    }

    /// A window the agent opened in an app that is gone (cleanup finds nothing to close).
    fn window(pid: i32) -> OpenedWindow {
        OpenedWindow {
            pid,
            window_id: 9,
            app: "Chrome".into(),
            browser: true,
        }
    }

    /// Lets the cleanup threads run, where nothing may change (`until` waits for what must).
    fn settle() {
        std::thread::sleep(Duration::from_millis(300));
    }

    #[test]
    fn stop_holds_connections_the_process_opened_before_the_stop() {
        let rt = rt();
        let a = connect(&rt, "Dsh", me(), false);
        call(&rt, &a);
        let id = open(&rt)[0].id.clone();
        // Bound before the stop, not in the task yet, under the same and another name.
        let b = connect(&rt, "Dsh", me(), false);
        let c = connect(&rt, "Other", me(), false);
        assert!(rt.stop_task(&id));
        for r in [&a, &b, &c] {
            assert_eq!(rt.run_info(r).unwrap().state, RunState::Stopped, "{r}");
            assert_eq!(rt.gate(r), Err(crate::STOPPED.to_string()));
        }
        assert_eq!(rt.task_begin_call(&b), None);
        assert!(open(&rt).is_empty());
        // Fail closed: a connection of a held process is refused even if not marked yet.
        let d = connect(&rt, "Late", me(), false);
        {
            let mut st = rt.inner.state.lock().unwrap();
            st.runs.get_mut(&d).unwrap().info.state = RunState::Active;
        }
        assert_eq!(rt.gate(&d), Err(crate::STOPPED.to_string()));
        assert_eq!(rt.task_begin_call(&d), None);
        assert_eq!(rt.run_info(&d).unwrap().state, RunState::Stopped);
        assert!(open(&rt).is_empty());
        // Resuming any connection of the process releases the whole process.
        assert!(rt.resume_run(&c));
        for r in [&a, &b, &c, &d] {
            assert!(rt.gate(r).is_ok(), "{r}");
        }
        assert!(rt.gate(&connect(&rt, "Dsh", me(), false)).is_ok());
    }

    #[test]
    fn stopping_one_connection_stops_its_whole_process() {
        let rt = rt();
        let a = connect(&rt, "Dsh", me(), false);
        let b = connect(&rt, "Other", me(), false);
        call(&rt, &b);
        assert!(rt.stop_run(&a));
        assert_eq!(rt.gate(&b), Err(crate::STOPPED.to_string()));
        // The open task of the process ended (its connections are held).
        assert!(open(&rt).is_empty());
        // A per-call agent resumed by its next connection (another name, same process).
        let n = connect(&rt, "Other", me(), false);
        assert_eq!(rt.run_info(&n).unwrap().state, RunState::Stopped);
        assert!(rt.resume_run(&n));
        assert!(rt.inner.state.lock().unwrap().stopped.is_empty());
        assert!(rt.gate(&a).is_ok() && rt.gate(&b).is_ok());
        assert!(rt.gate(&connect(&rt, "Dsh", me(), false)).is_ok());
    }

    #[test]
    fn a_task_about_to_end_takes_no_new_calls() {
        let rt = rt();
        let a = connect(&rt, "Codex", me(), true);
        let t1 = rt.task_begin_call(&a);
        assert_eq!(rt.turn_ended(me()), 1);
        // Another connection of the process calls after the turn-end signal: a new task.
        let b = connect(&rt, "Codex", me(), true);
        let t2 = rt.task_begin_call(&b);
        assert!(t2.is_some() && t2 != t1);
        rt.inner.state.lock().unwrap().leases.insert(
            (1, 7),
            Lease {
                run: b.clone(),
                last: Instant::now(),
            },
        );
        rt.set_clip_owner(Some(b.clone()));
        // The same connection calls again while its first call is in flight: the new task.
        let t3 = rt.task_begin_call(&a);
        assert_eq!(t3, t2);
        // The first call returns: only its task ends; the new one keeps its window and copy.
        rt.task_end_call(&a, t1.as_deref());
        let tasks = rt.tasks();
        let old = tasks.iter().find(|t| Some(&t.id) == t1.as_ref()).unwrap();
        assert_eq!(old.end_reason, Some(EndReason::TurnEnded));
        assert_eq!(open(&rt).len(), 1);
        assert_eq!(open(&rt)[0].id, t2.clone().unwrap());
        assert_eq!(rt.inner.state.lock().unwrap().leases.len(), 1);
        settle();
        assert_eq!(rt.clip_owner(), Some(b.clone()));
        rt.task_end_call(&a, t3.as_deref());
        rt.task_end_call(&b, t2.as_deref());
        assert_eq!(open(&rt).len(), 1, "no turn end for the new task yet");
        rt.set_clip_owner(None);
    }

    #[test]
    fn pause_after_a_turn_end_signal_keeps_the_task() {
        let rt = rt();
        let r = connect(&rt, "Codex", me(), true);
        let t = rt.task_begin_call(&r);
        assert_eq!(rt.turn_ended(me()), 1);
        let id = t.clone().unwrap();
        assert!(rt.pause_task(&id));
        rt.task_end_call(&r, t.as_deref());
        assert_eq!(open(&rt).len(), 1);
        assert!(open(&rt)[0].paused);
        // Resumed, it ends on the next turn end, not on the dropped one.
        assert!(rt.resume_task(&id));
        assert_eq!(open(&rt).len(), 1);
        // Even with the flag set, a paused task does not end when its call returns.
        let t2 = rt.task_begin_call(&r);
        assert_eq!(t2, t);
        rt.pause_task(&id);
        rt.inner
            .state
            .lock()
            .unwrap()
            .tasks
            .get_mut(&id)
            .unwrap()
            .end_after_call = Some(EndReason::TurnEnded);
        rt.task_end_call(&r, t2.as_deref());
        assert_eq!(open(&rt).len(), 1);
    }

    /// Ends the task of `r` for being idle, with the agent's copy on the clipboard and a
    /// window it opened. Returns the task's id.
    fn idle_end_with_copy_and_window(rt: &Runtime, r: &str) -> String {
        rt.update_settings(|s| {
            s.agents.idle_end_seconds = 60;
            s.agents.hooked_idle_end_seconds = 60;
        });
        let t = rt.task_begin_call(r);
        rt.task_opened_window(r, window(gone_pid()));
        rt.set_clip_owner(Some(r.to_string()));
        rt.task_end_call(r, t.as_deref());
        pass(rt, 60.0);
        rt.tick_tasks();
        let ended = rt.tasks().remove(0);
        assert_eq!(ended.end_reason, Some(EndReason::Idle));
        settle();
        assert_eq!(rt.clip_owner().as_deref(), Some(r));
        assert_eq!(rt.inner.state.lock().unwrap().carried.len(), 1);
        ended.id
    }

    /// Waits until the clipboard is the user's again and no window is carried over.
    #[track_caller]
    fn nothing_left(rt: &Runtime) {
        until(|| rt.clip_owner().is_none() && rt.inner.state.lock().unwrap().carried.is_empty());
    }

    #[test]
    fn turn_end_after_an_idle_end_puts_the_clipboard_back() {
        let rt = rt();
        let r = connect(&rt, "Codex", me(), true);
        idle_end_with_copy_and_window(&rt, &r);
        assert_eq!(rt.turn_ended(me()), 0);
        nothing_left(&rt);
        // With no carried windows either.
        let r2 = connect(&rt, "Codex", me(), true);
        rt.set_clip_owner(Some(r2.clone()));
        rt.turn_ended(me());
        nothing_left(&rt);
    }

    #[test]
    fn turn_end_keeps_a_copy_of_a_paused_or_working_task() {
        let rt = rt();
        let r = connect(&rt, "Codex", me(), true);
        // A call in flight: the copy stays until that call returns and the task ends.
        let t = rt.task_begin_call(&r);
        rt.set_clip_owner(Some(r.clone()));
        rt.turn_ended(me());
        settle();
        assert_eq!(rt.clip_owner(), Some(r.clone()));
        rt.task_end_call(&r, t.as_deref());
        nothing_left(&rt);
        // A paused task survives the turn end, and so does its copy.
        let t = rt.task_begin_call(&r);
        rt.set_clip_owner(Some(r.clone()));
        rt.pause_task(t.as_deref().unwrap());
        rt.task_end_call(&r, t.as_deref());
        rt.turn_ended(me());
        settle();
        assert_eq!(rt.clip_owner(), Some(r.clone()));
        rt.set_clip_owner(None);
    }

    #[test]
    fn stop_after_an_idle_end_puts_the_clipboard_back_and_takes_the_windows() {
        let rt = rt();
        let r = connect(&rt, "Dsh", me(), false);
        let id = idle_end_with_copy_and_window(&rt, &r);
        assert!(rt.stop_task(&id));
        nothing_left(&rt);
        assert_eq!(rt.gate(&r), Err(crate::STOPPED.to_string()));
    }

    #[test]
    fn an_agent_that_quit_after_an_idle_end_leaves_nothing_behind() {
        let rt = rt();
        let pid = gone_pid();
        let r = connect(&rt, "Agent", pid, false);
        {
            let mut st = rt.inner.state.lock().unwrap();
            st.carried
                .insert(("Agent".into(), pid), vec![window(gone_pid())]);
        }
        rt.set_clip_owner(Some(r.clone()));
        rt.tick_tasks();
        nothing_left(&rt);
    }

    /// A per-call agent: its task ended idle (a window carried), then its connection closed.
    fn idle_end_then_disconnect(rt: &Runtime) -> String {
        let r = connect(rt, "Dsh", me(), false);
        let id = idle_end_with_copy_and_window(rt, &r);
        rt.end_run(&r); // the connection closed: its copy went back
        assert_eq!(rt.clip_owner(), None);
        assert!(rt.inner.state.lock().unwrap().runs.is_empty());
        id
    }

    #[test]
    fn stop_all_after_an_idle_end_with_no_connection_takes_the_windows_and_holds() {
        let rt = rt();
        idle_end_then_disconnect(&rt);
        rt.stop_all();
        nothing_left(&rt);
        let st = rt.inner.state.lock().unwrap();
        assert!(process_stopped(&st, me()));
        drop(st);
        // Its next connection starts stopped.
        let r = connect(&rt, "Dsh", me(), false);
        assert_eq!(rt.gate(&r), Err(crate::STOPPED.to_string()));
        assert_eq!(rt.task_begin_call(&r), None);
    }

    #[test]
    fn stop_of_a_task_no_longer_listed_still_holds_and_cleans_up() {
        let rt = rt();
        let id = idle_end_then_disconnect(&rt);
        // Its end state was shown long enough: it leaves the list.
        pass(&rt, LINGER);
        rt.tick_tasks();
        assert!(rt.tasks().is_empty());
        assert!(rt.stop_task(&id));
        nothing_left(&rt);
        let r = connect(&rt, "Dsh", me(), false);
        assert_eq!(rt.gate(&r), Err(crate::STOPPED.to_string()));
        // Resuming it by the id it had releases the process.
        assert!(rt.resume_task(&id));
        let r = connect(&rt, "Dsh", me(), false);
        assert_eq!(rt.gate(&r), Ok(()));
        // Unknown ids stay unknown.
        assert!(!rt.stop_task("nope"));
    }

    #[test]
    fn stop_after_an_idle_end_puts_back_a_copy_of_an_unknown_process() {
        for stop_all in [false, true] {
            let rt = rt();
            rt.update_settings(|s| {
                s.agents.idle_end_seconds = 60;
                s.agents.hooked_idle_end_seconds = 60;
            });
            let r = connect(&rt, "Agent", 0, false);
            let t = rt.task_begin_call(&r);
            rt.set_clip_owner(Some(r.clone()));
            rt.task_end_call(&r, t.as_deref());
            pass(&rt, 60.0);
            rt.tick_tasks();
            let ended = rt.tasks().remove(0);
            assert_eq!(ended.end_reason, Some(EndReason::Idle));
            settle();
            assert_eq!(rt.clip_owner(), Some(r.clone()));
            if stop_all {
                rt.stop_all();
            } else {
                assert!(rt.stop_task(&ended.id));
            }
            nothing_left(&rt);
            assert_eq!(rt.gate(&r), Err(crate::STOPPED.to_string()));
        }
    }
}
