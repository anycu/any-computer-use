//! Every user setting, with defaults. Stored as one JSON file; unknown or
//! missing fields fall back to defaults so old files keep loading.

use crate::Tier;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// 2: no first-use prompt for normal apps (default tier "See, click and
/// type"); approvals only for irreversible actions. 5: new websites aren't asked about.
/// 9: keys moved to the sections they belong to (`bring_up_to_date`). 10: an agent's chat may
/// answer questions unless the user turned that off.
pub const SETTINGS_VERSION: u32 = 10;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub general: General,
    pub apps: Apps,
    pub approvals: Approvals,
    pub agents: Agents,
    pub browsers: Browsers,
    pub preview: Preview,
    pub privacy: Privacy,
    pub advanced: Advanced,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            general: General::default(),
            apps: Apps::default(),
            approvals: Approvals::default(),
            agents: Agents::default(),
            browsers: Browsers::default(),
            preview: Preview::default(),
            privacy: Privacy::default(),
            advanced: Advanced::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct General {
    /// Start AnyCU when you log in.
    pub launch_at_login: bool,
    /// Show the icon in the menu bar.
    pub show_menu_bar_icon: bool,
    /// Also live in the Dock (and ⌘-Tab); a click on the Dock icon shows the agents panel.
    pub show_in_dock: bool,
    /// The agent's cursor leaves the Dock icon when an agent starts and returns when it is done.
    pub dock_cursor: bool,
    /// The cursor back in the Dock icon keeps the colour of the agent that used it last (off: white).
    pub dock_cursor_keeps_color: bool,
    /// Global shortcut that stops every agent (Stop all).
    pub stop_all_shortcut: String,
    /// Global shortcut that pauses or resumes every agent.
    pub pause_all_shortcut: String,
    /// Global shortcut that takes an Appshot: the picture and text of the window in
    /// front, kept for the user's agents to read. Empty: Appshots are off.
    pub appshot_shortcut: String,
    /// Ask GitHub at launch and once a day whether there is a newer version. Installing one is always the user's click.
    pub check_for_updates: bool,
    /// Keep the Mac (and its display) awake while an agent works.
    pub keep_awake_while_working: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            launch_at_login: true,
            show_menu_bar_icon: true,
            show_in_dock: true,
            dock_cursor: true,
            dock_cursor_keeps_color: false,
            stop_all_shortcut: "ctrl+option+cmd+.".into(),
            pause_all_shortcut: "ctrl+option+cmd+p".into(),
            appshot_shortcut: String::new(),
            check_for_updates: true,
            keep_awake_while_working: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Apps {
    /// Tier for apps with no rule of their own.
    pub default_tier: Tier,
    /// Per-app tiers, by bundle id.
    pub rules: BTreeMap<String, Tier>,
    /// Extra apps agents can never see (on top of the built-in list).
    pub blocked: Vec<String>,
}

impl Default for Apps {
    fn default() -> Self {
        Self {
            default_tier: Tier::Type,
            rules: BTreeMap::new(),
            blocked: Vec::new(),
        }
    }
}

/// How much an agent may do before asking.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Autonomy {
    /// Ask before every action that changes something.
    AskEveryStep,
    /// Ask before risky actions only (send, pay, delete, post…).
    #[default]
    Balanced,
    /// Ask only before paying, sign-ins (handed to the user), sensitive text typed into a web page, a terminal,
    /// pasting the user's clipboard and opening files on this Mac in a browser. Files given to a website don't ask,
    /// except private ones and ones AnyCU can't name.
    /// Blocked apps, blocked websites and password fields stay off-limits.
    Autonomous,
    /// Ask nothing: nobody is there to answer. Not before paying, sensitive text, a terminal, the user's clipboard or
    /// any file, and no sign-in is handed over. What AnyCU never does stays as it is: blocked apps and websites,
    /// password fields, a locked Mac, a browser's warning about an unsafe site. A program AnyCU doesn't know is
    /// still asked about (`agents.new_agents`), and so is an app set to "Ask first".
    Unattended,
}

impl Autonomy {
    /// The agent works on its own: no question about a risky action, an app or a website.
    pub fn on_its_own(self) -> bool {
        matches!(self, Autonomy::Autonomous | Autonomy::Unattended)
    }
}

impl Approvals {
    /// Whether paying asks: its switch is on, and the mode isn't the one that asks nothing. The
    /// three below alike. Read these, never the switches themselves, to decide what asks.
    pub fn asks_before_paying(&self) -> bool {
        self.ask_for_payments && self.autonomy != Autonomy::Unattended
    }

    pub fn asks_before_terminals(&self) -> bool {
        self.ask_for_terminals && self.autonomy != Autonomy::Unattended
    }

    pub fn asks_before_sensitive_text(&self) -> bool {
        self.ask_for_sensitive_text && self.autonomy != Autonomy::Unattended
    }

    pub fn hands_off_sign_ins(&self) -> bool {
        self.hand_off_sign_ins && self.autonomy != Autonomy::Unattended
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SameWindow {
    /// The second agent waits until the first is done with the window.
    #[default]
    Wait,
    /// The second agent is told the window is busy.
    Refuse,
    /// Both agents may act in the window.
    Share,
}

/// What an agent does in the window the user is using right now.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum UserWindow {
    /// Act when the user pauses, and give their keyboard focus back.
    #[default]
    Wait,
    /// Don't act there: agents use a window of their own.
    Refuse,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Approvals {
    pub autonomy: Autonomy,
    /// Ask before clicks on buttons such as Send, Pay, Delete, Post.
    pub ask_for_risky_buttons: bool,
    /// Ask before Return or a line break in messaging and mail apps.
    pub ask_for_send_keys: bool,
    /// Ask before clicking a spot that has no identifiable element.
    pub ask_for_unknown_targets: bool,
    /// Ask before files are moved or copied to another drive.
    pub ask_for_file_transfers: bool,
    /// Ask before card numbers, IBANs, Social Security numbers and API keys are typed
    /// into a web page.
    pub ask_for_sensitive_text: bool,
    /// Ask before controls that pay or order (`PAYMENT`), whatever the autonomy and the
    /// app's tier.
    pub ask_for_payments: bool,
    /// Ask before text or keys go into a terminal inside an app or a web page, whatever the
    /// autonomy and the app's tier.
    pub ask_for_terminals: bool,
    /// Hand sign-ins to the user (a card; the agent's call waits), whatever the autonomy and
    /// the app's tier. Passwords are never typed or read, on or off.
    pub hand_off_sign_ins: bool,
    /// Extra words that make a click risky.
    pub extra_risky_words: Vec<String>,
    /// Extra apps where Return may send.
    pub extra_messaging_apps: Vec<String>,
    /// Seconds to wait for your answer before declining.
    pub timeout_seconds: u32,
    /// Play a sound when an approval is needed.
    pub sound: bool,
    /// Ask for Touch ID or your password before loosening a rule.
    pub require_auth_to_loosen: bool,
}

impl Default for Approvals {
    fn default() -> Self {
        Self {
            autonomy: Autonomy::Balanced,
            ask_for_risky_buttons: true,
            ask_for_send_keys: true,
            ask_for_unknown_targets: true,
            ask_for_file_transfers: true,
            ask_for_sensitive_text: true,
            ask_for_payments: true,
            ask_for_terminals: true,
            hand_off_sign_ins: true,
            extra_risky_words: Vec::new(),
            extra_messaging_apps: Vec::new(),
            timeout_seconds: 300,
            sound: true,
            require_auth_to_loosen: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentRule {
    pub enabled: bool,
    /// Highest tier this agent may use, whatever the app allows.
    pub max_tier: Tier,
    /// Who the program behind this agent was when first seen (`team:…`,
    /// `apple:…` or `path:…`, from its code signature). A later connection with
    /// the same name but another identity is treated as a different agent.
    pub identity: Option<String>,
    /// The program behind it and its signer when it last connected, to show in Settings.
    pub program: String,
    /// AnyCU's questions also go to this agent's chat, and the answer its app passes on counts
    /// (which questions: `Policy::chat_may_answer`).
    pub answers_in_chat: bool,
    /// Also those asked in every mode, sign-ins aside. Autonomous allows that without it; it does
    /// nothing while `answers_in_chat` is off.
    pub answers_all_in_chat: bool,
}

impl Default for AgentRule {
    fn default() -> Self {
        Self {
            enabled: true,
            max_tier: Tier::Full,
            identity: None,
            program: String::new(),
            answers_in_chat: true,
            answers_all_in_chat: false,
        }
    }
}

/// The signer (`AgentRule.identity`) of an agent whose maker AnyCU knows, by the name its sessions
/// report. Any other agent asks at its first call, connected or not.
pub fn known_signer(session: &str) -> Option<&'static str> {
    match session.to_lowercase().as_str() {
        "claude code" | "claude" => Some("team:Q6L2SF6YDW"),
        "codex" | "chatgpt" => Some("team:2DC432GLL2"),
        _ => None,
    }
}

/// Whether an old rule's identity stands for no program: none, empty, the bridge itself (taken for
/// the agent when an update had replaced its file: every agent runs that program), or a copy of
/// Claude Code whose signature couldn't be read (else it says `team:…`), gone with its version.
fn names_no_program(identity: Option<&str>) -> bool {
    let id = identity.unwrap_or_default();
    id.is_empty()
        || (id.starts_with("path:")
            && (id.ends_with("/anycu-mcp")
                || id.ends_with("/understudy-mcp")
                || id.contains("/.local/share/claude/versions/")))
}

impl Agents {
    /// v8: rules from before a rule named its program for sure (2026-12-24). Never turns one on,
    /// widens one, or binds one to a program for its name alone, only to the name's known maker.
    fn bind_old_rules(&mut self) {
        self.rules.retain(|name, r| {
            if !names_no_program(r.identity.as_deref()) {
                return true;
            }
            r.program.clear();
            r.identity = known_signer(name).map(str::to_string);
            // Bound to nobody it lets nobody in: the first program that asks gets the card. One
            // that limits or refuses whoever uses the name still does.
            r.identity.is_some() || !r.enabled || r.max_tier != Tier::Full
        });
        // The same program under a second name, from when its rule didn't know it: one agent.
        let copies: Vec<(String, String)> = self
            .rules
            .iter()
            .filter_map(|(name, r)| {
                let (base, _) = name.split_once(" (other program")?;
                let of = self.rules.get(base)?;
                (r.identity.is_some() && r.identity == of.identity)
                    .then(|| (name.clone(), base.to_string()))
            })
            .collect();
        for (name, base) in copies {
            if let (Some(copy), Some(r)) = (self.rules.remove(&name), self.rules.get_mut(&base)) {
                r.enabled &= copy.enabled;
                r.max_tier = r.max_tier.min(copy.max_tier);
            }
        }
    }
}

/// What happens when a program AnyCU has not seen before makes its first call.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum NewAgents {
    // (Strictest first: `loosenings` compares them.)
    Refuse,
    /// The user is asked once; the answer becomes the agent's rule.
    #[default]
    Ask,
    Allow,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Agents {
    pub new_agents: NewAgents,
    /// Per-agent rules, by agent name (e.g. "Claude Code").
    pub rules: BTreeMap<String, AgentRule>,
    /// Each agent's colour, by lower-cased name: an index into the runtime's palette (`colors.rs`).
    pub colors: BTreeMap<String, usize>,
    /// A task ends after this many seconds without a call (agents without a turn-end hook).
    pub idle_end_seconds: u32,
    /// …and after this many for agents whose hook says when each turn ends.
    pub hooked_idle_end_seconds: u32,
    /// At the end of a task, close windows the agent opened that show nothing.
    pub close_blank_windows: bool,
    /// What happens when two agents want the same window.
    pub same_window: SameWindow,
    /// Seconds a waiting agent waits for a busy window.
    pub same_window_wait_seconds: u32,
    /// What agents do in the window you're using right now.
    pub user_window: UserWindow,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            new_agents: NewAgents::default(),
            rules: BTreeMap::new(),
            colors: BTreeMap::new(),
            idle_end_seconds: 10,
            hooked_idle_end_seconds: 120,
            close_blank_windows: true,
            same_window: SameWindow::Wait,
            same_window_wait_seconds: 120,
            user_window: UserWindow::Wait,
        }
    }
}

/// What an agent's cursor does while the agent waits.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorIdle {
    /// Drifts a few points around its place, upright.
    #[default]
    Float,
    /// Turns about its tip and back.
    Rock,
    Still,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PreviewShow {
    /// While agents work.
    #[default]
    Always,
    /// Only when an approval needs you.
    Approvals,
    /// Never, not even for approvals (they use their own panel).
    Never,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PreviewStyle {
    /// The agent's window, live.
    #[default]
    Window,
    /// Minimized: a tab at the screen's right edge with the apps agents work in.
    Pill,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    #[default]
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Preview {
    /// When the live preview shows.
    pub show: PreviewShow,
    /// How a task's preview first appears: the live window, or a small pill.
    pub style: PreviewStyle,
    /// Where the preview appears.
    pub corner: Corner,
    /// Preview width in points.
    pub width: u32,
    /// Frames per second while the preview is visible.
    pub fps: u32,
    /// Minimized means gone (until Show Preview) instead of a tab at the screen's right edge.
    pub minimized_hidden: bool,
    /// Show each agent's cursor over the apps it uses.
    pub cursor_on_windows: bool,
    /// A soft glow around each agent's cursor.
    pub cursor_glow: bool,
    /// The glow slowly breathes while the agent is not paused (off: it is still).
    pub cursor_glow_breathes: bool,
    /// The glow's colour as "#RRGGBB"; empty: the colour of the agent's cursor.
    pub cursor_glow_color: String,
    /// What the cursor does while the agent waits.
    pub cursor_idle: CursorIdle,
    /// Hide the preview while the user is in the window the agent works in.
    pub hide_when_watching: bool,
    /// Hide the preview while an app is full screen (an approval still shows).
    pub hide_in_full_screen: bool,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            show: PreviewShow::Always,
            style: PreviewStyle::Window,
            corner: Corner::TopRight,
            width: 320,
            fps: 30,
            minimized_hidden: false,
            cursor_on_windows: true,
            cursor_glow: true,
            cursor_glow_breathes: true,
            cursor_glow_color: String::new(),
            cursor_idle: CursorIdle::Float,
            hide_when_watching: true,
            hide_in_full_screen: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Privacy {
    /// Days to keep the activity log.
    pub keep_days: u32,
    /// Save screenshots in the activity log.
    pub keep_screenshots: bool,
    /// Most space stored screenshots may take, in MB (the oldest go first). 0 = no limit.
    pub max_screenshot_mb: u32,
    /// Hide likely passwords, one-time codes and API keys before they reach an agent.
    pub redact_secrets: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            keep_days: 7,
            keep_screenshots: true,
            max_screenshot_mb: 200,
            redact_secrets: true,
        }
    }
}

/// Where an agent's tab group is, in Chrome with AnyCU's extension.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TabsIn {
    /// In the window the user already has, not shown.
    MyWindow,
    /// In a window of the agent's own, minimized.
    OwnWindow,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Browsers {
    /// Chrome with AnyCU's extension: where an agent's tab group is.
    pub tabs_in: TabsIn,
    /// Another page an agent opens goes into a new tab of the window it already has, not a new
    /// window each time.
    pub pages_in_tabs: bool,
    /// Ask before an agent uses a website that isn't in `allowed_sites` (off by default, and
    /// without effect while `approvals.autonomy` is Autonomous). Files on this Mac opened in a
    /// browser ask whatever this says.
    pub ask_new_sites: bool,
    /// Websites agents may use without asking ("example.com" covers its subdomains).
    pub allowed_sites: Vec<String>,
    /// Websites agents can't open or use, in any mode; wins over the allowed ones
    /// ("example.com" covers its subdomains).
    pub blocked_sites: Vec<String>,
    /// Close the tabs an agent opened when its task ends (turn end, quit or Stop).
    pub close_tabs_at_end: bool,
    /// Without AnyCU's extension: close the window an agent opened for itself when its task
    /// ends, unless the user used it or it holds something of theirs
    /// (`Engine::close_own_window`).
    pub close_own_window_at_end: bool,
    /// An agent's own window is parked at the screen edge so the browser keeps drawing its
    /// pages while the user's windows are in front.
    pub keep_windows_drawing: bool,
}

impl Default for Browsers {
    fn default() -> Self {
        Self {
            tabs_in: TabsIn::MyWindow,
            pages_in_tabs: true,
            ask_new_sites: false,
            allowed_sites: Vec::new(),
            blocked_sites: Vec::new(),
            close_tabs_at_end: false,
            close_own_window_at_end: true,
            keep_windows_drawing: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Advanced {
    /// Send window screenshots to agents with each get_app_state.
    pub screenshots_for_agents: bool,
    /// Longest screenshot edge in pixels.
    pub screenshot_max_edge: u32,
    /// JPEG quality, 10–100.
    pub screenshot_quality: u32,
    /// Most elements in one tree.
    pub max_tree_nodes: u32,
    /// Fewest tokens: a screenshot only when the agent asks for one (screenshot=true),
    /// and shorter trees. Agents may need an extra call in visual apps.
    pub efficient_mode: bool,
}

impl Advanced {
    /// Whether a call gets a screenshot: `asked` is its `screenshot` argument.
    pub fn sends_screenshot(&self, asked: Option<bool>) -> bool {
        self.screenshots_for_agents
            && if self.efficient_mode {
                asked == Some(true)
            } else {
                asked != Some(false)
            }
    }

    /// The most elements in one tree, for the current mode.
    pub fn tree_nodes(&self) -> u32 {
        if self.efficient_mode {
            self.max_tree_nodes.min(600)
        } else {
            self.max_tree_nodes
        }
    }
}

impl Default for Advanced {
    fn default() -> Self {
        Self {
            screenshots_for_agents: true,
            screenshot_max_edge: 1456,
            screenshot_quality: 75,
            max_tree_nodes: 1500,
            efficient_mode: false,
        }
    }
}

/// The rule that counts for `name`, whatever its case: the first one. What loosens is judged
/// by the same lookup as what is allowed.
pub(crate) fn rule_for<'a, T>(rules: &'a BTreeMap<String, T>, name: &str) -> Option<&'a T> {
    let name = name.to_lowercase();
    rules
        .iter()
        .find(|(k, _)| k.to_lowercase() == name)
        .map(|(_, r)| r)
}

/// Keys that moved in version 9: before, now.
const MOVED: [(&str, &str); 14] = [
    ("general.approval_sound", "approvals.sound"),
    (
        "apps.require_auth_to_loosen",
        "approvals.require_auth_to_loosen",
    ),
    ("approvals.same_window", "agents.same_window"),
    (
        "approvals.same_window_wait_seconds",
        "agents.same_window_wait_seconds",
    ),
    ("approvals.user_window", "agents.user_window"),
    (
        "advanced.keep_awake_while_working",
        "general.keep_awake_while_working",
    ),
    ("advanced.browser_tabs_in", "browsers.tabs_in"),
    ("advanced.browser_pages_in_tabs", "browsers.pages_in_tabs"),
    ("advanced.browser_ask_new_sites", "browsers.ask_new_sites"),
    ("advanced.browser_allowed_sites", "browsers.allowed_sites"),
    ("advanced.browser_blocked_sites", "browsers.blocked_sites"),
    (
        "advanced.browser_close_tabs_at_end",
        "browsers.close_tabs_at_end",
    ),
    (
        "advanced.browser_close_own_window_at_end",
        "browsers.close_own_window_at_end",
    ),
    (
        "advanced.keep_browser_windows_drawing",
        "browsers.keep_windows_drawing",
    ),
];

/// Gives a settings file from before version 9 today's layout. The only place that knows old
/// names: everything that reads a file calls it first. What the values of an old version meant
/// is `Settings::sanitized`'s, so `version` stays. A value it can't make sense of keeps its
/// place under the new name, for the typed read to refuse.
pub(crate) fn bring_up_to_date(file: &mut Value) {
    if file["version"].as_u64() >= Some(9) {
        return;
    }
    let Some(file) = file.as_object_mut() else {
        return;
    };
    for (old, new) in MOVED {
        let (Some((section, key)), Some((to, name))) = (old.split_once('.'), new.split_once('.'))
        else {
            continue;
        };
        let Some(v) = file
            .get_mut(section)
            .and_then(Value::as_object_mut)
            .and_then(|s| s.shift_remove(key))
        else {
            continue;
        };
        if let Some(to) = file
            .entry(to)
            .or_insert_with(|| Value::Object(Default::default()))
            .as_object_mut()
        {
            to.insert(name.into(), v);
        }
    }
    // Two switches became one choice.
    if let Some(p) = file.get_mut("preview").and_then(Value::as_object_mut) {
        let show = match (p.shift_remove("never"), p.get("show")) {
            (Some(Value::Bool(true)), _) => Some("never".into()),
            (Some(v), _) if !v.is_boolean() => Some(v),
            (_, Some(Value::Bool(false))) => Some("approvals".into()),
            (_, Some(Value::Bool(true))) | (Some(_), None) => Some("always".into()),
            _ => None,
        };
        if let Some(show) = show {
            p.insert("show".into(), show);
        }
    }
    // Before version 6 `new_agents` was a switch: on, a new program now asks once.
    if let Some(a) = file.get_mut("agents").and_then(Value::as_object_mut) {
        match a.shift_remove("allow_new_agents") {
            Some(Value::Bool(true)) => {
                a.entry("new_agents").or_insert("ask".into());
            }
            Some(Value::Bool(false)) => {
                a.insert("new_agents".into(), "refuse".into());
            }
            Some(v) => {
                a.insert("new_agents".into(), v);
            }
            None => {}
        }
    }
}

impl Settings {
    /// What changing from `self` to `new` loosens, in plain words (empty when
    /// nothing does). Used to require Touch ID or the password for those
    /// changes when `approvals.require_auth_to_loosen` is on.
    pub fn loosenings(&self, new: &Settings) -> Vec<String> {
        let mut out = Vec::new();
        let (a, b) = (&self.apps, &new.apps);
        if self.approvals.require_auth_to_loosen && !new.approvals.require_auth_to_loosen {
            out.push("turn off confirmation for loosening rules".into());
        }
        if b.default_tier > a.default_tier {
            out.push(format!(
                "make \"{}\" the default for apps",
                b.default_tier.label()
            ));
        }
        let tier = |s: &Apps, bundle: &str| {
            rule_for(&s.rules, bundle)
                .copied()
                .unwrap_or(s.default_tier)
        };
        for bundle in a.rules.keys().chain(b.rules.keys()) {
            let what = format!("give agents more access to {bundle}");
            if tier(b, bundle) > tier(a, bundle) && !out.contains(&what) {
                out.push(what);
            }
        }
        for x in &a.blocked {
            if !b.blocked.contains(x) {
                out.push(format!("unblock {x}"));
            }
        }
        for x in &self.browsers.blocked_sites {
            if !new.browsers.blocked_sites.contains(x) {
                out.push(format!("unblock {x}"));
            }
        }
        // (The window can't add these: an imported file can.)
        for x in &new.browsers.allowed_sites {
            if !self.browsers.allowed_sites.contains(x) {
                out.push(format!("let agents use {x} without asking"));
            }
        }
        let rank = |x: Autonomy| match x {
            Autonomy::AskEveryStep => 0,
            Autonomy::Balanced => 1,
            Autonomy::Autonomous => 2,
            Autonomy::Unattended => 3,
        };
        let (p, q) = (&self.approvals, &new.approvals);
        if rank(q.autonomy) > rank(p.autonomy) {
            out.push(if q.autonomy == Autonomy::Unattended {
                "let agents act with no approvals at all: paying, terminals and sign-ins included"
                    .into()
            } else {
                "let agents act with fewer approvals".into()
            });
        }
        for (was, now, what) in [
            (
                p.ask_for_risky_buttons,
                q.ask_for_risky_buttons,
                "stop asking before risky buttons",
            ),
            (
                p.ask_for_send_keys,
                q.ask_for_send_keys,
                "stop asking before send keys",
            ),
            (
                p.ask_for_unknown_targets,
                q.ask_for_unknown_targets,
                "stop asking before unlabeled clicks",
            ),
            (
                p.ask_for_file_transfers,
                q.ask_for_file_transfers,
                "stop asking before files go to another drive",
            ),
            (
                p.ask_for_sensitive_text,
                q.ask_for_sensitive_text,
                "stop asking before card numbers and keys are typed into a web page",
            ),
            (
                p.ask_for_payments,
                q.ask_for_payments,
                "stop asking before paying",
            ),
            (
                p.ask_for_terminals,
                q.ask_for_terminals,
                "stop asking before typing into a terminal",
            ),
            (
                p.hand_off_sign_ins,
                q.hand_off_sign_ins,
                "stop handing sign-ins to you",
            ),
            (
                self.privacy.redact_secrets,
                new.privacy.redact_secrets,
                "stop hiding secrets from agents",
            ),
            (
                self.browsers.ask_new_sites,
                new.browsers.ask_new_sites,
                "stop asking before new websites",
            ),
        ] {
            if was && !now {
                out.push(what.into());
            }
        }
        match (self.agents.new_agents, new.agents.new_agents) {
            (was, now) if now <= was => {}
            (_, NewAgents::Allow) => out.push("allow new programs without asking".into()),
            _ => out.push("let new programs ask to use AnyCU".into()),
        }
        for w in &p.extra_risky_words {
            if !q.extra_risky_words.contains(w) {
                out.push(format!("stop treating \"{w}\" as risky"));
            }
        }
        for m in &p.extra_messaging_apps {
            if !q.extra_messaging_apps.contains(m) {
                out.push(format!("stop treating {m} as a messaging app"));
            }
        }
        if self.agents.user_window == UserWindow::Refuse
            && new.agents.user_window == UserWindow::Wait
        {
            out.push("let agents act in the window you're using".into());
        }
        let share = |x: SameWindow| matches!(x, SameWindow::Share);
        if share(new.agents.same_window) && !share(self.agents.same_window) {
            out.push("let agents share a window".into());
        }
        // A rule is what lets a program in, and its identity says which program: neither can be
        // set in the window, but an imported file can hold them.
        let program = |r: &AgentRule| match r.identity.as_deref() {
            None | Some("") => "any program that uses the name first".to_string(),
            Some(id) => id.to_string(),
        };
        for (name, r) in &new.agents.rules {
            match rule_for(&self.agents.rules, name) {
                None if r.enabled && self.agents.new_agents != NewAgents::Allow => out.push(
                    format!("let {name} ({}) use AnyCU without asking", program(r)),
                ),
                Some(old) if old.identity != r.identity => {
                    out.push(format!("let another program ({}) be {name}", program(r)))
                }
                _ => {}
            }
            // (An agent without a rule gets the defaults.)
            let old = rule_for(&self.agents.rules, name)
                .cloned()
                .unwrap_or_default();
            if r.answers_in_chat && !old.answers_in_chat {
                out.push(format!("let {name} pass on your answers from its chat"));
            }
            if r.answers_all_in_chat && !old.answers_all_in_chat {
                out.push(format!(
                    "let {name} pass on your answers about paying and what else every mode asks from its chat"
                ));
            }
        }
        for (name, old) in &self.agents.rules {
            match rule_for(&new.agents.rules, name) {
                Some(r) => {
                    if r.enabled && !old.enabled {
                        out.push(format!("turn on {name}"));
                    }
                    if r.max_tier > old.max_tier {
                        out.push(format!("give {name} more access"));
                    }
                }
                // Forgetting an agent that was limited lets it back in as new.
                None if !old.enabled || old.max_tier != Tier::Full || !old.answers_in_chat => {
                    out.push(format!("remove the limits on {name}"))
                }
                None => {}
            }
        }
        out
    }

    /// Loads settings; a missing or unreadable file gives defaults.
    pub fn load(path: &Path) -> Settings {
        std::fs::read(path)
            .ok()
            .and_then(|d| Settings::read(&d).ok())
            .unwrap_or_default()
    }

    /// A settings file of any version up to this one, brought up to date.
    pub fn read(file: &[u8]) -> serde_json::Result<Settings> {
        let mut file = serde_json::from_slice(file)?;
        bring_up_to_date(&mut file);
        serde_json::from_value(file).map(Settings::sanitized)
    }

    /// Writes atomically with user-only permissions.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(tmp, path)
    }

    /// Clamps values into safe ranges and brings old files up to date.
    pub fn sanitized(mut self) -> Settings {
        // v1 asked on first use of every app. v2 doesn't (approvals are for
        // irreversible actions only), but a user who asked to confirm every
        // loosening keeps "Ask first" until they change it themselves.
        if self.version < 2
            && self.apps.default_tier == Tier::Ask
            && !self.approvals.require_auth_to_loosen
        {
            self.apps.default_tier = Tier::Type;
        }
        // v3 shows each agent's cursor on its window: files
        // from before start with it on, and it can be turned off again.
        if self.version < 3 {
            self.preview.cursor_on_windows = true;
        }
        // v5: agents aren't asked which websites they may use, except for a user who asked to confirm every loosening.
        if self.version < 5 && !self.approvals.require_auth_to_loosen {
            self.browsers.ask_new_sites = false;
        }
        // v7: Appshots are off unless the user sets a shortcut for them; the one every file held
        // until then was the default.
        if self.version < 7 && self.general.appshot_shortcut == "ctrl+option+cmd+a" {
            self.general.appshot_shortcut.clear();
        }
        if self.version < 8 {
            self.agents.bind_old_rules();
        }
        // v10: an agent's chat may answer AnyCU's questions unless the user turns that off. A
        // user who asked to confirm every loosening turns it on themselves.
        if self.version < 10 && self.approvals.require_auth_to_loosen {
            for r in self.agents.rules.values_mut() {
                r.answers_in_chat = false;
            }
        }
        self.version = SETTINGS_VERSION;
        self.privacy.keep_days = self.privacy.keep_days.clamp(1, 365);
        self.preview.fps = self.preview.fps.clamp(1, 60);
        self.preview.width = self.preview.width.clamp(200, 900);
        self.approvals.timeout_seconds = self.approvals.timeout_seconds.clamp(15, 3600);
        self.agents.same_window_wait_seconds = self.agents.same_window_wait_seconds.clamp(5, 3600);
        self.advanced.screenshot_max_edge = self.advanced.screenshot_max_edge.clamp(512, 3000);
        self.advanced.screenshot_quality = self.advanced.screenshot_quality.clamp(10, 100);
        self.advanced.max_tree_nodes = self.advanced.max_tree_nodes.clamp(100, 10_000);
        self
    }
}

#[cfg(test)]
mod loosening_tests {
    use super::*;

    /// Found by fuzzing: "notes" was left out because "com.example.notes" ends in it.
    #[test]
    fn every_app_that_gets_more_is_named() {
        let mut old = Settings::default();
        for app in ["com.example.notes", "notes"] {
            old.apps.rules.insert(app.into(), Tier::Blocked);
        }
        assert_eq!(old.loosenings(&Settings::default()).len(), 2);
    }

    #[test]
    fn detects_loosening_only() {
        let a = Settings::default();
        assert!(a.loosenings(&a).is_empty());
        // Tightening is never a loosening.
        let mut t = a.clone();
        t.approvals.autonomy = Autonomy::AskEveryStep;
        t.apps.blocked.push("com.x".into());
        t.agents.new_agents = NewAgents::Refuse;
        assert!(a.loosenings(&t).is_empty());
        // From any mode to the one that asks nothing is one, and it says what that includes.
        let mut auto = a.clone();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let mut unattended = a.clone();
        unattended.approvals.autonomy = Autonomy::Unattended;
        for from in [&a, &auto] {
            let l = from.loosenings(&unattended);
            assert!(l.iter().any(|x| x.contains("no approvals at all")), "{l:?}");
        }
        assert!(unattended.loosenings(&auto).is_empty());
        // Each of these is.
        let cases: [fn(&mut Settings); 12] = [
            |s| s.approvals.ask_for_file_transfers = false,
            |s| s.approvals.ask_for_sensitive_text = false,
            |s| s.approvals.ask_for_payments = false,
            |s| s.approvals.ask_for_terminals = false,
            |s| s.approvals.hand_off_sign_ins = false,
            |s| s.approvals.require_auth_to_loosen = false,
            |s| s.approvals.autonomy = Autonomy::Autonomous,
            |s| s.approvals.ask_for_send_keys = false,
            |s| s.privacy.redact_secrets = false,
            |s| s.agents.same_window = SameWindow::Share,
            |s| {
                s.apps.rules.insert("com.apple.Notes".into(), Tier::Full);
            },
            |s| s.apps.default_tier = Tier::Full,
        ];
        for (i, f) in cases.iter().enumerate() {
            let mut old = a.clone();
            old.approvals.require_auth_to_loosen = true;
            let mut new = old.clone();
            f(&mut new);
            assert!(!old.loosenings(&new).is_empty(), "case {i}");
        }
        // New programs: refuse, ask, allow, each step a loosening and none back.
        let with = |n| {
            let mut s = a.clone();
            s.agents.new_agents = n;
            s
        };
        let steps = [NewAgents::Refuse, NewAgents::Ask, NewAgents::Allow].map(with);
        for (i, old) in steps.iter().enumerate() {
            for (j, new) in steps.iter().enumerate() {
                assert_eq!(old.loosenings(new).is_empty(), j <= i, "{i} → {j}");
            }
        }
        // Unblocking, turning an agent on, reset to defaults from a strict setup.
        let mut strict = a.clone();
        strict.apps.blocked.push("com.x".into());
        strict.browsers.blocked_sites.push("bank.example".into());
        strict.agents.rules.insert(
            "Codex".into(),
            AgentRule {
                enabled: false,
                ..Default::default()
            },
        );
        strict.approvals.extra_risky_words.push("wire".into());
        let l = strict.loosenings(&Settings::default());
        assert!(l.iter().any(|x| x == "unblock com.x"));
        assert!(l.iter().any(|x| x == "unblock bank.example"));
        // Blocking a site is not a loosening.
        assert!(
            !Settings::default()
                .loosenings(&strict)
                .iter()
                .any(|x| x.contains("bank"))
        );
        assert!(l.iter().any(|x| x.contains("Codex")));
        assert!(l.iter().any(|x| x.contains("wire")));
    }

    /// Every setting docs/settings.md says can loosen a rule: what the user confirms, once and in
    /// its own words, on the way to the looser value, and nothing on the way back.
    #[test]
    fn every_setting_that_loosens_says_so() {
        let rows = [
            (
                "agents.new_agents",
                r#""refuse""#,
                r#""ask""#,
                "let new programs ask to use AnyCU",
            ),
            (
                "agents.new_agents",
                r#""ask""#,
                r#""allow""#,
                "allow new programs without asking",
            ),
            (
                "agents.rules",
                r#"{"A": {"max_tier": "see"}, "B": {"max_tier": "see"}}"#,
                r#"{"A": {"max_tier": "type"}, "B": {"max_tier": "see"}}"#,
                "give A more access",
            ),
            (
                "agents.same_window",
                r#""wait""#,
                r#""share""#,
                "let agents share a window",
            ),
            (
                "agents.user_window",
                r#""refuse""#,
                r#""wait""#,
                "let agents act in the window you're using",
            ),
            (
                "apps.default_tier",
                r#""blocked""#,
                r#""ask""#,
                "make \"Ask first\" the default for apps",
            ),
            (
                "apps.default_tier",
                r#""ask""#,
                r#""see""#,
                "make \"See only\" the default for apps",
            ),
            (
                "apps.default_tier",
                r#""see""#,
                r#""click""#,
                "make \"See and click\" the default for apps",
            ),
            (
                "apps.default_tier",
                r#""click""#,
                r#""type""#,
                "make \"See, click and type\" the default for apps",
            ),
            (
                "apps.default_tier",
                r#""type""#,
                r#""full""#,
                "make \"Full access\" the default for apps",
            ),
            (
                "apps.rules",
                r#"{"com.x": "see", "com.y": "see"}"#,
                r#"{"com.x": "click", "com.y": "see"}"#,
                "give agents more access to com.x",
            ),
            (
                "apps.blocked",
                r#"["com.x", "com.y"]"#,
                r#"["com.y"]"#,
                "unblock com.x",
            ),
            (
                "approvals.autonomy",
                r#""ask_every_step""#,
                r#""balanced""#,
                "let agents act with fewer approvals",
            ),
            (
                "approvals.autonomy",
                r#""balanced""#,
                r#""autonomous""#,
                "let agents act with fewer approvals",
            ),
            (
                "approvals.ask_for_risky_buttons",
                "true",
                "false",
                "stop asking before risky buttons",
            ),
            (
                "approvals.ask_for_send_keys",
                "true",
                "false",
                "stop asking before send keys",
            ),
            (
                "approvals.ask_for_unknown_targets",
                "true",
                "false",
                "stop asking before unlabeled clicks",
            ),
            (
                "approvals.ask_for_file_transfers",
                "true",
                "false",
                "stop asking before files go to another drive",
            ),
            (
                "approvals.ask_for_sensitive_text",
                "true",
                "false",
                "stop asking before card numbers and keys are typed into a web page",
            ),
            (
                "approvals.ask_for_terminals",
                "true",
                "false",
                "stop asking before typing into a terminal",
            ),
            (
                "approvals.ask_for_payments",
                "true",
                "false",
                "stop asking before paying",
            ),
            (
                "approvals.hand_off_sign_ins",
                "true",
                "false",
                "stop handing sign-ins to you",
            ),
            (
                "approvals.extra_risky_words",
                r#"["a", "b"]"#,
                r#"["b"]"#,
                "stop treating \"a\" as risky",
            ),
            (
                "approvals.extra_messaging_apps",
                r#"["com.x", "com.y"]"#,
                r#"["com.y"]"#,
                "stop treating com.x as a messaging app",
            ),
            (
                "approvals.require_auth_to_loosen",
                "true",
                "false",
                "turn off confirmation for loosening rules",
            ),
            (
                "browsers.ask_new_sites",
                "true",
                "false",
                "stop asking before new websites",
            ),
            (
                "browsers.allowed_sites",
                r#"["a.example"]"#,
                r#"["a.example", "b.example"]"#,
                "let agents use b.example without asking",
            ),
            (
                "browsers.blocked_sites",
                r#"["a.example", "b.example"]"#,
                r#"["b.example"]"#,
                "unblock a.example",
            ),
            (
                "privacy.redact_secrets",
                "true",
                "false",
                "stop hiding secrets from agents",
            ),
        ];
        for (key, strict, loose, says) in rows {
            let (group, name) = key.split_once('.').unwrap();
            let with = |value: &str| {
                let file = format!(
                    r#"{{"version": {SETTINGS_VERSION}, "{group}": {{"{name}": {value}}}}}"#
                );
                Settings::read(file.as_bytes()).unwrap()
            };
            let (strict, loose) = (with(strict), with(loose));
            assert_eq!(strict.loosenings(&loose), [says], "{key}");
            assert!(loose.loosenings(&strict).is_empty(), "{key}");
        }
        let doc = include_str!("../../../docs/settings.md");
        for row in doc.lines().filter_map(|l| l.strip_prefix("| `")) {
            let cells: Vec<&str> = row.split(" | ").collect();
            let key = cells[0].trim_end_matches('`');
            assert_eq!(cells[3] != "No", rows.iter().any(|r| r.0 == key), "{key}");
        }
    }

    #[test]
    fn a_rule_that_lets_an_agent_in_is_a_loosening() {
        let rule = |enabled, max_tier| AgentRule {
            enabled,
            max_tier,
            identity: Some("team:A".into()),
            ..Default::default()
        };
        let (on, off) = (rule(true, Tier::Full), rule(false, Tier::Full));
        let limited = rule(true, Tier::See);
        let with = |r: Option<&AgentRule>, new_agents| {
            let mut s = Settings::default();
            s.agents.new_agents = new_agents;
            s.agents.rules = r
                .map(|r| ("A".to_string(), r.clone()))
                .into_iter()
                .collect();
            s
        };
        let limits = "remove the limits on A";
        for (was, now, says) in [
            (
                None,
                Some(&on),
                Some("let A (team:A) use AnyCU without asking"),
            ),
            (None, Some(&off), None),
            (Some(&off), Some(&on), Some("turn on A")),
            (Some(&on), Some(&off), None),
            // Forgotten, a limited agent would come back as new.
            (Some(&off), None, Some(limits)),
            (Some(&limited), None, Some(limits)),
            (Some(&on), None, None),
        ] {
            let ask = |r| with(r, NewAgents::Ask);
            let says: Vec<_> = says.into_iter().collect();
            assert_eq!(ask(was).loosenings(&ask(now)), says, "{was:?} → {now:?}");
        }
        // Its chat may answer, which is the default: turned on again, or forgotten while off.
        let no_chat = AgentRule {
            answers_in_chat: false,
            ..on.clone()
        };
        let ask = |r| with(r, NewAgents::Ask);
        let says = "let A pass on your answers from its chat";
        assert_eq!(ask(Some(&no_chat)).loosenings(&ask(Some(&on))), [says]);
        assert_eq!(ask(Some(&no_chat)).loosenings(&ask(None)), [limits]);
        assert!(ask(Some(&on)).loosenings(&ask(Some(&no_chat))).is_empty());
        // Every question: also when it comes with a new rule (an imported file).
        let all = AgentRule {
            answers_all_in_chat: true,
            ..on.clone()
        };
        let says =
            "let A pass on your answers about paying and what else every mode asks from its chat";
        assert_eq!(ask(Some(&on)).loosenings(&ask(Some(&all))), [says]);
        assert!(
            ask(None)
                .loosenings(&ask(Some(&all)))
                .contains(&says.into())
        );
        assert!(ask(Some(&all)).loosenings(&ask(Some(&on))).is_empty());
        // Where every new program is let in anyway, a rule for one loosens nothing.
        let allow = |r| with(r, NewAgents::Allow);
        assert!(allow(None).loosenings(&allow(Some(&on))).is_empty());
        // The app whose id ends another's is named too.
        let mut new = Settings::default();
        for app in ["a.com.x", "com.x"] {
            new.apps.rules.insert(app.into(), Tier::Full);
        }
        assert_eq!(Settings::default().loosenings(&new).len(), 2);
    }

    #[test]
    fn efficient_mode_sends_a_picture_only_when_asked() {
        let mode = |screenshots_for_agents, efficient_mode| Advanced {
            screenshots_for_agents,
            efficient_mode,
            ..Default::default()
        };
        let sent = |a: Advanced| [None, Some(true), Some(false)].map(|q| a.sends_screenshot(q));
        assert_eq!(sent(mode(true, false)), [true, true, false]);
        assert_eq!(sent(mode(true, true)), [false, true, false]);
        // Turned off, no picture goes out, whatever the agent asks.
        assert_eq!(sent(mode(false, false)), [false; 3]);
        assert_eq!(sent(mode(false, true)), [false; 3]);
        assert_eq!(mode(true, false).tree_nodes(), 1500);
        assert_eq!(mode(true, true).tree_nodes(), 600);
    }

    #[test]
    fn saved_settings_come_back_and_only_the_user_can_read_them() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("us-settings-{}", std::process::id()));
        let path = dir.join("new/settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let mut s = Settings::default();
        s.apps.blocked.push("com.x".into());
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod older_settings_tests {
    use super::*;
    use crate::transfer::import;

    /// Every key of version 8, none at its default.
    const V8: &str = r##"{
        "version": 8,
        "general": {
            "launch_at_login": false, "show_menu_bar_icon": false, "show_in_dock": false,
            "dock_cursor": false, "dock_cursor_keeps_color": true, "approval_sound": false,
            "stop_all_shortcut": "ctrl+option+cmd+x", "pause_all_shortcut": "",
            "appshot_shortcut": "ctrl+option+cmd+s", "check_for_updates": false
        },
        "apps": {
            "default_tier": "see", "rules": {"com.apple.Notes": "click"}, "blocked": ["com.x"],
            "require_auth_to_loosen": true
        },
        "approvals": {
            "autonomy": "ask_every_step", "ask_for_risky_buttons": false,
            "ask_for_send_keys": false, "ask_for_unknown_targets": false,
            "ask_for_file_transfers": false, "ask_for_sensitive_text": false,
            "ask_for_payments": false, "ask_for_terminals": false, "hand_off_sign_ins": false,
            "extra_risky_words": ["wire"], "extra_messaging_apps": ["com.y"],
            "timeout_seconds": 60, "same_window": "refuse", "same_window_wait_seconds": 30,
            "user_window": "refuse"
        },
        "agents": {
            "new_agents": "refuse",
            "rules": {"Codex": {"enabled": false, "max_tier": "see", "identity": "team:X", "program": ""}},
            "colors": {"codex": 3}, "idle_end_seconds": 20, "hooked_idle_end_seconds": 60,
            "close_blank_windows": false
        },
        "preview": {
            "show": false, "never": true, "style": "pill", "corner": "bottom_left", "width": 400,
            "fps": 12, "minimized_hidden": true, "cursor_on_windows": false, "cursor_glow": false,
            "cursor_glow_breathes": false, "cursor_glow_color": "#112233", "cursor_idle": "still",
            "hide_when_watching": false, "hide_in_full_screen": false
        },
        "privacy": {
            "keep_days": 30, "keep_screenshots": false, "max_screenshot_mb": 50,
            "redact_secrets": false
        },
        "advanced": {
            "screenshots_for_agents": false, "screenshot_max_edge": 1000,
            "screenshot_quality": 50, "max_tree_nodes": 900, "browser_pages_in_tabs": false,
            "browser_tabs_in": "own_window", "browser_ask_new_sites": true,
            "browser_allowed_sites": ["ok.example"], "browser_blocked_sites": ["bank.example"],
            "keep_browser_windows_drawing": false, "efficient_mode": true,
            "keep_awake_while_working": false, "browser_close_tabs_at_end": true,
            "browser_close_own_window_at_end": false
        }
    }"##;

    /// Where the keys of version 8 are now, written out on its own: not from `MOVED`.
    const NOW: [(&str, &str); 16] = [
        ("general.approval_sound", "approvals.sound"),
        (
            "apps.require_auth_to_loosen",
            "approvals.require_auth_to_loosen",
        ),
        ("approvals.same_window", "agents.same_window"),
        (
            "approvals.same_window_wait_seconds",
            "agents.same_window_wait_seconds",
        ),
        ("approvals.user_window", "agents.user_window"),
        (
            "advanced.keep_awake_while_working",
            "general.keep_awake_while_working",
        ),
        ("advanced.browser_tabs_in", "browsers.tabs_in"),
        ("advanced.browser_pages_in_tabs", "browsers.pages_in_tabs"),
        ("advanced.browser_ask_new_sites", "browsers.ask_new_sites"),
        ("advanced.browser_allowed_sites", "browsers.allowed_sites"),
        ("advanced.browser_blocked_sites", "browsers.blocked_sites"),
        (
            "advanced.browser_close_tabs_at_end",
            "browsers.close_tabs_at_end",
        ),
        (
            "advanced.browser_close_own_window_at_end",
            "browsers.close_own_window_at_end",
        ),
        (
            "advanced.keep_browser_windows_drawing",
            "browsers.keep_windows_drawing",
        ),
        ("preview.show", "preview.show"),
        ("preview.never", "preview.show"),
    ];

    /// `section.key` and value of every setting in a file.
    fn keys(file: &Value) -> BTreeMap<String, Value> {
        let sections = file.as_object().unwrap().iter();
        sections
            .filter_map(|(s, keys)| Some((s, keys.as_object()?)))
            .flat_map(|(s, keys)| {
                keys.iter()
                    .map(move |(k, v)| (format!("{s}.{k}"), v.clone()))
            })
            .collect()
    }

    /// An update turns answers in chat on for the agents a file has, but not for a user who
    /// asked to confirm every loosening, and never again once the file is of this version.
    #[test]
    fn an_update_turns_answers_in_chat_on_unless_every_loosening_is_confirmed() {
        let file = |version: u32, confirm: bool, rule: &str| {
            let text = format!(
                r#"{{"version": {version}, "approvals": {{"require_auth_to_loosen": {confirm}}},
                "agents": {{"rules": {{"Codex": {{"enabled": true{rule}}}}}}}}}"#
            );
            Settings::read(text.as_bytes()).unwrap().agents.rules["Codex"].answers_in_chat
        };
        assert!(file(9, false, ""));
        assert!(!file(9, true, ""));
        assert!(!file(9, false, r#", "answers_in_chat": false"#));
        // Of this version: the user's own choice, whatever it is.
        assert!(file(SETTINGS_VERSION, true, r#", "answers_in_chat": true"#));
    }

    /// A lost value is a rule of the user's gone without a word. A key that moves in a later
    /// version: `bring_up_to_date` and `NOW`. A new setting version 8 didn't have: `new`.
    #[test]
    fn no_value_is_lost_on_the_way_from_version_8() {
        let new: [&str; 0] = [];
        let old = keys(&serde_json::from_str(V8).unwrap());
        let defaults = keys(&serde_json::to_value(Settings::default()).unwrap());
        // (3: the first version whose files no typed step changes, with these values.)
        for version in 3..=8 {
            let file = V8.replace("\"version\": 8", &format!("\"version\": {version}"));
            let read = Settings::read(file.as_bytes()).unwrap();
            assert_eq!(read.version, SETTINGS_VERSION);
            let mut now = keys(&serde_json::to_value(&read).unwrap());
            assert_eq!(
                now.keys().collect::<Vec<_>>(),
                defaults.keys().collect::<Vec<_>>()
            );
            // Fields version 8's rules didn't have: the first is on, unless the user asked to
            // confirm every loosening (this file did), and the second off.
            assert!(read.approvals.require_auth_to_loosen);
            for r in now
                .get_mut("agents.rules")
                .unwrap()
                .as_object_mut()
                .unwrap()
            {
                let r = r.1.as_object_mut().unwrap();
                assert_eq!(r.remove("answers_in_chat"), Some(false.into()));
                assert_eq!(r.remove("answers_all_in_chat"), Some(false.into()));
            }
            for (key, default) in &defaults {
                assert!(
                    new.contains(&key.as_str()) || now[key] != *default,
                    "{key} was lost"
                );
            }
            for (key, was) in &old {
                let place = NOW
                    .iter()
                    .find(|(old, _)| old == key)
                    .map_or(key.as_str(), |n| n.1);
                let want = if place == "preview.show" {
                    &"never".into()
                } else {
                    was
                };
                assert_eq!(&now[place], want, "{key} → {place}");
            }
            // Nothing arrived that the file didn't have.
            for key in old.keys() {
                now.remove(
                    NOW.iter()
                        .find(|(old, _)| old == key)
                        .map_or(key.as_str(), |n| n.1),
                );
            }
            assert!(now.keys().all(|k| new.contains(&k.as_str())), "{now:?}");
            // Import reads it the same way, and knows every key.
            let i = import(&Settings::default(), &file).unwrap();
            assert_eq!(i.settings, read);
            assert_eq!(i.changes.len(), defaults.len() - new.len());
            assert!(i.unknown.is_empty(), "{:?}", i.unknown);
        }
        // Written back and read again: the same.
        let read = Settings::read(V8.as_bytes()).unwrap();
        assert_eq!(
            Settings::read(&serde_json::to_vec(&read).unwrap()).unwrap(),
            read
        );
    }

    #[test]
    fn the_two_preview_switches_are_one_choice() {
        for (old, now) in [
            (r#""show": true, "never": false"#, PreviewShow::Always),
            (r#""show": false, "never": false"#, PreviewShow::Approvals),
            (r#""show": true, "never": true"#, PreviewShow::Never),
            (r#""show": false, "never": true"#, PreviewShow::Never),
            (r#""show": false"#, PreviewShow::Approvals),
            (r#""never": true"#, PreviewShow::Never),
            (r#""fps": 12"#, PreviewShow::Always),
        ] {
            let file = format!(r#"{{"version": 8, "preview": {{{old}}}}}"#);
            assert_eq!(
                Settings::read(file.as_bytes()).unwrap().preview.show,
                now,
                "{old}"
            );
        }
        // No answer is looser than another.
        let with = |show| {
            let mut s = Settings::default();
            s.preview.show = show;
            s
        };
        let all = [
            PreviewShow::Always,
            PreviewShow::Approvals,
            PreviewShow::Never,
        ]
        .map(with);
        for (a, b) in all.iter().flat_map(|a| all.iter().map(move |b| (a, b))) {
            assert!(a.loosenings(b).is_empty());
        }
    }

    #[test]
    fn a_new_file_with_old_names_changes_nothing_for_them() {
        let mut file: Value = serde_json::from_str(V8).unwrap();
        file["version"] = SETTINGS_VERSION.into();
        // (Still a key, but it takes a word now: a switch there can't be read.)
        file["preview"].as_object_mut().unwrap().remove("show");
        file["agents"]["allow_new_agents"] = false.into();
        let i = import(&Settings::default(), &file.to_string()).unwrap();
        let mut old: Vec<&str> = NOW.map(|n| n.0).into_iter().collect();
        old.retain(|k| *k != "preview.show");
        old.push("agents.allow_new_agents");
        old.sort();
        let mut unknown = i.unknown;
        unknown.sort();
        assert_eq!(unknown, old);
        for c in &i.changes {
            assert!(NOW.iter().all(|n| n.1 != c.key), "{}", c.key);
        }
        let switch = r#"{"version": 9, "preview": {"show": false}}"#;
        assert!(
            import(&Settings::default(), switch)
                .unwrap_err()
                .contains("can't read")
        );
    }

    #[test]
    fn an_old_value_that_cannot_be_read_is_refused_under_its_new_name_too() {
        for text in [
            r#"{"version": 8, "advanced": {"browser_blocked_sites": "bank.example"}}"#,
            r#"{"version": 8, "preview": {"never": "yes"}}"#,
            r#"{"version": 5, "agents": {"allow_new_agents": "no"}}"#,
            r#"{"version": 8, "approvals": 3, "general": {"approval_sound": false}}"#,
            r#"{"version": 8, "advanced": 3}"#,
        ] {
            let why = import(&Settings::default(), text).unwrap_err();
            assert!(why.contains("can't read"), "{text}: {why}");
        }
        // A file of today's version is read as it is, so the answer says where.
        let today =
            format!("{{\n\"version\": {SETTINGS_VERSION},\n\"preview\": {{\"show\": true}}}}");
        let why = import(&Settings::default(), &today).unwrap_err();
        assert!(why.contains("at line 3 column"), "{why}");
    }

    #[test]
    fn removed_agent_fields_are_ignored() {
        let old = r#"{"agents": {"allow_new_agents": false, "mode": "testing", "auto_connect": true,
            "skip_auto_connect": ["codex"], "test_connected": ["t3-code"]}}"#;
        let s: Settings = Settings::read(old.as_bytes()).unwrap();
        let s = s.sanitized();
        assert_eq!(s.agents.new_agents, NewAgents::Refuse);
        // Written back without the old switch; on, it becomes the question.
        let new = serde_json::to_string(&s).unwrap();
        assert!(!new.contains("allow_new_agents"));
        let again: Settings = Settings::read(new.as_bytes()).unwrap();
        assert_eq!(again.sanitized(), s);
        let on = r#"{"version": 5, "agents": {"allow_new_agents": true}}"#;
        let s: Settings = Settings::read(on.as_bytes()).unwrap();
        assert_eq!(s.sanitized().agents.new_agents, NewAgents::Ask);
    }

    #[test]
    fn old_rules_are_bound_to_their_maker_or_removed() {
        const CLAUDE: &str = "team:Q6L2SF6YDW";
        let rule = |on: bool, tier, id: Option<&str>| AgentRule {
            enabled: on,
            max_tier: tier,
            identity: id.map(str::to_string),
            ..Default::default()
        };
        let migrated = |version, rules: &[(&str, AgentRule)]| {
            let mut s = Settings {
                version,
                ..Default::default()
            };
            s.agents.rules = rules
                .iter()
                .map(|(n, r)| (n.to_string(), r.clone()))
                .collect();
            s.sanitized().agents.rules
        };
        let bridge = Some("path:/Applications/AnyCU.app/Contents/MacOS/anycu-mcp");
        let old_bridge = Some("path:/Applications/Understudy.app/Contents/MacOS/understudy-mcp");
        let old_copy = Some("path:/Users/me/.local/share/claude/versions/2.1.327");
        for nobody in [None, Some(""), bridge, old_bridge, old_copy] {
            // A known maker: bound to it, its tier and whether it is on kept.
            for (name, maker) in [("Claude Code", CLAUDE), ("Codex", "team:2DC432GLL2")] {
                for (on, tier) in [(true, Tier::See), (false, Tier::Full)] {
                    let r = migrated(7, &[(name, rule(on, tier, nobody))]);
                    assert_eq!(r[name], rule(on, tier, Some(maker)), "{nobody:?}");
                }
            }
            // None known: removed, unless it refuses or limits whoever uses the name.
            for name in [
                "Cursor",
                "Claude Code (other program)",
                "Codex (other program 2)",
            ] {
                assert!(migrated(7, &[(name, rule(true, Tier::Full, nobody))]).is_empty());
                for (on, tier) in [(false, Tier::Full), (true, Tier::See)] {
                    let r = migrated(7, &[(name, rule(on, tier, nobody))]);
                    assert_eq!(r[name], rule(on, tier, None));
                }
            }
        }
        // Bound to a program: as it was.
        let node = Some("path:/opt/homebrew/bin/node");
        let kept = [
            ("Claude Code", rule(true, Tier::Full, node)),
            (
                "Claude Code (other program)",
                rule(true, Tier::Type, Some("team:X")),
            ),
            ("Cursor", rule(false, Tier::Full, Some("apple:com.apple.x"))),
        ];
        assert_eq!(
            migrated(7, &kept).into_iter().collect::<Vec<_>>(),
            kept.map(|(n, r)| (n.to_string(), r))
        );
        // The same program twice: one agent, off when either was, with the stricter tier.
        for (on, copy_on) in [(true, true), (true, false), (false, true)] {
            let r = migrated(
                7,
                &[
                    ("Claude Code", rule(on, Tier::Click, None)),
                    (
                        "Claude Code (other program 2)",
                        rule(copy_on, Tier::Full, Some(CLAUDE)),
                    ),
                    (
                        "Claude Code (other program 3)",
                        rule(true, Tier::See, Some(CLAUDE)),
                    ),
                ],
            );
            assert_eq!(r.len(), 1);
            assert_eq!(
                r["Claude Code"],
                rule(on && copy_on, Tier::See, Some(CLAUDE))
            );
        }
        // Once: a file from version 8 on is left alone.
        for version in [8, SETTINGS_VERSION] {
            let r = migrated(version, &[("Cursor", rule(true, Tier::Full, None))]);
            assert_eq!(r.len(), 1, "{version}");
        }
    }

    #[test]
    fn the_removed_window_switch_is_ignored() {
        for on in [true, false] {
            let old = format!(
                r#"{{"version": 6, "advanced": {{"browser_use_my_window": {on}, "browser_close_tabs_at_end": true}}}}"#
            );
            let s: Settings = Settings::read(old.as_bytes()).unwrap();
            let s = s.sanitized();
            assert_eq!(s.browsers.tabs_in, TabsIn::MyWindow);
            assert!(s.browsers.close_tabs_at_end, "the rest is kept");
            assert!(s.browsers.close_own_window_at_end, "new, on by default");
            assert!(!serde_json::to_string(&s).unwrap().contains("use_my_window"));
        }
        let own = r#"{"version": 6, "advanced": {"browser_tabs_in": "own_window"}}"#;
        let s: Settings = Settings::read(own.as_bytes()).unwrap();
        assert_eq!(s.sanitized().browsers.tabs_in, TabsIn::OwnWindow);
    }

    #[test]
    fn older_settings_show_in_dock() {
        let old = r#"{"general": {"launch_at_login": false, "show_menu_bar_icon": true}}"#;
        let s: Settings = Settings::read(old.as_bytes()).unwrap();
        assert!(s.general.show_in_dock);
        assert!(s.general.dock_cursor);
        assert!(s.preview.cursor_glow && s.preview.cursor_glow_breathes);
        assert!(s.preview.cursor_glow_color.is_empty());
        assert_eq!(s.preview.cursor_idle, CursorIdle::Float);
        assert!(!s.general.dock_cursor_keeps_color);
        assert!(!s.general.launch_at_login);
    }

    #[test]
    fn appshots_are_off_until_a_shortcut_is_set() {
        let read = |json: &str| {
            Settings::read(json.as_bytes())
                .unwrap()
                .general
                .appshot_shortcut
        };
        assert_eq!(read("{}"), "");
        let old = r#"{"version": 6, "general": {"appshot_shortcut": "ctrl+option+cmd+a"}}"#;
        assert_eq!(read(old), "");
        assert_eq!(read(&old.replace("cmd+a", "cmd+s")), "ctrl+option+cmd+s");
        assert_eq!(read(&old.replace('6', "7")), "ctrl+option+cmd+a");
    }

    #[test]
    fn update_checks_are_on_and_loosen_nothing() {
        let old: Settings =
            Settings::read(r#"{"general": {"show_in_dock": true}}"#.as_bytes()).unwrap();
        assert!(old.general.check_for_updates);
        let mut off = old.clone();
        off.general.check_for_updates = false;
        assert!(old.loosenings(&off).is_empty() && off.loosenings(&old).is_empty());
    }
}
