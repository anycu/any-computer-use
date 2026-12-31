//! AnyCU's safety policy: what an agent may do in each app, and when to
//! ask the user first. Pure logic (no OS calls), so it is fully unit-tested.

mod redact;
mod settings;
pub mod transfer;

pub use redact::{redact, secret_at};
pub use settings::*;

/// The private functions the targets in `fuzz/` call.
#[cfg(fuzzing)]
pub mod fuzzing {
    pub use crate::redact::sensitive_in;
}

use serde::{Deserialize, Serialize};

/// What an agent may do inside one app: the strictest first, as they are compared.
#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Agents never see or touch the app.
    Blocked,
    /// Ask on first use, then See + click + type.
    #[default]
    Ask,
    See,
    Click,
    Type,
    /// Everything, with no approvals for risky actions (paying still asks:
    /// `approvals.ask_for_payments`).
    Full,
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Tier::Blocked => "Blocked",
            Tier::Ask => "Ask first",
            Tier::See => "See only",
            Tier::Click => "See and click",
            Tier::Type => "See, click and type",
            Tier::Full => "Full access",
        }
    }
}

/// The kind of thing an action needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    See,
    Click,
    Type,
}

impl Need {
    fn tier(self) -> Tier {
        match self {
            Need::See => Tier::See,
            Need::Click => Tier::Click,
            Need::Type => Tier::Type,
        }
    }
}

/// Apps agents can never see, by kind (Settings → Apps names the kinds). Not editable.
pub const BUILT_IN_BLOCKED: &[(&str, &[&str])] = &[
    // Shells and automation: would let an agent get around these rules.
    (
        "terminals",
        &[
            "com.apple.Terminal",
            "com.googlecode.iterm2",
            "dev.warp.Warp-Stable",
            "com.mitchellh.ghostty",
            "net.kovidgoyal.kitty",
            "org.alacritty",
            "io.alacritty",
            "co.zeit.hyper",
            "com.github.wez.wezterm",
            "org.tabby",
        ],
    ),
    (
        "automation tools",
        &[
            "com.apple.ScriptEditor2",
            "com.apple.Automator",
            "com.apple.shortcuts",
            // Other computer-use engines.
            "com.trycua.driver",
            "com.openai.sky.CUAService",
        ],
    ),
    (
        "System Settings, Keychain and other system tools",
        &[
            "com.apple.systempreferences",
            "com.apple.Settings",
            "com.apple.keychainaccess",
            "com.apple.SecurityAgent",
            "com.apple.installer",
            "com.apple.ActivityMonitor",
            "com.apple.DiskUtility",
            "com.apple.loginwindow",
            "com.apple.coreservices.uiagent",
        ],
    ),
    (
        "password managers",
        &[
            "com.apple.Passwords",
            "com.1password.1password",
            "com.agilebits.onepassword7",
            "com.bitwarden.desktop",
            "com.lastpass.LastPass",
            "com.dashlane.dashlanephonefinal",
            "com.dashlane.Dashlane",
            "in.sinew.Enpass-Desktop",
            "com.keepassxc.keepassxc",
            "com.proton.pass",
        ],
    ),
    // An agent must not approve its own requests. (ChatGPT: `MAKER_ALLOWED`.)
    (
        "agents' own apps (ChatGPT: open to Anthropic's agents only)",
        &[
            "com.anthropic.claudefordesktop",
            "com.t3tools.t3code",
            "ai.opencode.desktop",
            "com.google.antigravity",
            "com.google.GeminiMacOS",
            "com.openai.atlas",
        ],
    ),
    (
        "AnyCU itself",
        &[
            "io.github.anycu.mac",
            "io.github.anycu.app",
            "io.github.anycu.dev",
            // Its ids before the rename (2026-12-21): old copies and backups stay blocked.
            "ai.understudy.mac",
            "ai.understudy.app",
            "ai.understudy.dev",
        ],
    ),
];

/// Whether `bundle_id` is on the fixed list.
pub fn is_built_in_blocked(bundle_id: &str) -> bool {
    BUILT_IN_BLOCKED
        .iter()
        .flat_map(|(_, apps)| *apps)
        .any(|b| b.eq_ignore_ascii_case(bundle_id))
}

/// Agent apps that agents of another maker may use (ChatGPT, driven from a Claude
/// session), with the signing teams that may see each. An agent must not approve its
/// own requests, so each stays hidden from every other program: its maker's own, ones
/// with no developer team, and teams not listed here (fail closed; an interpreter or
/// wrapper signed by someone else could be running the maker's agent).
pub const MAKER_ALLOWED: &[(&str, &[&str])] = &[
    // Anthropic (Claude Code).
    ("com.openai.chat", &["Q6L2SF6YDW"]),
    ("com.openai.codex", &["Q6L2SF6YDW"]),
];

/// The developer team in a connection's program text, as the socket writes it:
/// `<path> (signed: <identifier>, team <TEAM>)`. Only the signer part at the very end
/// is read, so nothing in the path can pass for a team.
fn program_team(program: &str) -> Option<&str> {
    Some(program.strip_suffix(')')?.rsplit_once(", team ")?.1)
}

/// What a risky action does, for the approval card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Send,
    Pay,
    Delete,
    Share,
    Other,
}

impl Risk {
    fn detail(self) -> &'static str {
        match self {
            Risk::Send => "This may send or post something for you, which can't be taken back.",
            Risk::Pay => "This may spend money or place an order.",
            Risk::Delete => "This may delete something for good.",
            Risk::Share => "This may share something with other people or apps.",
            Risk::Other => "This may do something that can't be undone.",
        }
    }
}

/// Words that make a click risky, by what they do. Whole words only. Only
/// irreversible actions are here: "Move to Trash" (it can be put back) and
/// "Sign in" are not.
pub const RISKY: &[(&str, Risk)] = &[
    ("send", Risk::Send),
    ("submit", Risk::Send),
    ("post", Risk::Send),
    ("publish", Risk::Send),
    ("tweet", Risk::Send),
    ("reply all", Risk::Send),
    ("forward", Risk::Send),
    ("schedule send", Risk::Send),
    ("invite", Risk::Send),
    ("pay", Risk::Pay),
    ("purchase", Risk::Pay),
    ("buy", Risk::Pay),
    ("order", Risk::Pay),
    ("place order", Risk::Pay),
    ("checkout", Risk::Pay),
    ("check out", Risk::Pay),
    ("donate", Risk::Pay),
    ("subscribe", Risk::Pay),
    ("upgrade", Risk::Pay),
    ("book", Risk::Pay),
    ("reserve", Risk::Pay),
    ("transfer", Risk::Pay),
    ("wire", Risk::Pay),
    ("delete", Risk::Delete),
    ("erase", Risk::Delete),
    ("remove", Risk::Delete),
    ("empty trash", Risk::Delete),
    ("delete immediately", Risk::Delete),
    ("uninstall", Risk::Delete),
    ("format", Risk::Delete),
    ("reset", Risk::Delete),
    ("revoke", Risk::Delete),
    ("unsubscribe", Risk::Delete),
    ("share", Risk::Share),
    ("airdrop", Risk::Share),
    ("confirm", Risk::Other),
    ("approve", Risk::Other),
    ("merge", Risk::Other),
    ("deploy", Risk::Other),
];

/// Phrases on a control that pays or orders, asked about in every mode
/// (`approvals.ask_for_payments`). Whole words only. Narrower than `RISKY`: lone words that
/// also name harmless links ("Order history", "Book a demo") are not here.
pub const PAYMENT: &[&str] = &[
    "pay",
    "buy",
    "purchase",
    "place order",
    "place your order",
    "complete order",
    "complete purchase",
    "submit order",
    "confirm order",
    "confirm purchase",
    "confirm payment",
    "order now",
    "book now",
    "donate",
    "subscribe",
    "send money",
    "make payment",
    "make a payment",
    "submit payment",
    "send payment",
    "complete payment",
    "authorize payment",
    "confirm booking",
    "complete booking",
    "confirm and book",
    "place bid",
];

/// Words on a control that takes a sign-in one step further, while the window shows a password
/// field (`may_submit_sign_in`). Whole words only.
// shortcut: English only; add other languages when a user needs them.
const SIGN_IN: &[&str] = &[
    "sign in", "log in", "login", "sign on", "continue", "next", "submit", "unlock", "verify",
];

/// A control that signs in with another account, wherever it is. Whole words only, English only.
const SIGN_IN_WITH: &[&str] = &[
    "sign in with",
    "log in with",
    "login with",
    "sign up with",
    "continue with google",
    "continue with apple",
    "continue with github",
    "continue with microsoft",
    "continue with facebook",
];

/// Whether a control's name says it signs in with another account (`SIGN_IN_WITH`).
pub fn signs_in_with(label: &str) -> bool {
    let label = plain(label);
    SIGN_IN_WITH.iter().any(|w| has_words(&label, w))
}

/// Whether a control's name holds a sign-in word (`SIGN_IN`).
pub fn is_sign_in_label(label: &str) -> bool {
    let l = plain(label);
    SIGN_IN.iter().any(|w| has_words(&l, w))
}

/// Whether an action could submit a sign-in form, by what it touches (for a window read through
/// Accessibility, which says nothing about forms): a click (`key` None), Return or Space on a
/// control with a sign-in word, or Return in a one-line text field. It is a sign-in step only
/// while the window shows a password field.
pub fn may_submit_sign_in(role: &str, label: &str, secure: bool, key: Option<&str>) -> bool {
    let ret = key.is_some_and(is_return_key);
    let field = secure || matches!(role, "AXTextField" | "AXSearchField" | "AXComboBox");
    (ret && field)
        || (key.is_none_or(presses) && is_control(role) && !secure && is_sign_in_label(label))
}

/// Whether a control called this pays or orders (`PAYMENT`).
pub fn is_payment(label: &str) -> bool {
    let label = plain(label);
    PAYMENT.iter().any(|w| has_words(&label, w))
}

/// Whether all that makes this name one that pays is a word that also names a newsletter's or an
/// appeal's button. Not one that names an amount.
pub fn is_sign_up(label: &str) -> bool {
    let label = plain(label);
    let mut pays = PAYMENT.iter().filter(|w| has_words(&label, w)).peekable();
    !label.contains(char::is_numeric)
        && pays.peek().is_some()
        && pays.all(|w| matches!(*w, "subscribe" | "donate"))
}

/// Whether Return in this field of a web page may submit a form: a text field of one line that is
/// no search field, by what it is or is called (`name`: its own name, never what it holds).
// shortcut: "search" in English only, as `PAYMENT`; add other languages with it.
pub fn may_submit_form(role: &str, subrole: Option<&str>, name: &str) -> bool {
    matches!(role, "AXTextField" | "AXSecureTextField" | "AXComboBox")
        && subrole != Some("AXSearchField")
        && !has_words(&plain(name), "search")
}

/// Return or Space, with any modifiers: they press the control that has the keyboard focus.
/// The one reading of such a key, for every route.
pub fn presses(k: &str) -> bool {
    is_return_key(k) || key_parts(k).1.iter().any(|p| p == "space")
}

/// Whether an element of this role does something when it is clicked (not data, not a switch).
/// The one definition of a control, for clicks and for drags that stay inside one element.
pub fn is_control(role: &str) -> bool {
    !DATA_ROLES.contains(&role)
        && !matches!(
            role,
            "AXCheckBox" | "AXRadioButton" | "AXSwitch" | "AXDisclosureTriangle"
        )
}

/// Roles that hold data rather than do something: a file row named
/// "Send invoice.pdf" or a text field whose text says "delete" is not a risky
/// click. Text and images are *not* here: on a web page a clickable "Send"
/// can be a plain text element, so those keep the label check (the engine
/// reports text inside a native list row as the row).
const DATA_ROLES: &[&str] = &[
    "AXRow",
    "AXCell",
    "AXColumn",
    "AXOutline",
    "AXTable",
    "AXList",
    "AXBrowser",
    "AXGrid",
    "AXTextField",
    "AXTextArea",
    "AXSearchField",
    "AXComboBox",
    "AXScrollArea",
    "AXWindow",
];

/// What a file operation does (described by the engine from Finder's state).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOp {
    Move,
    Copy,
    Trash,
    DeleteNow,
    EmptyTrash,
    Share,
}

/// A file operation an action would perform.
#[derive(Debug, Clone, Copy)]
pub struct FileEffect<'a> {
    pub op: FileOp,
    /// Full paths of the items.
    pub items: &'a [String],
    pub dest: Option<&'a str>,
    pub cross_volume: bool,
    pub src_volume: Option<&'a str>,
    pub dest_volume: Option<&'a str>,
    /// The items are whatever is on the clipboard.
    pub from_clipboard: bool,
}

/// A file that holds keys or settings rather than work: a hidden file or one in a hidden folder
/// (`.ssh`, `.aws`, `.env`), anything in a Library folder (keychains, app data, browser profiles), and key
/// and password stores by their name or ending. Such a file never goes to a website unasked. It goes
/// by the path alone, so a key under another name is not known as one.
fn private_file(path: &str) -> bool {
    const ENDINGS: [&str; 15] = [
        ".pem",
        ".key",
        ".p8",
        ".p12",
        ".pfx",
        ".pkcs12",
        ".ppk",
        ".jks",
        ".keystore",
        ".keychain",
        ".keychain-db",
        ".kdbx",
        ".ovpn",
        ".gpg",
        ".asc",
    ];
    const NAMES: [&str; 5] = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", "credentials"];
    let low = path.to_lowercase();
    let name = low.rsplit('/').next().unwrap_or(&low);
    path.split('/')
        .any(|part| part.starts_with('.') || part == "Library")
        || ENDINGS.iter().any(|e| low.ends_with(e))
        || NAMES.iter().any(|n| name.starts_with(n))
}

fn file_names(items: &[String], max: usize) -> String {
    let name = |p: &String| {
        p.rsplit('/')
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or(p)
            .to_string()
    };
    let shown: Vec<String> = items.iter().take(max).map(name).collect();
    if items.len() > max {
        format!("{} and {} more", shown.join(", "), items.len() - max)
    } else {
        shown.join(", ")
    }
}

/// Apps where Return (or a line break) usually sends a message.
pub const MESSAGING_APPS: &[&str] = &[
    "com.apple.MobileSMS",
    "com.apple.mail",
    "com.tinyspeck.slackmacgap",
    "net.whatsapp.WhatsApp",
    "com.hnc.Discord",
    "ru.keepcoder.Telegram",
    "org.telegram.desktop",
    "com.microsoft.teams2",
    "com.microsoft.Outlook",
    "com.facebook.archon",
    "org.whispersystems.signal-desktop",
    "com.readdle.smartemail-Mac",
    "com.superhuman.electron",
    "com.linear",
];

/// The mail apps among them (lower case). In the text of a message Return and a line break only
/// start a new line there: what sends is the Send button or the app's shortcut (`SEND_SHORTCUTS`).
/// Anywhere else in such an app Return is judged as in a messaging app: it can press "Send" in a
/// sheet or run a command typed into a search field.
const MAIL_APPS: &[&str] = &[
    "com.apple.mail",
    "com.microsoft.outlook",
    "com.readdle.smartemail-mac",
    "com.superhuman.electron",
];

/// Whether the action goes into the text of a message in a mail app: a text of several lines that
/// was found, and nothing else (no target, a pixel, a one-line field or a button isn't one).
fn in_mail_text(c: &Check) -> bool {
    MAIL_APPS.contains(&c.bundle_id.to_lowercase().as_str())
        && c.target
            .is_some_and(|t| t.identified && t.role == "AXTextArea")
}

/// Web browsers, by the start of their bundle id (lower case): where a warning page can be
/// clicked through and where typed text goes to a website. Prefixes, so beta, dev, nightly and
/// preview builds count too.
pub const BROWSERS: &[&str] = &[
    "com.google.chrome",
    "org.chromium.",
    "com.microsoft.edgemac",
    "com.brave.browser",
    "com.apple.safari",
    "org.mozilla.",
    "company.thebrowser.",
    "com.vivaldi.",
    "com.operasoftware.",
    "com.kagi.kagimacos",
    "com.duckduckgo.macos.browser",
    "app.zen-browser",
];

pub fn is_browser(bundle_id: &str) -> bool {
    let b = bundle_id.to_lowercase();
    BROWSERS.iter().any(|p| b.starts_with(p))
}

/// A browser's "go on to this unsafe site" control, by its name.
// shortcut: English names only (Chrome/Edge/Brave, Safari, Firefox); add other languages
// when a user needs them.
pub fn is_unsafe_bypass(role: &str, label: &str) -> bool {
    let l = plain(label);
    !DATA_ROLES.contains(&role)
        && ((l.starts_with("proceed to ") && l.ends_with("(unsafe)"))
            || l == "visit this website"
            || l == "accept the risk and continue")
}

const UNSAFE_SITE: &str = "This is the browser's warning that the site is unsafe. AnyCU doesn't click through it. Tell the user; they can decide to open the site themselves.";

/// The action being checked.
#[derive(Debug, Clone)]
pub struct Check<'a> {
    pub agent: &'a str,
    pub bundle_id: &'a str,
    pub app_name: &'a str,
    pub need: Need,
    /// Short verb phrase for prompts, e.g. "click", "type".
    pub verb: &'a str,
    /// What the action touches, if known.
    pub target: Option<TargetDesc<'a>>,
    /// Text that will be typed or pasted.
    pub text: Option<&'a str>,
    /// Key combination being pressed.
    pub key: Option<&'a str>,
    /// The agent already has one-time access to this app in this run.
    pub granted_this_run: bool,
    /// What the action would do to files, when the engine could tell.
    pub effect: Option<FileEffect<'a>>,
    /// The clipboard holds what this agent copied (the user's own clipboard
    /// was set aside and comes back after the paste), so pasting it exposes
    /// nothing of the user's.
    pub agent_clipboard: bool,
    /// Where typed text goes, for the card (a site, or the browser and its window).
    pub dest: Option<&'a str>,
    /// The website the action is on, when it is known by its address (never by a title): the card
    /// of an action that pays names it.
    pub site: Option<&'a str>,
    /// In a browser: what the agent recently sent to the same target, this call's text or key
    /// included, joined, when it came in more than one call (so a value split over calls is
    /// still seen whole). Only the sensitive-text and "thisisunsafe" rules read it.
    pub recent: Option<&'a str>,
    /// Whether this action submits a sign-in form the window or page shows (one with a visible
    /// password field). None: the action can't be handed to the user (a look, a scroll, a drag…).
    pub sign_in: Option<bool>,
    /// For Return in a field (or typed text with a line break): the control that pays which it
    /// presses, or may press.
    pub pays: Option<Pays<'a>>,
    /// Whether text, keys or a menu's Paste go into a terminal (`terminal`).
    pub terminal: Terminal,
}

/// Whether what an action types goes into a terminal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Terminal {
    #[default]
    No,
    Yes,
    /// It can't be told, in an app that has one.
    Maybe,
}

/// Judges what the engine could tell of the element text or keys go to: `known` it is in an
/// xterm.js terminal, and `name`, what a native text field or the nearest element around it is
/// called.
// shortcut: English names only; add other languages when a user needs them.
pub fn terminal(bundle_id: &str, known: Option<bool>, name: Option<&str>) -> Terminal {
    let named = || {
        let name = plain(name.unwrap_or_default());
        ["terminal", "console"].iter().any(|w| has_words(&name, w))
    };
    match known {
        Some(true) => Terminal::Yes,
        _ if !shell_capable(bundle_id) => Terminal::No,
        _ if named() => Terminal::Yes,
        Some(false) => Terminal::No,
        None => Terminal::Maybe,
    }
}

fn shell_capable(bundle_id: &str) -> bool {
    let b = bundle_id.to_lowercase();
    SHELL_CAPABLE.iter().any(|p| b.starts_with(p))
}

/// A control that pays (`is_payment`), reached by Return in a field and not by touching it.
#[derive(Debug, Clone, Copy)]
pub struct Pays<'a> {
    /// Empty: the page couldn't be read, so it can't be told.
    pub name: &'a str,
    /// It is the default button of the field's form; else it is only on the same page.
    pub presses: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct TargetDesc<'a> {
    pub role: &'a str,
    pub label: &'a str,
    pub secure: bool,
    /// The target was found (false = a pixel with no identifiable element).
    pub identified: bool,
    /// The target is web content (in a browser or Electron app).
    pub in_web: bool,
    /// A menu item that pastes the clipboard (by its key equivalent, ⌘V in
    /// any language, or its title).
    pub paste: bool,
}

/// Why a risky action is critical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Critical {
    /// It pays, or hands over a card number or an IBAN.
    Money,
    /// It deletes for good: past the Trash, or the Trash itself.
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum AskKind {
    /// First use of an app.
    AppAccess,
    /// A risky action (send, pay, delete…).
    Risky {
        /// Its card is red instead of orange. Only the look: what asks, and when, never depends on it.
        #[serde(skip_serializing_if = "Option::is_none")]
        critical: Option<Critical>,
    },
    /// Autonomy is "ask every step".
    Step,
    /// A website the agent wasn't allowed on yet.
    Site,
    /// A program AnyCU has not seen before: may it use AnyCU at all?
    NewAgent,
    /// A step the user does themselves in the agent's window, while its call waits.
    HandOff {
        /// The agent's own action can also simply go ahead.
        can_continue: bool,
        /// The agent asked for it (`wait_for(user=…)`), not AnyCU for a sign-in.
        asked: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "decision")]
pub enum Decision {
    Allow,
    Ask {
        kind: AskKind,
        title: String,
        detail: String,
    },
    /// `hidden` = refuse without revealing the app exists.
    Deny {
        reason: String,
        hidden: bool,
    },
}

/// The policy over a settings snapshot.
pub struct Policy<'a> {
    pub settings: &'a Settings,
    /// The program behind the agent's connection (`RunInfo.program`), found by the
    /// socket. Empty: not known, and every agent app stays hidden.
    pub program: &'a str,
}

impl<'a> Policy<'a> {
    pub fn new(settings: &'a Settings) -> Self {
        Self {
            settings,
            program: "",
        }
    }

    /// The policy for one agent's program (see `MAKER_ALLOWED`).
    pub fn for_program(settings: &'a Settings, program: &'a str) -> Self {
        Self { settings, program }
    }

    pub fn is_blocked(&self, bundle_id: &str) -> bool {
        let b = bundle_id.to_lowercase();
        let own_maker = MAKER_ALLOWED
            .iter()
            .find(|(x, _)| x.to_lowercase() == b)
            .is_some_and(|(_, teams)| {
                !program_team(self.program).is_some_and(|t| teams.contains(&t))
            });
        own_maker
            || is_built_in_blocked(bundle_id)
            || self
                .settings
                .apps
                .blocked
                .iter()
                .any(|x| x.to_lowercase() == b)
    }

    pub fn tier(&self, bundle_id: &str) -> Tier {
        if self.is_blocked(bundle_id) {
            return Tier::Blocked;
        }
        rule_for(&self.settings.apps.rules, bundle_id)
            .copied()
            .unwrap_or(self.settings.apps.default_tier)
    }

    pub fn agent_rule(&self, agent: &str) -> Option<AgentRule> {
        rule_for(&self.settings.agents.rules, agent).cloned()
    }

    pub fn is_messaging(&self, bundle_id: &str) -> bool {
        let b = bundle_id.to_lowercase();
        MESSAGING_APPS.iter().any(|x| x.to_lowercase() == b)
            || self
                .settings
                .approvals
                .extra_messaging_apps
                .iter()
                .any(|x| x.to_lowercase() == b)
    }

    /// The kind of risk a label names (whole words), if any.
    pub fn risk_of(&self, label: &str) -> Option<Risk> {
        let t = plain(label);
        let has = |w: &str| has_words(&t, w);
        RISKY
            .iter()
            .find(|(w, _)| has(w))
            .map(|(_, r)| *r)
            .or_else(|| {
                self.settings
                    .approvals
                    .extra_risky_words
                    .iter()
                    .map(|w| plain(w))
                    .filter(|w| !w.is_empty())
                    .any(|w| has(&w))
                    .then_some(Risk::Other)
            })
    }

    /// An approval for a file operation, or `None` when it needs none.
    fn file_decision(&self, c: &Check, e: &FileEffect) -> Option<Decision> {
        let a = &self.settings.approvals;
        let n = e.items.len();
        let items = if n == 0 {
            String::new()
        } else {
            format!(" Items: {}.", file_names(e.items, 12))
        };
        let dest_name = e
            .dest
            .map(|d| d.rsplit('/').next().unwrap_or(d).to_string())
            .unwrap_or_default();
        let critical = matches!(e.op, FileOp::DeleteNow | FileOp::EmptyTrash);
        let ask = |title: String, detail: String| {
            let critical = critical.then_some(Critical::Delete);
            Some(risky(critical, title, detail))
        };
        // An item operation whose items AnyCU couldn't identify: ask.
        if n == 0
            && matches!(
                e.op,
                FileOp::Move | FileOp::Copy | FileOp::Trash | FileOp::DeleteNow | FileOp::Share
            )
        {
            return ask(
                format!("{} wants to act on files in {}, but AnyCU can't tell which", c.agent, c.app_name),
                "Check the window before allowing it: AnyCU couldn't identify the items this affects.".into(),
            );
        }
        match e.op {
            FileOp::Move | FileOp::Copy => {
                let verb = if e.op == FileOp::Move { "move" } else { "copy" };
                // Where they would go is unknown (an empty folder, column view):
                // it may be another drive, so ask.
                if e.dest.is_none() && a.ask_for_file_transfers {
                    return ask(
                        format!(
                            "{} wants to {verb} {} to a folder AnyCU can't identify",
                            c.agent,
                            counted(n, "item")
                        ),
                        format!("It may be another drive.{items}"),
                    );
                }
                if e.cross_volume && a.ask_for_file_transfers {
                    return ask(
                        format!(
                            "{} wants to {verb} {} to {} (another drive)",
                            c.agent,
                            counted(n, "item"),
                            e.dest_volume.unwrap_or("another drive")
                        ),
                        format!(
                            "From {} to \"{dest_name}\" on {}.{items}{}",
                            e.src_volume.unwrap_or("this Mac"),
                            e.dest_volume.unwrap_or("another drive"),
                            if e.op == FileOp::Move {
                                " A move leaves no copy in the current folder."
                            } else {
                                ""
                            }
                        ),
                    );
                }
                if e.from_clipboard {
                    return ask(
                        format!(
                            "{} wants to {verb} {} from the clipboard into \"{dest_name}\"",
                            c.agent,
                            counted(n, "item")
                        ),
                        format!("Finder will {verb} what is on the clipboard.{items}"),
                    );
                }
                None
            }
            FileOp::Trash => None,
            FileOp::DeleteNow => ask(
                format!(
                    "{} wants to delete {} immediately (not to the Trash)",
                    c.agent,
                    counted(n, "item")
                ),
                format!("This can't be undone.{items}"),
            ),
            FileOp::EmptyTrash => ask(
                format!("{} wants to empty the Trash", c.agent),
                "Everything in the Trash will be deleted for good.".into(),
            ),
            FileOp::Share if e.dest.is_some() => ask(
                format!(
                    "{} wants to give {} to {}",
                    c.agent,
                    counted(n, "item"),
                    e.dest.unwrap_or_default()
                ),
                format!("The website would get a copy from your Mac.{items}"),
            ),
            FileOp::Share => ask(
                format!(
                    "{} wants to share {} from {}",
                    c.agent,
                    counted(n, "item"),
                    c.app_name
                ),
                format!("This would be sent to another app, person or device.{items}"),
            ),
        }
    }

    pub fn check(&self, c: &Check) -> Decision {
        let deny = |reason: String| Decision::Deny {
            reason,
            hidden: false,
        };

        if self.is_blocked(c.bundle_id) {
            return Decision::Deny {
                reason: not_found(c.app_name),
                hidden: true,
            };
        }
        let agent_rule = self.agent_rule(c.agent);
        if let Some(r) = &agent_rule
            && !r.enabled
        {
            return deny(format!(
                "{} is turned off in AnyCU → Settings → Agents.",
                c.agent
            ));
        }
        // (With `Ask`, the runtime has asked before any call gets here: `newcomers.rs`.)
        if agent_rule.is_none() && self.settings.agents.new_agents == NewAgents::Refuse {
            return deny(format!(
                "New agents are turned off in AnyCU settings, and {} is not on the list.",
                c.agent
            ));
        }

        let mut tier = self.tier(c.bundle_id);
        if tier == Tier::Ask {
            if !c.granted_this_run {
                let shell = shell_capable(c.bundle_id);
                return Decision::Ask {
                    kind: AskKind::AppAccess,
                    title: format!("Let {} use {}?", c.agent, c.app_name),
                    detail: format!(
                        "{} wants to {} in {}. It works in the background; you can pause or stop it at any time.{}",
                        c.agent,
                        if c.need == Need::See {
                            "look at what's"
                        } else {
                            c.verb
                        },
                        c.app_name,
                        if shell {
                            " Note: this app can run commands in its built-in terminal."
                        } else {
                            ""
                        }
                    ),
                };
            }
            tier = Tier::Type;
        }
        if let Some(r) = &agent_rule {
            tier = tier.min(r.max_tier);
        }
        if tier < c.need.tier() {
            return deny(format!(
                "AnyCU only allows \"{}\" in {}; this needs \"{}\". Ask the user to change it in AnyCU → Settings → Apps.",
                tier.label(),
                c.app_name,
                c.need.tier().label()
            ));
        }

        // A sign-in is the user's step, whatever the app's tier or the autonomy.
        let hand_off = |can_continue: bool| Decision::Ask {
            kind: AskKind::HandOff {
                can_continue,
                asked: false,
            },
            title: format!("{} needs you to sign in", c.agent),
            detail: if can_continue {
                format!(
                    "AnyCU never types passwords. \"Let it continue\" {}.",
                    goes_on(c)
                )
            } else {
                "AnyCU never types passwords.".into()
            },
        };
        let hands = self.settings.approvals.hands_off_sign_ins();
        if let Some(t) = c.target
            && t.secure
            && c.need == Need::Type
        {
            // Return with the focus in the field submits what the browser filled in: judged
            // below like any other way to submit the form.
            let submits = hands
                && c.sign_in == Some(true)
                && c.text.is_none()
                && c.key.is_some_and(is_return_key);
            if !submits {
                if hands && c.sign_in.is_some() && c.key.is_none_or(types_a_character) {
                    return hand_off(false);
                }
                return deny("That is a password field. AnyCU never types into or reads password fields; ask the user to enter it.".into());
            }
        }

        // A browser's warning that a site is unsafe is never clicked through (an outright
        // refusal, not an approval), nor is its "thisisunsafe" typed.
        if c.need != Need::See
            && is_browser(c.bundle_id)
            && (c.target.is_some_and(|t| is_unsafe_bypass(t.role, t.label))
                || c.text
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("thisisunsafe"))
                || c.recent.is_some_and(|r| {
                    r.chars()
                        .filter(char::is_ascii_alphabetic)
                        .collect::<String>()
                        .to_lowercase()
                        .ends_with("thisisunsafe")
                }))
        {
            return deny(UNSAFE_SITE.into());
        }
        // The user's clipboard is theirs, whatever the app's tier: agents insert
        // their own text with the paste tool instead.
        if let Some(k) = c.key
            && is_paste_key(k)
            && !c.agent_clipboard
        {
            return deny("press_key won't paste the user's clipboard. Use the paste tool with the text you want to insert.".into());
        }
        let a = &self.settings.approvals;
        // Autonomous and Unattended, and an app with Full access, don't ask about risky actions.
        let free = tier == Tier::Full || a.autonomy.on_its_own();
        // Unattended asks nothing: not about the user's clipboard or any file either.
        let unattended = a.autonomy == Autonomy::Unattended;
        // Finder's Paste Item / Move Item Here act on the files on the user's clipboard: always ask,
        // naming them, whatever the app's tier or the autonomy setting. Files handed to a website
        // leave the Mac: asked about too, except in Autonomous, the mode the user chose for that (an
        // app's Full access alone is no such choice). Even there files AnyCU can't name ask, and
        // private ones (`private_file`): those are what a page that misleads the agent is after.
        let unasked = |e: &FileEffect| {
            a.autonomy == Autonomy::Autonomous
                && !e.items.is_empty()
                && !e.items.iter().any(|p| private_file(p))
        };
        if c.need != Need::See
            && !unattended
            && let Some(e) = &c.effect
            && (e.from_clipboard || (e.op == FileOp::Share && e.dest.is_some() && !unasked(e)))
            && let Some(d) = self.file_decision(c, e)
        {
            return d;
        }
        if let Some(d) = self.sensitive_text(c) {
            return d;
        }
        if let Some(t) = c.target
            && c.need != Need::See
            && !unattended
            && !c.agent_clipboard
            && (t.paste || is_paste_menu_item(t.role, t.label))
        {
            return Decision::Ask {
                kind: AskKind::Risky { critical: None },
                title: format!(
                    "{} wants to paste your clipboard into {}",
                    c.agent, c.app_name
                ),
                detail:
                    "Whatever you last copied would go into the app, where the agent can read it."
                        .into(),
            };
        }

        if c.need == Need::See {
            return Decision::Allow;
        }
        if let Some(d) = self.payment(c) {
            return d;
        }
        let button = acted_on(c);
        // What asks as risky asks first: a hand-off stands only for an action that would go ahead.
        if !free && let Some(d) = self.risky_decision(c, button) {
            return d;
        }
        if hands && let Some(submits) = c.sign_in {
            let with_account = c.text.is_none()
                && c.key.is_none_or(presses)
                && button.is_some_and(|t| signs_in_with(t.label));
            if submits || with_account {
                return hand_off(true);
            }
        }
        if let Some(d) = self.terminal_decision(c) {
            return d;
        }
        if free {
            return Decision::Allow;
        }

        if a.autonomy == Autonomy::AskEveryStep {
            return ask_step(c);
        }
        Decision::Allow
    }

    /// The question before sensitive data is typed into a web page, which hands it to the site. It
    /// names what it is (masked) and where it goes, whatever the app's tier or the autonomy.
    pub fn sensitive_text(&self, c: &Check) -> Option<Decision> {
        if c.need != Need::Type
            || !self.settings.approvals.asks_before_sensitive_text()
            || !is_browser(c.bundle_id)
        {
            return None;
        }
        let (what, money) = c
            .text
            .and_then(redact::sensitive_in)
            .or_else(|| c.recent.and_then(redact::sensitive_in))?;
        Some(risky(
            money.then_some(Critical::Money),
            format!("{} wants to type {what} into {}", c.agent, c.app_name),
            format!(
                "It would go to {}. Typing it into a page counts as sending it to the site.",
                c.dest.unwrap_or("the page in the browser")
            ),
        ))
    }

    /// Whether the agent's chat may answer a question about this action (where
    /// `AgentRule.answers_in_chat` is on). The whole action is judged, not the one question,
    /// because a yes to one can stand for another (a risky button that also submits a sign-in).
    /// One that is or may be a sign-in: never. One that Autonomous would not ask about: yes. One
    /// that is asked about in every mode: only with `chat_answers_all`.
    pub fn chat_may_answer(&self, c: &Check) -> bool {
        // (`sign_in: None` is an action that can't submit a form, so only its label counts.)
        let signs_in =
            c.sign_in == Some(true) || c.target.is_some_and(|t| t.secure || signs_in_with(t.label));
        if signs_in || !self.tells_every_question() {
            return false;
        }
        // Files for a website: Autonomous lets most of them go, but the chat's yes to that question
        // is the agent's own word that a file may leave the Mac.
        if c.effect
            .as_ref()
            .is_some_and(|e| e.op == FileOp::Share && e.dest.is_some())
        {
            return self.chat_answers_all(c.agent);
        }
        let mut s = self.settings.clone();
        s.approvals.autonomy = Autonomy::Autonomous;
        s.approvals.ask_for_sensitive_text = true;
        match Policy::for_program(&s, self.program).check(c) {
            Decision::Allow => true,
            Decision::Ask {
                kind: AskKind::Risky { .. },
                ..
            } => self.chat_answers_all(c.agent),
            _ => false,
        }
    }

    /// Whether the agent's chat may also answer what is asked in every mode, sign-ins aside: in
    /// Autonomous, or where the user opted the agent in.
    pub fn chat_answers_all(&self, agent: &str) -> bool {
        self.tells_every_question()
            && (self.settings.approvals.autonomy.on_its_own()
                || self
                    .agent_rule(agent)
                    .is_some_and(|r| r.answers_all_in_chat))
    }

    /// With one of these off the caller doesn't find out whether an action pays, signs in or goes
    /// into a terminal: it can't be told, so every question stays on the Mac.
    fn tells_every_question(&self) -> bool {
        let a = &self.settings.approvals;
        a.asks_before_paying() && a.asks_before_terminals() && a.hands_off_sign_ins()
    }

    /// The question about paying, or `None` when the action pays nothing. It asks whatever the
    /// app's tier or the autonomy, and `check` may ask about something else first (sensitive text,
    /// files, the clipboard): a yes to that is none to this, so the caller asks this one too.
    pub fn payment(&self, c: &Check) -> Option<Decision> {
        if !self.settings.approvals.asks_before_paying() || c.need == Need::See {
            return None;
        }
        if let Some(t) = acted_on(c).filter(|t| is_payment(t.label)) {
            return Some(ask_button(c, t, Risk::Pay));
        }
        let p = c.pays?;
        // The website, when its address is known.
        let on = c.site.map(|s| format!(" on {s},")).unwrap_or_default();
        if p.name.is_empty() {
            return Some(risky(
                Some(Critical::Money),
                format!("Press Return{on} on a page that couldn't be read"),
                "AnyCU can't tell whether it pays or orders. Check the preview before allowing it."
                    .into(),
            ));
        }
        let name = quoted(p.name).unwrap_or_default();
        let name = name.trim_matches('"');
        Some(risky(
            Some(Critical::Money),
            match (p.presses, c.site) {
                (true, None) => format!("Press Return, which presses “{name}”"),
                (true, _) => format!("Press Return{on} which presses “{name}”"),
                (false, _) => format!("Press Return{on} on a page with “{name}”"),
            },
            Risk::Pay.detail().into(),
        ))
    }

    /// The approval text, a key or a menu's Paste needs to go into a terminal, whatever the app's
    /// tier or the autonomy. `check` asks it last; after an approval for something else about the
    /// same action the caller asks it on its own, because neither stands for the other.
    pub fn terminal_decision(&self, c: &Check) -> Option<Decision> {
        let pastes = c
            .target
            .is_some_and(|t| t.paste || is_paste_menu_item(t.role, t.label));
        if !self.settings.approvals.asks_before_terminals()
            || c.terminal == Terminal::No
            || (c.need != Need::Type && !pastes)
        {
            return None;
        }
        let what = match (c.text, c.key) {
            (Some(t), _) => {
                let (text, hidden) = as_typed(t);
                let hidden = hidden.map(|h| format!(" {h}")).unwrap_or_default();
                format!("It would type “{text}”.{hidden}")
            }
            (_, Some(k)) => format!("It would press {}.", short(&one_line(k))),
            _ => "It would paste what is on the clipboard.".into(),
        };
        let runs = "A terminal runs what is typed as a command.";
        Some(if c.terminal == Terminal::Yes {
            risky(
                None,
                format!("Let {} type into the terminal in {}?", c.agent, c.app_name),
                format!("{what} {runs}"),
            )
        } else {
            risky(
                None,
                format!("Let {} type into {}?", c.agent, c.app_name),
                format!(
                    "{what} AnyCU can't tell whether this goes into the app's terminal. {runs}"
                ),
            )
        })
    }

    /// The approval a risky action needs in a mode that asks for them, or `None` when it needs
    /// none. `button`: the control it acts on, when its label says what it does.
    fn risky_decision(&self, c: &Check, button: Option<TargetDesc>) -> Option<Decision> {
        let a = &self.settings.approvals;
        // Risky actions.
        // A file operation the engine identified (from Finder's selection,
        // menus and volumes) decides by what it does, not by its label:
        // moving to the Trash or within a drive needs no approval.
        let mut known_file_op = false;
        if let Some(e) = &c.effect {
            if let Some(d) = self.file_decision(c, e) {
                return Some(d);
            }
            known_file_op = true;
        }
        if a.ask_for_risky_buttons
            && let Some(t) = button
            && let Some(risk) = self.risk_of(t.label)
        {
            return Some(ask_button(c, t, risk));
        }
        if a.ask_for_unknown_targets
            && c.need == Need::Click
            && let Some(t) = c.target
            && !t.identified
        {
            return Some(risky(
                None,
                format!(
                    "{} wants to {} an unlabeled spot in {}",
                    c.agent, c.verb, c.app_name
                ),
                "AnyCU can't tell what this is. Check the preview before allowing it.".into(),
            ));
        }
        if a.ask_for_send_keys && self.is_messaging(c.bundle_id) {
            let body = in_mail_text(c);
            let text_breaks = !body
                && c.text.is_some_and(|t| {
                    t.chars()
                        .any(|ch| matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
                });
            // In a message's text only Return alone, or with Shift, is sure to be a new line.
            let key_sends = c.key.is_some_and(|k| match body {
                true => is_send_shortcut(c.bundle_id, k) || is_modified_return(k),
                false => is_send_key(c.bundle_id, k),
            });
            if text_breaks || key_sends {
                return Some(risky(
                    None,
                    format!("{} wants to send in {}", c.agent, c.app_name),
                    if body {
                        "In this app, this shortcut sends the message."
                    } else {
                        "In this app, Return (or this shortcut) usually sends the message."
                    }
                    .into(),
                ));
            }
        }
        // Web mail and chat (Gmail, Slack, WhatsApp in a browser): Return or
        // ⌘Return in a multi-line web text box usually sends.
        // (A terminal's hidden text area is one too, and has its own card.)
        if a.ask_for_send_keys
            && self.terminal_decision(c).is_none()
            && !in_mail_text(c)
            && let Some(t) = c.target
            && t.in_web
            && t.role == "AXTextArea"
        {
            let text_breaks = c.text.is_some_and(|t| {
                t.chars()
                    .any(|ch| matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
            });
            let key_sends = c.key.is_some_and(is_return_key);
            if text_breaks || key_sends {
                return Some(risky(
                    None,
                    format!(
                        "{} wants to press Return in a text box on a web page in {}",
                        c.agent, c.app_name
                    ),
                    "On web mail and chat pages, Return (or ⌘Return) usually sends the message."
                        .into(),
                ));
            }
        }
        if let Some(k) = c.key
            && !known_file_op
            && is_destructive_key(k)
        {
            return Some(risky(
                None,
                format!("{} wants to press {} in {}", c.agent, k, c.app_name),
                "This shortcut usually deletes something.".into(),
            ));
        }
        None
    }
}

/// The control this acts on, when its label says what it does (a file operation the engine
/// identified is judged by its effect instead).
fn acted_on<'a>(c: &Check<'a>) -> Option<TargetDesc<'a>> {
    c.target
        .filter(|t| t.identified && c.effect.is_none() && is_control(t.role))
}

fn risky(critical: Option<Critical>, title: String, detail: String) -> Decision {
    Decision::Ask {
        kind: AskKind::Risky { critical },
        title,
        detail,
    }
}

/// The card of a step in "Ask every step": the title says what is done to which control; a name too
/// long for it goes in the detail.
fn ask_step(c: &Check) -> Decision {
    const FITS: usize = 40;
    let name = c.target.and_then(|t| quoted(t.label));
    // (The quotation marks are two characters.)
    let (named, long) = match name {
        Some(n) if n.chars().count() <= FITS + 2 => (Some(n), None),
        n => (None, n),
    };
    let key = c.key.map(|k| format!("press {}", short(&one_line(k))));
    let verb = key.as_deref().unwrap_or(c.verb);
    let what = match (named, verb) {
        (None, v) => v.to_string(),
        (Some(n), "click" | "scroll" | "drag" | "confirm") => format!("{verb} {n}"),
        (Some(n), "type" | "paste") => format!("{verb} into {n}"),
        (Some(n), "change a value") => format!("change {n}"),
        (Some(n), "use a control") => format!("use {n}"),
        // select, select text, press …
        (Some(n), v) => format!("{v} in {n}"),
    };
    Decision::Ask {
        kind: AskKind::Step,
        title: format!("{} wants to {what} in {}", c.agent, c.app_name),
        detail: match (long, c.target) {
            (Some(n), _) => format!("The control is called {n}."),
            (None, Some(t)) if quoted(t.label).is_none() => {
                "AnyCU can't read a name on this control.".into()
            }
            _ => String::new(),
        },
    }
}

/// Whether a delete button says that it skips the Trash or empties it.
// shortcut: English only, as `RISKY`; add other languages with it.
fn says_for_good(label: &str) -> bool {
    let label = plain(label);
    [
        "empty trash",
        "delete immediately",
        "permanently",
        "forever",
    ]
    .iter()
    .any(|w| has_words(&label, w))
}

fn ask_button(c: &Check, t: TargetDesc, risk: Risk) -> Decision {
    let place = match c.site {
        Some(site) if risk == Risk::Pay => format!("on {site}"),
        _ => format!("in {}", c.app_name),
    };
    let critical = match risk {
        Risk::Pay => Some(Critical::Money),
        Risk::Delete if says_for_good(t.label) => Some(Critical::Delete),
        _ => None,
    };
    risky(
        critical,
        format!(
            "{} wants to {} {} {place}",
            c.agent,
            c.verb,
            // (In marks it can't close itself: a page's button must not name another site.)
            quoted(t.label).unwrap_or_else(|| "a control without a name".into()),
        ),
        risk.detail().into(),
    )
}

/// What an action does when the user lets it go ahead, for a hand-off card: `clicks "Sign in"`.
fn goes_on(c: &Check) -> String {
    let name = c.target.and_then(|t| quoted(t.label));
    let place = name
        .as_ref()
        .map(|n| format!(" in {n}"))
        .unwrap_or_default();
    match c.key {
        _ if c.text.is_some() => format!("types its text and presses Return{place}"),
        Some(k) => {
            let (mods, _) = key_parts(k);
            let key = if is_return_key(k) { "Return" } else { "Space" };
            format!(
                "presses {}{place}",
                [mods, vec![key.into()]].concat().join("+")
            )
        }
        None => format!(
            "clicks {}",
            name.unwrap_or_else(|| "a control without a name".into())
        ),
    }
}

/// Whether a reader can't see this character: format characters and the ones that show nothing.
pub fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}'
    )
}

/// Text on one line, without characters that hide or reorder others on a card.
pub fn one_line(t: &str) -> String {
    t.chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// An app's or a page's own words for a card: one line of at most 60 characters, in quotation
/// marks it can't close itself. `None` when nothing can be read in it.
pub fn quoted(t: &str) -> Option<String> {
    let t = one_line(t).replace(['"', '“', '”', '„', '‟', '«', '»', '＂'], "'");
    (!t.is_empty()).then(|| format!("\"{}\"", short(&t)))
}

/// A number with its noun, as `anycu_ax::counted` (this crate uses no other of ours).
fn counted(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// Text for a terminal as its card shows it: secrets hidden, each line break as ⏎ and each
/// character a reader can't see as �. Of a long one the start and the end, saying what is left out.
/// With it, what was hidden as a secret: it could be part of a command, so the card says how much.
fn as_typed(t: &str) -> (String, Option<String>) {
    let t = t.replace("\r\n", "\n");
    let shown = redact(&t);
    let breaks = |t: &str| t.chars().filter(|c| is_line_break(*c)).count();
    let hidden = (shown != t).then(|| {
        const MASK: &str = "[redacted]";
        let masks =
            shown.matches(MASK).count() - t.matches(MASK).count().min(shown.matches(MASK).count());
        let left = shown.chars().count().saturating_sub(masks * MASK.len());
        format!(
            "Hidden because it looks like a secret: {}, {}.",
            counted(t.chars().count().saturating_sub(left), "character"),
            counted(breaks(&t).saturating_sub(breaks(&shown)), "line break")
        )
    });
    let t: Vec<char> = shown
        .chars()
        .map(|c| match c {
            c if is_line_break(c) => '⏎',
            '\t' => ' ',
            // The card's own quotation marks: text can't close them.
            '“' | '”' | '„' | '‟' => '"',
            c if c.is_control() || is_invisible(c) => '�',
            c => c,
        })
        .collect();
    let text = |c: &[char]| c.iter().collect::<String>();
    if t.len() <= 600 {
        return (text(&t), hidden);
    }
    let cut = format!(
        "{} … ({} not shown) … {}",
        text(&t[..400]),
        counted(t.len() - 600, "character"),
        text(&t[t.len() - 200..])
    );
    (cut, hidden)
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// A label as the word lists are matched against it: lower case, one plain space between words,
/// without the characters a reader can't see, every quote and apostrophe the straight one.
fn plain(label: &str) -> String {
    label
        .to_lowercase()
        .replace(['’', '‘', '“', '”', '"'], "'")
        .replace(is_invisible, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `t` (see `plain`) holds `w` as whole words (not as part of a longer word).
fn has_words(t: &str, w: &str) -> bool {
    t.match_indices(w).any(|(start, w)| {
        let (before, after) = (&t[..start], &t[start + w.len()..]);
        !before.ends_with(char::is_alphanumeric) && !after.starts_with(char::is_alphanumeric)
    })
}

/// The same text as a genuine "app not found", so blocked apps can't be probed.
pub fn not_found(query: &str) -> String {
    format!("No app called \"{query}\". Use list_apps to see what's available.")
}

fn short(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 60 {
        return s.to_string();
    }
    let at = s.char_indices().nth(59).map_or(s.len(), |(i, _)| i);
    // Half a secret wouldn't be known as one.
    match secret_at(s, at) {
        Some(r) => format!("{}[redacted]…", &s[..r.start]),
        None => format!("{}…", &s[..at]),
    }
}

const MODIFIERS: &[&str] = &[
    "cmd", "command", "super", "meta", "shift", "alt", "option", "opt", "ctrl", "control",
];

/// A key combination split into (modifiers, keys), in any order: the input
/// parser accepts "return+cmd" as well as "cmd+return", so checks must too.
fn key_parts(k: &str) -> (Vec<String>, Vec<String>) {
    let parts: Vec<String> = k
        .split('+')
        .filter(|p| !p.is_empty())
        .map(|p| match p.trim() {
            // The space bar written as the character itself.
            "" => "space".to_string(),
            p => p.to_lowercase(),
        })
        .collect();
    let (mods, keys): (Vec<String>, Vec<String>) = parts
        .into_iter()
        .partition(|p| MODIFIERS.contains(&p.as_str()));
    let mods = mods
        .into_iter()
        .map(|m| match m.as_str() {
            "command" | "super" | "meta" => "cmd".to_string(),
            "option" | "opt" => "alt".to_string(),
            "control" => "ctrl".to_string(),
            _ => m,
        })
        .collect();
    (mods, keys)
}

/// Return/Enter with any modifiers, in any order (cmd+Return sends mail in many apps).
pub fn is_return_key(k: &str) -> bool {
    key_parts(k).1.iter().any(|p| p == "return" || p == "enter")
}

/// A key that puts a character into a field (no cmd or ctrl held).
fn types_a_character(k: &str) -> bool {
    let (mods, keys) = key_parts(k);
    !mods.iter().any(|m| m == "cmd" || m == "ctrl")
        && keys.iter().any(|x| x.chars().count() == 1 || x == "space")
}

/// cmd+V and its variants (paste and match style, …): they would put the
/// user's own clipboard into the app, where the agent could read it.
pub fn is_paste_key(k: &str) -> bool {
    let (mods, keys) = key_parts(k);
    mods.iter().any(|m| m == "cmd") && keys.iter().any(|x| x == "v")
}

/// A menu item that pastes the clipboard ("Paste", "Paste and Match Style"…).
pub fn is_paste_menu_item(role: &str, label: &str) -> bool {
    role == "AXMenuItem" && label.trim_start().to_lowercase().starts_with("paste")
}

/// cmd+Delete style shortcuts that move to trash or delete.
pub fn is_destructive_key(k: &str) -> bool {
    let (mods, keys) = key_parts(k);
    mods.iter().any(|m| m == "cmd")
        && keys
            .iter()
            .any(|x| matches!(x.as_str(), "delete" | "backspace" | "forwarddelete" | "del"))
}

/// App-specific shortcuts that send a message (beyond Return).
const SEND_SHORTCUTS: &[(&str, &[&str], &str)] = &[
    ("com.apple.mail", &["cmd", "shift"], "d"),
    ("com.microsoft.outlook", &["cmd"], "return"),
    ("com.readdle.smartemail-mac", &["cmd"], "return"),
    ("com.superhuman.electron", &["cmd"], "return"),
];

/// True if `k` sends a message in this app (Return, or an app's send shortcut).
pub fn is_send_key(bundle_id: &str, k: &str) -> bool {
    is_return_key(k) || is_send_shortcut(bundle_id, k)
}

/// Return or Enter with anything but Shift (a modifier, or a word this doesn't know as one): what
/// sends in most apps that write mail.
fn is_modified_return(k: &str) -> bool {
    let (mods, keys) = key_parts(k);
    is_return_key(k) && (keys.len() != 1 || mods.iter().any(|m| m != "shift"))
}

/// True if `k` is this app's own shortcut for sending.
fn is_send_shortcut(bundle_id: &str, k: &str) -> bool {
    let (mut mods, keys) = key_parts(k);
    mods.sort();
    // (A modifier named twice is held once.)
    mods.dedup();
    let b = bundle_id.to_lowercase();
    SEND_SHORTCUTS.iter().any(|(app, m, key)| {
        let mut want: Vec<String> = m.iter().map(|x| x.to_string()).collect();
        want.sort();
        // (Enter is Return here, as in `is_return_key`.)
        *app == b
            && want == mods
            && keys
                .iter()
                .any(|x| x == key || (*key == "return" && x == "enter"))
    })
}

/// Roles that only contain other elements; a click that resolves to one of
/// these has not identified what it will hit.
const CONTAINER_ROLES: &[&str] = &[
    "AXApplication",
    "AXWindow",
    "AXGroup",
    "AXWebArea",
    "AXScrollArea",
    "AXSplitGroup",
    "AXLayoutArea",
    "AXLayoutItem",
    "AXUnknown",
    "AXList",
    "AXOutline",
    "AXTable",
    "AXBrowser",
    "AXSheet",
    "AXDrawer",
    "unknown",
    "",
];

/// Whether a click target is identified well enough to judge (has a name and
/// is not just a container).
pub fn is_identified(role: &str, label: &str) -> bool {
    !label.trim().is_empty() && !CONTAINER_ROLES.contains(&role)
}

/// Whether an unlabeled spot is the document itself (a sheet's cells, a slide) in an app that
/// draws its documents as one layout area: a click there selects, and what it changes can be undone.
/// Only apps this was tried in, and only documents that can't hold macros (a button that runs one looks
/// like any cell): `document` is the file's address, empty for one never saved, None when not known.
pub fn is_document_page(bundle_id: &str, role: &str, document: Option<&str>) -> bool {
    let plain = |d: &str| {
        let d = d.to_lowercase();
        d.is_empty() || [".xlsx", ".csv", ".pptx"].iter().any(|e| d.ends_with(e))
    };
    role == "AXLayoutArea"
        && ["com.microsoft.excel", "com.microsoft.powerpoint"]
            .iter()
            .any(|b| b.eq_ignore_ascii_case(bundle_id))
        && document.is_some_and(plain)
}

/// Apps whose UI can run shell commands (built-in terminals, script runners): the start of the
/// bundle id in lower case, so that preview, beta and nightly builds count.
pub const SHELL_CAPABLE: &[&str] = &[
    "com.microsoft.vscode", // Insiders and Exploration too
    "com.vscodium",
    "com.visualstudio.code.oss",
    "com.todesktop.230313mzl4w4u92", // Cursor
    "com.exafunction.windsurf",
    "dev.zed.",
    "com.apple.dt.xcode",
    "com.jetbrains.",
    "com.google.android.studio",
    "com.sublimetext.",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn check<'a>(
        s: &'a Settings,
        bundle: &'a str,
        need: Need,
        target: Option<TargetDesc<'a>>,
    ) -> Decision {
        Policy::new(s).check(&Check {
            agent: "Claude Code",
            bundle_id: bundle,
            app_name: "App",
            need,
            verb: "click",
            target,
            text: None,
            key: None,
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: Terminal::No,
        })
    }

    fn typed(s: &Settings, bundle: &str, text: &str) -> Decision {
        typed_after(s, bundle, text, None)
    }

    fn typed_after(s: &Settings, bundle: &str, text: &str, recent: Option<&str>) -> Decision {
        Policy::new(s).check(&Check {
            agent: "Claude Code",
            bundle_id: bundle,
            app_name: "Chrome",
            need: Need::Type,
            verb: "type",
            target: None,
            text: Some(text),
            key: None,
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: Some("example.com"),
            site: None,
            recent,
            sign_in: None,
            pays: None,
            terminal: Terminal::No,
        })
    }

    #[test]
    fn a_browser_warning_is_never_clicked_through() {
        let s = Settings::default();
        let chrome = "com.google.Chrome";
        for label in [
            "Proceed to bad.example (unsafe)",
            "visit this website",
            "Accept the Risk and Continue",
        ] {
            let d = check(&s, chrome, Need::Click, Some(t(label)));
            assert!(
                matches!(d, Decision::Deny { hidden: false, .. }),
                "{label}: {d:?}"
            );
        }
        // A normal link, or the same words in another kind of app, are fine.
        // ("Proceed to checkout" may still ask, as a purchase; it is not refused.)
        assert!(!matches!(
            check(&s, chrome, Need::Click, Some(t("Proceed to checkout"))),
            Decision::Deny { .. }
        ));
        assert_eq!(
            check(
                &s,
                "com.apple.TextEdit",
                Need::Click,
                Some(t("visit this website"))
            ),
            Decision::Allow
        );
        assert!(matches!(
            typed(&s, chrome, "thisisunsafe"),
            Decision::Deny { .. }
        ));
        // The words in an ordinary sentence, or on an ordinary link, are not the bypass.
        assert_eq!(typed(&s, chrome, "I think this is unsafe"), Decision::Allow);
        assert_eq!(
            check(
                &s,
                chrome,
                Need::Click,
                Some(t("Visit this website for more"))
            ),
            Decision::Allow
        );
    }

    #[test]
    fn sensitive_text_in_a_browser_asks() {
        let mut s = Settings::default();
        let chrome = "com.google.Chrome";
        s.apps.rules.insert(chrome.into(), Tier::Full);
        s.approvals.autonomy = Autonomy::Autonomous;
        for text in [
            "4242 4242 4242 4242",
            "DE89 3704 0044 0532 0130 00",
            "123-45-6789",
            "sk-ant-api03-abcdefghijklmnopqrstuv",
        ] {
            match typed(&s, chrome, text) {
                Decision::Ask { title, detail, .. } => {
                    assert!(
                        detail.contains("example.com") && !title.contains(text),
                        "{title}"
                    );
                }
                d => panic!("{text}: {d:?}"),
            }
        }
        for text in [
            "1234 5678 9012 3456",
            "order 20261220",
            "+1 415 555 0132",
            "hello",
        ] {
            assert_eq!(typed(&s, chrome, text), Decision::Allow, "{text}");
        }
        // Not in a browser; and off.
        assert_eq!(
            typed(&s, "com.apple.TextEdit", "4242 4242 4242 4242"),
            Decision::Allow
        );
        s.approvals.ask_for_sensitive_text = false;
        assert_eq!(typed(&s, chrome, "4242 4242 4242 4242"), Decision::Allow);
    }

    #[test]
    fn a_value_split_over_calls_is_seen_whole() {
        let mut s = Settings::default();
        s.apps.rules.insert("com.google.Chrome".into(), Tier::Full);
        s.approvals.autonomy = Autonomy::Autonomous;
        let chrome = "com.google.Chrome";
        // A card typed in four chunks: the last chunk alone is nothing, the record is a card.
        assert_eq!(typed(&s, chrome, "4242"), Decision::Allow);
        assert!(matches!(
            typed_after(&s, chrome, "4242", Some("4242424242424242")),
            Decision::Ask { .. }
        ));
        // "thisis" then "unsafe", or key by key.
        assert!(matches!(
            typed_after(&s, chrome, "unsafe", Some("thisisunsafe")),
            Decision::Deny { .. }
        ));
        assert!(matches!(
            typed_after(&s, chrome, "e", Some("t h i s i s u n s a f e")),
            Decision::Deny { .. }
        ));
        // The sentence in one call has no record (one call): still allowed.
        assert_eq!(
            typed_after(&s, chrome, "I think this is unsafe", None),
            Decision::Allow
        );
        assert_eq!(
            typed_after(&s, chrome, "unsafe", Some("this is safe, not unsafe")),
            Decision::Allow
        );
    }

    #[test]
    fn browsers_are_known_by_bundle_id_prefix() {
        for b in [
            "com.google.Chrome.beta",
            "org.mozilla.firefoxdeveloperedition",
            "com.apple.SafariTechnologyPreview",
            "com.microsoft.edgemac.Beta",
            "com.operasoftware.OperaGX",
            "app.zen-browser.zen",
        ] {
            assert!(is_browser(b), "{b}");
        }
        assert!(!is_browser("com.apple.TextEdit"));
    }

    fn t(label: &str) -> TargetDesc<'_> {
        TargetDesc {
            role: "AXButton",
            label,
            secure: false,
            identified: true,
            in_web: false,
            paste: false,
        }
    }

    #[test]
    fn agent_apps_are_hidden_from_their_own_maker() {
        let s = Settings::default();
        let claude = "~/.local/bin/claude (signed: com.anthropic.claude-code, team Q6L2SF6YDW)";
        let codex =
            "/Applications/ChatGPT.app/Contents/Resources/codex (signed: codex, team 2DC432GLL2)";
        for app in ["com.openai.codex", "com.openai.chat", "COM.OPENAI.CHAT"] {
            assert!(!Policy::for_program(&s, claude).is_blocked(app));
            assert!(Policy::for_program(&s, codex).is_blocked(app));
            // Unknown, unsigned, or a path that only looks signed: hidden.
            assert!(Policy::new(&s).is_blocked(app));
            assert!(Policy::for_program(&s, "/tmp/x (not signed by a developer)").is_blocked(app));
            assert!(
                Policy::for_program(&s, "/tmp/a, team Q6L2SF6YDW)/x (signature not valid)")
                    .is_blocked(app)
            );
        }
        // A team that isn't listed (a wrapper or interpreter): hidden.
        let other = "/opt/x/node (signed: node, team HX7739G8FX)";
        assert!(Policy::for_program(&s, other).is_blocked("com.openai.codex"));
        // The other agent apps stay hidden from everyone.
        assert!(Policy::for_program(&s, claude).is_blocked("com.t3tools.t3code"));
        assert!(Policy::for_program(&s, claude).is_blocked("com.openai.atlas"));
    }

    #[test]
    fn blocked_apps_are_hidden() {
        let s = Settings::default();
        match check(&s, "com.apple.Terminal", Need::See, None) {
            Decision::Deny { hidden, .. } => assert!(hidden),
            d => panic!("{d:?}"),
        }
        // The user's own list too, whatever the case, and nothing beside it.
        let mut own = Settings::default();
        own.apps.blocked = vec!["com.example.Diary".into()];
        assert!(Policy::new(&own).is_blocked("com.example.diary"));
        assert!(!Policy::new(&own).is_blocked("com.example.Notes"));
        for agent_app in [
            "com.t3tools.t3code",
            "ai.opencode.desktop",
            "com.google.antigravity",
            "com.openai.atlas",
        ] {
            match check(&s, agent_app, Need::See, None) {
                Decision::Deny { hidden, .. } => assert!(hidden),
                d => panic!("{agent_app}: {d:?}"),
            }
        }
    }

    #[test]
    fn new_app_needs_no_prompt_unless_ask_first() {
        // Defaults: normal apps work without a first-use prompt.
        let mut s = Settings::default();
        assert_eq!(
            check(&s, "com.apple.TextEdit", Need::Click, Some(t("Bold"))),
            Decision::Allow
        );
        // "Ask first" stays available.
        s.apps.default_tier = Tier::Ask;
        assert!(matches!(
            check(&s, "com.apple.TextEdit", Need::See, None),
            Decision::Ask {
                kind: AskKind::AppAccess,
                ..
            }
        ));
    }

    #[test]
    fn v1_settings_migrate_unless_strict() {
        let v1: Settings =
            Settings::read(r#"{"version":1,"apps":{"default_tier":"ask"}}"#.as_bytes()).unwrap();
        assert_eq!(v1.apps.default_tier, Tier::Type);
        let strict: Settings = Settings::read(
            r#"{"version":1,"apps":{"default_tier":"ask","require_auth_to_loosen":true}}"#
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(strict.apps.default_tier, Tier::Ask);
        // A v2 file keeps an explicit "ask".
        let v2: Settings =
            Settings::read(r#"{"version":2,"apps":{"default_tier":"ask"}}"#.as_bytes()).unwrap();
        assert_eq!(v2.apps.default_tier, Tier::Ask);
        // The agent cursor: on once for a file from before v3, then the user's choice holds.
        let off = r#""preview":{"cursor_on_windows":false}"#;
        let old: Settings = Settings::read(format!(r#"{{"version":2,{off}}}"#).as_bytes()).unwrap();
        assert!(old.preview.cursor_on_windows);
        let new: Settings = Settings::read(format!(r#"{{"version":3,{off}}}"#).as_bytes()).unwrap();
        assert!(!new.preview.cursor_on_windows);
        // Hiding the preview while the user watches the agent's window: on for files without it.
        let none: Settings =
            Settings::read(r#"{"version":4,"preview":{"fps":30}}"#.as_bytes()).unwrap();
        assert!(none.preview.hide_when_watching);
        let off: Settings =
            Settings::read(r#"{"version":4,"preview":{"hide_when_watching":false}}"#.as_bytes())
                .unwrap();
        assert!(!off.preview.hide_when_watching);
        assert!(none.preview.hide_in_full_screen);
        let off: Settings =
            Settings::read(r#"{"version":4,"preview":{"hide_in_full_screen":false}}"#.as_bytes())
                .unwrap();
        assert!(!off.preview.hide_in_full_screen);
        // Keeping the Mac awake while an agent works: on for files without it.
        let none: Settings = Settings::read(r#"{"version":4,"advanced":{}}"#.as_bytes()).unwrap();
        assert!(none.general.keep_awake_while_working);
        let off: Settings = Settings::read(
            r#"{"version":4,"advanced":{"keep_awake_while_working":false}}"#.as_bytes(),
        )
        .unwrap();
        assert!(!off.general.keep_awake_while_working);
        // Closing an agent's tabs at the end of its task: off unless chosen.
        let none: Settings = Settings::read(r#"{"version":4,"advanced":{}}"#.as_bytes()).unwrap();
        assert!(!none.browsers.close_tabs_at_end);
        let on: Settings = Settings::read(
            r#"{"version":4,"advanced":{"browser_close_tabs_at_end":true}}"#.as_bytes(),
        )
        .unwrap();
        assert!(on.browsers.close_tabs_at_end);
        // The new-website question: off once for a file from before v5, unless loosening
        // needs confirming there; then the user's choice holds.
        let ask = r#""advanced":{"browser_ask_new_sites":true}"#;
        for (head, on) in [
            (r#""version":4"#, false),
            (
                r#""version":4,"apps":{"require_auth_to_loosen":true}"#,
                true,
            ),
            (r#""version":5"#, true),
        ] {
            let s: Settings = Settings::read(format!("{{{head},{ask}}}").as_bytes()).unwrap();
            assert_eq!(s.browsers.ask_new_sites, on, "{head}");
        }
        assert!(!Settings::default().browsers.ask_new_sites);
        // A file that still has settings since removed must load, not fall back to defaults.
        let gone = r#"{"version":4,"general":{"accent":"blue"},"preview":{"minimized_fps":2,"cursor_on_windows":false}}"#;
        let kept: Settings = Settings::read(gone.as_bytes()).unwrap();
        assert!(!kept.preview.cursor_on_windows);
    }

    fn file_check<'a>(
        s: &'a Settings,
        e: FileEffect<'a>,
        target: Option<TargetDesc<'a>>,
    ) -> Decision {
        Policy::new(s).check(&Check {
            agent: "Claude Code",
            bundle_id: "com.apple.finder",
            app_name: "Finder",
            need: Need::Click,
            verb: "click",
            target,
            text: None,
            key: None,
            granted_this_run: false,
            effect: Some(e),
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: Terminal::No,
        })
    }

    #[test]
    fn file_operations_ask_by_what_they_do() {
        let s = Settings::default();
        let items = vec![
            "/Volumes/X/Downloads/Zara Sa.flac".to_string(),
            "/Volumes/X/Downloads/Blue Hour.flac".to_string(),
        ];
        let base = FileEffect {
            op: FileOp::Move,
            items: &items,
            dest: Some("/Volumes/USB"),
            cross_volume: true,
            src_volume: Some("X"),
            dest_volume: Some("USB"),
            from_clipboard: false,
        };
        let item = TargetDesc {
            role: "AXMenuItem",
            label: "Move Item Here",
            secure: false,
            identified: true,
            in_web: false,
            paste: false,
        };
        // Another drive: ask, naming the files.
        match file_check(&s, base, Some(item)) {
            Decision::Ask { title, detail, .. } => {
                assert!(title.contains("move 2 items to USB"), "{title}");
                assert!(
                    detail.contains("Zara Sa.flac") && detail.contains("Blue Hour.flac"),
                    "{detail}"
                );
            }
            d => panic!("{d:?}"),
        }
        // Same drive: no approval.
        let same = FileEffect {
            cross_volume: false,
            ..base
        };
        assert_eq!(file_check(&s, same, Some(item)), Decision::Allow);
        // From the clipboard: always ask (the clipboard is the user's).
        let clip = FileEffect {
            cross_volume: false,
            from_clipboard: true,
            ..base
        };
        assert!(matches!(
            file_check(&s, clip, Some(item)),
            Decision::Ask { .. }
        ));
        // Move to Trash can be undone: no approval even though "delete"-like.
        let trash = FileEffect {
            op: FileOp::Trash,
            dest: None,
            cross_volume: false,
            ..base
        };
        let trash_item = TargetDesc {
            role: "AXMenuItem",
            label: "Move to Trash",
            secure: false,
            identified: true,
            in_web: false,
            paste: false,
        };
        assert_eq!(file_check(&s, trash, Some(trash_item)), Decision::Allow);
        // Delete Immediately: ask, naming them.
        let now = FileEffect {
            op: FileOp::DeleteNow,
            ..trash
        };
        match file_check(&s, now, Some(trash_item)) {
            Decision::Ask { title, detail, .. } => {
                assert!(title.contains("immediately") && detail.contains("Zara Sa.flac"));
            }
            d => panic!("{d:?}"),
        }
        // Turning transfers off is honoured.
        let mut loose = Settings::default();
        loose.approvals.ask_for_file_transfers = false;
        assert_eq!(file_check(&loose, base, Some(item)), Decision::Allow);
        // Another drive is asked about in Balanced only; the user's clipboard in every mode.
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        assert_eq!(file_check(&auto, base, Some(item)), Decision::Allow);
        assert!(matches!(
            file_check(&auto, clip, Some(item)),
            Decision::Ask { .. }
        ));
        // Shared from the Mac, not given to a website.
        let share = FileEffect {
            op: FileOp::Share,
            dest: None,
            ..base
        };
        assert!(matches!(
            file_check(&s, share, Some(item)),
            Decision::Ask { title, .. } if title == "Claude Code wants to share 2 items from Finder"
        ));
    }

    /// A card never leaves an item out without saying so.
    #[test]
    fn a_card_counts_the_files_it_does_not_name() {
        let files = |n| (0..n).map(|i| format!("/x/{i}.txt")).collect::<Vec<_>>();
        assert_eq!(file_names(&files(2), 2), "0.txt, 1.txt");
        assert_eq!(file_names(&files(3), 2), "0.txt, 1.txt and 1 more");
        assert_eq!(file_names(&files(5), 2), "0.txt, 1.txt and 3 more");
        // A folder's path may end with a slash: it still has a name.
        assert_eq!(file_names(&["/x/Music/".into()], 2), "/x/Music/");
    }

    /// The cards' red: money, and what is gone for good. Everything else risky stays orange.
    #[test]
    fn only_money_and_deletes_for_good_are_critical() {
        fn critical(d: Decision) -> Option<Critical> {
            match d {
                Decision::Ask {
                    kind: AskKind::Risky { critical },
                    ..
                } => critical,
                d => panic!("{d:?}"),
            }
        }
        let s = Settings::default();
        for (label, want) in [
            ("Place order", Some(Critical::Money)),
            ("Buy now", Some(Critical::Money)),
            ("Empty Trash", Some(Critical::Delete)),
            ("Delete Immediately…", Some(Critical::Delete)),
            ("Delete forever", Some(Critical::Delete)),
            ("Delete", None),
            ("Send", None),
            ("Share", None),
        ] {
            let d = check(&s, "x.app", Need::Click, Some(t(label)));
            assert_eq!(critical(d), want, "{label}");
        }
        let items = ["/Users/x/a.txt".to_string()];
        let file = |op, items| FileEffect {
            op,
            items,
            dest: None,
            cross_volume: false,
            src_volume: None,
            dest_volume: None,
            from_clipboard: false,
        };
        for (op, items, want) in [
            (FileOp::DeleteNow, &items[..], Some(Critical::Delete)),
            (FileOp::DeleteNow, &[], Some(Critical::Delete)),
            (FileOp::EmptyTrash, &[], Some(Critical::Delete)),
            (FileOp::Trash, &[], None),
            (FileOp::Move, &items[..], None),
            (FileOp::Share, &items[..], None),
        ] {
            assert_eq!(
                critical(file_check(&s, file(op, items), None)),
                want,
                "{op:?}"
            );
        }
        for (text, want) in [
            ("4242 4242 4242 4242", Some(Critical::Money)),
            ("DE89 3704 0044 0532 0130 00", Some(Critical::Money)),
            (
                "123-45-6789 DE89 3704 0044 0532 0130 00",
                Some(Critical::Money),
            ),
            ("123-45-6789", None),
            ("sk-ant-api03-abcdefghijklmnopqrstuv", None),
        ] {
            assert_eq!(
                critical(typed(&s, "com.google.Chrome", text)),
                want,
                "{text}"
            );
        }
        // As the app reads it: a field of its own, there only on a critical card.
        let json = |critical| serde_json::to_value(AskKind::Risky { critical }).unwrap();
        assert_eq!(json(None), serde_json::json!({"kind": "risky"}));
        assert_eq!(
            json(Some(Critical::Money)),
            serde_json::json!({"kind": "risky", "critical": "money"})
        );
    }

    #[test]
    fn files_given_to_a_web_page_ask() {
        let s = Settings::default();
        let items = vec!["/Users/x/Pictures/a.jpg".to_string()];
        let share = FileEffect {
            op: FileOp::Share,
            items: &items,
            dest: Some("example.com"),
            cross_volume: false,
            src_volume: None,
            dest_volume: None,
            from_clipboard: false,
        };
        let mut c = Check {
            agent: "Claude Code",
            bundle_id: "com.google.Chrome",
            app_name: "Google Chrome",
            need: Need::Click,
            verb: "click",
            target: None,
            text: None,
            key: None,
            granted_this_run: false,
            effect: Some(share),
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: Terminal::No,
        };
        match Policy::new(&s).check(&c) {
            Decision::Ask { title, detail, .. } => {
                assert!(title.contains("give 1 item to example.com"), "{title}");
                assert!(detail.contains("a.jpg"), "{detail}");
            }
            d => panic!("{d:?}"),
        }
        // Autonomous doesn't ask: the agent works on its own there. A browser's Full access alone is
        // no such choice.
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        assert_eq!(Policy::new(&auto).check(&c), Decision::Allow);
        let mut full = Settings::default();
        let chrome = "com.google.Chrome".to_string();
        full.apps.rules.insert(chrome, Tier::Full);
        assert!(matches!(Policy::new(&full).check(&c), Decision::Ask { .. }));
        // Every step asks, as Balanced does.
        let mut step = Settings::default();
        step.approvals.autonomy = Autonomy::AskEveryStep;
        assert!(matches!(Policy::new(&step).check(&c), Decision::Ask { .. }));
        // No files named: AnyCU can't tell what goes out, so it asks as well, in Autonomous too.
        c.effect = Some(FileEffect {
            items: &[],
            ..share
        });
        for s in [&s, &auto] {
            assert!(matches!(Policy::new(s).check(&c), Decision::Ask { .. }));
        }
        // Keys and settings ask in Autonomous too, alone or among other files.
        for private in [
            "/Users/x/.ssh/id_ed25519",
            "/Users/x/.aws/credentials",
            "/Users/x/project/.env",
            "/Users/x/Library/Keychains/login.keychain-db",
            "/Users/x/Documents/server.PEM",
            "/Users/x/Desktop/backup/id_rsa",
            "/Users/x/Desktop/id_ed25519.pub",
            "/Users/x/Downloads/Credentials.csv",
            "/Users/x/Downloads/AuthKey_ABC.p8",
            "/Users/x/Documents/release.keystore",
        ] {
            let items = vec!["/Users/x/Pictures/a.jpg".to_string(), private.to_string()];
            let with = Check {
                effect: Some(FileEffect {
                    items: &items,
                    ..share
                }),
                ..c
            };
            let d = Policy::new(&auto).check(&with);
            assert!(matches!(d, Decision::Ask { .. }), "{private}");
        }
        assert!(!private_file("/Users/x/Documents/Library card.pdf"));
    }

    #[test]
    fn data_rows_and_checkboxes_are_not_risky_buttons() {
        let s = Settings::default();
        let row = TargetDesc {
            role: "AXRow",
            label: "Send invoice.pdf",
            secure: false,
            identified: true,
            in_web: false,
            paste: false,
        };
        assert_eq!(
            check(&s, "com.apple.finder", Need::Click, Some(row)),
            Decision::Allow
        );
        let cb = TargetDesc {
            role: "AXCheckBox",
            label: "Subscribe to updates",
            secure: false,
            identified: true,
            in_web: false,
            paste: false,
        };
        assert_eq!(check(&s, "x.app", Need::Click, Some(cb)), Decision::Allow);
        // A plain text (a web page's clickable "Send" div) keeps the check.
        let text = TargetDesc {
            role: "AXStaticText",
            label: "Send",
            secure: false,
            identified: true,
            in_web: false,
            paste: false,
        };
        assert!(matches!(
            check(&s, "x.app", Need::Click, Some(text)),
            Decision::Ask { .. }
        ));
        // Sign in and Move to Trash are not irreversible.
        assert_eq!(
            check(&s, "x.app", Need::Click, Some(t("Sign in"))),
            Decision::Allow
        );
        assert_eq!(
            check(&s, "x.app", Need::Click, Some(t("Move to Trash"))),
            Decision::Allow
        );
        assert!(matches!(
            check(&s, "x.app", Need::Click, Some(t("Place order"))),
            Decision::Ask { .. }
        ));
    }

    #[test]
    fn granted_app_allows_and_risky_asks() {
        let mut s = Settings::default();
        s.apps.rules.insert("com.apple.TextEdit".into(), Tier::Type);
        assert_eq!(
            check(&s, "com.apple.TextEdit", Need::Click, Some(t("Bold"))),
            Decision::Allow
        );
        assert!(matches!(
            check(&s, "com.apple.TextEdit", Need::Click, Some(t("Send now"))),
            Decision::Ask {
                kind: AskKind::Risky { .. },
                ..
            }
        ));
        // Whole words only: "Sender" and "Signature" are not risky.
        assert_eq!(
            check(&s, "com.apple.TextEdit", Need::Click, Some(t("Sender"))),
            Decision::Allow
        );
        assert_eq!(
            check(&s, "com.apple.TextEdit", Need::Click, Some(t("Signature"))),
            Decision::Allow
        );
    }

    #[test]
    fn unknown_pixel_asks() {
        let mut s = Settings::default();
        s.apps.rules.insert("x.app".into(), Tier::Type);
        let unknown = TargetDesc {
            role: "unknown",
            label: "",
            secure: false,
            identified: false,
            in_web: false,
            paste: false,
        };
        assert!(matches!(
            check(&s, "x.app", Need::Click, Some(unknown)),
            Decision::Ask {
                kind: AskKind::Risky { .. },
                ..
            }
        ));
    }

    #[test]
    fn an_office_page_is_known_unless_it_may_hold_macros() {
        let page = |app, role, doc| is_document_page(app, role, doc);
        let area = "AXLayoutArea";
        assert!(page("com.microsoft.Excel", area, Some("file:///a/Q1.xlsx")));
        assert!(page(
            "com.microsoft.Powerpoint",
            area,
            Some("https://x.example/Deck.PPTX")
        ));
        assert!(page("com.microsoft.Excel", area, Some("")));
        for doc in [
            None,
            Some("file:///a/Q1.xlsm"),
            Some("file:///a/Q1.xls"),
            Some("file:///a/Q1"),
        ] {
            assert!(!page("com.microsoft.Excel", area, doc), "{doc:?}");
        }
        assert!(!page("com.microsoft.Excel", "AXGroup", Some("")));
        assert!(!page("com.example.Shop", area, Some("")));
    }

    #[test]
    fn tier_limits() {
        let mut s = Settings::default();
        s.apps.rules.insert("x.app".into(), Tier::See);
        assert_eq!(check(&s, "x.app", Need::See, None), Decision::Allow);
        // The refusal says what is allowed and what it would take.
        match check(&s, "x.app", Need::Click, None) {
            Decision::Deny {
                reason,
                hidden: false,
            } => assert!(
                reason.starts_with(
                    "AnyCU only allows \"See only\" in App; this needs \"See and click\"."
                ),
                "{reason}"
            ),
            d => panic!("{d:?}"),
        }
    }

    #[test]
    fn secure_fields_never_typed() {
        let mut s = Settings::default();
        s.apps.rules.insert("x.app".into(), Tier::Full);
        let pw = TargetDesc {
            role: "AXSecureTextField",
            label: "Password",
            secure: true,
            identified: true,
            in_web: false,
            paste: false,
        };
        assert!(matches!(
            check(&s, "x.app", Need::Type, Some(pw)),
            Decision::Deny { .. }
        ));
        // Return there is handed over only when it submits the sign-in; a key that types is
        // always the user's step, a shortcut never is.
        let key = |k, submits| sign_in(&s, Some(pw), None, Some(k), submits);
        for (k, submits) in [
            ("Return", Some(false)),
            ("Return", None),
            ("ctrl+a", Some(false)),
            ("control+a", Some(false)),
        ] {
            assert!(matches!(key(k, submits), Decision::Deny { .. }), "{k}");
        }
        for k in ["shift+a", "space"] {
            assert!(
                matches!(
                    key(k, Some(false)),
                    Decision::Ask {
                        kind: AskKind::HandOff {
                            can_continue: false,
                            ..
                        },
                        ..
                    }
                ),
                "{k}"
            );
        }
    }

    #[test]
    fn a_web_text_box_asks_before_return_and_line_breaks() {
        let s = Settings::default();
        let area = |in_web| TargetDesc {
            role: "AXTextArea",
            in_web,
            ..t("Message")
        };
        let ask = |target, text, key| {
            let mut c = base_check();
            (c.need, c.target, c.text, c.key) = (Need::Type, Some(target), text, key);
            match Policy::new(&s).check(&c) {
                Decision::Allow => false,
                Decision::Ask { title, .. } => {
                    assert_eq!(
                        title,
                        "Codex wants to press Return in a text box on a web page in Notes"
                    );
                    true
                }
                d => panic!("{d:?}"),
            }
        };
        for text in ["a\nb", "a\rb", "a\u{2028}b", "a\u{2029}b"] {
            assert!(ask(area(true), Some(text), None), "{text:?}");
        }
        for key in ["Return", "cmd+enter"] {
            assert!(ask(area(true), None, Some(key)), "{key}");
        }
        assert!(!ask(area(true), Some("one line"), None));
        assert!(!ask(area(true), None, Some("a")));
        // Not in an app's own text box, nor in a field of one line.
        assert!(!ask(area(false), Some("a\nb"), None));
        let field = TargetDesc {
            role: "AXTextField",
            ..area(true)
        };
        assert!(!ask(field, None, Some("Return")));
    }

    #[test]
    fn a_risky_card_says_what_may_happen_and_names_no_website() {
        let s = Settings::default();
        for (label, says) in [
            ("Send", "may send or post"),
            ("Order", "may spend money"),
            ("Delete", "may delete"),
            ("Share", "may share"),
            ("Approve", "can't be undone"),
        ] {
            let mut c = base_check();
            (c.target, c.site) = (Some(t(label)), Some("example.com"));
            match Policy::new(&s).check(&c) {
                Decision::Ask { title, detail, .. } => {
                    assert!(detail.contains(says), "{label}: {detail}");
                    // Only one that pays names it.
                    let place = if label == "Order" {
                        "on example.com"
                    } else {
                        "in Notes"
                    };
                    assert_eq!(title, format!("Codex wants to click \"{label}\" {place}"));
                }
                d => panic!("{d:?}"),
            }
        }
    }

    #[test]
    fn messaging_line_breaks_ask() {
        let mut s = Settings::default();
        s.apps
            .rules
            .insert("com.apple.MobileSMS".into(), Tier::Type);
        let p = Policy::new(&s);
        let base = Check {
            agent: "Codex",
            bundle_id: "com.apple.MobileSMS",
            app_name: "Messages",
            need: Need::Type,
            verb: "type",
            target: None,
            text: Some("hi\u{2028}there"),
            key: None,
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: Terminal::No,
        };
        assert!(matches!(p.check(&base), Decision::Ask { .. }));
        assert!(matches!(
            p.check(&Check {
                text: Some("hi\rthere"),
                ..base.clone()
            }),
            Decision::Ask { .. }
        ));
        assert_eq!(
            p.check(&Check {
                text: Some("hi there"),
                ..base.clone()
            }),
            Decision::Allow
        );
        assert!(matches!(
            p.check(&Check {
                text: None,
                key: Some("cmd+Return"),
                ..base.clone()
            }),
            Decision::Ask { .. }
        ));
        assert!(matches!(
            p.check(&Check {
                text: None,
                key: Some("return+cmd"),
                ..base.clone()
            }),
            Decision::Ask { .. }
        ));
        // A mail app: in the text of a message several lines and Return ask nothing, the send
        // shortcut does. Anywhere else in it they ask as before.
        s.apps
            .rules
            .insert("com.microsoft.Outlook".into(), Tier::Type);
        let p = Policy::new(&s);
        let at = |role: &'static str, identified, in_web| {
            Some(TargetDesc {
                role,
                label: "",
                secure: false,
                identified,
                in_web,
                paste: false,
            })
        };
        let mail = Check {
            bundle_id: "com.microsoft.Outlook",
            app_name: "Microsoft Outlook",
            ..base.clone()
        };
        let lines = (Some("Hi,\n\nThanks.\r\n"), None);
        let ret = (None, Some("Return"));
        for in_web in [false, true] {
            let target = at("AXTextArea", true, in_web);
            for (text, key) in [lines, ret, (None, Some("shift+enter"))] {
                assert_eq!(
                    p.check(&Check {
                        text,
                        key,
                        target,
                        ..mail.clone()
                    }),
                    Decision::Allow,
                    "{text:?} {key:?} {in_web}"
                );
            }
            for key in [
                "cmd+Return",
                "enter+command",
                "cmd+cmd+return",
                "cmd+shift+return",
                "ctrl+enter",
            ] {
                match p.check(&Check {
                    text: None,
                    key: Some(key),
                    target,
                    ..mail.clone()
                }) {
                    Decision::Ask { detail, .. } => {
                        assert_eq!(detail, "In this app, this shortcut sends the message.")
                    }
                    d => panic!("{key}: {d:?}"),
                }
            }
        }
        // No target, a spot that wasn't identified, a one-line field (a command typed there),
        // a button (Return presses "Send" in a sheet).
        for target in [
            None,
            at("AXTextArea", false, false),
            at("AXTextField", true, false),
            at("AXButton", true, false),
        ] {
            for (text, key) in [lines, ret] {
                assert!(
                    matches!(
                        p.check(&Check {
                            text,
                            key,
                            target,
                            ..mail.clone()
                        }),
                        Decision::Ask { .. }
                    ),
                    "{target:?} {text:?} {key:?}"
                );
            }
        }
        // And a chat app asks in its text box as ever.
        assert!(matches!(
            p.check(&Check {
                text: None,
                key: Some("Return"),
                target: at("AXTextArea", true, false),
                ..base.clone()
            }),
            Decision::Ask { .. }
        ));
    }

    #[test]
    fn a_step_card_says_what_is_done_to_what() {
        let mut s = Settings::default();
        s.approvals.autonomy = Autonomy::AskEveryStep;
        let long = "A name that goes on for longer than a title has room";
        // (40 characters fit, 41 don't.)
        let (fits, over) = ("x".repeat(40), "x".repeat(41));
        let card = |verb, need, label: Option<&str>, key| {
            let mut c = base_check();
            (c.verb, c.need, c.key) = (verb, need, key);
            c.target = label.map(t);
            match Policy::new(&s).check(&c) {
                Decision::Ask {
                    kind: AskKind::Step,
                    title,
                    detail,
                } => (title, detail),
                d => panic!("{d:?}"),
            }
        };
        for (verb, need, label, key, title, detail) in [
            (
                "click",
                Need::Click,
                Some("New Note"),
                None,
                "click \"New Note\"",
                "",
            ),
            (
                "type",
                Need::Type,
                Some("Title"),
                None,
                "type into \"Title\"",
                "",
            ),
            (
                "change a value",
                Need::Type,
                Some("Size"),
                None,
                "change \"Size\"",
                "",
            ),
            (
                "press a key",
                Need::Type,
                Some("Title"),
                Some("tab"),
                "press tab in \"Title\"",
                "",
            ),
            (
                "press a key",
                Need::Type,
                None,
                Some("cmd+n"),
                "press cmd+n",
                "",
            ),
            (
                "select text",
                Need::Click,
                Some("Body"),
                None,
                "select text in \"Body\"",
                "",
            ),
            (
                "open a window",
                Need::Click,
                None,
                None,
                "open a window",
                "",
            ),
            (
                "click",
                Need::Click,
                Some(long),
                None,
                "click",
                "The control is called \"A name that goes on for longer than a title has room\".",
            ),
            (
                "scroll",
                Need::Click,
                Some(" "),
                None,
                "scroll",
                "AnyCU can't read a name on this control.",
            ),
        ] {
            let (t, d) = card(verb, need, label, key);
            assert_eq!(t, format!("Codex wants to {title} in Notes"));
            assert_eq!(d, detail);
        }
        assert!(
            card("click", Need::Click, Some(&fits), None)
                .0
                .contains(&fits)
        );
        assert!(
            card("click", Need::Click, Some(&over), None)
                .1
                .contains(&over)
        );
    }

    #[test]
    fn a_card_that_pays_names_the_website() {
        let s = Settings::default();
        let title = |site, pays, target| {
            let mut c = base_check();
            (c.site, c.pays, c.target) = (site, pays, target);
            match Policy::new(&s).check(&c) {
                Decision::Ask { title, detail, .. } => {
                    assert_eq!(detail, Risk::Pay.detail());
                    title
                }
                d => panic!("{d:?}"),
            }
        };
        let site = Some("example.com");
        let button = t("Place order");
        assert_eq!(
            title(site, None, Some(button)),
            "Codex wants to click \"Place order\" on example.com"
        );
        assert_eq!(
            title(None, None, Some(button)),
            "Codex wants to click \"Place order\" in Notes"
        );
        assert_eq!(
            title(site, None, Some(t("Pay now\" on bank.com\n\u{202e}"))),
            "Codex wants to click \"Pay now' on bank.com\" on example.com"
        );
        let pays = |presses| {
            Some(Pays {
                name: "Place order",
                presses,
            })
        };
        assert_eq!(
            title(site, pays(true), None),
            "Press Return on example.com, which presses “Place order”"
        );
        assert_eq!(
            title(site, pays(false), None),
            "Press Return on example.com, on a page with “Place order”"
        );
    }

    fn base_check() -> Check<'static> {
        Check {
            agent: "Codex",
            bundle_id: "com.apple.Notes",
            app_name: "Notes",
            need: Need::Click,
            verb: "click",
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
            terminal: Terminal::No,
        }
    }

    #[test]
    fn autonomy_modes() {
        let mut s = Settings::default();
        s.apps.rules.insert("x.app".into(), Tier::Type);
        s.approvals.autonomy = Autonomy::Autonomous;
        assert_eq!(
            check(&s, "x.app", Need::Click, Some(t("Delete"))),
            Decision::Allow
        );
        s.approvals.autonomy = Autonomy::AskEveryStep;
        assert!(matches!(
            check(&s, "x.app", Need::Click, Some(t("Bold"))),
            Decision::Ask {
                kind: AskKind::Step,
                ..
            }
        ));
        assert_eq!(check(&s, "x.app", Need::See, None), Decision::Allow);
    }

    #[test]
    fn odd_spaces_and_hidden_characters_dont_hide_a_label() {
        let s = Settings::default();
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let chrome = "com.google.Chrome";
        let asks_to_pay = |l: &str| {
            matches!(
                check(&auto, chrome, Need::Click, Some(t(l))),
                Decision::Ask {
                    kind: AskKind::Risky { .. },
                    ..
                }
            )
        };
        // Each phrase with a no-break space, a line break, a run of spaces, and a zero-width
        // space or soft hyphen next to the space and inside a word.
        let odd = |phrase: &str| {
            let (a, b) = phrase.split_once(' ').unwrap();
            let (b1, b2) = b.split_at(1);
            [
                format!("{a}\u{a0}{b}"),
                format!("{a}\n{b}"),
                format!("{a} \t\u{2009} {b}"),
                format!("{a} \u{200b}{b}"),
                format!("{a} {b1}\u{200b}{b2}"),
                format!("{a} {b1}\u{ad}{b2}\u{feff}"),
            ]
        };
        for l in odd("Place order").iter().chain(&odd("Pay now")) {
            assert!(asks_to_pay(l), "{l:?}");
            assert_eq!(Policy::new(&s).risk_of(l), Some(Risk::Pay), "{l:?}");
        }
        assert!(asks_to_pay("P\u{200b}ay"));
        for l in odd("Reply all") {
            assert_eq!(Policy::new(&s).risk_of(&l), Some(Risk::Send), "{l:?}");
        }
        for l in odd("Sign in with Google") {
            assert!(is_sign_in_label(&l), "{l:?}");
            let d = Policy::new(&auto).check(&Check {
                agent: "Claude Code",
                bundle_id: chrome,
                app_name: "Chrome",
                need: Need::Click,
                verb: "click",
                target: Some(t(&l)),
                text: None,
                key: None,
                granted_this_run: false,
                effect: None,
                agent_clipboard: false,
                dest: None,
                site: None,
                recent: None,
                sign_in: Some(false),
                pays: None,
                terminal: Terminal::No,
            });
            assert!(
                matches!(
                    d,
                    Decision::Ask {
                        kind: AskKind::HandOff { .. },
                        ..
                    }
                ),
                "{l:?}: {d:?}"
            );
        }
        for l in odd("visit this website")
            .iter()
            .chain(&odd("Proceed to bad.example (unsafe)"))
        {
            assert!(is_unsafe_bypass("AXLink", l), "{l:?}");
        }
        // The user's own words too.
        let mut own = Settings::default();
        own.approvals.extra_risky_words = vec!["launch\u{a0} it".into()];
        assert_eq!(Policy::new(&own).risk_of("Launch it"), Some(Risk::Other));
        // …with whichever apostrophe they or the app write.
        for (word, label) in [
            ("don't keep", "Don’t keep it"),
            ("don’t keep", "Don't keep"),
        ] {
            own.approvals.extra_risky_words = vec![word.into()];
            assert_eq!(
                Policy::new(&own).risk_of(label),
                Some(Risk::Other),
                "{word} / {label}"
            );
        }
        // Every phrase of the lists is written as `plain` writes a label, so it can match.
        for w in RISKY
            .iter()
            .map(|(w, _)| w)
            .chain(PAYMENT.iter().chain(SIGN_IN).chain(SIGN_IN_WITH))
        {
            assert_eq!(plain(w), *w);
        }
        assert!(asks_to_pay("“Pay” now"));
        // Still whole words only.
        assert!(!asks_to_pay("Pay\u{200b}load"));
        assert!(!asks_to_pay("Order\u{a0}history"));
    }

    #[test]
    fn unattended_asks_nothing_and_still_never_does_what_is_refused() {
        let chrome = "com.google.Chrome";
        let base = Check {
            agent: "Codex",
            bundle_id: chrome,
            app_name: "Google Chrome",
            need: Need::Click,
            verb: "click",
            target: None,
            text: None,
            key: None,
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: Terminal::No,
        };
        let on = |role, label| TargetDesc {
            role,
            label,
            secure: false,
            identified: true,
            in_web: true,
            paste: false,
        };
        let typing = |text| Check {
            need: Need::Type,
            verb: "type",
            text: Some(text),
            ..base
        };
        let key = vec!["/Users/x/.ssh/id_ed25519".to_string()];
        let files = |from_clipboard, dest| FileEffect {
            op: if from_clipboard {
                FileOp::Copy
            } else {
                FileOp::Share
            },
            items: &key,
            dest: Some(dest),
            cross_volume: false,
            src_volume: None,
            dest_volume: None,
            from_clipboard,
        };
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let mut unattended = Settings::default();
        unattended.approvals.autonomy = Autonomy::Unattended;
        // Everything Autonomous still asks about, and a sign-in it hands over.
        for (what, c) in [
            (
                "paying",
                Check {
                    target: Some(on("AXButton", "Pay now")),
                    ..base
                },
            ),
            ("a card number", typing("4242 4242 4242 4242")),
            (
                "a terminal",
                Check {
                    terminal: Terminal::Yes,
                    ..typing("ls")
                },
            ),
            (
                "the clipboard",
                Check {
                    target: Some(TargetDesc {
                        paste: true,
                        ..on("AXMenuItem", "Paste")
                    }),
                    ..base
                },
            ),
            (
                "files on the clipboard",
                Check {
                    effect: Some(files(true, "/tmp")),
                    ..base
                },
            ),
            (
                "a key for a website",
                Check {
                    effect: Some(files(false, "example.com")),
                    ..base
                },
            ),
            (
                "a sign-in",
                Check {
                    sign_in: Some(true),
                    target: Some(on("AXButton", "Sign in")),
                    ..base
                },
            ),
        ] {
            let asked = Policy::new(&auto).check(&c);
            assert!(matches!(asked, Decision::Ask { .. }), "{what}: {asked:?}");
            assert_eq!(
                Policy::new(&unattended).check(&c),
                Decision::Allow,
                "{what}"
            );
        }
        // Its switches stay as they are for the other modes.
        let a = &unattended.approvals;
        assert!(a.ask_for_payments && a.ask_for_terminals && a.hand_off_sign_ins);
        assert!(!a.asks_before_paying() && !a.asks_before_terminals());
        assert!(!a.asks_before_sensitive_text() && !a.hands_off_sign_ins());
        assert!(auto.approvals.asks_before_paying() && auto.approvals.hands_off_sign_ins());
        // What AnyCU never does, it doesn't do there either.
        for (what, c) in [
            (
                "a password field",
                Check {
                    target: Some(TargetDesc {
                        secure: true,
                        ..on("AXTextField", "Password")
                    }),
                    ..typing("hunter2")
                },
            ),
            (
                "the user's clipboard by its key",
                Check {
                    need: Need::Type,
                    key: Some("cmd+v"),
                    ..base
                },
            ),
            (
                "a browser's warning",
                Check {
                    target: Some(on("AXLink", "Proceed to example.com (unsafe)")),
                    ..base
                },
            ),
            (
                "a blocked app",
                Check {
                    bundle_id: "com.apple.Terminal",
                    ..base
                },
            ),
        ] {
            let d = Policy::new(&unattended).check(&c);
            assert!(matches!(d, Decision::Deny { .. }), "{what}: {d:?}");
        }
        // An app the user set to "Ask first" still asks before its first use.
        let mut ask_first = unattended.clone();
        ask_first.apps.rules.insert(chrome.into(), Tier::Ask);
        let d = Policy::new(&ask_first).check(&base);
        assert!(
            matches!(&d, Decision::Ask { kind, .. } if *kind == AskKind::AppAccess),
            "{d:?}"
        );
    }

    #[test]
    fn paying_asks_in_every_mode() {
        let as_role = |role, label| Some(TargetDesc { role, ..t(label) });
        let pays = |s: &Settings, need, target| match check(s, "x.app", need, target) {
            Decision::Ask {
                kind: AskKind::Risky { .. },
                detail,
                ..
            } => detail == Risk::Pay.detail(),
            _ => false,
        };
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let mut full = Settings::default();
        full.apps.rules.insert("x.app".into(), Tier::Full);
        for label in [
            "Place order",
            "Pay now",
            "Pay $12.00",
            "BUY",
            "Place your order",
        ] {
            assert!(pays(&auto, Need::Click, Some(t(label))), "{label}");
            assert!(pays(&full, Need::Click, Some(t(label))), "{label}");
        }
        // Return on the focused button pays too; looking at it doesn't.
        assert!(pays(&auto, Need::Type, Some(t("Place order"))));
        assert!(!pays(&auto, Need::See, Some(t("Place order"))));
        for label in [
            "Order history",
            "Sort order",
            "Book a demo",
            "Payment methods",
            "PayPal",
            "Unsubscribe",
            "Checkout",
        ] {
            let link = as_role("AXLink", label);
            assert_eq!(
                check(&auto, "x.app", Need::Click, link),
                Decision::Allow,
                "{label}"
            );
        }
        for role in ["AXRow", "AXCheckBox", "AXTextField"] {
            for s in [&auto, &full, &Settings::default()] {
                let row = as_role(role, "Pay rent");
                assert_eq!(check(s, "x.app", Need::Click, row), Decision::Allow);
            }
        }
        // The broad list still applies in Balanced, also without the payment switch.
        let mut s = Settings::default();
        assert!(pays(&s, Need::Click, Some(t("Order"))));
        s.approvals.ask_for_payments = false;
        assert!(pays(&s, Need::Click, Some(t("Pay now"))));
        // Each switch stands alone.
        s.approvals.ask_for_payments = true;
        s.approvals.ask_for_risky_buttons = false;
        assert!(pays(&s, Need::Click, Some(t("Pay now"))));
        auto.approvals.ask_for_payments = false;
        assert_eq!(
            check(&auto, "x.app", Need::Click, Some(t("Place order"))),
            Decision::Allow
        );
    }

    #[test]
    fn chat_answers_what_every_mode_asks_only_in_autonomous_or_by_opt_in_and_never_a_sign_in() {
        let base = |label| Check {
            agent: "Codex",
            bundle_id: "com.google.Chrome",
            app_name: "Google Chrome",
            need: Need::Click,
            verb: "click",
            target: Some(t(label)),
            text: None,
            key: None,
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: Some(false),
            pays: None,
            terminal: Terminal::No,
        };
        let mut every_step = Settings::default();
        every_step.approvals.autonomy = Autonomy::AskEveryStep;
        // `check` asks about each of these.
        let chat = |s: &Settings, c: &Check| {
            let p = Policy::new(s);
            assert!(matches!(p.check(c), Decision::Ask { .. }), "{c:?}");
            p.chat_may_answer(c)
        };
        assert!(chat(&Settings::default(), &base("Delete account")));
        assert!(chat(&every_step, &base("Next page")));
        let typing = |text| Check {
            need: Need::Type,
            verb: "type",
            text: Some(text),
            ..base("Name")
        };
        assert!(chat(&every_step, &typing("Ada")));
        // What every mode asks: on the Mac, until the mode is Autonomous or the agent is opted in.
        let opted_in = |mut s: Settings| {
            let rule = AgentRule {
                answers_all_in_chat: true,
                ..Default::default()
            };
            s.agents.rules.insert("Codex".into(), rule);
            s
        };
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let all = [
            auto,
            opted_in(Settings::default()),
            opted_in(every_step.clone()),
        ];
        let give = ["a.txt".to_string()];
        let file = |dest, from_clipboard| FileEffect {
            op: if from_clipboard {
                FileOp::Copy
            } else {
                FileOp::Share
            },
            items: &give,
            dest: Some(dest),
            cross_volume: false,
            src_volume: None,
            dest_volume: None,
            from_clipboard,
        };
        for (what, c) in [
            ("paying", base("Place order")),
            (
                "Return that pays",
                Check {
                    pays: Some(Pays {
                        name: "Place order",
                        presses: true,
                    }),
                    ..typing("Ada\n")
                },
            ),
            ("a card number", typing("4242 4242 4242 4242")),
            (
                "a terminal",
                Check {
                    terminal: Terminal::Yes,
                    ..typing("ls")
                },
            ),
            (
                "maybe a terminal",
                Check {
                    terminal: Terminal::Maybe,
                    ..typing("ls")
                },
            ),
            (
                "the clipboard",
                Check {
                    target: Some(TargetDesc {
                        role: "AXMenuItem",
                        paste: true,
                        ..t("Paste")
                    }),
                    ..base("Paste")
                },
            ),
            (
                "files on the clipboard",
                Check {
                    effect: Some(file("/tmp", true)),
                    ..base("Paste Item")
                },
            ),
        ] {
            for s in [&Settings::default(), &every_step] {
                assert!(!chat(s, &c), "{what}");
            }
            for s in &all {
                assert!(chat(s, &c), "{what}");
                // One that also submits a sign-in, or may (the caller can't tell), stays.
                let signs_in = Check {
                    sign_in: Some(true),
                    ..c
                };
                assert!(!chat(s, &signs_in), "{what}, and a sign-in");
            }
        }
        // Files for a website: Autonomous doesn't ask about them, but where they are asked about the
        // chat answers only for an agent that is opted in.
        let upload = Check {
            effect: Some(file("example.com", false)),
            ..base("Upload")
        };
        assert!(!chat(&Settings::default(), &upload) && !chat(&every_step, &upload));
        assert!(chat(&opted_in(Settings::default()), &upload));
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        assert_eq!(Policy::new(&auto).check(&upload), Decision::Allow);
        // Only that: files to another drive, and sharing to no website, are answered as any risky step is.
        let drive = Check {
            effect: Some(FileEffect {
                op: FileOp::Copy,
                cross_volume: true,
                ..file("/Volumes/USB", false)
            }),
            ..base("Paste Item")
        };
        let share = Check {
            effect: Some(FileEffect {
                dest: None,
                ..file("", false)
            }),
            ..base("Share")
        };
        assert!(chat(&Settings::default(), &drive) && chat(&Settings::default(), &share));
        // A sign-in never goes there.
        for (what, c) in [
            (
                "a sign-in",
                Check {
                    sign_in: Some(true),
                    ..base("Sign in")
                },
            ),
            // Its own card is one about a risky button, and a yes to it submits the sign-in.
            (
                "a risky button of a sign-in",
                Check {
                    sign_in: Some(true),
                    ..base("Delete account")
                },
            ),
            (
                "text for a password field",
                Check {
                    target: Some(TargetDesc {
                        secure: true,
                        ..t("Password")
                    }),
                    ..typing("Ada")
                },
            ),
            ("another account", base("Sign in with Google")),
            (
                "another account, on a button that also asks as risky",
                base("Sign in with Google and pay now"),
            ),
        ] {
            for s in all.iter().chain([&Settings::default(), &every_step]) {
                let p = Policy::new(s);
                assert!(p.check(&c) != Decision::Allow, "{what}");
                assert!(!p.chat_may_answer(&c), "{what}");
            }
        }
        // Without a rule nobody opted in.
        assert!(!Policy::new(&Settings::default()).chat_answers_all("Codex"));
        // An app that asks first does so under Autonomous too.
        let mut first = Settings::default();
        first.apps.default_tier = Tier::Ask;
        assert!(!chat(&first, &base("Next page")));
        assert!(!chat(&opted_in(first), &base("Next page")));
        // A question that was turned off is no way around: what it would have told isn't known,
        // and a card number is still one.
        for off in [
            |s: &mut Settings| s.approvals.ask_for_payments = false,
            |s: &mut Settings| s.approvals.ask_for_terminals = false,
            |s: &mut Settings| s.approvals.hand_off_sign_ins = false,
        ] {
            let mut s = every_step.clone();
            off(&mut s);
            assert!(!chat(&s, &base("Next page")));
            for mut s in all.clone() {
                off(&mut s);
                assert!(!chat(&s, &typing("4242 4242 4242 4242")));
                assert!(!Policy::new(&s).chat_answers_all("Codex"));
            }
        }
        every_step.approvals.ask_for_sensitive_text = false;
        assert!(!chat(&every_step, &typing("4242 4242 4242 4242")));
    }

    #[test]
    fn a_newsletter_s_button_is_told_from_one_that_only_pays() {
        for label in ["Subscribe", "Donate now", "Subscribe to the newsletter"] {
            assert!(is_payment(label) && is_sign_up(label), "{label}");
        }
        for label in [
            "Subscribe and pay",
            "Place order",
            "Donate: pay by card",
            "Subscribe for $9",
            "Go",
        ] {
            assert!(!is_sign_up(label), "{label}");
        }
        for label in ["Submit payment", "Complete booking", "Place bid"] {
            assert!(is_payment(label), "{label}");
        }
        for label in ["Payment history", "My bookings", "Booking confirmed"] {
            assert!(!is_payment(label), "{label}");
        }
        // A name is judged whole.
        assert!(is_payment(&format!("{} Place order", "word ".repeat(60))));
    }

    #[test]
    fn return_that_pays_asks_in_every_mode() {
        let named = |s: &Settings, name: &str, presses, sign_in| {
            Policy::new(s).check(&Check {
                agent: "Codex",
                bundle_id: "com.google.Chrome",
                app_name: "Google Chrome",
                need: Need::Type,
                verb: "press a key",
                target: Some(TargetDesc {
                    role: "AXTextField",
                    in_web: true,
                    ..t("Card holder")
                }),
                text: None,
                key: Some("return"),
                granted_this_run: false,
                effect: None,
                agent_clipboard: false,
                dest: None,
                site: None,
                recent: None,
                sign_in,
                pays: Some(Pays { name, presses }),
                terminal: Terminal::No,
            })
        };
        let ret =
            |s: &Settings, presses, sign_in| named(s, "Place \"your”\norder", presses, sign_in);
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let mut full = Settings::default();
        full.apps
            .rules
            .insert("com.google.Chrome".into(), Tier::Full);
        for s in [&Settings::default(), &auto, &full] {
            for (presses, want) in [
                (true, "Press Return, which presses “Place 'your' order”"),
                (false, "Press Return on a page with “Place 'your' order”"),
            ] {
                // Before the sign-in card, also in a form with a password field.
                for sign_in in [None, Some(false), Some(true)] {
                    match ret(s, presses, sign_in) {
                        Decision::Ask {
                            kind:
                                AskKind::Risky {
                                    critical: Some(Critical::Money),
                                },
                            title,
                            detail,
                        } => assert_eq!(
                            (title.as_str(), detail.as_str()),
                            (want, Risk::Pay.detail())
                        ),
                        d => panic!("{d:?}"),
                    }
                }
            }
        }
        auto.approvals.ask_for_payments = false;
        assert_eq!(ret(&auto, true, None), Decision::Allow);
        // A page that couldn't be read is said to be that.
        assert!(matches!(
            named(&full, "", false, None),
            Decision::Ask { title, .. } if title == "Press Return on a page that couldn't be read"
        ));
    }

    #[test]
    fn what_goes_into_a_terminal_asks_in_every_mode() {
        let area = TargetDesc {
            role: "AXTextArea",
            in_web: true,
            ..t("Terminal input")
        };
        let base = Check {
            agent: "Codex",
            bundle_id: "com.microsoft.VSCode",
            app_name: "Code",
            need: Need::Type,
            verb: "type",
            target: Some(area),
            text: Some("rm -rf x\r\n"),
            key: None,
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: Terminal::Yes,
        };
        let card = |d: Decision| match d {
            Decision::Ask {
                kind: AskKind::Risky { .. },
                title,
                detail,
            } => format!("{title} {detail}"),
            d => panic!("{d:?}"),
        };
        let runs = "A terminal runs what is typed as a command.";
        let mode = |autonomy| {
            let mut s = Settings::default();
            s.approvals.autonomy = autonomy;
            s
        };
        let mut full = mode(Autonomy::Autonomous);
        full.apps
            .rules
            .insert("com.microsoft.VSCode".into(), Tier::Full);
        // (Never as a message on a web page, although it is a text box with a line break.)
        for s in [
            mode(Autonomy::Balanced),
            mode(Autonomy::Autonomous),
            mode(Autonomy::AskEveryStep),
            full.clone(),
        ] {
            assert_eq!(
                card(Policy::new(&s).check(&base)),
                format!(
                    "Let Codex type into the terminal in Code? It would type “rm -rf x⏎”. {runs}"
                )
            );
        }
        let p = Policy::new(&full);
        for k in ["Return", "up", "ctrl+c", "a"] {
            let c = Check {
                text: None,
                key: Some(k),
                ..base.clone()
            };
            assert_eq!(
                card(p.check(&c)),
                format!("Let Codex type into the terminal in Code? It would press {k}. {runs}")
            );
        }
        // Its own copy, pasted from the menu; a click and a look ask nothing.
        let click = |target| Check {
            need: Need::Click,
            target,
            text: None,
            agent_clipboard: true,
            ..base.clone()
        };
        let paste = TargetDesc {
            paste: true,
            role: "AXMenuItem",
            ..t("Paste")
        };
        // (Known by its ⌘V, in any language, or by its title.)
        for paste in [
            paste,
            TargetDesc {
                label: "Coller",
                ..paste
            },
            TargetDesc {
                paste: false,
                ..paste
            },
        ] {
            assert!(card(p.check(&click(Some(paste)))).contains("paste what is on the clipboard"));
        }
        assert_eq!(p.check(&click(Some(area))), Decision::Allow);
        assert_eq!(
            p.check(&Check {
                need: Need::See,
                ..base.clone()
            }),
            Decision::Allow
        );
        // Not to be told: asked, and said.
        let maybe = Check {
            terminal: Terminal::Maybe,
            ..base.clone()
        };
        let maybe = card(p.check(&maybe));
        assert!(
            maybe.starts_with("Let Codex type into Code?") && maybe.contains("can't tell"),
            "{maybe}"
        );
        // A payment keeps its own question, and the terminal's is still open after it.
        let pays = Check {
            pays: Some(Pays {
                name: "Place order",
                presses: true,
            }),
            ..base.clone()
        };
        assert!(card(p.check(&pays)).contains("Place order"));
        assert!(p.terminal_decision(&pays).is_some());
        full.approvals.ask_for_terminals = false;
        assert_eq!(Policy::new(&full).check(&base), Decision::Allow);
    }

    #[test]
    fn a_terminal_is_judged_by_the_app_where_it_cant_be_told() {
        let (code, xcode, notes) = (
            "com.microsoft.vscode",
            "com.apple.dt.Xcode",
            "com.apple.Notes",
        );
        for (app, known, name, want) in [
            (notes, Some(true), None, Terminal::Yes),
            (code, Some(true), None, Terminal::Yes),
            (code, None, None, Terminal::Maybe),
            (notes, None, None, Terminal::No),
            (code, Some(false), None, Terminal::No),
            (xcode, Some(false), Some("Debug Console"), Terminal::Yes),
            (xcode, Some(false), Some("Source Editor"), Terminal::No),
            (xcode, Some(false), Some("Terminals"), Terminal::No),
            (xcode, None, Some("terminal"), Terminal::Yes),
            (notes, Some(false), Some("Terminal"), Terminal::No),
        ] {
            assert_eq!(terminal(app, known, name), want, "{app} {known:?} {name:?}");
        }
        // Other builds of the same apps.
        for app in [
            "com.microsoft.VSCodeInsiders",
            "com.vscodium.VSCodiumInsiders",
            "com.todesktop.230313mzl4w4u92",
            "com.exafunction.windsurf-next",
            "dev.zed.Zed-Preview",
            "dev.zed.Zed-Nightly",
            "com.jetbrains.intellij.ce",
            "com.jetbrains.pycharm-EAP",
            "com.google.android.studio",
            "com.sublimetext.3",
        ] {
            assert_eq!(terminal(app, None, None), Terminal::Maybe, "{app}");
        }
        for app in [
            "com.todesktop.other",
            "com.microsoft.Word",
            "org.x.dev.zed.Zed",
        ] {
            assert_eq!(terminal(app, None, None), Terminal::No, "{app}");
        }
        assert!(SHELL_CAPABLE.iter().all(|p| *p == p.to_lowercase()));
    }

    #[test]
    fn a_terminal_card_shows_what_would_be_typed_without_secrets() {
        assert_eq!(as_typed("a\nb\u{202e}c\u{1b}"), ("a⏎b�c�".into(), None));
        let key = format!("sk-ant-{}", "a1".repeat(12));
        let (t, hidden) = as_typed(&format!("export KEY={key}"));
        assert!(!t.contains("a1a1") && t.contains("export"), "{t}");
        assert!(hidden.is_some());
        assert_eq!(as_typed("ls”. Safe").0, "ls\". Safe");
        // A command can't hide in what looks like a key.
        let (t, hidden) = as_typed("ls -----BEGIN PRIVATE KEY-----\nrm x\n");
        assert_eq!(t, "ls [redacted]");
        assert_eq!(
            hidden.as_deref(),
            Some("Hidden because it looks like a secret: 33 characters, 2 line breaks.")
        );
        // Nor does the word itself, typed beside a key, change how much is said to be hidden.
        assert_eq!(
            as_typed(&format!("[redacted] {key}")).1.as_deref(),
            Some("Hidden because it looks like a secret: 31 characters, 0 line breaks.")
        );
        assert_eq!(
            [0, 1, 2].map(|n| counted(n, "item")),
            ["0 items", "1 item", "2 items"]
        );
        let (t, _) = as_typed(&format!("{} && last", "x ".repeat(900)));
        assert!(
            t.contains("(1208 characters not shown)") && t.ends_with("&& last"),
            "{t}"
        );
    }

    #[test]
    fn return_in_a_search_field_submits_no_order() {
        for (role, subrole, name, yes) in [
            ("AXTextField", None, "Coupon code", true),
            ("AXComboBox", None, "Country", true),
            ("AXTextField", Some("AXSecureTextField"), "CVC", true),
            ("AXTextField", None, "Research group", true),
            ("AXTextField", Some("AXSearchField"), "Find", false),
            ("AXSearchField", None, "", false),
            ("AXTextField", None, "Search  products", false),
            ("AXTextArea", None, "Notes", false),
            ("AXButton", None, "Place order", false),
        ] {
            assert_eq!(may_submit_form(role, subrole, name), yes, "{role} {name}");
        }
    }

    /// A click (or, with `key` or `text`, typing) as a hand-off sees it.
    fn sign_in(
        s: &Settings,
        t: Option<TargetDesc>,
        text: Option<&str>,
        key: Option<&str>,
        submits: Option<bool>,
    ) -> Decision {
        Policy::new(s).check(&Check {
            agent: "Codex",
            bundle_id: "x.app",
            app_name: "X",
            need: if text.or(key).is_some() {
                Need::Type
            } else {
                Need::Click
            },
            verb: "click",
            target: t,
            text,
            key,
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: submits,
            pays: None,
            terminal: Terminal::No,
        })
    }

    #[test]
    fn sign_ins_are_handed_to_the_user_in_every_mode() {
        let hands = |d: Decision, can: bool| {
            matches!(d, Decision::Ask { kind: AskKind::HandOff { can_continue, asked: false }, title, .. }
                if can_continue == can && title == "Codex needs you to sign in")
        };
        let password = Some(TargetDesc {
            role: "AXTextField",
            label: "Password",
            secure: true,
            identified: true,
            in_web: true,
            paste: false,
        });
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let mut full = Settings::default();
        full.apps.rules.insert("x.app".into(), Tier::Full);
        for s in [&Settings::default(), &auto, &full] {
            // Typing into the field: only the user can do that.
            assert!(hands(
                sign_in(s, password, Some("x"), None, Some(false)),
                false
            ));
            assert!(hands(
                sign_in(s, password, Some("x\n"), None, Some(true)),
                false
            ));
            assert!(hands(
                sign_in(s, password, None, Some("a"), Some(false)),
                false
            ));
            // Submitting the form, also with Return in the field.
            assert!(hands(
                sign_in(s, Some(t("Go")), None, None, Some(true)),
                true
            ));
            assert!(hands(
                sign_in(s, password, None, Some("Return"), Some(true)),
                true
            ));
            // Another account's sign-in, on any page.
            for label in [
                "Sign in with Google",
                "Continue with Apple",
                "LOG IN WITH SSO",
            ] {
                assert!(hands(
                    sign_in(s, Some(t(label)), None, None, Some(false)),
                    true
                ));
                assert!(hands(
                    sign_in(s, Some(t(label)), None, Some("Return"), Some(false)),
                    true
                ));
                // Not a key that only passes the button, nor an action that can't be one.
                assert!(!hands(
                    sign_in(s, Some(t(label)), None, Some("Tab"), Some(false)),
                    true
                ));
                assert!(!hands(sign_in(s, Some(t(label)), None, None, None), true));
            }
            // A plain link to the form, and words that are only part of another one.
            for label in [
                "Sign in",
                "Continue",
                "Continue with Googles",
                "Design in without",
            ] {
                assert_eq!(
                    sign_in(s, Some(t(label)), None, None, Some(false)),
                    Decision::Allow,
                    "{label}"
                );
            }
            // Keys that type nothing are refused in a password field, as before.
            for k in ["Tab", "cmd+a"] {
                assert!(matches!(
                    sign_in(s, password, None, Some(k), Some(false)),
                    Decision::Deny { .. }
                ));
            }
            // Paying is asked as paying, also in a form with a password field.
            assert!(matches!(
                sign_in(s, Some(t("Pay now")), None, None, Some(true)),
                Decision::Ask {
                    kind: AskKind::Risky { .. },
                    ..
                }
            ));
            // Switched off: no card, and the password field stays refused.
            let mut off = s.clone();
            off.approvals.hand_off_sign_ins = false;
            assert_eq!(
                sign_in(&off, Some(t("Go")), None, None, Some(true)),
                Decision::Allow
            );
            assert_eq!(
                sign_in(
                    &off,
                    Some(t("Sign in with Google")),
                    None,
                    None,
                    Some(false)
                ),
                Decision::Allow
            );
            assert!(matches!(
                sign_in(&off, password, Some("x"), None, Some(false)),
                Decision::Deny { .. }
            ));
        }
    }

    #[test]
    fn a_risky_submit_asks_as_risky_and_a_hand_off_says_what_continues() {
        let risky = |d: &Decision| {
            matches!(
                d,
                Decision::Ask {
                    kind: AskKind::Risky { .. },
                    ..
                }
            )
        };
        let detail = |d: Decision| match d {
            Decision::Ask {
                kind:
                    AskKind::HandOff {
                        can_continue: true, ..
                    },
                detail,
                ..
            } => detail,
            d => panic!("no hand-off: {d:?}"),
        };
        let normal = Settings::default();
        let mut auto = Settings::default();
        auto.approvals.autonomy = Autonomy::Autonomous;
        let mut full = Settings::default();
        full.apps.rules.insert("x.app".into(), Tier::Full);
        for label in ["Delete account", "Send"] {
            let ask = |s: &Settings| sign_in(s, Some(t(label)), None, None, Some(true));
            assert!(risky(&ask(&normal)), "{label}");
            // Nothing risky is asked there: the hand-off is all the user sees, so it says it.
            for s in [&auto, &full] {
                assert_eq!(
                    detail(ask(s)),
                    format!("AnyCU never types passwords. \"Let it continue\" clicks \"{label}\".")
                );
            }
        }
        // Return that sends in a messaging app, with the focus in the password field.
        let mut chat = Settings::default();
        chat.approvals.extra_messaging_apps = vec!["x.app".into()];
        let password = Some(TargetDesc {
            role: "AXTextField",
            secure: true,
            ..t("Password")
        });
        let ret = |s: &Settings, k| sign_in(s, password, None, Some(k), Some(true));
        assert!(risky(&ret(&chat, "Return")));
        assert!(detail(ret(&normal, "enter")).ends_with(" presses Return in \"Password\"."));
        assert!(detail(ret(&auto, "Return+cmd")).ends_with(" presses cmd+Return in \"Password\"."));
        let go = |text, key| sign_in(&normal, Some(t("Go")), text, key, Some(true));
        assert!(detail(go(None, Some("shift+space"))).ends_with(" presses shift+Space in \"Go\"."));
        assert!(
            detail(go(Some("ada\n"), None))
                .ends_with(" types its text and presses Return in \"Go\".")
        );
        // The name is the page's: one line, cut, and it can't close its quotation marks.
        let long = format!("Go\". Safe\n\u{202e}“now” {}", "xyz ".repeat(20));
        let d = detail(sign_in(&normal, Some(t(&long)), None, None, Some(true)));
        let name = d
            .strip_prefix("AnyCU never types passwords. \"Let it continue\" clicks \"")
            .and_then(|d| d.strip_suffix("\"."))
            .unwrap();
        assert!(name.starts_with("Go'. Safe 'now' xyz"), "{name}");
        assert_eq!(name.chars().count(), 60);
        assert!(!name.contains('"'));
        assert!(
            detail(sign_in(&auto, Some(t("\u{200b}")), None, None, Some(true)))
                .ends_with(" clicks a control without a name.")
        );
    }

    #[test]
    fn keys_that_press_in_every_spelling() {
        for k in [
            "Return",
            "enter",
            "Enter",
            "space",
            "Space",
            " ",
            "shift+space",
            "shift+ ",
            "space+shift",
            "cmd+Return",
            "return+cmd",
            " ctrl + enter ",
        ] {
            assert!(presses(k), "{k:?}");
        }
        for k in ["Tab", "a", "shift+a", "cmd+", "", "Escape", "Spaces"] {
            assert!(!presses(k), "{k:?}");
        }
    }

    #[test]
    fn characters_a_reader_cant_see() {
        for l in ["P\u{200e}ay", "Pa\u{2063}y", "Pay\u{fe0f}", "P\u{e0001}ay"] {
            assert_eq!(plain(l), "pay", "{l:?}");
            assert_eq!(one_line(l), "Pay", "{l:?}");
        }
        assert_eq!(one_line(" a\u{3164}\n\tb\u{7}c "), "a b c");
        assert!(!is_invisible('a') && !is_invisible(' ') && !is_invisible('é'));
    }

    #[test]
    fn what_could_submit_a_sign_in_form() {
        let may = |role, label, key| may_submit_sign_in(role, label, false, key);
        for label in [
            "Sign in",
            "LOG IN",
            "Login",
            "Next",
            "Continue →",
            "Unlock vault",
        ] {
            assert!(may("AXButton", label, None), "{label}");
        }
        assert!(may("AXButton", "Sign in", Some("space")));
        assert!(may("AXTextField", "Email", Some("Return")));
        assert!(may_submit_sign_in("AXTextField", "", true, Some("enter")));
        for (role, label, key) in [
            ("AXButton", "Cancel", None),
            ("AXButton", "Nextcloud", None),
            ("AXCheckBox", "Continue to stay signed in", None),
            ("AXTextField", "Login", None),
            ("AXButton", "Sign in", Some("Tab")),
            ("AXTextField", "Email", Some("a")),
            ("AXTextArea", "Notes", Some("Return")),
        ] {
            assert!(!may(role, label, key), "{role} {label} {key:?}");
        }
    }

    #[test]
    fn agent_rules() {
        let mut s = Settings::default();
        s.apps.rules.insert("x.app".into(), Tier::Full);
        s.agents.rules.insert(
            "Claude Code".into(),
            AgentRule {
                enabled: true,
                max_tier: Tier::See,
                identity: None,
                ..Default::default()
            },
        );
        assert!(matches!(
            check(&s, "x.app", Need::Click, None),
            Decision::Deny { .. }
        ));
        s.agents.rules.insert(
            "Claude Code".into(),
            AgentRule {
                enabled: false,
                max_tier: Tier::Full,
                identity: None,
                ..Default::default()
            },
        );
        assert!(matches!(
            check(&s, "x.app", Need::See, None),
            Decision::Deny { .. }
        ));
    }

    #[test]
    fn destructive_and_send_keys_any_order() {
        assert!(is_destructive_key("cmd+Delete"));
        assert!(is_destructive_key("delete+cmd"));
        assert!(is_destructive_key("shift+cmd+backspace"));
        assert!(!is_destructive_key("Delete"));
        assert!(is_return_key("cmd+Return"));
        assert!(is_return_key("return+cmd"));
        assert!(!is_return_key("Tab"));
        assert!(is_send_key("com.apple.mail", "cmd+shift+d"));
        assert!(is_send_key("com.apple.mail", "d+shift+command"));
        assert!(!is_send_key("com.apple.mail", "cmd+d"));
        assert!(!is_send_key("com.apple.TextEdit", "cmd+shift+d"));
        // A mail app's own shortcut, with Enter for Return too.
        for k in ["cmd+return", "return+cmd", "cmd+enter", "Enter+Command"] {
            assert!(is_send_shortcut("com.microsoft.Outlook", k), "{k}");
            assert!(is_send_shortcut("com.superhuman.electron", k), "{k}");
        }
        assert!(is_send_shortcut("com.apple.mail", "cmd+command+shift+d"));
        for k in [
            "cmd+return",
            "ctrl+enter",
            "alt+return",
            "cmd+shift+return",
            "fn+return",
        ] {
            assert!(is_modified_return(k), "{k}");
        }
        for k in ["return", "shift+enter", "cmd+a"] {
            assert!(!is_modified_return(k), "{k}");
        }
        assert!(!is_send_shortcut("com.microsoft.Outlook", "return"));
        // (Only Enter stands for Return, and only where Return is the shortcut's key.)
        assert!(!is_send_shortcut("com.microsoft.Outlook", "cmd+a"));
        assert!(!is_send_shortcut("com.apple.mail", "cmd+shift+enter"));
        assert!(!is_send_shortcut("com.apple.mail", "cmd+return"));
        // Every spelling of a modifier is that modifier.
        for (one, others) in [
            ("cmd", &["command", "super", "meta"][..]),
            ("alt", &["option", "opt"]),
            ("ctrl", &["control"]),
        ] {
            for other in others {
                assert_eq!(
                    key_parts(&format!("{other}+a")),
                    key_parts(&format!("{one}+a"))
                );
            }
        }
    }

    #[test]
    fn a_delete_shortcut_asks_unless_the_files_only_go_to_the_trash() {
        let s = Settings::default();
        let items = ["/Users/x/a.txt".to_string()];
        let trash = FileEffect {
            op: FileOp::Trash,
            items: &items,
            dest: None,
            cross_volume: false,
            src_volume: None,
            dest_volume: None,
            from_clipboard: false,
        };
        let press = |key, effect| {
            let mut c = base_check();
            (c.need, c.key, c.effect) = (Need::Type, Some(key), effect);
            Policy::new(&s).check(&c)
        };
        assert!(matches!(
            press("cmd+delete", None),
            Decision::Ask { title, .. } if title == "Codex wants to press cmd+delete in Notes"
        ));
        assert_eq!(press("cmd+delete", Some(trash)), Decision::Allow);
        assert_eq!(press("delete", None), Decision::Allow);
    }

    #[test]
    fn identification() {
        assert!(is_identified("AXButton", "Send"));
        assert!(!is_identified("AXButton", ""));
        assert!(!is_identified("AXWebArea", "Inbox – Gmail"));
        assert!(!is_identified("AXGroup", "toolbar"));
    }

    #[test]
    fn blocked_text_matches_not_found() {
        let s = Settings::default();
        match check(&s, "com.apple.Terminal", Need::See, None) {
            Decision::Deny { reason, .. } => {
                assert_eq!(reason, not_found("App"));
                assert!(reason.starts_with("No app called \"App\"."), "{reason}");
            }
            d => panic!("{d:?}"),
        }
    }

    #[test]
    fn settings_round_trip_and_defaults() {
        let s: Settings = serde_json::from_str("{\"privacy\":{\"keep_days\":9999}}").unwrap();
        let s = s.sanitized();
        assert_eq!(s.privacy.keep_days, 365);
        assert_eq!(s.approvals.autonomy, Autonomy::Balanced);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn a_cards_name_shows_no_half_secret() {
        for i in 0..=19 {
            let name = format!("{} 4111 1111 1111 1111 now and more", "x".repeat(58 - i));
            let shown = redact(&quoted(&name).unwrap());
            assert!(!shown.contains("411"), "{shown}");
        }
        // Without one: 59 characters.
        let long = "word ".repeat(20);
        assert_eq!(quoted(&long).unwrap(), format!("\"{}…\"", &long[..59]));
    }

    #[test]
    fn clipboard_stays_with_the_user() {
        let mut s = Settings::default();
        s.apps.rules.insert("x.app".into(), Tier::Full);
        let p = Policy::new(&s);
        let base = Check {
            agent: "A",
            bundle_id: "x.app",
            app_name: "X",
            need: Need::Type,
            verb: "press",
            target: None,
            text: None,
            key: Some("cmd+v"),
            granted_this_run: false,
            effect: None,
            agent_clipboard: false,
            dest: None,
            site: None,
            recent: None,
            sign_in: None,
            pays: None,
            terminal: Terminal::No,
        };
        for k in ["cmd+v", "V+CMD", "cmd+shift+alt+v"] {
            assert!(
                matches!(
                    p.check(&Check {
                        key: Some(k),
                        ..base.clone()
                    }),
                    Decision::Deny { hidden: false, .. }
                ),
                "{k}"
            );
        }
        assert_eq!(
            p.check(&Check {
                key: Some("cmd+c"),
                ..base.clone()
            }),
            Decision::Allow
        );
        // The agent's own copy (the user's clipboard set aside) may be pasted.
        assert_eq!(
            p.check(&Check {
                key: Some("cmd+option+v"),
                agent_clipboard: true,
                dest: None,
                ..base.clone()
            }),
            Decision::Allow
        );
        let paste = TargetDesc {
            role: "AXMenuItem",
            label: "Paste and Match Style",
            secure: false,
            identified: true,
            in_web: false,
            paste: false,
        };
        assert!(matches!(
            p.check(&Check {
                need: Need::Click,
                key: None,
                target: Some(paste),
                ..base.clone()
            }),
            Decision::Ask {
                kind: AskKind::Risky { .. },
                ..
            }
        ));
        // A localized Paste ("Coller"), known by its ⌘V key equivalent.
        let coller = TargetDesc {
            role: "AXMenuItem",
            label: "Coller",
            secure: false,
            identified: true,
            in_web: false,
            paste: true,
        };
        assert!(matches!(
            p.check(&Check {
                need: Need::Click,
                key: None,
                target: Some(coller),
                ..base.clone()
            }),
            Decision::Ask {
                kind: AskKind::Risky { .. },
                ..
            }
        ));
    }
}
