//! Background computer use for macOS.
//!
//! App-scoped tools, the same shape ChatGPT's and Claude's computer-use models
//! are trained on: read an app (`get_app_state`: accessibility tree + window
//! screenshot), then act on it by element ref or screenshot pixel. Every
//! action is delivered to the target process only — the user's cursor never
//! moves and their front app never changes.
//!
//! Refs (`[N]`) are stable: an element keeps its ref while it exists and shows
//! the same thing. Before every action the engine re-reads the element and
//! checks it still is what the agent saw (role, labels, what a row shows);
//! if not, it finds it again or refuses with what is there now. Pixel input
//! goes only to a point where the element is visible and on top (hit-tested).
//! Every action then reports what actually changed (selection, focus, value,
//! title, windows, page) and returns the window's new state.
//!
//! This crate holds **no policy**. Callers decide what is allowed (see
//! `TargetInfo` and `Effect` for what an action will touch) and then call it.

pub mod apps;
mod coexist;
pub use coexist::front_app;
mod browser;
mod files;
mod finder;
mod keyroute;
mod lists;
pub mod markdown;
mod menus;
mod pasteboard;
mod pointer;
mod probe;
mod remote;
mod session;
mod state;
mod terminal;
mod textedit;
mod typing;
mod unseen;
mod windows;
use browser::*;
use finder::*;
use lists::*;
use menus::*;
use pointer::*;
use probe::*;
use session::*;
use state::*;
use terminal::*;
use textedit::*;
use windows::*;

pub use anycu_ax::{Access, CGPoint, CGRect};
pub use anycu_capture::{Options as CaptureOptions, Shot, shrink};
pub use anycu_input::skylight::MouseButton;
pub use anycu_sys::CGSize;
pub use apps::AppInfo;
pub use files::{Effect, EffectKind};
pub use pointer::{DRAG_IS_CLICK, common};
pub use state::steady;
pub use terminal::{Terminal, TerminalCheck, is_terminal_class};

pub use anycu_ax::{CURLY_QUOTES, FULL_TEXT, Held, counted, cut, keep_whole};
use anycu_ax::{Element, FrameRule, Limits, Node, Refs, RowWindow, Snapshot, Value};
use anycu_input::{self as input, KeyCombo, skylight};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Longest text kept per attribute when re-reading one element.
const MAX_TEXT: usize = 120;

/// With `ANYCU_TRACE=1`, timings of each step go to stderr (the
/// headless log), for diagnosing slow or wrong actions.
fn trace(what: &str, since: Instant) {
    if tracing() {
        eprintln!(
            "[trace] {what}: {:.1} ms",
            since.elapsed().as_secs_f64() * 1000.0
        );
    }
}

fn tracing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ANYCU_TRACE").is_some_and(|v| !v.is_empty() && v != "0"))
}

/// Shows the system Accessibility prompt (adds the app to the Settings list).
pub fn request_accessibility() -> bool {
    anycu_ax::request_trust()
}

/// Shows the system Screen Recording prompt.
pub fn request_screen_recording() -> bool {
    anycu_capture::request_permission()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    AppNotFound(String),
    Launch(String),
    NoWindow(String),
    NeedState(String),
    /// The ref no longer means what the agent saw (full message).
    Stale(String),
    BadIndex(u32),
    NotActionable(String),
    /// Something else is on top of the element where the pointer would go. The one refusal
    /// after which typing may ask the field itself to take the focus (`may_focus_instead`).
    Covered(String),
    /// Several running apps answer to the name. Callers with a policy drop the candidates the
    /// agent may not see before showing this (a blocked app must read like "not found").
    Ambiguous {
        query: String,
        candidates: Vec<AppInfo>,
    },
    Unsupported(String),
    Ax(String),
    Input(String),
    /// The window this workspace is bound to has closed (or its app was restarted): the
    /// action stops. The message names what closed and the windows the app has now.
    TargetClosed(String),
    /// A window selector matched several windows (or none by id): the message lists the
    /// choices. Nothing is picked for the agent.
    WindowChoice(String),
    /// What the caller checked (the element keys would go to, what is under a pixel)
    /// changed before any input went out. Nothing was sent; the caller may check the new
    /// target and try once more.
    CheckChanged(String),
    /// macOS doesn't let AnyCU use this app: the user chose which apps it may use (macOS 27.3
    /// and later). `opened`: the app wasn't running and was started for this call.
    NotAllowed {
        app: String,
        opened: bool,
    },
}

/// What a call to `app` returned, when macOS refused it because the user gave access to other
/// apps only. Judged by a real call, never by asking first: an app set to "Ask First" gets
/// macOS's own alert from that call.
pub(crate) fn refused(
    r: std::result::Result<Option<Value>, anycu_ax::AxError>,
    app: &AppInfo,
    opened: bool,
) -> Result<()> {
    match r {
        Err(anycu_ax::AxError::ApiDisabled) if anycu_ax::has_per_app_access() => {
            Err(EngineError::NotAllowed {
                app: app.name.clone(),
                opened,
            })
        }
        _ => Ok(()),
    }
}

impl EngineError {
    /// Whether this error says that no input reached the app (the action was withheld).
    /// False once part of the input went out (`partly_sent` marks those messages).
    pub fn withheld(&self) -> bool {
        !self.to_string().contains(PARTLY_SENT)
    }
}

/// The marker sentence of an error raised after part of an action's input went out.
pub const PARTLY_SENT: &str = "Part of this action's input had already gone out";

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AppNotFound(q) => write!(
                f,
                "No app called \"{q}\". Use list_apps to see what's available."
            ),
            Self::Launch(m) => write!(f, "Could not open {m}."),
            Self::NoWindow(a) => write!(f, "{a} has no open window."),
            Self::NeedState(a) => write!(f, "Call get_app_state(\"{a}\") first."),
            Self::Stale(m) => write!(f, "{m}"),
            Self::BadIndex(i) => write!(
                f,
                "element_index {i} is not in the latest state. Call get_app_state again."
            ),
            Self::NotActionable(m) | Self::Covered(m) => write!(f, "{m}"),
            Self::Ambiguous { query, candidates } => {
                write!(f, "{}", apps::ambiguous(query, candidates))
            }
            Self::Unsupported(m) => write!(f, "{m}"),
            Self::Ax(m) => write!(f, "Accessibility error: {m}"),
            Self::Input(m) => write!(f, "Input error: {m}"),
            Self::TargetClosed(m) | Self::WindowChoice(m) | Self::CheckChanged(m) => {
                write!(f, "{m}")
            }
            Self::NotAllowed { app, opened } => write!(
                f,
                "macOS doesn't let AnyCU use {app}: the user gave AnyCU access to chosen apps only. {} Tell the user: System Settings → Privacy & Security → System & App Protection Override → AnyCU, add {app} there or allow all apps.",
                if *opened {
                    format!("{app} was opened in the background; nothing else was done.")
                } else {
                    "Nothing was done.".into()
                }
            ),
        }
    }
}

impl std::error::Error for EngineError {}

pub type Result<T> = std::result::Result<T, EngineError>;

/// What an action addresses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    /// element ref (`[N]`) from `get_app_state` or `find`.
    Element(u32),
    /// Pixel in the latest screenshot (or window points if there was none).
    Point { x: f64, y: f64 },
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl From<CGRect> for Rect {
    fn from(r: CGRect) -> Self {
        Self {
            x: r.origin.x,
            y: r.origin.y,
            width: r.size.width,
            height: r.size.height,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub frame: Rect,
}

/// The result of `get_app_state`.
#[derive(Clone)]
pub struct AppState {
    pub app: AppInfo,
    pub window: WindowInfo,
    pub snapshot: u64,
    /// Compact indexed accessibility tree.
    pub tree: String,
    /// The same tree as `(identity, line)` rows, for comparing two reads.
    pub rows: Vec<(String, String)>,
    pub screenshot: Option<Shot>,
    /// Open menus and pop-overs above the window, each as its own image (the window's
    /// screenshot doesn't show them).
    pub popups: Vec<Shot>,
    /// Lines about the window (a Finder folder and its selection).
    pub context: Vec<String>,
    pub notes: Vec<String>,
    /// Time spent reading the tree and capturing the screenshot.
    pub elapsed: Duration,
}

impl AppState {
    /// The text an agent reads (header + tree + notes).
    pub fn text(&self) -> String {
        self.text_with(&self.tree)
    }

    /// Header + `body` (the tree, or a summary of changes) + notes.
    pub fn text_with(&self, body: &str) -> String {
        let mut s = format!(
            "App: {} ({}) · window \"{}\" (window id {}) · {}×{} pt",
            self.app.name,
            self.app.bundle_id,
            self.window.title,
            self.window.id,
            self.window.frame.width as i64,
            self.window.frame.height as i64
        );
        if let Some(shot) = &self.screenshot {
            s.push_str(&format!(
                " · screenshot {}×{} px (x,y clicks use these pixels)",
                shot.width, shot.height
            ));
        }
        s.push('\n');
        for c in &self.context {
            s.push_str(c);
            s.push('\n');
        }
        s.push_str(body);
        for n in &self.notes {
            s.push_str("Note: ");
            s.push_str(n);
            s.push('\n');
        }
        s
    }
}

/// What an action will touch, for the caller's policy checks.
#[derive(Debug, Clone, Serialize)]
pub struct TargetInfo {
    pub app: String,
    pub bundle_id: String,
    pub index: Option<u32>,
    pub role: String,
    /// Title, description, what a row shows, or value, whichever names it.
    pub label: String,
    pub secure: bool,
    /// What the action would do to files (Finder), when known.
    pub effect: Option<Effect>,
    /// The element is web content (a page in a browser or Electron app).
    pub in_web: bool,
    /// A menu item that pastes the clipboard (⌘V key equivalent, or titled Paste…).
    pub paste: bool,
    /// For an app's drawing area (`AXLayoutArea`): the address of the document its window shows, empty
    /// when the window says it has none (never saved). None: not such an area, or it can't be told.
    pub document: Option<String>,
}

/// The window after an action, with refs as in `get_app_state`.
#[derive(Debug, Clone)]
pub struct View {
    pub wid: u32,
    pub rows: Vec<(String, String)>,
    pub tree: String,
}

/// How much is known about what an action did, once its input went out. (An action
/// that was refused before any input is an `Err` whose `withheld()` is true.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The action's own result was read back and is what was asked for: a value, a
    /// selection, a file on disk, the control's own state, a menu it opened.
    Verified,
    /// Something changed in the window, but nothing shows it is the intended result.
    Changed,
    /// Input went out and nothing was seen to change.
    NoChange,
    /// The app didn't confirm the action in time: it may or may not have happened.
    Unconfirmed,
}

/// Something an action opened that the agent will act in next (a menu, a sheet): its
/// rows, read directly from it, so they are complete even when the window's tree is
/// cut off before them.
#[derive(Debug, Clone)]
pub struct Surface {
    /// "menu" or "sheet".
    pub kind: &'static str,
    /// The header line and the rows, ready to show.
    pub text: String,
    /// The refs of the rows listed (so a caller doesn't list them twice).
    pub refs: Vec<u32>,
}

/// What an action did and what is verifiably true afterwards.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub text: String,
    pub status: Status,
    /// A menu or sheet the action opened, with its actionable rows.
    pub surface: Option<Surface>,
    /// The window the action ran in: `(pid, window id)`.
    pub window: Option<(i32, u32)>,
    /// For an action on a text field: whether the keyboard focus is in that field
    /// afterwards (keys sent next go there). `None`: the target is not a text field.
    pub focus_on_target: Option<bool>,
    /// From the start of the call until its input had gone out, in milliseconds.
    pub input_ms: u64,
    /// From the start of the call until the first change was seen (if any was).
    pub effect_ms: Option<u64>,
    pub after: Option<View>,
    /// This action put the agent's own copy on the clipboard (the user's was
    /// set aside). Set by the engine, never read from app text.
    pub copied: bool,
    /// Keys the user pressed in the app while the agent's window held its
    /// keyboard focus (some may have landed in the agent's window). A count
    /// only, never what they typed. Above 0 the action is reported as an error.
    pub interfered: u64,
}

/// What the caller checked (and the user may have approved) before an
/// action. The engine checks it again right before input and refuses if it
/// changed in between (the selection, the clipboard, what is under a pixel).
#[derive(Debug, Clone, Default)]
pub struct Approved {
    /// The file effect that was checked (Finder).
    pub effect: Option<Effect>,
    /// For a pixel target: the role and label that were checked.
    pub target: Option<(String, String)>,
    /// The same for the end of a drag to a pixel.
    pub end: Option<(String, String)>,
    /// A paste was allowed because the clipboard held the agent's own copy:
    /// it must still hold it when the paste goes out.
    pub agent_clipboard: bool,
    /// For keys or text with no named element (`press_key`, `type_text` and
    /// `paste` without an index): the element the keys were checked to go to
    /// (`Engine::focused_info`), as role and label; `Some(None)` when nothing
    /// had focus. The engine checks it again once focus is where the keys go;
    /// `None`: not checked (internal calls).
    pub focus: Option<Option<(String, String)>>,
    /// For `press_key`: the button of a system panel the key was checked to press
    /// (`Engine::key_button`), as role and label; `Some(None)` when it presses none.
    /// `None`: not checked (internal calls).
    pub button: Option<Option<(String, String)>>,
    /// Which terminal text, keys and a menu's Paste were allowed to go into, if any. `None`: not
    /// checked.
    pub terminal: Option<TerminalCheck>,
    /// The same for an option of a pop-up that pastes: it goes where the keyboard focus is, not
    /// into the pop-up, and was asked about on its own.
    pub paste_terminal: Option<TerminalCheck>,
}

fn same_effect(a: &Effect, b: &Effect) -> bool {
    let mut x = a.items.clone();
    let mut y = b.items.clone();
    x.sort();
    y.sort();
    a.kind == b.kind && a.dest == b.dest && x == y && a.from_clipboard == b.from_clipboard
}

/// Refuses when what an action would do to files differs from what was checked.
fn check_same_effect(approved: &Option<Effect>, now: &Option<Effect>) -> Result<()> {
    match (approved, now) {
        (None, None) => Ok(()),
        (Some(a), Some(b)) if same_effect(a, b) => Ok(()),
        (_, now) => Err(EngineError::NotActionable(format!(
            "What this would do changed since it was checked{}. Nothing was done. Look again (get_app_state) and retry.",
            now.as_ref()
                .map(|e| format!(": now it would {}", e.describe()))
                .unwrap_or_default()
        ))),
    }
}

/// Refuses when the button a key would press in a system panel (role and label; `None`: none)
/// isn't the one that was checked.
fn check_same_button(
    approved: &Option<Option<(String, String)>>,
    now: Option<(&str, &str)>,
) -> Result<()> {
    let Some(checked) = approved else {
        return Ok(());
    };
    if checked.as_ref().map(|(r, l)| (r.as_str(), l.as_str())) == now {
        return Ok(());
    }
    Err(EngineError::CheckChanged(format!(
        "The button this key presses changed since it was checked{}. Nothing was done. Look again (get_app_state), or click a button by element_index.",
        now.map(|(_, label)| format!(": now \"{}\"", preview(label)))
            .unwrap_or_default()
    )))
}

#[test]
fn a_key_presses_only_the_panel_button_that_was_checked() {
    let save = Some(("AXButton", "Save"));
    let checked = |b: Option<(&str, &str)>| Some(b.map(|(r, l)| (r.to_string(), l.to_string())));
    assert!(check_same_button(&checked(save), save).is_ok());
    assert!(check_same_button(&checked(None), None).is_ok());
    for (was, now) in [
        (save, Some(("AXButton", "Replace"))),
        // The panel closed, or opened, meanwhile.
        (save, None),
        (None, save),
    ] {
        let e = check_same_button(&checked(was), now).unwrap_err();
        assert!(matches!(e, EngineError::CheckChanged(_)), "{e}");
        assert!(e.to_string().contains("Nothing was done"), "{e}");
    }
    // AnyCU's own key, which nobody judged.
    assert!(check_same_button(&None, save).is_ok());
}

/// How a selection changes (`select`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectMode {
    Replace,
    Add,
    Remove,
}

/// What `select_text` leaves in the field: the text selected, or an empty
/// selection (the caret) right before or right after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectionType {
    #[default]
    Text,
    CursorBefore,
    CursorAfter,
}

/// Modifier keys from names ("cmd", "shift", "option", "ctrl").
pub fn modifier_flags(names: &[String]) -> std::result::Result<u64, String> {
    use anycu_sys::{
        kCGEventFlagMaskAlternate, kCGEventFlagMaskCommand, kCGEventFlagMaskControl,
        kCGEventFlagMaskShift,
    };
    let mut f = 0;
    for n in names {
        f |= match n.trim().to_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" => kCGEventFlagMaskCommand,
            "shift" => kCGEventFlagMaskShift,
            "alt" | "option" | "opt" => kCGEventFlagMaskAlternate,
            "ctrl" | "control" => kCGEventFlagMaskControl,
            other => {
                return Err(format!(
                    "Unknown modifier \"{other}\"; use cmd, shift, option or ctrl."
                ));
            }
        };
    }
    Ok(f)
}

/// Which pages and frames of an app (its bundle id, then the address, "" when it can't be read)
/// a caller wants neither read nor used, and why (`Engine::set_frame_rule`).
pub type SiteRule = Arc<dyn Fn(&str, &str) -> Option<Held> + Send + Sync>;

struct Ctx {
    /// The caller's frame rule for this app, as it was when the call began.
    frames: Option<FrameRule>,
    /// This workspace's key in `Inner::ctx` (the session's namespace plus the process).
    key: String,
    app: AppInfo,
    pid: i32,
    /// When the process started (seconds since 1970): the same pid with another start
    /// is another process instance.
    started: Option<u64>,
    /// The exact window this workspace is bound to. Reads, waits, refs, coordinates and
    /// input all use it; it changes only when the agent asks for another window
    /// (`get_app_state` with `window`, `open_window`) or when it closed.
    window: Element,
    wid: u32,
    /// The window's title when last read (to name it once it has closed).
    title: String,
    /// For a sheet: the window it is attached to, which the workspace goes back to
    /// when the sheet closes.
    parent: Option<Element>,
    /// The latest read of the window (refs assigned). Updated after actions.
    snap: Snapshot,
    /// The pages a `find` after that read went through (its rows come from a read of its own).
    found: Vec<String>,
    snap_id: u64,
    /// Refs for this app (they never repeat while AnyCU runs).
    refs: Refs,
    /// Elements the agent saw that are gone now: ref → their line.
    gone: HashMap<u32, String>,
    /// Elements `find` returned that the latest read doesn't list.
    extra: HashMap<u32, Node>,
    /// Image geometry of the latest screenshot.
    shot: Option<(CGRect, f64)>,
    /// Chromium or Electron: text fields take keys only after a real click.
    web: bool,
    /// While a call runs on a window that isn't showing: keeps its pages reporting.
    awake: Option<unseen::Awake>,
    /// When they were last asked to.
    woken: Option<Instant>,
    /// The window shows a system panel drawn by another process (see `remote`).
    remote: bool,
    /// Frame of the window plus any attached sheet when last read.
    group: CGRect,
    /// The system-panel field last focused or typed into: panels often don't
    /// report keyboard focus, and keys (Return, cmd+A) need to know it.
    panel_field: Option<Element>,
    /// The app's keyboard focus when the current action began (the user's),
    /// given back right after the agent's input is sent (see `coexist`).
    user_focus: Option<coexist::Focus>,
    /// The selection `select_text` just made (element, start, length in UTF-16 units),
    /// for the action that follows it.
    pending_sel: Option<(Element, usize, usize)>,
    /// That selection during the following action: put back right before its keys or
    /// paste go out (`reselect`), since getting the keyboard to the window can drop it.
    sel_now: Option<(Element, usize, usize)>,
    /// The browser's own field (its address bar) the call before this one put text in, and
    /// what it must read, for a Return that follows (`Engine::same_in_bar`).
    pending_bar: Option<(Element, String)>,
    /// That field and text during the following action.
    bar_now: Option<(Element, String)>,
    /// The user's front app when the current action began.
    user_front: Option<i32>,
    /// Keeps it in front while the action runs, when it isn't the agent's app too.
    front_guard: Option<FrontGuard>,
    /// When the agent's input began (for "borrowed focus for N ms").
    borrowed_at: Option<Instant>,
    /// When the current action's `begin` ran.
    action_start: Option<Instant>,
    /// App-level menus open when the current action began.
    menus_at_begin: Vec<Element>,
    /// What had keyboard focus in the agent's window after its last action.
    agent_focus: Option<Element>,
    /// `agent_focus` took its text through Accessibility (the user had the
    /// app in front), so the page's own focus is not on it: keys sent next
    /// must put focus there first.
    agent_unfocused: bool,
    /// A Chromium browser (not Electron).
    chromium: bool,
    /// The agent's window holds the app's keyboard focus now (borrowed from
    /// the user, in the app they have in front).
    borrowed: bool,
    /// The user's key count when focus was last borrowed, and right before the
    /// agent's last post in that borrow (see `coexist::key_count`).
    k0: Option<u64>,
    k_post: Option<u64>,
    /// Keys the user pressed while the agent held focus, this action.
    interfered: u64,
    /// Until when this action may wait for the user to pause.
    borrow_deadline: Option<Instant>,
    /// This action put text in through Accessibility only (focus untouched).
    ax_routed: bool,
    /// The element the agent's keys were going to at its last clear post
    /// (`clear_before_post`): after focus is given back mid-action and
    /// borrowed again, keys go on only once focus is back on it.
    keys_to: Option<Element>,
    /// Where the latest search for a password field began (what the action touched), and the
    /// field in view it found (see `password_near`).
    password_from: Option<Element>,
    password: Option<Element>,
    /// This call acted on the window (see `Engine::see_tabs`).
    acted: bool,
    /// What of this action's input has gone out (a click, a line of text, a
    /// key), for an error after some of it: "Nothing was done" would be false.
    sent: Vec<String>,
    /// The folder this window was opened on, or the agent's last action opened in it (an
    /// empty folder has no rows to tell it from): (window id, path).
    folder_hint: Option<(u32, String)>,
    /// The folder this action opens in Finder, for `folder_hint`.
    opening: Option<String>,
    /// "Shared … with the user" when focus was given back early (before the
    /// action's effect was waited for).
    shared_note: Option<String>,
    /// When the current call entered the engine (for the timings in `Outcome`).
    call_start: Option<Instant>,
    /// For rows of a menu an action opened: the menu's name and the control that opens
    /// it (its ref and line), to say how to get it back once it has closed.
    menu_of: HashMap<u32, (String, Option<(u32, String)>)>,
}

impl Ctx {
    /// A workspace bound to `window` with nothing read yet.
    fn bare(key: String, app: AppInfo, pid: i32, window: Element, wid: u32, title: String) -> Ctx {
        Ctx {
            key,
            app,
            pid,
            started: keyroute::process_start(pid),
            window,
            wid,
            title,
            parent: None,
            snap: Snapshot::from_nodes(Vec::new()),
            found: Vec::new(),
            snap_id: 0,
            refs: Refs::new(),
            gone: HashMap::new(),
            extra: HashMap::new(),
            shot: None,
            web: false,
            awake: None,
            woken: None,
            remote: false,
            group: CGRect::default(),
            panel_field: None,
            user_focus: None,
            pending_sel: None,
            sel_now: None,
            pending_bar: None,
            bar_now: None,
            user_front: None,
            front_guard: None,
            borrowed_at: None,
            acted: false,
            action_start: None,
            menus_at_begin: Vec::new(),
            agent_focus: None,
            password_from: None,
            password: None,
            agent_unfocused: false,
            chromium: false,
            borrowed: false,
            k0: None,
            k_post: None,
            interfered: 0,
            borrow_deadline: None,
            ax_routed: false,
            keys_to: None,
            sent: Vec::new(),
            folder_hint: None,
            opening: None,
            shared_note: None,
            call_start: None,
            menu_of: HashMap::new(),
            frames: None,
        }
    }
}

/// What `open_window` was asked to show.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Dest {
    Url(String),
    Folder(String),
    /// The app's own new window (a blank document or page).
    Blank,
}

/// An `open_window` in flight or not confirmed: the windows the app had before it.
struct PendingOpen {
    before: Vec<u32>,
    dest: Dest,
    at: Instant,
}

/// A window an `open_window` created.
#[derive(Clone)]
struct OwnedWindow {
    ns: Arc<str>,
    dest: Dest,
    /// A Chromium browser window (the kind that stops drawing when covered).
    browser: bool,
    /// Where it was before it was parked at the screen edge (`keep_drawing`).
    home: Option<(f64, f64)>,
    /// Which screen corner it is parked in (0–3).
    spot: Option<u8>,
    win: Element,
    /// Where its tabs are, once found (`windows::count_tabs`).
    strip: Option<Element>,
    /// The tabs it had after the agent's latest action there.
    tabs: usize,
    /// It got a tab no action of the agent brought: the window is not closed for the agent.
    others_tab: bool,
}

/// How much of a parked window stays on screen, in points.
const SLIVER: f64 = 2.0;

/// How long an unconfirmed `open_window` is remembered for reconciling.
const PENDING_OPEN: Duration = Duration::from_secs(120);

/// Which window a read is of.
enum Sel<'a> {
    /// The window the workspace is bound to (else the app's default window).
    Bound,
    /// The window the agent named (an id or a title).
    Want(&'a str),
    /// Exactly this window (one `open_window` just found).
    Exact(Element),
}

/// The result of `open_window`.
pub struct Opened {
    pub app: AppInfo,
    pub pid: i32,
    /// The window, known before it was read.
    pub window_id: u32,
    pub title: String,
    /// This call (or an earlier one of this session whose reply was lost) created the
    /// window: the session owns it. False for a window that was already open (Finder
    /// showing the folder in an existing window): that one was never the agent's.
    pub created: bool,
    /// Nothing new was opened: the session already had this window (it still shows what
    /// was asked for), or an earlier unconfirmed `open_window` had created it.
    pub reused: bool,
    /// The page went into a new tab of a window the session already had (browsers),
    /// instead of a new window.
    pub tab: bool,
    /// The app took the front from the user's app as the window opened, or took the user out of
    /// their own full-screen window of it; `notes` says whether they are back where they were.
    /// Also true when the app in front couldn't be told: nothing is then known of the user's place.
    pub came_forward: bool,
    /// The window's state, or why it couldn't be read yet (the window is open either way).
    pub state: std::result::Result<AppState, String>,
    pub notes: Vec<String>,
}

/// How `paste` treats its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasteFormat {
    #[default]
    Text,
    /// Markdown, pasted as formatted text.
    Markdown,
    /// An HTML fragment, pasted as formatted text.
    Html,
}

/// Background computer-use engine. Cheap to share across threads.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
    /// Whose workspaces this handle uses (see `scoped`): one agent session's view of each
    /// app (its window, refs and last read) is kept apart from every other session's.
    ns: Arc<str>,
}

struct Inner {
    ctx: Mutex<HashMap<String, Ctx>>,
    input: Mutex<()>,
    seq: AtomicU64,
    web_enabled: Mutex<HashSet<i32>>,
    keep_alive: Mutex<HashMap<i32, anycu_ax::KeepAlive>>,
    capture: Mutex<CaptureOptions>,
    max_nodes: std::sync::atomic::AtomicUsize,
    frame_rule: Mutex<Option<SiteRule>>,
    /// The user's clipboard, kept while it holds what an agent copied.
    clip: Mutex<Option<ClipGuard>>,
    /// Don't act in the window the user is using (else: wait for a pause).
    refuse_user_window: std::sync::atomic::AtomicBool,
    /// Park the browser windows agents open at the screen edge (`keep_drawing`).
    park: std::sync::atomic::AtomicBool,
    /// The current action made the agent's copy (see `Outcome::copied`).
    just_copied: std::sync::atomic::AtomicBool,
    /// App-level menus (context menus, a page's pop-up options) the agent's
    /// own actions opened, per app. Only these are shown in its snapshots:
    /// a menu the user opened is theirs.
    /// Keyed by workspace (`Ctx::key`), so one session never sees another's menus.
    agent_menus: Mutex<HashMap<String, Vec<Element>>>,
    /// When a screen lock last ended, as this engine saw it (see `keyroute`).
    route: keyroute::Routes,
    /// `open_window` calls whose window isn't confirmed yet, per workspace: recorded
    /// before the app is asked to open anything, so a call that loses its window (a slow
    /// app, a lost reply) is reconciled by the next one instead of opening another.
    opens: Mutex<HashMap<String, PendingOpen>>,
    /// Windows `open_window` created, with the session that owns each.
    owned: Mutex<HashMap<(i32, u32), OwnedWindow>>,
    /// One `open_window` at a time: a window that appears while one is waiting is its own
    /// (or the user's), never another session's.
    opening: Mutex<()>,
    /// App processes whose menus were woken (see `wake_menus`): once each.
    menus_woken: Mutex<HashSet<i32>>,
    /// Apps that moved keyboard focus when a web field's value was set
    /// through Accessibility: that route is refused there from then on.
    ax_moves_focus: Mutex<HashSet<i32>>,
    /// Test hooks (dev builds only, see `set_dev_borrow_hooks`).
    dev_hooks: Mutex<DevHooks>,
    /// Windows the user clicked, scrolled or typed in since the agent last read them
    /// (`coexist`: the touch sampler), and whether that sampler runs.
    touched: Mutex<HashSet<u32>>,
    watching: std::sync::atomic::AtomicBool,
    /// How often the sampler looks, in ms (`set_touch_active`); 0: it doesn't run.
    touch_every: AtomicU64,
}

/// Test hooks for the borrow of keyboard focus. Only dev builds set them.
#[derive(Default, Clone)]
struct DevHooks {
    /// Touched each time focus is borrowed in the user's front app.
    mark: Option<std::path::PathBuf>,
    /// How long to hold focus after borrowing it, before the agent's input.
    hold: Option<Duration>,
    /// One-shot faults for `open_window` (see `set_dev_open_fault`).
    open_miss: bool,
    read_fail: bool,
}

/// While an agent's copy (Finder items, say) is on the clipboard: the user's
/// clipboard as it was, and the change count right after the agent's copy.
struct ClipGuard {
    saved: pasteboard::Saved,
    count: isize,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(CaptureOptions::default())
    }
}

/// How long to wait for an action's effect to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// An Accessibility call: done when it returns, effects follow quickly.
    Sync,
    /// Posted events: the app handles them asynchronously.
    Async,
    /// May load a page or open something.
    Nav,
}

impl Engine {
    pub fn new(capture: CaptureOptions) -> Self {
        Self {
            inner: Arc::new(Inner {
                ctx: Mutex::new(HashMap::new()),
                input: Mutex::new(()),
                seq: AtomicU64::new(1),
                web_enabled: Mutex::new(HashSet::new()),
                keep_alive: Mutex::new(HashMap::new()),
                capture: Mutex::new(capture),
                max_nodes: std::sync::atomic::AtomicUsize::new(Limits::default().max_nodes),
                frame_rule: Mutex::new(None),
                clip: Mutex::new(None),
                refuse_user_window: std::sync::atomic::AtomicBool::new(false),
                park: std::sync::atomic::AtomicBool::new(true),
                just_copied: std::sync::atomic::AtomicBool::new(false),
                agent_menus: Mutex::new(HashMap::new()),
                route: keyroute::Routes::start(),
                opens: Mutex::new(HashMap::new()),
                owned: Mutex::new(HashMap::new()),
                opening: Mutex::new(()),
                menus_woken: Mutex::new(HashSet::new()),
                ax_moves_focus: Mutex::new(HashSet::new()),
                dev_hooks: Mutex::new(DevHooks::default()),
                touched: Mutex::new(HashSet::new()),
                watching: std::sync::atomic::AtomicBool::new(false),
                touch_every: AtomicU64::new(coexist::TOUCH_WORKING),
            }),
            ns: Arc::from(""),
        }
    }

    /// A handle on the same engine for one agent session: its workspaces (which window
    /// of each app it works in, its refs, its last read, its open menus) are its own.
    /// Two sessions can work in different windows of one app without redirecting each
    /// other, and a session that reconnects under the same `ns` finds its windows again.
    pub fn scoped(&self, ns: &str) -> Engine {
        Engine {
            inner: self.inner.clone(),
            ns: Arc::from(ns),
        }
    }

    /// Drops this session's workspaces (its task is over and cleaned up).
    pub fn forget_workspaces(&self) {
        let prefix = format!("{}\u{1f}", self.ns);
        self.inner
            .ctx
            .lock()
            .unwrap()
            .retain(|k, _| !k.starts_with(&prefix));
        self.inner
            .agent_menus
            .lock()
            .unwrap()
            .retain(|k, _| !k.starts_with(&prefix));
    }

    /// Test hooks (dev builds only; the installed app never calls this):
    /// `mark` is touched whenever keyboard focus is borrowed in the user's front
    /// app, and focus is then held for `hold` before the agent's input, so a
    /// test can make a simulated user type into that gap.
    pub fn set_dev_borrow_hooks(&self, mark: Option<std::path::PathBuf>, hold: Option<Duration>) {
        let mut h = self.inner.dev_hooks.lock().unwrap();
        h.mark = mark;
        h.hold = hold;
    }

    /// Test hook (dev builds only), for the next `open_window` only. `"open_miss"`: the
    /// app is asked for the window but the call behaves as if it never showed up in
    /// time (a slow app). `"read_fail"`: the window is found but its first read fails.
    /// Both leave a real window behind that the following calls must not duplicate.
    pub fn set_dev_open_fault(&self, fault: &str) {
        let mut h = self.inner.dev_hooks.lock().unwrap();
        match fault {
            "open_miss" => h.open_miss = true,
            "read_fail" => h.read_fail = true,
            _ => {}
        }
    }

    /// In the window the user is using: `true` refuses agent actions there,
    /// `false` acts while they pause and gives their focus back.
    pub fn set_refuse_user_window(&self, refuse: bool) {
        self.inner
            .refuse_user_window
            .store(refuse, Ordering::Relaxed);
    }

    /// Whether the clipboard holds what an agent copied (not the user's own
    /// content). Pasting that doesn't expose anything of the user's.
    pub fn clipboard_is_agents(&self) -> bool {
        self.inner
            .clip
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|g| g.count == pasteboard::change_count())
    }

    /// Before an agent's copy: the clipboard as it is now (the user's, unless
    /// it already holds an earlier agent copy).
    fn clip_begin(&self) -> (pasteboard::Saved, isize) {
        (pasteboard::save(), pasteboard::change_count())
    }

    /// After an agent's copy: if the clipboard changed, keep the user's
    /// original aside (to put back after the paste) and say so.
    fn clip_end(&self, candidate: (pasteboard::Saved, isize)) -> Vec<String> {
        let (saved, count) = candidate;
        let deadline = Instant::now() + Duration::from_millis(500);
        while pasteboard::change_count() == count && Instant::now() < deadline {
            sleep(Duration::from_millis(15));
        }
        let now = settled_change_count(count);
        if now == count {
            return vec!["Nothing was copied (the clipboard didn't change).".into()];
        }
        if now != count + 1 {
            return vec![MIXED_COPY.into()];
        }
        let mut g = self.inner.clip.lock().unwrap();
        if g.as_ref().is_some_and(|x| x.count == count) {
            // It held an earlier agent copy: the user's original stays aside.
            if let Some(x) = g.as_mut() {
                x.count = now;
            }
        } else {
            *g = Some(ClipGuard { saved, count: now });
        }
        drop(g);
        let files = pasteboard::file_paths();
        let what = if files.is_empty() {
            "Copied".to_string()
        } else {
            format!(
                "Copied {} ({})",
                counted(files.len(), "item"),
                files::names(&files, 8)
            )
        };
        self.inner.just_copied.store(true, Ordering::Relaxed);
        vec![format!(
            "{what} to the clipboard. The user's own clipboard is kept and put back after you paste."
        )]
    }

    /// After an agent's ⌘C or ⌘X in a text field, done without keys (so there is nothing to wait
    /// for): the user's original stays aside, as in `clip_end`.
    fn clip_text_end(&self, (saved, count): (pasteboard::Saved, isize)) -> Vec<String> {
        let now = pasteboard::change_count();
        if now == count {
            return vec![];
        }
        // More than the one change of this copy: the user copied too, and theirs is never taken for the agent's.
        if now != count + 1 {
            return vec![MIXED_COPY.into()];
        }
        let mut g = self.inner.clip.lock().unwrap();
        match g.as_mut() {
            // The clipboard already held an earlier agent copy: keep
            // the user's original, not that copy.
            Some(x) if x.count == count => x.count = now,
            _ => *g = Some(ClipGuard { saved, count: now }),
        }
        self.inner.just_copied.store(true, Ordering::Relaxed);
        vec!["The user's own clipboard is kept and put back after you paste.".into()]
    }

    /// Puts the user's clipboard back if it still holds an agent's copy
    /// (after the paste, or when the agent's session ends).
    pub fn restore_clipboard(&self) -> bool {
        let mut g = self.inner.clip.lock().unwrap();
        match g.take() {
            Some(guard) if guard.count == pasteboard::change_count() => {
                pasteboard::restore(guard.saved);
                true
            }
            // The user copied something since: theirs stays.
            _ => false,
        }
    }

    /// Most elements in one tree snapshot.
    pub fn set_max_nodes(&self, n: usize) {
        self.inner
            .max_nodes
            .store(n.clamp(50, 20_000), Ordering::Relaxed);
    }

    /// Frames `rule` withholds are left out of every read (one row says so), and nothing inside
    /// one takes input.
    pub fn set_frame_rule(&self, rule: Option<SiteRule>) {
        *self.inner.frame_rule.lock().unwrap() = rule;
    }

    fn frame_rule(&self, bundle_id: &str) -> Option<FrameRule> {
        let rule = self.inner.frame_rule.lock().unwrap().clone()?;
        let id = bundle_id.to_string();
        Some(Arc::new(move |url| rule(&id, url)))
    }

    fn limits(&self, bundle_id: &str) -> Limits {
        Limits {
            max_nodes: self.inner.max_nodes.load(Ordering::Relaxed),
            frames: self.frame_rule(bundle_id),
            ..Limits::default()
        }
    }

    /// Changes screenshot size/quality for later captures.
    pub fn set_capture(&self, opts: CaptureOptions) {
        *self.inner.capture.lock().unwrap() = opts;
    }

    /// True while the Mac is locked. AnyCU never acts while locked.
    pub fn screen_locked() -> bool {
        input::screen_locked()
    }

    /// Which apps macOS lets this process control (see `anycu_ax::access`).
    pub fn access() -> Access {
        anycu_ax::access()
    }

    /// Whether this macOS lets the user give access to chosen apps only (27.3 and later).
    pub fn has_per_app_access() -> bool {
        anycu_ax::has_per_app_access()
    }

    /// Whether macOS lets this process control one app (see `anycu_ax::may_control`).
    pub fn may_control(bundle_id: &str) -> bool {
        anycu_ax::may_control(bundle_id)
    }

    /// What macOS says about Screen Recording; it can keep the answer from launch.
    pub fn screen_recording_granted() -> bool {
        anycu_capture::has_permission()
    }

    /// Whether other apps' window titles show, which needs Screen Recording.
    pub fn sees_titles() -> bool {
        anycu_capture::sees_titles()
    }

    /// Whether capture really works (see `anycu_capture::probe`).
    pub fn capture_probe() -> Option<bool> {
        anycu_capture::probe()
    }

    /// Running apps, then installed ones.
    pub fn list_apps(&self) -> Vec<AppInfo> {
        apps::all()
    }

    pub fn find_app(&self, query: &str) -> Result<AppInfo> {
        apps::find(query)
    }

    /// Workspace key: one per agent session and running process (two sessions, and two
    /// copies of an app, stay apart).
    fn key(&self, app: &AppInfo) -> String {
        format!(
            "{}\u{1f}{}:{}",
            self.ns,
            app.pid.unwrap_or(0),
            app.bundle_id.to_lowercase()
        )
    }
}

fn is_text_role(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
    )
}

fn is_list_role(role: &str) -> bool {
    matches!(
        role,
        "AXOutline" | "AXTable" | "AXList" | "AXBrowser" | "AXGrid"
    )
}

/// Whether an element takes typed text as text (fields, text views, editable web content).
fn is_text_input(e: &Element) -> bool {
    let role = e.str_attr("AXRole").unwrap_or_default();
    matches!(
        role.as_str(),
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
    ) || e.attr("AXSelectedTextRange").ok().flatten().is_some()
}

/// Elements of `role` under `root`, breadth first, reading at most `budget` elements.
fn find_role(root: &Element, role: &str, budget: usize) -> Vec<Element> {
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::from([root.clone()]);
    let mut seen = 0;
    while let Some(e) = queue.pop_front() {
        seen += 1;
        if seen > budget {
            break;
        }
        if e.str_attr("AXRole").as_deref() == Some(role) {
            out.push(e.clone());
            continue;
        }
        queue.extend(e.elements_attr("AXChildren"));
    }
    out
}

/// Text as names are compared: any case, spacing and kind of quotes alike.
fn norm(s: &str) -> String {
    anycu_ax::clean(s, 2 * anycu_ax::FULL_TEXT)
        .to_lowercase()
        .replace(anycu_ax::CURLY_QUOTES, "'")
}

/// Role names an agent may write ("button", "text field", "row") → AX roles.
fn role_names(r: &str) -> Vec<String> {
    let k: String = r
        .trim()
        .trim_start_matches("AX")
        .trim_start_matches("ax")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    let mapped: &[&str] = match k.as_str() {
        "button" => &["AXButton"],
        "link" => &["AXLink"],
        "textfield" | "field" | "input" | "textbox" => {
            &["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox"]
        }
        "searchfield" | "search" => &["AXSearchField", "AXSearchField"],
        "row" | "item" | "file" => &["AXRow"],
        "checkbox" => &["AXCheckBox"],
        "radio" | "radiobutton" => &["AXRadioButton"],
        "menuitem" => &["AXMenuItem"],
        "popup" | "popupbutton" | "select" | "dropdown" => &["AXPopUpButton", "AXComboBox"],
        "tab" => &["AXRadioButton", "AXTab"],
        "image" => &["AXImage"],
        "text" | "statictext" | "label" => &["AXStaticText"],
        "heading" => &["AXHeading"],
        "list" => &["AXList", "AXOutline", "AXTable"],
        "table" => &["AXTable"],
        "outline" => &["AXOutline"],
        "cell" => &["AXCell"],
        "window" => &["AXWindow"],
        "sheet" | "dialog" => &["AXSheet", "AXDialog"],
        "menu" => &["AXMenu"],
        "slider" => &["AXSlider"],
        "group" => &["AXGroup"],
        _ => &[],
    };
    if mapped.is_empty() {
        // "disclosure triangle" → AXDisclosureTriangle
        let camel: String = r
            .trim()
            .trim_start_matches("AX")
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut cs = w.chars();
                cs.next()
                    .map(|f| f.to_uppercase().collect::<String>() + cs.as_str())
                    .unwrap_or_default()
            })
            .collect();
        vec![format!("AX{camel}"), r.trim().to_string()]
    } else {
        mapped.iter().map(|s| s.to_string()).collect()
    }
}

fn flag_names(flags: u64) -> String {
    use anycu_sys::{
        kCGEventFlagMaskAlternate, kCGEventFlagMaskCommand, kCGEventFlagMaskControl,
        kCGEventFlagMaskShift,
    };
    let mut v = Vec::new();
    if flags & kCGEventFlagMaskControl != 0 {
        v.push("ctrl");
    }
    if flags & kCGEventFlagMaskAlternate != 0 {
        v.push("option");
    }
    if flags & kCGEventFlagMaskShift != 0 {
        v.push("shift");
    }
    if flags & kCGEventFlagMaskCommand != 0 {
        v.push("cmd");
    }
    v.join("+")
}

fn value_text(el: &Element) -> Option<String> {
    el.attr("AXValue")
        .ok()
        .flatten()
        .and_then(|v| v.display_text())
}

fn node_label(n: &Node) -> String {
    match n.label() {
        Some(l) => format!("{} \"{}\"", n.role.trim_start_matches("AX"), preview(l)),
        None => match &n.subrole {
            // e.g. Button(CloseButton), so a click result names what was pressed.
            Some(sub) => format!(
                "{}({})",
                n.role.trim_start_matches("AX"),
                sub.trim_start_matches("AX")
            ),
            None => n.role.trim_start_matches("AX").to_string(),
        },
    }
}

/// A node as text without its ref ("Row \"a.flac\" (…)").
fn short_line(n: &Node) -> String {
    strip_ref(&line_in_sentence(n)).to_string()
}

/// `anycu_ax::line` for a sentence: a long static text, read in full, is clipped.
fn line_in_sentence(n: &Node) -> String {
    let mut n = n.clone();
    n.value = n.value.map(|v| anycu_ax::clean(&v, MAX_TEXT));
    anycu_ax::line(&n)
}

fn strip_ref(l: &str) -> &str {
    let t = l.trim_start();
    match t.find("] ") {
        Some(i) if t.starts_with('[') => &t[i + 2..],
        _ => t,
    }
}

fn preview(s: &str) -> String {
    anycu_ax::cut(&no_controls(s), 60)
}

/// The end of a long text (where typing lands).
fn preview_tail(s: &str) -> String {
    anycu_ax::cut_start(&no_controls(s), 80)
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn a_preview_shows_no_half_secret() {
        const CARD: &str = "4111 1111 1111 1111";
        // What the runtime installs, for one card number.
        anycu_ax::keep_whole(|s, at| {
            let r = s.find(CARD).map(|i| i..i + CARD.len())?;
            (r.start < at && at < r.end).then_some(r)
        });
        for i in 0..=CARD.len() {
            for (out, before, after) in [
                (preview as fn(&str) -> String, 60 - i, 40),
                (preview_url, 120 - i, 40),
                (preview_tail, 100, 80 - i),
            ] {
                let s = format!("{}{CARD}{}", "a".repeat(before), "b".repeat(after));
                let out = out(&s);
                let half = out.contains('1') && !out.contains(CARD);
                assert!(!half && out.contains('…'), "{out}");
            }
        }
        // Without a secret: 60 and 120 characters from the start, 80 from the end.
        let s = "é".repeat(130);
        assert_eq!(preview(&s), format!("{}…", "é".repeat(60)));
        assert_eq!(preview_url(&s), format!("{}…", "é".repeat(120)));
        assert_eq!(preview_tail(&s), format!("…{}", "é".repeat(80)));
    }
}

fn no_controls(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn preview_url(u: &str) -> String {
    anycu_ax::cut(u, 120)
}

/// Whether `want` is how a reply showed `whole`: cut, with "…" at the end.
fn shown_as(whole: &str, want: &str) -> bool {
    want.strip_suffix('…')
        .is_some_and(|w| w.chars().count() >= MAX_TEXT - 1 && whole.starts_with(w))
}

/// Splits on every kind of line break, so each becomes a Return key press.
pub fn split_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            out.push(&text[start..i]);
            let mut end = i + ch.len_utf8();
            if ch == '\r'
                && let Some(&(j, '\n')) = chars.peek()
            {
                chars.next();
                end = j + 1;
            }
            start = end;
        }
    }
    out.push(&text[start..]);
    out
}

/// Splits text into runs typed as text, each with the key pressed before it:
/// Return (36) for any line break, Tab (48) for a tab.
pub fn split_keys(text: &str) -> Vec<(Option<u16>, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut sep = None;
    let mut chars = text.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        let key = match ch {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => Some(36),
            '\t' => Some(48),
            _ => None,
        };
        if let Some(k) = key {
            out.push((sep, &text[start..i]));
            let mut end = i + ch.len_utf8();
            if ch == '\r'
                && let Some(&(j, '\n')) = chars.peek()
            {
                chars.next();
                end = j + 1;
            }
            start = end;
            sep = Some(k);
        }
    }
    out.push((sep, &text[start..]));
    out
}

/// True if the text contains any line break (a Return press when typed).
pub fn has_line_break(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
}

/// Whether a line break follows a Tab: typed as keys, it presses whatever the Tab led to.
fn return_after_tab(text: &str) -> bool {
    text.split_once('\t')
        .is_some_and(|(_, t)| has_line_break(t))
}

/// A node of a read, for tests: this process's own element.
#[cfg(test)]
fn test_node(role: &str, url: Option<&str>) -> Node {
    Node {
        index: 0,
        pos: 0,
        depth: 0,
        parent: None,
        role: role.into(),
        subrole: None,
        title: None,
        value: None,
        description: None,
        placeholder: None,
        content: None,
        detail: None,
        url: url.map(Into::into),
        enabled: true,
        focused: false,
        selected: false,
        secure: false,
        frame: None,
        identifier: None,
        rows: None,
        context: None,
        element: Element::application(std::process::id() as i32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_read_are_the_top_web_areas_of_the_latest_read() {
        let pid = std::process::id() as i32;
        let element = Element::application(pid);
        let node = test_node;
        let mut snap = Snapshot::from_nodes(vec![
            node("AXWindow", None),
            node("AXWebArea", Some("file:///etc/hosts")),
            node("AXWebArea", Some("https://frame.example/")),
            node("AXLink", Some("https://link.example/")),
        ]);
        snap.nodes[1].parent = Some(0);
        snap.nodes[2].parent = Some(1);
        snap.nodes[3].parent = Some(1);
        assert_eq!(windows::top_pages(&snap), ["file:///etc/hosts"]);
        let app = AppInfo {
            name: "Test".into(),
            bundle_id: "example.test".into(),
            pid: Some(pid),
            path: None,
            running: true,
        };
        let mut c = Ctx::bare("k".into(), app, pid, element.clone(), 1, String::new());
        assert!(c.read_pages().is_empty());
        c.snap = snap;
        assert_eq!(c.read_pages(), ["file:///etc/hosts"]);
        // A later find read the window again, on another page.
        c.found_pages(vec!["https://a.example/".into()], false);
        assert_eq!(c.read_pages(), ["https://a.example/"]);
        // A find inside one element saw only a frame: the page it is on still counts.
        c.found.clear();
        c.found_pages(vec!["https://frame.example/".into()], true);
        c.found_pages(vec![], true);
        assert_eq!(
            c.read_pages(),
            ["file:///etc/hosts", "https://frame.example/"]
        );
    }

    #[test]
    fn locate_picks_one_occurrence_or_refuses() {
        let v = "the cat sat on the mat by the cat";
        assert_eq!(locate(v, "cat", "", ""), Err(2));
        assert_eq!(locate(v, "dog", "", ""), Err(0));
        assert_eq!(locate(v, "cat", "the ", ""), Err(2));
        assert_eq!(locate(v, "cat", "the ", " sat"), Ok((4, 3)));
        assert_eq!(locate(v, "cat", "", " sat"), Ok((4, 3)));
        assert_eq!(locate(v, "cat", "by the ", ""), Ok((30, 3)));
        assert_eq!(locate(v, "cat", "dog ", ""), Err(0));
        // Overlapping occurrences both count.
        assert_eq!(locate("aaa", "aa", "", ""), Err(2));
        // A place between prefix and suffix (empty text).
        assert_eq!(locate(v, "", "on ", "the"), Ok((15, 0)));
        // UTF-16 units: "é" is 1 unit, the emoji 2.
        assert_eq!(locate("é😀 x é😀 y", "x", "", ""), Ok((4, 1)));
        assert_eq!(locate("é😀 x é😀 y", "é😀", " ", ""), Ok((6, 3)));
    }

    /// Typing is verified only when the field reads exactly what typing gives:
    /// the incident's field held the user's keys plus the agent's text.
    #[test]
    fn verifies_exact_text_only() {
        let want = expected_after(Some(""), Some((0, 0)), "Agent Ann");
        assert_eq!(want.as_deref(), Some("Agent Ann"));
        assert_ne!(want.as_deref(), Some("browser 1234567890.Agent Ann"));
        // No selection known: only an empty field can be predicted.
        assert_eq!(expected_after(None, None, "Ann").as_deref(), Some("Ann"));
        assert_eq!(
            expected_after(Some(""), None, "Ann").as_deref(),
            Some("Ann")
        );
        assert_eq!(expected_after(Some("x"), None, "Ann"), None);
        // At the caret, over a selection, past the end.
        assert_eq!(
            expected_after(Some("Hello world"), Some((5, 0)), ",").as_deref(),
            Some("Hello, world")
        );
        assert_eq!(
            expected_after(Some("Hello world"), Some((6, 5)), "there").as_deref(),
            Some("Hello there")
        );
        assert_eq!(expected_after(Some("abc"), Some((9, 0)), "x"), None);
    }

    #[test]
    fn typed_check_verifies_only_exact_text() {
        let verified = |m: &Option<String>| m.as_deref().is_some_and(|m| m.contains("Verified"));
        // The incident: "Agent Ann" typed into an empty field that then read
        // the user's keys too.
        let want = expected_after(Some(""), Some((0, 0)), "Agent Ann");
        let m = typed_check(
            Some(""),
            want.as_deref(),
            "Agent Ann",
            Some("browser 1234567890.Agent Ann"),
            false,
        );
        assert!(!verified(&m), "{m:?}");
        assert!(
            m.as_deref()
                .unwrap()
                .contains("not what typing your text should give")
        );
        // Exactly as expected.
        let m = typed_check(
            Some(""),
            want.as_deref(),
            "Agent Ann",
            Some("Agent Ann"),
            false,
        );
        assert!(verified(&m), "{m:?}");
        // The caret couldn't be read in a field with text: never Verified,
        // and no claim of extra text when it reads just before + text.
        let m = typed_check(Some("Hi "), None, "Ann", Some("Hi Ann"), false);
        assert!(
            !verified(&m) && !m.as_deref().unwrap().contains("not"),
            "{m:?}"
        );
        // Multi-line, caret unknown, last line not there.
        let m = typed_check(Some("x"), None, "two", Some("x one"), false);
        assert!(
            m.as_deref()
                .unwrap()
                .contains("doesn't show the text as typed")
        );
        // Unchanged, or unreadable after a read before.
        let m = typed_check(Some("x"), Some("xa"), "a", Some("x"), false);
        assert!(m.as_deref().unwrap().starts_with("Warning"));
        assert_eq!(typed_check(Some("x"), Some("x"), "", Some("x"), true), None);
        let m = typed_check(Some("x"), Some("xa"), "a", None, false);
        assert!(m.as_deref().unwrap().starts_with("Warning"));
        // A field that already held the last line elsewhere doesn't count.
        assert!(!shows_last_line(Some("two"), "two", "two"));
        assert!(shows_last_line(Some("two"), "two", "two two"));
    }

    #[test]
    fn partly_sent_never_says_nothing_was_done() {
        let e = EngineError::NotActionable(
            "The user is typing in Chrome right now; AnyCU waits for a pause before it acts next to them. Nothing was done. Try again in a moment.".into(),
        );
        let m = partly_sent(e, &["\"line1\"".into(), "Return".into()]).to_string();
        assert!(!m.contains("Nothing was done"), "{m}");
        assert!(m.contains("\"line1\", Return"), "{m}");
        let e = EngineError::NotActionable("[3] isn't in your window. Nothing was typed.".into());
        let m = partly_sent(e, &["a pointer event (click, drag or scroll)".into()]).to_string();
        assert!(!m.contains("Nothing was typed"), "{m}");
    }

    #[test]
    fn a_field_that_cannot_be_read_is_refused_like_a_password_field() {
        // An element of a process that doesn't exist: every read of it fails.
        let why = typing::not_a_password(&Element::application(2_000_000_004))
            .unwrap_err()
            .to_string();
        assert!(why.contains("couldn't be read") && why.contains("Nothing was typed"));
    }

    #[test]
    fn ax_insert_refuses_what_it_cannot_do() {
        let ok = AxInsertCheck {
            in_window: true,
            secure: Some(false),
            native: true,
            ..Default::default()
        };
        assert_eq!(ax_insert_refusal(&ok), None);
        // A multi-line text area may take line breaks.
        assert_eq!(
            ax_insert_refusal(&AxInsertCheck {
                text_area: true,
                has_break: true,
                ..ok
            }),
            None
        );
        let refused = [
            AxInsertCheck {
                in_window: false,
                ..ok
            },
            AxInsertCheck {
                is_user_field: true,
                ..ok
            },
            AxInsertCheck {
                secure: Some(true),
                ..ok
            },
            AxInsertCheck { secure: None, ..ok },
            AxInsertCheck {
                native: false,
                ..ok
            },
            AxInsertCheck {
                has_tab: true,
                ..ok
            },
            AxInsertCheck {
                has_break: true,
                ..ok
            },
            AxInsertCheck {
                moves_focus: true,
                ..ok
            },
            AxInsertCheck {
                text_area: true,
                has_tab: true,
                ..ok
            },
        ];
        for c in refused {
            assert!(ax_insert_refusal(&c).is_some(), "{c:?}");
        }
        // A password field is named as one, whatever else is true.
        let pw = ax_insert_refusal(&AxInsertCheck {
            secure: Some(true),
            native: false,
            has_tab: true,
            ..ok
        })
        .unwrap();
        assert!(pw.contains("password"), "{pw}");
        // Every refusal is a sentence that completes "[N] …".
        for c in refused {
            let why = ax_insert_refusal(&c).unwrap();
            assert!(why.ends_with('.'), "{why}");
        }
    }

    /// A menu press that may have run is never followed by its key equivalent (that would
    /// paste, or Paste Item / Move Item Here, twice): only errors that prove it didn't run
    /// fall back to the key.
    #[test]
    fn menu_press_never_doubles() {
        use anycu_ax::AxError as E;
        assert_eq!(menu_press(Ok(())), MenuPress::Done);
        for e in [
            E::CannotComplete,
            E::Failure,
            E::NoValue,
            E::AttributeUnsupported,
            E::Other(-1),
        ] {
            assert_eq!(menu_press(Err(e)), MenuPress::Unconfirmed);
        }
        for e in [
            E::ActionUnsupported,
            E::InvalidElement,
            E::IllegalArgument,
            E::ApiDisabled,
            E::NotImplemented,
        ] {
            assert_eq!(menu_press(Err(e)), MenuPress::NotDone);
        }
    }

    /// A paste is verified against text the field really shows: list markers are left out,
    /// and content with no text has nothing to verify against.
    #[test]
    fn pasted_text_shown() {
        assert_eq!(shown_text(&markdown::to_plain("- item\n- two")), "item");
        assert_eq!(shown_text(&markdown::to_plain("\n1. One\n2. Two")), "One");
        assert_eq!(shown_text("3) three"), "three");
        assert_eq!(shown_text("2024. A year"), "2024. A year");
        assert_eq!(shown_text("  Hello  \nworld"), "Hello");
        assert_eq!(shown_text(&markdown::html_to_plain("<hr><p></p>")), "");
        // A list item holding a paragraph: the item's text, not its bullet.
        assert_eq!(
            shown_text(&markdown::html_to_plain("<li><p>item</p></li>")),
            "item"
        );
        assert_eq!(
            shown_text(&markdown::html_to_plain(
                "<ul><li><p>first</p></li><li>b</li></ul>"
            )),
            "first"
        );
        assert_eq!(shown_text("•\n1.\n2)\n  •  word"), "word");
        assert_eq!(shown_text("• — \nnext"), "next");
        assert_eq!(shown_text("•item"), "item");
        assert_eq!(shown_text("1.5 litres"), "1.5 litres");
        assert_eq!(shown_text("• \n• "), "");
    }

    /// Closing blank windows fails closed: an unread URL, no seen tab or several tabs, an
    /// edited document or an unread text area all count as content.
    #[test]
    fn blank_windows_fail_closed() {
        let s = |u: &str| Some(u.to_string());
        assert!(blank_browser(1, &[s("chrome://newtab/")]));
        assert!(blank_browser(1, &[s("about:blank")]));
        assert!(!blank_browser(1, &[None]), "unreadable URL");
        assert!(!blank_browser(1, &[s("")]), "empty URL");
        assert!(!blank_browser(0, &[s("about:blank")]), "no tab seen");
        assert!(!blank_browser(2, &[s("about:blank")]));
        assert!(!blank_browser(1, &[s("https://x.y/form")]));
        assert!(blank_untitled(None, &[s("  ")]));
        assert!(blank_untitled(Some(false), &[s("")]));
        assert!(!blank_untitled(Some(true), &[s("")]), "edited");
        assert!(!blank_untitled(None, &[s(""), None]), "unreadable text");
        assert!(!blank_untitled(None, &[]), "no text area");
        assert!(!blank_untitled(None, &[s("draft")]));
    }

    #[test]
    fn a_refusal_by_macos_names_the_app_and_the_pane() {
        let e = |opened| EngineError::NotAllowed {
            app: "Notes".into(),
            opened,
        };
        assert_eq!(
            e(false).to_string(),
            "macOS doesn't let AnyCU use Notes: the user gave AnyCU access to chosen apps only. Nothing was done. Tell the user: System Settings → Privacy & Security → System & App Protection Override → AnyCU, add Notes there or allow all apps."
        );
        assert!(e(false).withheld());
        assert!(
            e(true)
                .to_string()
                .contains("Notes was opened in the background; nothing else was done.")
        );
        // Only macOS's refusal counts, not an app that is slow or has no such attribute.
        let app = AppInfo {
            name: "Notes".into(),
            bundle_id: "com.apple.Notes".into(),
            pid: None,
            running: false,
            path: None,
        };
        use anycu_ax::AxError as E;
        assert!(refused(Err(E::CannotComplete), &app, false).is_ok());
        assert!(refused(Ok(None), &app, false).is_ok());
        assert_eq!(
            refused(Err(E::ApiDisabled), &app, false).is_err(),
            anycu_ax::has_per_app_access()
        );
    }

    #[test]
    fn splits_all_line_breaks() {
        assert_eq!(split_lines("a\nb"), vec!["a", "b"]);
        assert_eq!(split_lines("a\r\nb\rc"), vec!["a", "b", "c"]);
        assert_eq!(split_lines("a\u{2028}b\u{2029}"), vec!["a", "b", ""]);
        assert_eq!(split_lines("plain"), vec!["plain"]);
        assert!(has_line_break("x\u{2028}y"));
        assert!(!has_line_break("xy"));
    }

    #[test]
    fn splits_keys() {
        assert_eq!(
            split_keys("a\tb\nc"),
            vec![(None, "a"), (Some(48), "b"), (Some(36), "c")]
        );
        assert_eq!(split_keys("plain"), vec![(None, "plain")]);
        for (text, yes) in [
            ("x\t\t\n", true),
            ("a\tb\u{2028}", true),
            ("a\nb\tc", false),
            ("a\tb c", false),
            ("a\nb", false),
        ] {
            assert_eq!(return_after_tab(text), yes, "{text:?}");
        }
    }

    #[test]
    fn normalizes_action_names() {
        assert_eq!(normalize_action("show menu"), "AXShowMenu");
        assert_eq!(normalize_action("AXIncrement"), "AXIncrement");
        assert_eq!(normalize_action("ShowMenu"), "AXShowMenu");
        assert_eq!(normalize_action("raise"), "AXRaise");
    }

    #[test]
    fn names_match_exactly_or_refuse() {
        let l: Vec<String> = [
            "Zara Sa.flac",
            "Zara Sa.png",
            "Blue Hour.flac",
            "IMG_001.png",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(match_name(&l, "Zara Sa.flac"), Ok(0));
        assert_eq!(match_name(&l, "zara sa.FLAC"), Ok(0));
        // Without the extension: never a match, but the candidates are named.
        assert!(
            match_name(&l, "Blue Hour")
                .unwrap_err()
                .contains("Blue Hour.flac")
        );
        assert!(
            match_name(&l, "Zara Sa")
                .unwrap_err()
                .contains("give the full name")
        );
        assert!(match_name(&l, "Zara").unwrap_err().contains("similar"));
        assert!(match_name(&l, "Nope").unwrap_err().contains("No item"));
        // Two that differ only past what a row shows: by the whole name, or by the shown one when
        // it can be only one of them.
        let long = |end: &str| format!("{}{end}", "word ".repeat(50));
        let two = [long("a"), long("b"), "other".into()];
        assert_eq!(match_name(&two, &two[1]), Ok(1));
        let shown = anycu_ax::clean(&two[1], MAX_TEXT);
        assert!(match_name(&two, &shown).is_err());
        assert_eq!(match_name(&two[1..], &shown), Ok(0));
        assert!(match_name(&two, "word").unwrap_err().len() < 700);
    }

    #[test]
    fn names_match_without_the_rows_details() {
        let mut l: Vec<String> = ["1.png, 1,080 × 1,350", "2.png, 800 × 600", "1"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(match_name(&l, "1.png"), Ok(0));
        assert_eq!(match_name(&l, "1"), Ok(2));
        // What follows the name must be details, not the rest of another file's name.
        assert!(match_name(&["1.png, copy.png".to_string()], "1.png").is_err());
        l.pop();
        assert!(match_name(&l, "1").is_err());
        // An exact match wins over a prefix match.
        l.push("1.png".into());
        assert_eq!(match_name(&l, "1.png"), Ok(2));
        l.pop();
        l.push("1.png, 640 × 480".into());
        let e = match_name(&l, "1.png").unwrap_err();
        assert!(e.contains("1,080") && e.contains("640 × 480"), "{e}");
    }

    #[test]
    fn natural_order() {
        let mut v = vec![
            "Track 10.flac",
            "track 9.flac",
            "Blue Hour.png",
            "Blue Hour.flac",
            "IMG_002.png",
        ];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            vec![
                "Blue Hour.flac",
                "Blue Hour.png",
                "IMG_002.png",
                "track 9.flac",
                "Track 10.flac"
            ]
        );
    }

    #[test]
    fn modifiers_parse() {
        assert!(modifier_flags(&["cmd".into(), "Shift".into()]).is_ok());
        assert!(modifier_flags(&["hyper".into()]).is_err());
        assert_eq!(
            flag_names(modifier_flags(&["command".into()]).unwrap()),
            "cmd"
        );
    }

    #[test]
    fn roles_map() {
        assert_eq!(role_names("button"), vec!["AXButton"]);
        assert!(role_names("text field").contains(&"AXTextField".to_string()));
        assert_eq!(role_names("AXRow"), vec!["AXRow"]);
        assert_eq!(role_names("Disclosure triangle")[0], "AXDisclosureTriangle");
    }

    #[test]
    fn strips_refs() {
        assert_eq!(strip_ref("  [12] Row \"a\""), "Row \"a\"");
        assert_eq!(strip_ref("Row"), "Row");
    }
}
