//! Compact, indexed snapshots of an element tree.
//!
//! One round trip per element (`AXUIElementCopyMultipleAttributeValues`), DFS
//! pre-order, and pruning of empty layout groups so the text sent to a model
//! stays small. Long native lists are read through `AXVisibleRows` (only what
//! is on screen) and each native row is one line, so a folder of 800 files
//! costs what its visible rows cost.
//!
//! Every node carries an identity fingerprint (`Node::key`: role, labels and
//! what it shows). [`Refs`] turns positions into refs that stay the same while
//! an element exists and shows the same thing, and change when a recycled
//! view starts showing something else.

use crate::cf::{CfRef, cfstr};
use crate::element::{AxError, Element, Value};
use anycu_sys::{CGPoint, CGRect, CGSize};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Why a caller keeps a frame from being read or used: the note its row carries, and what an
/// action into it is refused with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub row: String,
    pub refusal: String,
}

/// Asked for the address of a page or frame ("" when it can't be read); `Some` withholds it.
pub type FrameRule = Arc<dyn Fn(&str) -> Option<Held> + Send + Sync>;

#[derive(Clone)]
pub struct Limits {
    pub max_nodes: usize,
    pub max_depth: usize,
    /// Drop empty layout groups and zero-size leaves.
    pub prune: bool,
    /// Read only the visible rows of long native lists (see `LONG_LIST`).
    pub visible_rows: bool,
    /// Frames (web pages inside another) this withholds become one row.
    pub frames: Option<FrameRule>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_nodes: 1500,
            max_depth: 48,
            prune: true,
            visible_rows: true,
            frames: None,
        }
    }
}

impl Limits {
    /// Everything: no budget, no visible-rows shortcut (for searches).
    pub fn exhaustive(max_nodes: usize) -> Self {
        Self {
            max_nodes,
            visible_rows: false,
            ..Self::default()
        }
    }
}

/// A list's rows when only the visible ones were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowWindow {
    pub total: usize,
    /// 1-based positions of the first and last visible row, when known.
    pub first: Option<usize>,
    pub last: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Node {
    /// The ref shown to agents (`[N]`). Equals the position until
    /// [`Refs::assign`] gives it a stable ref.
    pub index: u32,
    /// Position in `Snapshot::nodes`.
    pub pos: u32,
    pub depth: u16,
    /// Position of the parent node.
    pub parent: Option<u32>,
    pub role: String,
    pub subrole: Option<String>,
    pub title: Option<String>,
    pub value: Option<String>,
    pub description: Option<String>,
    pub placeholder: Option<String>,
    /// For a native row folded into one line: its first text (the item's name).
    pub content: Option<String>,
    /// …and its other texts (date, size, kind), joined.
    pub detail: Option<String>,
    /// `AXURL`: a file path (Finder items) or a web address (links, pages).
    pub url: Option<String>,
    pub enabled: bool,
    pub focused: bool,
    pub selected: bool,
    pub secure: bool,
    pub frame: Option<CGRect>,
    /// `AXIdentifier`: stable across languages (e.g. a panel's "OKButton").
    pub identifier: Option<String>,
    /// Set on a long list read through its visible rows.
    pub rows: Option<RowWindow>,
    /// What the row (or cell) around this element shows, as a hash: part of
    /// its identity, so a "Delete" button keeps its ref only while it sits in
    /// a row showing the same thing (see [`row_context`]).
    pub context: Option<u64>,
    pub element: Element,
}

impl Node {
    /// Centre of the element in screen coordinates.
    pub fn center(&self) -> Option<CGPoint> {
        self.frame.map(|f| CGPoint {
            x: f.origin.x + f.size.width / 2.0,
            y: f.origin.y + f.size.height / 2.0,
        })
    }

    /// The text that names this element for people and agents.
    pub fn label(&self) -> Option<&str> {
        self.title
            .as_deref()
            .or(self.description.as_deref())
            .or(self.content.as_deref())
            .or(if self.secure {
                None
            } else {
                self.value.as_deref()
            })
            .or(self.placeholder.as_deref())
    }

    /// Identity fingerprint: what makes this the element the agent saw (role,
    /// labels, what a row shows, its file or link), not its changing state
    /// (focus, selection, a field's text, a checkbox's value).
    pub fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.role.hash(&mut h);
        self.subrole.hash(&mut h);
        self.title.hash(&mut h);
        self.description.hash(&mut h);
        self.placeholder.hash(&mut h);
        self.identifier.hash(&mut h);
        self.content.hash(&mut h);
        self.url.hash(&mut h);
        // Without a URL, a row's other columns (detail) tell apart two rows
        // that show the same name.
        if self.url.is_none() {
            self.detail.hash(&mut h);
        }
        let labelled = self.title.is_some()
            || self.description.is_some()
            || self.identifier.is_some()
            || self.placeholder.is_some()
            || self.content.is_some();
        if !labelled && !STATE_VALUE_ROLES.contains(&self.role.as_str()) && !self.secure {
            // A plain text's value is what it is (a static text, a cell).
            self.value.hash(&mut h);
        }
        h.finish()
    }

    /// `key` plus the row around the element: the identity refs are kept by.
    pub fn full_key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.key().hash(&mut h);
        self.context.hash(&mut h);
        h.finish()
    }

    /// Whether anything names this element (so two of them can be told apart).
    pub fn labelled(&self) -> bool {
        self.title.is_some()
            || self.description.is_some()
            || self.identifier.is_some()
            || self.placeholder.is_some()
            || self.content.is_some()
            || self.url.is_some()
            || (self.value.is_some() && !STATE_VALUE_ROLES.contains(&self.role.as_str()))
    }
}

/// Hash of what a row or cell shows: its folded content, else the first
/// texts inside it (from `nodes`, in tree order after position `i`).
fn row_hash(nodes: &[Node], i: usize) -> u64 {
    let n = &nodes[i];
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if n.content.is_some() || n.url.is_some() {
        n.content.hash(&mut h);
        n.detail.hash(&mut h);
        n.url.hash(&mut h);
        return h.finish();
    }
    let mut texts = 0;
    for m in nodes.iter().skip(i + 1) {
        if m.depth <= n.depth {
            break;
        }
        for t in [&m.title, &m.description, &m.content, &m.url]
            .into_iter()
            .flatten()
        {
            t.hash(&mut h);
            texts += 1;
        }
        if !m.secure
            && !STATE_VALUE_ROLES.contains(&m.role.as_str())
            && let Some(v) = &m.value
        {
            v.hash(&mut h);
            texts += 1;
        }
        if texts >= 4 {
            break;
        }
    }
    h.finish()
}

/// Sets each node's `context`: the hash of the nearest row or cell around it.
fn set_contexts(nodes: &mut [Node]) {
    let rows: Vec<Option<u64>> = (0..nodes.len())
        .map(|i| matches!(nodes[i].role.as_str(), "AXRow" | "AXCell").then(|| row_hash(nodes, i)))
        .collect();
    for i in 0..nodes.len() {
        let mut p = nodes[i].parent;
        for _ in 0..8 {
            let Some(pp) = p else { break };
            let pp = pp as usize;
            if let Some(h) = rows.get(pp).copied().flatten() {
                nodes[i].context = Some(h);
                break;
            }
            p = nodes.get(pp).and_then(|x| x.parent);
        }
    }
}

/// The `context` of a live element: what the row or cell around it shows now
/// (re-read), comparable with the `context` recorded in a snapshot.
pub fn row_context(el: &Element) -> Option<u64> {
    let mut cur = el.clone();
    for _ in 0..8 {
        let p = cur.element_attr("AXParent")?;
        match p.str_attr("AXRole").as_deref() {
            Some("AXRow" | "AXCell") => {
                let snap = Snapshot::capture(
                    &p,
                    Limits {
                        max_nodes: 60,
                        visible_rows: false,
                        ..Limits::default()
                    },
                );
                return (!snap.nodes.is_empty()).then(|| row_hash(&snap.nodes, 0));
            }
            Some("AXWindow" | "AXApplication" | "AXSheet") | None => return None,
            _ => cur = p,
        }
    }
    None
}

/// Roles whose value is changing state rather than a name.
pub const STATE_VALUE_ROLES: &[&str] = &[
    "AXTextField",
    "AXTextArea",
    "AXSearchField",
    "AXComboBox",
    "AXSecureTextField",
    "AXCheckBox",
    "AXRadioButton",
    "AXSlider",
    "AXScrollBar",
    "AXValueIndicator",
    "AXIncrementor",
    "AXStepper",
    "AXProgressIndicator",
    "AXBusyIndicator",
    "AXLevelIndicator",
    "AXSwitch",
    "AXToggle",
    "AXDisclosureTriangle",
    "AXPopUpButton",
    "AXMenuButton",
    "AXSplitter",
    "AXDateField",
    "AXTimeField",
    "AXColorWell",
    "AXWindow",
    "AXSheet",
    "AXWebArea",
    "AXTabGroup",
    "AXRadioGroup",
];

#[derive(Debug)]
pub struct Snapshot {
    pub nodes: Vec<Node>,
    /// AX elements visited, including pruned ones.
    pub visited: usize,
    pub truncated: bool,
    /// Reading stopped at the time limit (`MAX_TIME`): the app answers slowly.
    pub slow: bool,
    /// Position of the first node read after the budget ran out (see `capture`).
    pub tail_from: Option<usize>,
    pub elapsed: Duration,
    /// ref → position, once refs are assigned.
    ids: HashMap<u32, u32>,
}

const ATTRS: [&str; 14] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXValue",
    "AXDescription",
    "AXPlaceholderValue",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXPosition",
    "AXSize",
    "AXChildren",
    "AXIdentifier",
    "AXURL",
];

/// Roles whose children are rows of data. Past the node budget their
/// remaining rows are skipped, so the controls after them still show.
const COLLECTION_ROLES: [&str; 8] = [
    "AXOutline",
    "AXTable",
    "AXList",
    "AXBrowser",
    "AXGrid",
    "AXRow",
    "AXColumn",
    "AXCell",
];

/// A native list with more rows than this is read through its visible rows.
const LONG_LIST: usize = 30;

/// Past the node budget, up to this many more nodes are read…
const TAIL_NODES: usize = 200;
/// …at this depth or shallower: the window's remaining controls (a panel's
/// Save and Cancel buttons after a long file list), not the rest of the list.
const TAIL_DEPTH: u16 = 3;

/// Roles that only arrange other elements; dropped when they carry no text.
const LAYOUT_ROLES: [&str; 6] = [
    "AXGroup",
    "AXUnknown",
    "AXSplitGroup",
    "AXLayoutArea",
    "AXLayoutItem",
    "AXScrollArea",
];

/// Inside a native row, these stay elements of their own (they do something);
/// everything else becomes the row's text.
const ROW_CONTROLS: [&str; 12] = [
    "AXButton",
    "AXCheckBox",
    "AXRadioButton",
    "AXDisclosureTriangle",
    "AXPopUpButton",
    "AXMenuButton",
    "AXLink",
    "AXSlider",
    "AXComboBox",
    "AXIncrementor",
    "AXSwitch",
    "AXTextArea",
];

/// Elements read inside one row (its cells and texts).
const ROW_BUDGET: usize = 14;

/// What is read for a row's cells and texts: no frames (computing them is
/// most of an app's cost per element, and a folded row's parts don't need one).
/// The placeholder and identifier are for `keep_secure`, which knows a field by its name.
const FOLD_ATTRS: [&str; 14] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXValue",
    "AXDescription",
    "AXPlaceholderValue",
    "AXEnabled",
    "AXFocused",
    "AXNone",
    "AXNone",
    "AXNone",
    "AXChildren",
    "AXIdentifier",
    "AXURL",
];

struct Raw {
    role: String,
    subrole: Option<String>,
    title: Option<String>,
    value: Option<String>,
    description: Option<String>,
    placeholder: Option<String>,
    enabled: bool,
    focused: bool,
    selected: bool,
    secure: bool,
    frame: Option<CGRect>,
    identifier: Option<String>,
    url: Option<String>,
    children: Vec<Element>,
}

/// A text is read up to here: a search, a rule and its identity go by all of it. Whoever shows it
/// cuts it.
pub const FULL_TEXT: usize = 60_000;

/// `line` shows this much of a name or value; of a static text everything.
const SHOWN: usize = 120;

/// Live readings some apps append to names (Chrome's tab titles carry the
/// tab's memory use): dropped, so the element keeps one identity.
fn strip_live(s: String) -> String {
    match s.find(" - Memory usage - ") {
        Some(i) => s[..i].to_string(),
        None => s,
    }
}

/// A password field some read saw. A page's "show password" button turns it into an ordinary
/// text field whose value is the password: it stays a password field for AnyCU.
struct Secure {
    element: Element,
    pid: Option<i32>,
    window: Option<u32>,
    label: Option<String>,
    frame: Option<CGRect>,
    /// The page a field of a web page is in (`page_of`).
    page: Option<Page>,
    /// Whether `page` is known: no page then means a native field.
    told: bool,
}

/// A whole web page, as its window showed it.
#[derive(Clone)]
struct Page {
    area: Element,
    /// Its middle, from the window's top left corner.
    middle: CGPoint,
    /// The page seen in its place after the window left it (`settle_left`).
    after: Option<Element>,
    /// The browser destroyed it and the next page was drawn: it never shows again.
    over: bool,
}

/// The password fields seen, the oldest first.
// shortcut: process-wide, so one session's memory also covers another's (only ever stricter),
// and the last 256 fields; keep it per workspace if that many are ever in use at once.
static SECURE: std::sync::Mutex<Vec<Secure>> = std::sync::Mutex::new(Vec::new());

/// The roles a password field can have once its text is shown.
fn takes_text(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
    )
}

/// What names a field apart from its text.
fn field_name(raw: &Raw) -> Option<String> {
    [
        &raw.title,
        &raw.description,
        &raw.placeholder,
        &raw.identifier,
    ]
    .into_iter()
    .flatten()
    .next()
    .map(|s| s.chars().take(100).collect())
}

/// Remembers a password field, and makes a text field that was one read as one again: by the
/// element itself, or (an app that re-created it) by its name in the same window, or by its
/// place when neither has a name.
fn keep_secure(el: &Element, raw: &mut Raw) {
    if !raw.secure && !takes_text(&raw.role) {
        return;
    }
    let (pid, label) = (el.pid(), field_name(raw));
    {
        let seen = SECURE.lock().unwrap();
        if let Some(s) = seen.iter().find(|s| s.element.same(el)) {
            let told = s.told;
            drop(seen);
            withhold(raw);
            // The page it is in couldn't be told so far.
            if !told && let Some(page) = page_of(el) {
                let mut seen = SECURE.lock().unwrap();
                if let Some(s) = seen.iter_mut().find(|s| s.element.same(el)) {
                    (s.page, s.told) = (page, true);
                }
            }
            return;
        }
        // Any other text field costs the app nothing more.
        if !raw.secure && !seen.iter().any(|s| s.named(pid, &label)) {
            return;
        }
    }
    // A row's parts are read without it (`FOLD_ATTRS`).
    if raw.frame.is_none() {
        raw.frame = place(el);
    }
    // (Once more: a busy app may answer the second time.)
    let page = page_of(el).or_else(|| page_of(el));
    let now = Secure {
        element: el.clone(),
        pid,
        window: el.window_id(),
        label,
        frame: raw.frame,
        told: page.is_some(),
        page: page.flatten(),
    };
    let mut seen = SECURE.lock().unwrap();
    if raw.secure || seen.iter().any(|s| s.is(&now)) {
        withhold(raw);
        remember(&mut seen, now);
    }
}

/// Adds a field, or puts it in the place of the one it re-creates.
fn remember(seen: &mut Vec<Secure>, now: Secure) {
    // Also in the same place: two fields of one name ("Password", twice) are both kept, so each
    // is still known by its element when the page renames it too. And the one of another page, which
    // Back can bring back.
    let other_page =
        |s: &Secure| matches!((&s.page, &now.page), (Some(a), Some(b)) if !a.area.same(&b.area));
    if let Some(old) = seen
        .iter_mut()
        .find(|s| s.is(&now) && same_frame(s.frame, now.frame) && !other_page(s))
    {
        *old = now;
        return;
    }
    if seen.len() >= 256 {
        seen.remove(0);
    }
    seen.push(now);
}

impl Secure {
    fn named(&self, pid: Option<i32>, label: &Option<String>) -> bool {
        self.pid == pid && self.label == *label
    }

    /// Whether `now` is this field, re-created.
    fn is(&self, now: &Secure) -> bool {
        self.named(now.pid, &now.label)
            && (self.window == now.window || self.window.is_none() || now.window.is_none())
            && (self.label.is_some() || (self.frame.is_some() && same_frame(self.frame, now.frame)))
    }
}

/// Reads as the password field it was: no value, no text inside it, and the same identity.
fn withhold(raw: &mut Raw) {
    raw.secure = true;
    raw.value = None;
    raw.children.clear();
    if raw.role != "AXSecureTextField" {
        raw.subrole = Some("AXSecureTextField".into());
    }
}

/// Whether `el` is a password field, or was one when it was read before (see `keep_secure`).
/// `None`: it can't be told, because the app gave no answer about it (it is busy, or the element
/// is gone). Whatever protects a password field takes that as "may be one"; only code that names
/// or draws something may take it as "no".
pub fn is_secure(el: &Element) -> Option<bool> {
    // Asked one by one: a read of many attributes leaves out the ones that failed.
    el.attr("AXRole").ok()?;
    el.attr("AXSubrole").ok()?;
    read_node(el).map(|n| n.secure)
}

fn place(el: &Element) -> Option<CGRect> {
    match (el.attr("AXPosition"), el.attr("AXSize")) {
        (Ok(Some(Value::Point(origin))), Ok(Some(Value::Size(size)))) => {
            Some(CGRect { origin, size })
        }
        _ => None,
    }
}

/// The whole page a web page's field is in: the topmost web area above it (a frame has one of its
/// own), if that names its window now. `Some(None)`: a native field. `None`: it can't be told.
fn page_of(el: &Element) -> Option<Option<Page>> {
    let (mut cur, mut area) = (el.clone(), None);
    for _ in 0..200 {
        let up = match cur.attr("AXParent").ok()? {
            Some(Value::Element(up)) => up,
            // The app itself, with no window on the way.
            _ => {
                let top = cur.str_attr("AXRole").as_deref() == Some("AXApplication");
                return (top && area.is_none()).then_some(None);
            }
        };
        match up.attr("AXRole").ok()??.as_str() {
            Some("AXWebArea") => area = Some(up.clone()),
            Some("AXWindow") => {
                let Some(area) = area else {
                    return Some(None);
                };
                if !shows(&area.attr("AXWindow")) {
                    return None;
                }
                let (page, window) = (place(&area)?, place(&up)?);
                let middle = CGPoint {
                    x: page.origin.x + page.size.width / 2.0 - window.origin.x,
                    y: page.origin.y + page.size.height / 2.0 - window.origin.y,
                };
                return Some(Some(Page {
                    area,
                    middle,
                    after: None,
                    over: false,
                }));
            }
            _ => {}
        }
        cur = up;
    }
    None
}

/// Whether a page that answers `window` to `AXWindow` is one its window shows.
fn shows(window: &Result<Option<Value>, AxError>) -> bool {
    matches!(window, Ok(Some(_)))
}

/// Whether the answer of a page that once named its window says no window shows it now: a browser
/// keeps a page it has left (for Back), and one in another tab, with every place in it. One it
/// doesn't keep is destroyed, and answers that it is invalid. Any other error is no such answer.
fn left(window: &Result<Option<Value>, AxError>) -> bool {
    matches!(window, Ok(None) | Err(AxError::InvalidElement))
}

/// Whether a field whose element is gone is out of the picture too. `page`: what the page it was in
/// answers to `AXWindow` (`None`: a native field, if that is `told`), and whether the page is `gone`. A page still shown
/// removed the field; the picture of one that was destroyed stays up like that of one that was left
/// (Chrome 159, 2026-12-24, going to a page busy for 3 s: invalid from the first read, 0.4 s after
/// Return in the address bar, and the old picture still up at 3.0 s).
fn removed(told: bool, page: Option<(&Result<Option<Value>, AxError>, bool)>) -> bool {
    page.map_or(told, |(window, gone)| gone || shows(window))
}

impl Page {
    /// Whether the window shows another page in this one's place. That this page has no window is
    /// not enough: Chrome keeps its picture up until the next page draws (4 s measured).
    fn gone(&self) -> bool {
        self.over
            || left(&self.area.attr("AXWindow"))
                && self
                    .after
                    .as_ref()
                    .is_some_and(|a| shows(&a.attr("AXWindow")))
    }

    fn destroyed(&self) -> bool {
        matches!(self.area.attr("AXWindow"), Err(AxError::InvalidElement))
    }
}

/// Keeps what was found out about `pages` with every field in them.
fn note_pages(pages: &[Page]) {
    for s in SECURE.lock().unwrap().iter_mut() {
        if let Some(p) = &mut s.page
            && let Some(q) = pages.iter().find(|q| q.area.same(&p.area))
        {
            *p = q.clone();
        }
    }
}

/// A field of a page that couldn't be told, whose element is gone: it is out of the picture once
/// `snap` shows a loaded page where the field was (0.1 s later, as in `settle_left`).
// shortcut: one in a window that shows no page there any more keeps its pictures back until the
// window closes; it takes an app that failed to answer at every read of the field.
fn settle_untold(window: u32, snap: &Snapshot) {
    let fields: Vec<(Element, CGRect)> = SECURE
        .lock()
        .unwrap()
        .iter()
        .filter(|s| !s.told && s.window == Some(window))
        .filter_map(|s| Some((s.element.clone(), s.frame?)))
        .collect();
    let gone: Vec<Element> = fields
        .into_iter()
        .filter(|(el, f)| {
            matches!(el.attr("AXPosition"), Err(AxError::InvalidElement))
                && snap.nodes.iter().any(|n| {
                    n.role == "AXWebArea"
                        && n.frame.is_some_and(|w| holds_middle(w, *f))
                        && n.element.bool_attr("AXLoaded") == Some(true)
                        && shows(&n.element.attr("AXWindow"))
                })
        })
        .map(|(el, _)| el)
        .collect();
    if gone.is_empty() {
        return;
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    // (Kept, so that the field is still known when the page makes it again.)
    for s in SECURE.lock().unwrap().iter_mut() {
        s.told |= gone.iter().any(|g| g.same(&s.element));
    }
}

/// Whether the middle of `f` lies in `w`.
fn holds_middle(w: CGRect, f: CGRect) -> bool {
    let (x, y) = (
        f.origin.x + f.size.width / 2.0,
        f.origin.y + f.size.height / 2.0,
    );
    (w.origin.x..w.origin.x + w.size.width).contains(&x)
        && (w.origin.y..w.origin.y + w.size.height).contains(&y)
}

/// Notes which pages with a password field `window` has left for a loaded one that `snap`, a read
/// of it, shows in the same place, so that `secure_places` leaves their fields out. Waits 0.1 s when
/// it finds one: the new page is listed just before it is drawn (under 50 ms measured in Chrome).
pub fn settle_left(window: &Element, snap: &Snapshot) {
    let Some(id) = window.window_id() else { return };
    settle_untold(id, snap);
    let mut pages: Vec<Page> = vec![];
    for s in SECURE.lock().unwrap().iter() {
        if let Some(p) = s.page.as_ref().filter(|p| s.window == Some(id) && !p.over)
            && !pages.iter().any(|q| q.area.same(&p.area))
        {
            pages.push(p.clone());
        }
    }
    let (mut over, mut pages): (Vec<_>, Vec<_>) = pages.into_iter().partition(Page::gone);
    // (One kept for Back can be destroyed later.)
    over.retain(Page::destroyed);
    over.iter_mut().for_each(|p| p.over = true);
    note_pages(&over);
    pages.retain(|p| left(&p.area.attr("AXWindow")));
    if pages.is_empty() {
        return;
    }
    let Some(CGRect { origin, .. }) = place(window) else {
        return;
    };
    let shown: Vec<(&Element, CGRect)> = snap
        .nodes
        .iter()
        .filter(|n| n.role == "AXWebArea")
        .filter_map(|n| Some((&n.element, n.frame?)))
        .filter(|(e, _)| e.bool_attr("AXLoaded") == Some(true) && shows(&e.attr("AXWindow")))
        .collect();
    // (By its place: a side panel is a page of its own.)
    let next = |p: &Page| {
        let (x, y) = (origin.x + p.middle.x, origin.y + p.middle.y);
        shown.iter().find(|(e, f)| {
            !e.same(&p.area)
                && (f.origin.x..f.origin.x + f.size.width).contains(&x)
                && (f.origin.y..f.origin.y + f.size.height).contains(&y)
        })
    };
    for p in &mut pages {
        p.after = next(p).map(|(e, _)| (*e).clone());
    }
    pages.retain(|p| p.after.is_some());
    if pages.is_empty() {
        return;
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    for p in &mut pages {
        p.over = p.destroyed();
    }
    note_pages(&pages);
}

/// Where the password fields of the windows `ids` are on screen now: every one seen in them that is
/// still there, but for those of a page the window has left (`settle_left`), and `also`. `None`: the
/// place of one can't be told. Asks nothing with none of either.
pub fn secure_places(pid: i32, ids: &[u32], also: &[Element]) -> Option<Vec<CGRect>> {
    let mut els: Vec<(Element, bool)> = vec![];
    // (Whether each is gone, and whether a field missing from it was removed.)
    let mut pages: Vec<(Element, bool, bool)> = vec![];
    // (Copied: nothing is asked of an app while the lock is held.)
    let mut kept = vec![];
    for s in SECURE.lock().unwrap().iter() {
        // (A web page can be drawn by another process, so by the window first.)
        let here = s
            .window
            .map_or(s.pid == Some(pid), |window| ids.contains(&window));
        if here {
            kept.push((s.element.clone(), s.page.clone(), s.told));
        }
    }
    for (el, page, told) in kept {
        // Each page is asked once.
        let (gone, removed) = match page {
            None => (false, removed(told, None)),
            Some(p) => match pages.iter().find(|(q, ..)| q.same(&p.area)) {
                Some((_, gone, removed)) => (*gone, *removed),
                None => {
                    let gone = p.gone();
                    let removed = removed(told, Some((&p.area.attr("AXWindow"), gone)));
                    pages.push((p.area, gone, removed));
                    (gone, removed)
                }
            },
        };
        if !gone {
            els.push((el, removed));
        }
    }
    for e in also {
        if !els.iter().any(|(k, _)| k.same(e)) {
            els.push((e.clone(), true));
        }
    }
    let mut out = vec![];
    for (el, removed) in els {
        match (el.attr("AXPosition"), el.attr("AXSize")) {
            (Err(AxError::InvalidElement), _) | (_, Err(AxError::InvalidElement)) if removed => {}
            (Ok(Some(Value::Point(origin))), Ok(Some(Value::Size(size)))) => {
                out.push(CGRect { origin, size })
            }
            // An app that ended doesn't answer either.
            _ if el.pid().is_some_and(|p| !anycu_sys::process_alive(p)) => {}
            _ => return None,
        }
    }
    Some(out)
}

/// Whether a password field of `el`'s process is remembered. Asks the app nothing.
fn remembers(el: &Element) -> bool {
    let pid = el.pid();
    SECURE.lock().unwrap().iter().any(|s| s.pid == pid)
}

/// Whether `el`, a text field that is no password field now, was one before. Asks the app nothing
/// while no password field of its process is remembered, so it is cheap for every row of a list.
/// For naming rows only: one that can't be read counts as none (its text can't be read either).
pub fn was_secure(el: &Element) -> bool {
    remembers(el) && is_secure(el) == Some(true)
}

fn read(el: &Element, names: &[CfRef]) -> Option<Raw> {
    let vals = el.attrs(names).ok()?;
    let text = |i: usize| -> Option<String> {
        vals[i]
            .as_ref()
            .and_then(Value::display_text)
            .map(strip_live)
            .map(|s| clean(&s, FULL_TEXT))
            .filter(|s| !s.is_empty())
    };
    let flag = |i: usize| vals[i].as_ref().and_then(Value::as_bool).unwrap_or(false);
    let role = text(0).unwrap_or_else(|| "AXUnknown".into());
    let subrole = text(1);
    let secure = role == "AXSecureTextField" || subrole.as_deref() == Some("AXSecureTextField");
    let frame = match (&vals[9], &vals[10]) {
        (Some(Value::Point(p)), Some(Value::Size(s))) => Some(CGRect {
            origin: *p,
            size: *s,
        }),
        _ => None,
    };
    let children = match &vals[11] {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| match v {
                Value::Element(e) => Some(e.clone()),
                _ => None,
            })
            .collect(),
        _ => vec![],
    };
    let url = match &vals[13] {
        Some(Value::Url(u)) => Some(u.clone()),
        _ => None,
    };
    let mut raw = Raw {
        title: text(2),
        value: if secure { None } else { text(3) },
        description: text(4),
        placeholder: text(5),
        enabled: vals[6].as_ref().and_then(Value::as_bool).unwrap_or(true),
        focused: flag(7),
        selected: flag(8),
        identifier: text(12),
        role,
        subrole,
        secure,
        frame,
        url,
        children,
    };
    keep_secure(el, &mut raw);
    Some(raw)
}

/// The longest a snapshot keeps reading (each element may take up to the 1 s messaging
/// timeout when the app is busy).
pub const MAX_TIME: Duration = Duration::from_millis(2500);

/// Whether `el` is new to a walk; some apps report cycles (an element among its own descendants).
fn first_visit(seen: &mut HashMap<usize, Vec<Element>>, el: &Element) -> bool {
    let bucket = seen.entry(el.hash()).or_default();
    let new = !bucket.iter().any(|e| e.same(el));
    if new {
        bucket.push(el.clone());
    }
    new
}

/// For a long native list: how many rows it has, and the ones that are visible.
fn visible_rows(el: &Element, role: &str) -> Option<(usize, Vec<Element>)> {
    let (all, vis) = match role {
        "AXList" | "AXGrid" => ("AXChildren", "AXVisibleChildren"),
        "AXOutline" | "AXTable" => ("AXRows", "AXVisibleRows"),
        _ => return None,
    };
    let total = el.count(all).filter(|n| *n > LONG_LIST)?;
    let visible = el.elements_attr(vis);
    (!visible.is_empty()).then_some((total, visible))
}

/// How many elements `Snapshot::password_near` visits at most, each a round trip to the app
/// (about 30 µs in Chrome: 87 ms for 3,000, 2026-12-24). Most windows have fewer.
const NEAR: usize = 3_000;

/// What `outward` walks.
trait Tree {
    type El: Clone;
    fn parent(&mut self, el: &Self::El) -> Option<Self::El>;
    fn same(&self, a: &Self::El, b: &Self::El) -> bool;
    /// Whether the walk comes to `el` for the first time.
    fn first(&mut self, el: &Self::El) -> bool;
    /// Looks at `el` and gives its children; `None` ends the walk.
    fn visit(&mut self, el: &Self::El) -> Option<Vec<Self::El>>;
}

/// Visits at most `budget` elements outward from `start`: what is inside it, then what is inside
/// its parent, and so on up to `root` (where it goes when a parent is missing). At each level the
/// nearest siblings come first, each with everything inside it in document order.
fn outward<T: Tree>(t: &mut T, start: T::El, root: &T::El, mut budget: usize) {
    let mut stack = vec![start.clone()];
    let mut at = start;
    loop {
        while let Some(el) = stack.pop() {
            if !t.first(&el) {
                continue;
            }
            if budget == 0 {
                return;
            }
            budget -= 1;
            let Some(kids) = t.visit(&el) else { return };
            stack.extend(kids.into_iter().rev());
        }
        if budget == 0 || t.same(&at, root) {
            return;
        }
        budget -= 1;
        let up = match t.parent(&at) {
            Some(p) if t.first(&p) => p,
            _ if t.first(root) => root.clone(),
            _ => return,
        };
        let Some(mut kids) = t.visit(&up) else { return };
        if let Some(i) = kids.iter().position(|k| t.same(k, &at)) {
            kids = nearest_first(kids, i);
        }
        stack.extend(kids.into_iter().rev());
        at = up;
    }
}

/// The items around position `i`, without it: the one before, the one after, two before…
fn nearest_first<E>(mut items: Vec<E>, i: usize) -> Vec<E> {
    let mut after = items.split_off(i + 1).into_iter();
    items.pop();
    let mut before = items.into_iter().rev();
    let mut out = Vec::with_capacity(before.len() + after.len());
    while before.len() + after.len() > 0 {
        out.extend(before.next());
        out.extend(after.next());
    }
    out
}

/// The search of `Snapshot::password_near`. Its elements carry whether they are in web content.
struct Near<'a, F> {
    started: Instant,
    names: [CfRef; 3],
    seen: HashMap<usize, Vec<Element>>,
    root: &'a Element,
    found: F,
    fields: Vec<Node>,
    visited: usize,
    truncated: bool,
    slow: bool,
}

impl<F: Fn(&Node) -> bool> Tree for Near<'_, F> {
    type El = (Element, bool);

    fn parent(&mut self, (el, web): &Self::El) -> Option<Self::El> {
        match el.attr("AXParent") {
            // Never past the window: an app's other windows are no part of this.
            Ok(Some(Value::Element(p)))
                if p.same(self.root)
                    || p.str_attr("AXRole").as_deref() != Some("AXApplication") =>
            {
                Some((p, *web))
            }
            Ok(_) | Err(AxError::InvalidElement) => None,
            Err(_) => {
                self.truncated = true;
                None
            }
        }
    }

    fn same(&self, a: &Self::El, b: &Self::El) -> bool {
        a.0.same(&b.0)
    }

    fn first(&mut self, (el, _): &Self::El) -> bool {
        first_visit(&mut self.seen, el)
    }

    fn visit(&mut self, (el, web): &Self::El) -> Option<Vec<Self::El>> {
        if self.started.elapsed() > MAX_TIME {
            (self.truncated, self.slow) = (true, true);
            return None;
        }
        self.visited += 1;
        let vals = match el.attrs(&self.names) {
            Ok(v) => v,
            // Gone since it was listed, so it shows nothing (the window itself is another matter).
            Err(AxError::InvalidElement) if !el.same(self.root) => return Some(Vec::new()),
            Err(_) => {
                self.truncated = true;
                return Some(Vec::new());
            }
        };
        let text = |i: usize| vals[i].as_ref().and_then(Value::as_str).unwrap_or_default();
        let role = text(0);
        if role == "AXSecureTextField"
            || text(1) == "AXSecureTextField"
            || (takes_text(role) && remembers(el))
        {
            match read_node(el) {
                None => self.truncated = true,
                Some(n) if n.secure => {
                    let enough = (self.found)(&n);
                    self.fields.push(n);
                    return (!enough).then(Vec::new);
                }
                Some(_) => {}
            }
        }
        let web = *web || role == "AXWebArea";
        if !web && let Some((_, rows)) = visible_rows(el, role) {
            return Some(rows.into_iter().map(|c| (c, web)).collect());
        }
        Some(match &vals[2] {
            Some(Value::Array(kids)) => kids
                .iter()
                .filter_map(|v| match v {
                    Value::Element(c) => Some((c.clone(), web)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        })
    }
}

impl Snapshot {
    /// The password fields (see `is_secure`) near `start`, up to the first one `found` accepts:
    /// a search outward from it to `root`, the nearest `NEAR` elements. `truncated`: something
    /// couldn't be read or `MAX_TIME` ran out, so a near field may be missing. Reaching `NEAR` is
    /// not that: whatever is farther away belongs to something else.
    pub fn password_near(
        start: &Element,
        root: &Element,
        found: impl Fn(&Node) -> bool,
    ) -> Snapshot {
        let mut near = Near {
            started: Instant::now(),
            names: ["AXRole", "AXSubrole", "AXChildren"].map(cfstr),
            seen: HashMap::new(),
            root,
            found,
            fields: Vec::new(),
            visited: 0,
            truncated: false,
            slow: false,
        };
        // Whether they are in web content is known at the start; the elements around it are taken
        // to be so too, which only means that a native list there is walked row by row.
        let web = in_web(start);
        outward(
            &mut near,
            (start.clone(), web),
            &(root.clone(), false),
            NEAR,
        );
        Snapshot {
            visited: near.visited,
            truncated: near.truncated,
            slow: near.slow,
            elapsed: near.started.elapsed(),
            ..Snapshot::from_nodes(near.fields)
        }
    }

    pub fn capture(root: &Element, limits: Limits) -> Snapshot {
        let started = Instant::now();
        let names: Vec<CfRef> = ATTRS.iter().map(|a| cfstr(a)).collect();
        let mut snap = Snapshot {
            nodes: Vec::with_capacity(256),
            visited: 0,
            truncated: false,
            slow: false,
            tail_from: None,
            elapsed: Duration::ZERO,
            ids: HashMap::new(),
        };
        // (element, emitted depth, parent position, real depth, inside web content)
        let mut stack: Vec<(Element, u16, Option<u32>, usize, bool)> =
            vec![(root.clone(), 0, None, 0, false)];
        let mut seen: HashMap<usize, Vec<Element>> = HashMap::new();
        // What is inside withheld frames (element, real depth) is read, for the password fields a
        // picture must have covered (`keep_secure`), and shown nowhere.
        let mut hidden: Vec<(Element, usize)> = vec![];
        let mut hidden_read = 0;
        let root_in_page = limits.frames.is_some() && in_web(root);

        loop {
            while let Some((el, real_depth)) = hidden.pop() {
                if started.elapsed() > MAX_TIME
                    || snap.nodes.len() + hidden_read >= limits.max_nodes
                    || real_depth > limits.max_depth
                {
                    snap.truncated = true;
                    continue;
                }
                if first_visit(&mut seen, &el) {
                    hidden_read += 1;
                    snap.visited += 1;
                    let kids = read(&el, &names).map_or(vec![], |r| r.children);
                    hidden.extend(kids.into_iter().rev().map(|c| (c, real_depth + 1)));
                }
            }
            let Some((el, depth, parent, real_depth, web)) = stack.pop() else {
                break;
            };
            // A hung or very slow app must not stall the agent: stop at the time limit.
            if started.elapsed() > MAX_TIME {
                snap.truncated = true;
                snap.slow = true;
                break;
            }
            if snap.nodes.len() + hidden_read >= limits.max_nodes && snap.tail_from.is_none() {
                snap.truncated = true;
                snap.tail_from = Some(snap.nodes.len());
            }
            if snap.tail_from.is_some() {
                let in_collection = parent
                    .and_then(|p| snap.nodes.get(p as usize))
                    .is_some_and(|p| COLLECTION_ROLES.contains(&p.role.as_str()));
                if snap.nodes.len() + hidden_read >= limits.max_nodes + TAIL_NODES {
                    break;
                }
                if depth > TAIL_DEPTH || in_collection {
                    continue;
                }
            }
            if !first_visit(&mut seen, &el) {
                continue;
            }
            snap.visited += 1;
            let Some(raw) = read(&el, &names) else {
                continue;
            };
            let web_here = web || raw.role == "AXWebArea";
            if raw.role == "AXWebArea"
                && (web || root_in_page)
                && let Some(rule) = &limits.frames
                && let Some(held) = rule(&el.url_attr("AXURL").unwrap_or_default())
            {
                hidden.extend(raw.children.into_iter().rev().map(|c| (c, real_depth + 1)));
                let pos = snap.nodes.len() as u32;
                snap.nodes
                    .push(held_row(el, raw.frame, held.row, pos, depth, parent));
                continue;
            }
            let has_text = raw.title.is_some() || raw.value.is_some() || raw.description.is_some();
            let zero = raw.frame.is_some_and(|f| f.size == CGSize::default());
            let prune = limits.prune
                && parent.is_some()
                && ((LAYOUT_ROLES.contains(&raw.role.as_str()) && !has_text)
                    || (zero && raw.children.is_empty()));
            if prune {
                if real_depth < limits.max_depth {
                    for c in raw.children.into_iter().rev() {
                        stack.push((c, depth, parent, real_depth + 1, web_here));
                    }
                } else if !raw.children.is_empty() {
                    snap.truncated = true;
                }
                continue;
            }

            // A native row becomes one line: its texts, plus its own controls.
            let fold_row = raw.role == "AXRow" && !web_here && limits.prune;
            // A long native list: only its visible rows.
            let mut window = None;
            let mut children = raw.children;
            if limits.visible_rows
                && !web_here
                && let Some((total, visible)) = visible_rows(&el, &raw.role)
            {
                let at = |e: &Element| match e.attr("AXIndex").ok().flatten() {
                    Some(Value::Int(i)) => Some(i as usize + 1),
                    _ => None,
                };
                window = Some(RowWindow {
                    total,
                    first: visible.first().and_then(at),
                    last: visible.last().and_then(at),
                });
                children = visible;
            }
            let pos = snap.nodes.len() as u32;
            let mut node = Node {
                index: pos,
                pos,
                depth,
                parent,
                role: raw.role,
                subrole: raw.subrole,
                title: raw.title,
                value: raw.value,
                description: raw.description,
                placeholder: raw.placeholder,
                content: None,
                detail: None,
                url: raw.url,
                enabled: raw.enabled,
                focused: raw.focused,
                selected: raw.selected,
                secure: raw.secure,
                frame: raw.frame,
                identifier: raw.identifier,
                rows: window,
                context: None,
                element: el,
            };
            let mut controls = Vec::new();
            if fold_row {
                let (texts, ctl, url, editing) = fold(&children, &names);
                let mut it = texts.into_iter();
                node.content = it.next();
                let rest: Vec<String> = it.collect();
                if !rest.is_empty() {
                    node.detail = Some(rest.join(" · "));
                }
                if node.url.is_none() {
                    node.url = url;
                }
                node.focused |= editing;
                controls = ctl;
            }
            snap.nodes.push(node);
            let (child_depth, child_parent) = (depth + 1, Some(pos));
            let children = if fold_row { controls } else { children };

            // Past the budget, a collection is listed without its rows.
            if snap.tail_from.is_some()
                && (child_depth > TAIL_DEPTH
                    || snap
                        .nodes
                        .last()
                        .is_some_and(|n| COLLECTION_ROLES.contains(&n.role.as_str())))
            {
                continue;
            }
            if real_depth + 1 > limits.max_depth {
                if !children.is_empty() {
                    snap.truncated = true;
                }
                continue;
            }
            for c in children.into_iter().rev() {
                stack.push((c, child_depth, child_parent, real_depth + 1, web_here));
            }
        }
        set_contexts(&mut snap.nodes);
        snap.elapsed = started.elapsed();
        snap
    }

    /// Adds another snapshot's tree under this one's root (an open menu
    /// that belongs to the app rather than the window).
    pub fn append_under_root(&mut self, other: Snapshot) {
        let base = self.nodes.len() as u32;
        for mut n in other.nodes {
            n.pos += base;
            n.index = n.pos;
            n.parent = Some(n.parent.map(|p| p + base).unwrap_or(0));
            n.depth += 1;
            self.nodes.push(n);
        }
        self.visited += other.visited;
    }

    /// A snapshot of loose nodes (e.g. rows found off screen), for refs.
    pub fn from_nodes(mut nodes: Vec<Node>) -> Snapshot {
        for (i, n) in nodes.iter_mut().enumerate() {
            n.pos = i as u32;
            n.index = i as u32;
            n.parent = None;
            n.depth = 0;
        }
        Snapshot {
            nodes,
            visited: 0,
            truncated: false,
            slow: false,
            tail_from: None,
            elapsed: Duration::ZERO,
            ids: HashMap::new(),
        }
    }

    /// The node with ref `id` (see [`Refs`]).
    pub fn get(&self, id: u32) -> Option<&Node> {
        if self.ids.is_empty() {
            return self.nodes.get(id as usize).filter(|n| n.index == id);
        }
        self.ids.get(&id).and_then(|p| self.nodes.get(*p as usize))
    }

    /// The parent of a node.
    pub fn parent_of(&self, n: &Node) -> Option<&Node> {
        n.parent.and_then(|p| self.nodes.get(p as usize))
    }

    /// The compact text form given to models: one line per element.
    pub fn render(&self) -> String {
        let mut out = String::with_capacity(self.nodes.len() * 48);
        for (i, (_, line)) in self.rows().into_iter().enumerate() {
            if self.tail_from == Some(i) {
                out.push_str("… (tree truncated here; the window's remaining controls follow)\n");
            }
            out.push_str(&line);
            out.push('\n');
        }
        if self.truncated && self.tail_from.is_none_or(|t| t >= self.nodes.len()) {
            out.push_str("… (tree truncated)\n");
        }
        out
    }

    /// One `(identity, line)` per row. The identity is the ref plus its
    /// parent's ref; the line is the indented text.
    pub fn rows(&self) -> Vec<(String, String)> {
        self.nodes
            .iter()
            .map(|n| {
                let parent = self.parent_of(n).map(|p| p.index);
                let id = format!("{}<{:?}", n.index, parent);
                let mut out = String::with_capacity(48);
                for _ in 0..n.depth {
                    out.push(' ');
                }
                out.push_str(&line(n));
                (id, out)
            })
            .collect()
    }
}

/// One element as text, without indentation.
pub fn line(n: &Node) -> String {
    let mut out = String::with_capacity(48);
    let _ = write!(
        out,
        "[{}] {}",
        n.index,
        n.role.strip_prefix("AX").unwrap_or(&n.role)
    );
    if let Some(s) = &n.subrole {
        let _ = write!(out, "({})", s.strip_prefix("AX").unwrap_or(s));
    }
    // Read in full, cut here.
    let shown = |t: &Option<String>| t.as_ref().map(|t| clean(t, SHOWN));
    let title = shown(&n.title);
    if let Some(t) = &title {
        let _ = write!(out, " \"{t}\"");
    }
    if let Some(c) = &shown(&n.content)
        && title.as_ref() != Some(c)
    {
        let _ = write!(out, " \"{c}\"");
    }
    if let Some(d) = shown(&n.detail) {
        let _ = write!(out, " ({d})");
    }
    if let Some(d) = &shown(&n.description)
        && title.as_ref() != Some(d)
    {
        let _ = write!(out, " desc=\"{d}\"");
    }
    if n.secure {
        out.push_str(" value=<secure>");
    } else if let Some(v) = &(if n.role == "AXStaticText" {
        n.value.clone()
    } else {
        shown(&n.value)
    }) && title.as_ref() != Some(v)
    {
        let _ = write!(out, " value=\"{v}\"");
    }
    if let Some(p) = shown(&n.placeholder) {
        let _ = write!(out, " placeholder=\"{p}\"");
    }
    if n.role == "AXWebArea"
        && let Some(u) = &n.url
    {
        let _ = write!(out, " url=\"{}\"", clean(u, 160));
    }
    if n.focused {
        out.push_str(" focused");
    }
    if n.selected {
        out.push_str(" selected");
    }
    if !n.enabled {
        out.push_str(" disabled");
    }
    if let Some(w) = n.rows {
        match (w.first, w.last) {
            (Some(a), Some(b)) => {
                let _ = write!(
                    out,
                    " ({}; only the visible rows {a}–{b} are listed: use find or select for the others)",
                    counted(w.total, "row")
                );
            }
            _ => {
                let _ = write!(
                    out,
                    " ({}; only the visible ones are listed: use find or select for the others)",
                    counted(w.total, "row")
                );
            }
        }
    }
    out
}

/// Reads a native row's descendants (bounded): its texts in order, the
/// controls inside it, the first file/link URL, and whether a field in it is
/// being edited (a rename).
fn fold(
    children: &[Element],
    _names: &[CfRef],
) -> (Vec<String>, Vec<Element>, Option<String>, bool) {
    let names: Vec<CfRef> = FOLD_ATTRS.iter().map(|a| cfstr(a)).collect();
    let names = &names[..];
    let mut texts: Vec<String> = Vec::new();
    let mut controls = Vec::new();
    let mut url = None;
    let mut editing = false;
    let mut budget = ROW_BUDGET;
    let mut stack: Vec<(Element, usize)> = children.iter().rev().map(|c| (c.clone(), 0)).collect();
    let mut images: Vec<String> = Vec::new();
    while let Some((el, d)) = stack.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let Some(raw) = read(&el, names) else {
            continue;
        };
        let editable_field = matches!(raw.role.as_str(), "AXTextField" | "AXSearchField")
            && raw.focused
            && !raw.secure;
        if ROW_CONTROLS.contains(&raw.role.as_str()) || editable_field || raw.secure {
            let labelled = raw.title.is_some() || raw.description.is_some();
            // Unlabelled, disabled decorations (iCloud status badges) are noise.
            if labelled || raw.enabled {
                controls.push(el);
            }
            editing |= editable_field;
            continue;
        }
        if url.is_none() {
            url = raw.url.clone();
        }
        if raw.role == "AXImage" {
            if let Some(d) = raw.description.or(raw.title) {
                images.push(d);
            }
        } else {
            for t in [raw.title, raw.value, raw.description]
                .into_iter()
                .flatten()
            {
                if !texts.contains(&t) {
                    texts.push(t);
                }
            }
        }
        if d < 3 {
            for c in raw.children.into_iter().rev() {
                stack.push((c, d + 1));
            }
        }
    }
    if texts.is_empty() {
        texts = images;
    }
    (texts, controls, url, editing)
}

/// A live element with its full key, its ref and its parent's ref.
type Live = (Element, u64, u32, Option<u32>);

/// A ref with its parent's ref and its frame.
type Placed = (u32, Option<u32>, Option<CGRect>);

/// Stable refs for one window: an element keeps its ref while it exists and
/// shows the same thing (same [`Node::key`]). A recycled view showing other
/// content gets a new ref, so an old ref can never silently mean it.
#[derive(Default)]
pub struct Refs {
    next: u32,
    /// CFHash → (element, full key, ref, parent ref).
    live: HashMap<usize, Vec<Live>>,
    /// key → (ref, parent ref, frame) for elements an app re-created.
    by_key: HashMap<u64, Vec<Placed>>,
    entries: usize,
}

impl Refs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives every node of `snap` its ref (`Node::index`) and remembers them.
    pub fn assign(&mut self, snap: &mut Snapshot) {
        let mut used: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let mut ids = HashMap::with_capacity(snap.nodes.len());
        for i in 0..snap.nodes.len() {
            let key = snap.nodes[i].full_key();
            let labelled = snap.nodes[i].labelled();
            let parent_ref = snap.nodes[i]
                .parent
                .and_then(|p| snap.nodes.get(p as usize))
                .map(|p| p.index);
            let el = snap.nodes[i].element.clone();
            let frame = snap.nodes[i].frame;
            // The same element, showing the same thing, in the same place in the tree.
            let exact = self
                .live
                .get(&el.hash())
                .and_then(|v| {
                    v.iter()
                        .find(|(e, k, _, p)| *k == key && *p == parent_ref && e.same(&el))
                })
                .map(|(_, _, id, _)| *id)
                .filter(|id| !used.contains(id));
            let found = exact.or_else(|| {
                // Re-created by the app (same thing, same place, same parent),
                // only for elements a name tells apart.
                if !labelled {
                    return None;
                }
                self.by_key.get(&key).and_then(|v| {
                    v.iter()
                        .find(|(id, p, f)| {
                            !used.contains(id) && *p == parent_ref && same_frame(*f, frame)
                        })
                        .map(|(id, _, _)| *id)
                })
            });
            let id = found.unwrap_or_else(|| {
                let id = self.next;
                self.next += 1;
                id
            });
            used.insert(id);
            ids.insert(id, i as u32);
            snap.nodes[i].index = id;
            if exact.is_none() {
                self.live
                    .entry(el.hash())
                    .or_default()
                    .push((el, key, id, parent_ref));
                self.entries += 1;
            }
            if found.is_none() && labelled {
                self.by_key
                    .entry(key)
                    .or_default()
                    .push((id, parent_ref, frame));
            }
        }
        snap.ids = ids;
        // Bounded memory: start over when it grows large (refs keep counting up,
        // so an old ref can't come back meaning something else).
        if self.entries > 60_000 {
            self.live.clear();
            self.by_key.clear();
            self.entries = 0;
        }
    }

    /// The next ref that will be handed out (refs below it were used).
    pub fn high_water(&self) -> u32 {
        self.next
    }
}

fn same_frame(a: Option<CGRect>, b: Option<CGRect>) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() <= 1.0;
    match (a, b) {
        (Some(f), Some(g)) => {
            near(f.origin.x, g.origin.x)
                && near(f.origin.y, g.origin.y)
                && near(f.size.width, g.size.width)
                && near(f.size.height, g.size.height)
        }
        (None, None) => true,
        _ => false,
    }
}

/// Reads one element as a node (no children), e.g. to re-check a ref.
pub fn read_node(el: &Element) -> Option<Node> {
    let names: Vec<CfRef> = ATTRS.iter().map(|a| cfstr(a)).collect();
    let raw = read(el, &names)?;
    let fold_row = raw.role == "AXRow" && !in_web(el);
    let mut node = Node {
        index: 0,
        pos: 0,
        depth: 0,
        parent: None,
        role: raw.role,
        subrole: raw.subrole,
        title: raw.title,
        value: raw.value,
        description: raw.description,
        placeholder: raw.placeholder,
        content: None,
        detail: None,
        url: raw.url,
        enabled: raw.enabled,
        focused: raw.focused,
        selected: raw.selected,
        secure: raw.secure,
        frame: raw.frame,
        identifier: raw.identifier,
        rows: None,
        context: None,
        element: el.clone(),
    };
    if fold_row {
        let (texts, _, url, editing) = fold(&raw.children, &names);
        let mut it = texts.into_iter();
        node.content = it.next();
        let rest: Vec<String> = it.collect();
        if !rest.is_empty() {
            node.detail = Some(rest.join(" · "));
        }
        if node.url.is_none() {
            node.url = url;
        }
        node.focused |= editing;
    }
    Some(node)
}

/// The one row of a withheld frame.
fn held_row(
    element: Element,
    frame: Option<CGRect>,
    why: String,
    pos: u32,
    depth: u16,
    parent: Option<u32>,
) -> Node {
    Node {
        index: pos,
        pos,
        depth,
        parent,
        role: "AXFrame".into(),
        subrole: None,
        title: None,
        value: None,
        description: None,
        placeholder: None,
        content: None,
        detail: Some(why),
        url: None,
        enabled: true,
        focused: false,
        selected: false,
        secure: false,
        frame,
        identifier: None,
        rows: None,
        context: None,
        element,
    }
}

/// Whether `rule` withholds `el`: what it says of the nearest page or frame it withholds, of
/// those `el` is or is in. `Err`: the way up couldn't be read, so it can't be told.
pub fn held(el: &Element, rule: &FrameRule) -> Result<Option<Held>, AxError> {
    let mut cur = el.clone();
    for _ in 0..200 {
        match cur.attr("AXRole")?.as_ref().and_then(Value::as_str) {
            Some("AXWebArea") => {
                if let Some(h) = rule(&cur.url_attr("AXURL").unwrap_or_default()) {
                    return Ok(Some(h));
                }
            }
            Some("AXWindow" | "AXApplication") => return Ok(None),
            _ => {}
        }
        match cur.attr("AXParent")? {
            Some(Value::Element(p)) => cur = p,
            _ => return Ok(None),
        }
    }
    Err(AxError::Failure)
}

/// The frames inside the web pages under `root`, however many elements there are: for a read that
/// stopped at its node budget. Asks only for what leads to them. `None`: not all of it could be read
/// in `MAX_TIME`, so there may be more.
// shortcut: a walk of every element; ask the browser to search for frames
// (`AXUIElementsForSearchPredicate`) if pages too large for it matter.
pub fn inner_frames(root: &Element) -> Option<Vec<Element>> {
    let started = Instant::now();
    let names = ["AXRole", "AXChildren"].map(cfstr);
    let mut seen = HashMap::new();
    let mut found = vec![];
    let mut stack = vec![(root.clone(), false)];
    while let Some((el, web)) = stack.pop() {
        if started.elapsed() > MAX_TIME {
            return None;
        }
        if !first_visit(&mut seen, &el) {
            continue;
        }
        let vals = match el.attrs(&names) {
            Ok(v) => v,
            // Gone since it was listed.
            Err(AxError::InvalidElement) if !el.same(root) => continue,
            Err(_) => return None,
        };
        let page = vals[0].as_ref().and_then(Value::as_str) == Some("AXWebArea");
        if let Some(Value::Array(kids)) = &vals[1] {
            stack.extend(kids.iter().rev().filter_map(|v| match v {
                Value::Element(c) => Some((c.clone(), web || page)),
                _ => None,
            }));
        }
        if web && page {
            found.push(el);
        }
    }
    Some(found)
}

/// Where those of `frames` that `rule` withholds now are on screen, to cover them in a picture.
/// `None`: the place of one can't be told, or one is gone (what shows there now was never read).
pub fn held_places(frames: &[Element], rule: &FrameRule) -> Option<Vec<CGRect>> {
    withheld_places(
        frames.iter().map(|el| {
            // (Asked on its own: an address that can't be read is judged, a frame that is gone isn't.)
            let there = el.attr("AXRole").is_ok();
            let url = el.url_attr("AXURL").unwrap_or_default();
            (there.then_some(url), place(el))
        }),
        rule,
    )
}

/// `held_places` for what each frame answered: its address (`None`: it is gone) and its place.
fn withheld_places(
    frames: impl Iterator<Item = (Option<String>, Option<CGRect>)>,
    rule: &FrameRule,
) -> Option<Vec<CGRect>> {
    let mut out = vec![];
    for (url, place) in frames {
        if rule(&url?).is_some() {
            out.push(place?);
        }
    }
    Some(out)
}

/// Whether an element sits inside web content (an `AXWebArea` ancestor).
/// Anything unreadable counts as "no" (see [`web_ancestry`] to tell that
/// apart).
pub fn in_web(el: &Element) -> bool {
    web_ancestry(el) == Some(true)
}

/// Whether an element sits inside web content: `Some(true)` with an
/// `AXWebArea` ancestor, `Some(false)` when the walk up reaches the window,
/// the application or the top without one, and `None` when it can't be told
/// (a parent or role couldn't be read, or the walk ran past 40 levels).
pub fn web_ancestry(el: &Element) -> Option<bool> {
    let mut cur = el.clone();
    for _ in 0..40 {
        match cur.attr("AXParent").ok()? {
            Some(Value::Element(p)) => {
                match p.attr("AXRole").ok()?.as_ref().and_then(Value::as_str) {
                    Some("AXWebArea") => return Some(true),
                    Some("AXWindow" | "AXApplication") => return Some(false),
                    Some(_) => {}
                    None => return None,
                }
                cur = p;
            }
            Some(_) => return None,
            None => return Some(false),
        }
    }
    None
}

/// Attributes that mark a web control as a rich editor (a `contenteditable`
/// root) rather than a plain `<input>`. Empty until one is shown, in Chrome and
/// Electron, to be present on rich editors and absent on native controls
/// (none found so far). While it is empty, multi-line web
/// text areas don't count as plain text controls (a rich editor reports the
/// same role). Checked 2026-12-04 on fixtures/web/editors.html (Chrome): a
/// `<textarea>` and a `contenteditable role="textbox"` expose the same
/// attribute names, so no name can go here; don't add one without a new finding.
///
/// Nor does `AXSelectedText` get text into one without keys (tried 2026-12-24 there, Chrome
/// 159.0.8154.113, each field clicked first, so `AXFocused` was true and the caret known): Chrome
/// answers the set with success and does nothing, in a `<textarea>`, in every `contenteditable`
/// editor and in a text area the page's script controls. The value and the caret stay, no
/// `input` event reaches the page, and there is nothing to undo; a key typed next goes in as
/// usual. So web text areas keep the key route.
pub const RICH_EDIT_ATTRS: &[&str] = &[];

/// What decides whether a web text control takes text by setting its
/// `AXValue` (see [`is_native_text_control`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextControlFacts {
    pub role: Option<String>,
    pub subrole: Option<String>,
    /// Inside web content (an `AXWebArea` ancestor).
    pub in_web: bool,
    /// `AXValue` is settable.
    pub value_settable: bool,
    pub enabled: Option<bool>,
    /// A rich-editor marker ([`RICH_EDIT_ATTRS`]) is present; `None` when the
    /// element's attributes couldn't be read.
    pub rich: Option<bool>,
    /// How many Accessibility children it has; `None` when that can't be
    /// read. A plain `<input>` or `<textarea>` is a leaf in Chromium's tree
    /// (its text is its value), while a `contenteditable` root that holds
    /// text exposes that text (paragraphs, runs) as children, whatever role
    /// the page gave it. Until a rich-editor marker is proven, a control with
    /// any child is not counted as plain.
    pub children: Option<usize>,
}

impl TextControlFacts {
    /// Reads the facts from the app (a few Accessibility calls).
    pub fn read(el: &Element) -> Self {
        let names = el.attr_names();
        TextControlFacts {
            role: el.str_attr("AXRole"),
            subrole: el.str_attr("AXSubrole"),
            in_web: in_web(el),
            value_settable: el.is_settable("AXValue"),
            enabled: el.bool_attr("AXEnabled"),
            rich: (!names.is_empty())
                .then(|| RICH_EDIT_ATTRS.iter().any(|a| names.iter().any(|n| n == a))),
            children: el.count("AXChildren"),
        }
    }

    /// See [`is_native_text_control`]. Pure: anything unknown gives `false`.
    pub fn native(&self) -> bool {
        let role = self.role.as_deref().unwrap_or("");
        let sub = self.subrole.as_deref().unwrap_or("");
        if role == "AXSecureTextField" || sub == "AXSecureTextField" {
            return false;
        }
        let single_line =
            (role == "AXTextField" && matches!(sub, "" | "AXSearchField")) || role == "AXComboBox";
        let multi_line = role == "AXTextArea" && !RICH_EDIT_ATTRS.is_empty();
        (single_line || multi_line)
            && self.in_web
            && self.value_settable
            && self.enabled != Some(false)
            && self.rich == Some(false)
            && self.children == Some(0)
    }
}

/// Whether `el` is a plain web text control (an `<input>`, or a `<textarea>`
/// once a rich-editor marker is known) whose `AXValue` can be set directly:
/// a single-line text field (or search field, or editable combo box), in web
/// content, enabled, with a settable `AXValue`, never a password field, and
/// not a rich editor (no rich-editor marker, and no Accessibility children: a
/// `contenteditable` with `role="textbox"` reports the same role as an
/// `<input>`, but exposes its content as children). Anything that can't be
/// read counts as "no": callers
/// use this to decide that setting `AXValue` stands in for typing, so a
/// `false` only means "don't".
pub fn is_native_text_control(el: &Element) -> bool {
    TextControlFacts::read(el).native()
}

/// Asked for the part of a text that a cut at a byte offset would split and that must not be shown
/// in half (a card number, a key).
pub type KeepWhole = fn(&str, usize) -> Option<Range<usize>>;

static KEEP_WHOLE: OnceLock<KeepWhole> = OnceLock::new();

/// Every cut in this process asks `f` first. What it names is left out, marked `[redacted]`: whoever
/// hides secrets later can't tell the half of one. The first call counts.
pub fn keep_whole(f: KeepWhole) {
    let _ = KEEP_WHOLE.set(f);
}

/// How much past a cut is looked at: longer than anything that must stay whole.
const PAST_CUT: usize = 4_096;

fn split_at(s: &str, at: usize) -> Option<Range<usize>> {
    let mut end = s.len().min(at + PAST_CUT);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    KEEP_WHOLE.get()?(&s[..end], at)
}

/// A number with its noun: "1 row", "0 rows", "2 rows". Every count an agent or the user reads goes through here.
pub fn counted<N: std::fmt::Display + PartialEq + From<u8>>(n: N, one: &str) -> String {
    let end = match one {
        _ if n == N::from(1) => "",
        _ if one.ends_with("ch") => "es",
        _ => "s",
    };
    format!("{n} {one}{end}")
}

/// The first `max` characters of `s`, with "…" when there are more. Never ends in part of what
/// `keep_whole` names. The one way to shorten a text that others will read.
pub fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        None => s.to_string(),
        Some((at, _)) => match split_at(s, at) {
            Some(r) => format!("{}[redacted]…", &s[..r.start]),
            None => format!("{}…", &s[..at]),
        },
    }
}

/// `cut`, keeping the end.
pub fn cut_start(s: &str, max: usize) -> String {
    let n = s.chars().count();
    let Some((at, _)) = s
        .char_indices()
        .nth(n.saturating_sub(max))
        .filter(|_| n > max)
    else {
        return s.to_string();
    };
    match split_at(s, at) {
        Some(r) => format!("…[redacted]{}", &s[r.end..]),
        None => format!("…{}", &s[at..]),
    }
}

/// Typographic quotes and apostrophes. Whoever compares names takes them for the straight `'`,
/// as `clean` writes `"`: a person, or an agent, types "Don't Save" for "Don’t Save".
pub const CURLY_QUOTES: [char; 4] = ['’', '‘', '“', '”'];

/// `s` on one line without double quotes and control characters, `cut` to `max`.
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max + 3));
    let mut count = 0;
    let mut last_space = false;
    for ch in s.chars() {
        let ch = match ch {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            '"' => '\'',
            c if c.is_control() => continue,
            c => c,
        };
        if ch == ' ' {
            if last_space {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        // (`cut` needs what follows the cut.)
        if count > max + PAST_CUT {
            break;
        }
        out.push(ch);
        count += 1;
    }
    cut(&out, max).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_agrees_with_its_noun() {
        let items = [0usize, 1, 2].map(|n| counted(n, "item"));
        assert_eq!(items, ["0 items", "1 item", "2 items"]);
        let found = [0usize, 1, 2].map(|n| counted(n, "match"));
        assert_eq!(found, ["0 matches", "1 match", "2 matches"]);
        let pages = [0.5, 1.0, 2.0].map(|n| counted(n, "page"));
        assert_eq!(pages, ["0.5 pages", "1 page", "2 pages"]);
    }

    fn field(value: &str, name: Option<&str>, x: f64) -> Raw {
        Raw {
            role: "AXTextField".into(),
            subrole: None,
            title: None,
            value: Some(value.into()),
            description: None,
            placeholder: name.map(Into::into),
            enabled: true,
            focused: false,
            selected: false,
            secure: false,
            frame: Some(CGRect {
                origin: CGPoint { x, y: 10.0 },
                size: CGSize {
                    width: 200.0,
                    height: 24.0,
                },
            }),
            identifier: None,
            url: None,
            children: vec![Element::application(1)],
        }
    }

    #[test]
    fn a_withheld_frame_is_one_row_that_says_why() {
        let row = held_row(
            Element::application(1),
            None,
            "not read: its site is blocked in AnyCU".into(),
            7,
            2,
            Some(3),
        );
        assert_eq!(
            line(&row),
            "[7] Frame (not read: its site is blocked in AnyCU)"
        );
    }

    #[test]
    fn a_withheld_frame_is_covered_where_it_is_or_no_picture_goes_out() {
        let rule: FrameRule = Arc::new(|url| {
            (url.is_empty() || url.contains("blocked")).then(|| Held {
                row: String::new(),
                refusal: String::new(),
            })
        });
        let at = |x: f64| {
            Some(CGRect {
                origin: CGPoint { x, y: 5.0 },
                size: CGSize {
                    width: 420.0,
                    height: 200.0,
                },
            })
        };
        let frame = |url: &str, at| (Some(url.to_string()), at);
        let places = |f: Vec<_>| withheld_places(f.into_iter(), &rule);
        assert_eq!(places(vec![]), Some(vec![]));
        // One that may be read stays visible, wherever it is.
        assert_eq!(places(vec![frame("https://new", None)]), Some(vec![]));
        assert_eq!(
            places(vec![
                frame("https://blocked", at(1.0)),
                frame("https://new", at(2.0)),
                frame("", at(3.0)),
            ]),
            Some(vec![at(1.0).unwrap(), at(3.0).unwrap()])
        );
        // Its place can't be told, or a frame is gone and what shows there wasn't read.
        assert_eq!(
            places(vec![frame("https://blocked", None), frame("", at(3.0))]),
            None
        );
        assert_eq!(places(vec![(None, None)]), None);
        // Asked of an element whose app doesn't answer.
        assert!(inner_frames(&Element::application(2_000_000_003)).is_none());
        assert_eq!(
            held_places(&[Element::application(2_000_000_003)], &rule),
            None
        );
    }

    #[test]
    fn a_field_that_cannot_be_read_is_not_said_to_be_no_password_field() {
        // An element of a process that doesn't exist: every read of it fails.
        let gone = Element::application(2_000_000_003);
        assert!(gone.attr("AXRole").is_err());
        assert_eq!(is_secure(&gone), None);
    }

    #[test]
    fn a_field_whose_place_cannot_be_read_is_not_left_out() {
        // A process that answers no Accessibility call, then the same one gone.
        let mut app = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let field = [Element::application(app.id() as i32)];
        assert_eq!(secure_places(1, &[], &field).map(|p| p.len()), None);
        app.kill().unwrap();
        app.wait().unwrap();
        assert_eq!(secure_places(1, &[], &field).map(|p| p.len()), Some(0));
        assert_eq!(secure_places(1, &[], &[]).map(|p| p.len()), Some(0));
    }

    #[test]
    fn a_password_field_made_visible_stays_one() {
        // Elements of processes that don't exist: nothing is asked of an app.
        let (el, other) = (
            Element::application(2_000_000_001),
            Element::application(2_000_000_002),
        );
        let read_as = |el: &Element, mut raw: Raw| {
            keep_secure(el, &mut raw);
            (raw.secure, raw.value.clone(), raw.children.len())
        };
        let open = |v: &str| (false, Some(v.to_string()), 1);
        // Not seen as a password field yet.
        assert_eq!(read_as(&el, field("ada", None, 0.0)), open("ada"));
        let mut hidden = field("", Some("Password"), 0.0);
        hidden.secure = true;
        hidden.subrole = Some("AXSecureTextField".into());
        assert!(read_as(&el, hidden).0);
        // The same element, whatever it is called now; its subrole too, so it keeps its ref.
        let mut shown = field("hunter2", Some("Hide"), 50.0);
        keep_secure(&el, &mut shown);
        assert_eq!((shown.secure, shown.value), (true, None));
        assert_eq!(shown.subrole.as_deref(), Some("AXSecureTextField"));
        assert!(shown.children.is_empty());
        // Another process is not touched.
        assert_eq!(
            read_as(&other, field("x", Some("Password"), 0.0)),
            open("x")
        );
        // Re-created: by its name in that window, or by its place when neither has one.
        let place = |name: Option<&str>, x: f64, window: Option<u32>| Secure {
            element: el.clone(),
            pid: Some(1),
            window,
            label: name.map(Into::into),
            frame: field("", None, x).frame,
            page: None,
            told: true,
        };
        let was = place(Some("Password"), 0.0, Some(7));
        assert!(was.is(&place(Some("Password"), 90.0, Some(7))));
        assert!(!was.is(&place(Some("Email"), 0.0, Some(7))));
        assert!(!was.is(&place(Some("Password"), 0.0, Some(8))));
        assert!(!was.is(&place(None, 0.0, Some(7))));
        let bare = place(None, 0.0, Some(7));
        assert!(bare.is(&place(None, 0.5, Some(7))));
        assert!(!bare.is(&place(None, 90.0, Some(7))));
        // The app is asked for more only about a field of that process with that name.
        let name = |n: &str| Some(n.to_string());
        assert!(was.named(Some(1), &name("Password")) && bare.named(Some(1), &None));
        assert!(!was.named(Some(1), &name("Search")) && !was.named(Some(1), &None));
        assert!(!was.named(Some(2), &name("Password")) && !bare.named(Some(1), &name("Search")));
        // One field re-created on every read takes one place; another of that name has its own.
        let mut seen = vec![place(Some("Email password"), 0.0, Some(7))];
        for _ in 0..300 {
            remember(&mut seen, place(Some("Password"), 0.0, Some(7)));
            remember(&mut seen, place(Some("Password"), 90.0, Some(7)));
        }
        assert_eq!(seen.len(), 3);
        for i in 0..300 {
            remember(&mut seen, place(None, 10.0 * i as f64, Some(7)));
        }
        assert_eq!(seen.len(), 256);
        // The same sign-in page loaded twice: the first one can come back with its own field.
        let mut seen = vec![];
        for page in [&el, &other, &el] {
            let mut now = place(Some("Password"), 0.0, Some(7));
            now.page = Some(Page {
                area: page.clone(),
                middle: CGPoint { x: 0.0, y: 0.0 },
                after: None,
                over: false,
            });
            remember(&mut seen, now);
        }
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn only_a_page_that_says_it_has_no_window_is_left() {
        let window = Element::application(2_000_000_001);
        assert!(left(&Ok(None)) && !shows(&Ok(None)));
        let named = Ok(Some(Value::Element(window.clone())));
        assert!(shows(&named) && !left(&named));
        for e in [AxError::CannotComplete, AxError::Failure] {
            assert!(!left(&Err(e)) && !shows(&Err(e)));
        }
        // One the browser destroyed is left too; its missing field was not removed by the page, so it
        // is out of the picture only once another page shows.
        let destroyed = Err(AxError::InvalidElement);
        assert!(left(&destroyed) && !shows(&destroyed));
        assert!(
            !removed(true, Some((&destroyed, false))) && removed(true, Some((&destroyed, true)))
        );
        assert!(!removed(true, Some((&Ok(None), false))));
        assert!(!removed(true, Some((&Err(AxError::CannotComplete), false))));
        assert!(removed(true, Some((&named, false))) && removed(true, None));
        // No page known is a native field only when that could be told.
        assert!(!removed(false, None));
        assert!(page_of(&window).is_none());
        let at = |x, y| CGRect {
            origin: CGPoint { x, y },
            size: CGSize {
                width: 100.0,
                height: 20.0,
            },
        };
        assert!(holds_middle(at(0.0, 0.0), at(40.0, 5.0)));
        assert!(!holds_middle(at(0.0, 0.0), at(60.0, 5.0)));
        // A field of a page that doesn't answer is not left out, whatever was seen after it.
        let app = std::process::Command::new("/bin/sleep").arg("30").spawn();
        let mut app = app.unwrap();
        let el = Element::application(app.id() as i32);
        SECURE.lock().unwrap().push(Secure {
            element: el.clone(),
            pid: Some(2_000_000_009),
            window: Some(4_000_000_009),
            label: None,
            frame: None,
            page: Some(Page {
                area: el.clone(),
                middle: CGPoint { x: 0.0, y: 0.0 },
                after: Some(window),
                over: false,
            }),
            told: true,
        });
        assert!(secure_places(1, &[4_000_000_009], &[]).is_none());
        // One that was destroyed, with the next page drawn, never shows again: nothing is asked of it.
        for s in SECURE.lock().unwrap().iter_mut() {
            if let Some(p) = s.page.as_mut().filter(|p| p.area.same(&el)) {
                p.over = true;
            }
        }
        assert_eq!(
            secure_places(1, &[4_000_000_009], &[]).map(|p| p.len()),
            Some(0)
        );
        app.kill().unwrap();
        app.wait().unwrap();
    }

    #[test]
    fn a_search_that_reads_nothing_cant_tell() {
        // A process that doesn't exist: no field found says nothing about its window.
        let el = Element::application(2_000_000_003);
        let none = Snapshot::password_near(&el, &el, |_| true);
        assert!(none.nodes.is_empty() && none.truncated);
    }

    /// A tree of numbers: `kids[n]` are the children of `n`. The walk ends at `field`.
    struct Numbers {
        kids: Vec<Vec<usize>>,
        parent: Vec<Option<usize>>,
        field: usize,
        order: Vec<usize>,
        seen: std::collections::HashSet<usize>,
    }

    impl Numbers {
        /// Adds a child of `p` with `leaves` children of its own.
        fn add(&mut self, p: usize, leaves: usize) -> usize {
            let n = self.kids.len();
            self.kids.push((n + 1..=n + leaves).collect());
            self.parent.push(Some(p));
            self.kids[p].push(n);
            self.kids.extend(vec![Vec::new(); leaves]);
            self.parent.extend(vec![Some(n); leaves]);
            n
        }

        fn walk(&mut self, start: usize, budget: usize, field: usize) -> Vec<usize> {
            self.field = field;
            self.seen.clear();
            self.order.clear();
            outward(self, start, &0, budget);
            self.order.clone()
        }
    }

    impl Tree for Numbers {
        type El = usize;
        fn parent(&mut self, el: &usize) -> Option<usize> {
            self.parent[*el]
        }
        fn same(&self, a: &usize, b: &usize) -> bool {
            a == b
        }
        fn first(&mut self, el: &usize) -> bool {
            self.seen.insert(*el)
        }
        fn visit(&mut self, el: &usize) -> Option<Vec<usize>> {
            self.order.push(*el);
            (*el != self.field).then(|| self.kids[*el].clone())
        }
    }

    fn numbers() -> Numbers {
        Numbers {
            kids: vec![Vec::new()],
            parent: vec![None],
            field: 0,
            order: Vec::new(),
            seen: Default::default(),
        }
    }

    const NO_FIELD: usize = usize::MAX;

    #[test]
    fn a_search_goes_outward_nearest_first() {
        // 0 holds 1, 4, 7, 10 and 13, with two leaves each.
        let mut t = numbers();
        for _ in 0..5 {
            t.add(0, 2);
        }
        // From the leaf 8: itself, its parent's other child, then its neighbours by distance.
        let all = [8, 7, 9, 0, 4, 5, 6, 10, 11, 12, 1, 2, 3, 13, 14, 15];
        assert_eq!(t.walk(8, NEAR, NO_FIELD), all);
        // From inside out: what `start` holds comes before what is around it.
        assert_eq!(t.walk(7, NEAR, NO_FIELD)[..4], [7, 8, 9, 0]);
        // It stops at the field, and at the budget.
        assert_eq!(t.walk(8, NEAR, 10), all[..8]);
        assert_eq!(t.walk(8, 6, NO_FIELD), all[..6]);
        // From the window: in document order, all of a small one.
        assert_eq!(t.walk(0, NEAR, NO_FIELD), (0..16).collect::<Vec<_>>());
        // No parent, or a cycle: it goes on at the window.
        t.parent[7] = None;
        assert_eq!(t.walk(8, NEAR, NO_FIELD).len(), 16);
        t.parent[7] = Some(8);
        assert_eq!(t.walk(8, NEAR, NO_FIELD).len(), 16);
    }

    #[test]
    fn a_search_finds_what_is_near_on_a_large_page() {
        let mut t = numbers();
        let search = t.add(0, 1);
        for _ in 0..400 {
            t.add(0, 99);
        }
        // A password field and its button, after 40,000 other elements.
        let field = t.add(0, 1);
        let button = t.add(0, 0);
        assert!(field > 40_000);
        assert_eq!(t.walk(button, NEAR, field), [button, 0, field]);
        // The search field at the top of that page has nothing to do with it.
        let seen = t.walk(search + 1, NEAR, field);
        assert!(seen.len() == NEAR && !seen.contains(&field));
        // The last one in reach, and the first one out of it.
        let mut t = numbers();
        let list = t.add(0, NEAR);
        assert!(
            t.walk(list, NEAR, list + NEAR - 1)
                .contains(&(list + NEAR - 1))
        );
        assert!(!t.walk(list, NEAR, list + NEAR).contains(&(list + NEAR)));
    }

    #[test]
    fn native_text_control_fails_closed() {
        let field = TextControlFacts {
            role: Some("AXTextField".into()),
            subrole: None,
            in_web: true,
            value_settable: true,
            enabled: Some(true),
            rich: Some(false),
            children: Some(0),
        };
        assert!(field.native());
        let search = TextControlFacts {
            subrole: Some("AXSearchField".into()),
            ..field.clone()
        };
        assert!(search.native());
        // Unreadable attributes, rich editors, read-only, disabled, outside web
        // content, passwords and unknown roles: not native.
        for f in [
            TextControlFacts {
                rich: None,
                ..field.clone()
            },
            TextControlFacts {
                rich: Some(true),
                ..field.clone()
            },
            // A contenteditable that holds text (children), or one whose
            // children can't be counted.
            TextControlFacts {
                children: Some(1),
                ..field.clone()
            },
            TextControlFacts {
                children: None,
                ..field.clone()
            },
            TextControlFacts {
                value_settable: false,
                ..field.clone()
            },
            TextControlFacts {
                enabled: Some(false),
                ..field.clone()
            },
            TextControlFacts {
                in_web: false,
                ..field.clone()
            },
            TextControlFacts {
                subrole: Some("AXSecureTextField".into()),
                ..field.clone()
            },
            TextControlFacts {
                role: Some("AXSecureTextField".into()),
                ..field.clone()
            },
            TextControlFacts {
                role: None,
                ..field.clone()
            },
            TextControlFacts {
                role: Some("AXGroup".into()),
                ..field.clone()
            },
        ] {
            assert!(!f.native(), "{f:?}");
        }
        // A text area counts only once a rich-editor marker is known.
        let area = TextControlFacts {
            role: Some("AXTextArea".into()),
            ..field.clone()
        };
        assert_eq!(area.native(), !super::RICH_EDIT_ATTRS.is_empty());
    }

    /// What the runtime installs, for one card number.
    fn card(s: &str, at: usize) -> Option<Range<usize>> {
        let r = s.find("4111 1111 1111 1111").map(|i| i..i + 19)?;
        (r.start < at && at < r.end).then_some(r)
    }

    #[test]
    fn no_cut_shows_half_of_what_must_stay_whole() {
        keep_whole(card);
        for i in 0..=30 {
            let long = format!(
                "{}4111 1111 1111 1111 {}",
                "ab ".repeat(i),
                "cd ".repeat(40)
            );
            for out in [cut(&long, 40), clean(&long, 40), cut_start(&long, 130)] {
                assert!(
                    out.contains("4111 1111 1111 1111") || !out.contains('1'),
                    "{out}"
                );
            }
        }
        assert_eq!(cut("pay 4111 1111 1111 1111 now", 10), "pay [redacted]…");
        assert_eq!(
            cut_start("pay 4111 1111 1111 1111 now", 10),
            "…[redacted] now"
        );
        // Nothing to keep whole: exactly `max` characters.
        assert_eq!((cut("ééé", 2), cut("ééé", 3)), ("éé…".into(), "ééé".into()));
        assert_eq!(
            (cut_start("ééé", 2), cut_start("ééé", 3)),
            ("…éé".into(), "ééé".into())
        );
    }

    #[test]
    fn a_row_is_cut_where_it_is_written() {
        keep_whole(card);
        let long = format!("{} Buy now", "word ".repeat(40).trim());
        let mut n = held_row(
            Element::application(std::process::id() as i32),
            None,
            String::new(),
            1,
            0,
            None,
        );
        n.role = "AXButton".into();
        n.title = Some(long.clone());
        n.value = Some(long.clone());
        n.description = None;
        n.detail = None;
        // The rules get all of it; the row shows 120 characters, and the same text once.
        assert_eq!(n.label(), Some(long.as_str()));
        assert_eq!(line(&n), format!("[1] Button \"{}\"", clean(&long, SHOWN)));
        assert!(!line(&n).contains("Buy now"));
        let secret = format!("{}4111 1111 1111 1111 and more", "x".repeat(SHOWN - 8));
        n.title = Some(secret.clone());
        n.value = None;
        for f in [
            |n: &mut Node, t| n.description = t,
            |n: &mut Node, t| n.value = t,
            |n: &mut Node, t| n.placeholder = t,
            |n: &mut Node, t| n.content = t,
            |n: &mut Node, t| n.detail = t,
        ] as [fn(&mut Node, Option<String>); 5]
        {
            f(&mut n, Some(format!("y{secret}")));
            let l = line(&n);
            assert!(
                !l.contains('4') && l.matches("[redacted]…").count() == 2,
                "{l}"
            );
            f(&mut n, None);
        }
        // A static text is written whole: `brief` cuts it, after the redaction.
        n.role = "AXStaticText".into();
        n.title = None;
        n.value = Some(secret.clone());
        assert!(line(&n).contains(&secret));
    }

    #[test]
    fn clean_collapses_and_truncates() {
        assert_eq!(clean("a\n\n  b\t\"c\"", 50), "a b 'c'");
        assert_eq!(clean("abcdef", 3), "abc…");
        assert_eq!(clean("  ", 10), "");
        assert_eq!(clean("a\u{2028}b", 10), "a b");
    }
}
