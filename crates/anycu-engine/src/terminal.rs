//! Whether what text or keys go to is a terminal: a fact for the caller's policy, read only when
//! input is about to go out.

use super::*;

/// The classes xterm.js gives its own elements (VS Code, Cursor, Windsurf and most web terminals
/// use it).
const XTERM: &[&str] = &["xterm", "xterm-helper-textarea", "xterm-screen"];

/// Whether a class name is one only an xterm.js terminal has.
pub fn is_terminal_class(class: &str) -> bool {
    XTERM.contains(&class)
}

/// What a result says of text that went into a terminal.
pub(super) const TERMINAL_UNREAD: &str = "(Sent. A terminal has no text field to read back, so AnyCU can't confirm it: look at the window.)";

fn in_xterm(l: &Level) -> bool {
    l.classes.iter().any(|c| is_terminal_class(c))
}

/// What can be told about the element text or keys go to.
#[derive(Debug, Clone, Default)]
pub struct Terminal {
    /// It is in an xterm.js terminal: yes or no. `None`: it can't be told (nothing has the focus,
    /// the app didn't answer, or it names only a window or a group and draws the rest itself).
    pub known: Option<bool>,
    /// For a native text field or area: its name, else that of the nearest named element around
    /// it (never the window's title).
    pub name: Option<String>,
    /// Which one it is: the element, or the whole xterm.js terminal or open menu it is in.
    place: Option<Element>,
}

/// An element and what matters about it here.
#[derive(Default)]
struct Level {
    role: String,
    name: Option<String>,
    classes: Vec<String>,
}

/// The element (first) and the ones around it, up to its page or window. `whole`: the walk got
/// there.
fn judge(levels: &[Level], whole: bool) -> Terminal {
    if levels.iter().any(in_xterm) {
        return Terminal {
            known: Some(true),
            ..Terminal::default()
        };
    }
    let Some(el) = levels.first() else {
        return Terminal::default();
    };
    // In a page the classes say it all: a file open in an editor may be called "terminal.rs".
    let web = levels[1..].iter().any(|l| l.role == "AXWebArea");
    let says_nothing = matches!(
        el.role.as_str(),
        "AXApplication"
            | "AXWindow"
            | "AXWebArea"
            | "AXGroup"
            | "AXScrollArea"
            | "AXSplitGroup"
            | "AXUnknown"
    );
    // An open menu, a page's own too: its Paste goes to what had the focus before it opened.
    let menu = el.role.starts_with("AXMenu") && el.role != "AXMenuButton";
    Terminal {
        known: (whole && !menu && (web || !says_nothing)).then_some(false),
        name: (!web && is_text_role(&el.role))
            .then(|| levels.iter().find_map(|l| l.name.clone()))
            .flatten(),
        place: None,
    }
}

/// Which level says which terminal it is: the outermost element of an xterm.js terminal or of an
/// open menu (the focus moves about inside both), else the element itself.
fn place_of(levels: &[Level]) -> usize {
    let menu = |l: &Level| matches!(l.role.as_str(), "AXMenu" | "AXMenuItem");
    levels
        .iter()
        .rposition(in_xterm)
        .or_else(|| levels.iter().take_while(|l| menu(l)).count().checked_sub(1))
        .unwrap_or(0)
}

/// `judge` for `el` as the app shows it now: one round trip for each level.
pub(super) fn terminal_at(el: Option<Element>) -> Terminal {
    let names = [
        "AXRole",
        "AXParent",
        "AXDOMClassList",
        "AXTitle",
        "AXDescription",
    ]
    .map(anycu_ax::cfstr);
    let (mut levels, mut els): (Vec<Level>, Vec<Element>) = (vec![], vec![]);
    let mut cur = el;
    let mut whole = false;
    while let Some(e) = cur.take().filter(|_| levels.len() < 60) {
        let Ok(v) = e.attrs(&names) else { break };
        let text = |i: usize| v[i].as_ref().and_then(Value::as_str);
        let Some(role) = text(0) else { break };
        let top = matches!(role, "AXWindow" | "AXSheet" | "AXApplication")
            || role == "AXWebArea" && !levels.is_empty();
        levels.push(Level {
            role: role.into(),
            name: [3, 4]
                .into_iter()
                .filter_map(text)
                .find(|t| !top && !t.trim().is_empty())
                .map(Into::into),
            classes: match &v[2] {
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(|c| c.as_str().map(Into::into))
                    .collect(),
                _ => vec![],
            },
        });
        els.push(e);
        // (The class of the outermost element of an xterm.js terminal.)
        if top
            || levels
                .last()
                .is_some_and(|l| l.classes.iter().any(|c| c == "xterm"))
        {
            whole = true;
            break;
        }
        if let Some(Value::Element(p)) = &v[1] {
            cur = Some(p.clone());
        }
    }
    Terminal {
        place: els.get(place_of(&levels)).cloned(),
        ..judge(&levels, whole)
    }
}

/// What was checked about terminals before an action (`Approved::terminal`).
#[derive(Debug, Clone)]
pub struct TerminalCheck {
    /// The caller's rule: whether text or keys for this element, in the app with this bundle id,
    /// count as going into a terminal.
    pub rule: fn(&str, &Terminal) -> bool,
    /// The one that was checked and allowed (`Engine::terminal`). `None`: what was checked is none.
    pub allowed: Option<Terminal>,
}

/// Right before input: it goes into the terminal that was allowed (`el`, now), or into none.
pub(super) fn same_terminal(
    bundle: &str,
    check: Option<&TerminalCheck>,
    el: Option<&Element>,
) -> Result<()> {
    let Some(check) = check else { return Ok(()) };
    let now = terminal_at(el.cloned());
    let ok = match &check.allowed {
        None => !(check.rule)(bundle, &now),
        Some(was) => covers(was, &now, |p| {
            el.is_some_and(|e| p.same(e) || is_ancestor(p, e, 60))
        }),
    };
    if ok {
        return Ok(());
    }
    Err(EngineError::CheckChanged(
        if check.allowed.is_some() {
            "This would no longer go where the user was asked about: the keyboard focus or the page changed. Nothing was done. Look again (get_app_state)."
        } else {
            "This would now go into a terminal, which wasn't checked. Nothing was done. Look again (get_app_state)."
        }
        .into(),
    ))
}

/// Whether a yes for `was` counts for `now`. `holds`: the element it was given for is, or has in
/// it, what is there now (a group that was named hands the focus to a field in it).
fn covers(was: &Terminal, now: &Terminal, holds: impl Fn(&Element) -> bool) -> bool {
    match (&was.place, &now.place) {
        (Some(a), Some(b)) => {
            let told = was.known == Some(true) || now.known == Some(true);
            a.same(b) || !told && holds(a)
        }
        // Nothing had the focus, so the card said it can't be told: it still can't.
        (None, _) => now.known.is_none(),
        (Some(_), None) => false,
    }
}

/// What has the keyboard focus after a key that can move it. An app reports a new focus a moment
/// late, so one read is no evidence that it stayed: read until it is somewhere else than `was`,
/// twice the same, or `stayed` says the key went into the field, or there is no time for `more`.
pub(super) fn settled_focus<T>(
    was: Option<&T>,
    same: impl Fn(&T, &T) -> bool,
    mut read: impl FnMut() -> Option<T>,
    mut stayed: impl FnMut() -> bool,
    mut more: impl FnMut() -> bool,
) -> Option<T> {
    let mut last = read();
    while more() {
        let now = read();
        if let (Some(n), Some(l)) = (&now, &last)
            && same(n, l)
            && (!was.is_some_and(|w| same(n, w)) || stayed())
        {
            return now;
        }
        last = now;
    }
    last
}

impl Engine {
    /// Whether `target` (`None`: what the keyboard focus is in, where keys and a menu's Paste go)
    /// is a terminal. For policy checks, like `target_info`.
    pub fn terminal(&self, query: &str, target: Option<Target>) -> Result<Terminal> {
        self.with_ctx(query, |c| {
            Ok(terminal_at(match target {
                Some(t) => self.target_element(c, t)?,
                None => keys_target(c),
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(role: &str, name: &str, classes: &[&str]) -> Level {
        Level {
            role: role.into(),
            name: (!name.is_empty()).then(|| name.into()),
            classes: classes.iter().map(|c| c.to_string()).collect(),
        }
    }

    #[test]
    fn a_terminal_is_known_by_its_classes_and_a_native_field_named() {
        let page = || level("AXWebArea", "", &[]);
        let window = || level("AXWindow", "", &[]);
        let group = |classes: &[&str]| level("AXGroup", "", classes);
        let known = |l: &[Level]| judge(l, true).known;
        // The hidden text area keys go to, and a row of the terminal's text.
        let area = level("AXTextArea", "Terminal 1, zsh", &["xterm-helper-textarea"]);
        assert_eq!(known(&[area, page()]), Some(true));
        let row = level("AXStaticText", "$ ls", &[]);
        let term = ["terminal", "xterm", "focus"];
        assert_eq!(known(&[row, group(&[]), group(&term), page()]), Some(true));
        // Seen before the app stopped answering: still one.
        assert_eq!(judge(&[group(&["xterm-screen"])], false).known, Some(true));
        // Whole class names only, and in a page no names.
        let editor = level(
            "AXTextArea",
            "terminal.rs, Editor",
            &["xterm-like", "monaco"],
        );
        let t = judge(&[editor, group(&[]), page()], true);
        assert_eq!((t.known, t.name), (Some(false), None));
        // A native field goes by its own name, else the nearest one around it.
        let field = || level("AXTextArea", "", &[]);
        let named = [
            field(),
            group(&[]),
            level("AXGroup", "Terminal", &[]),
            window(),
        ];
        let t = judge(&named, true);
        assert_eq!(
            (t.known, t.name.as_deref()),
            (Some(false), Some("Terminal"))
        );
        // A button's surroundings say nothing about it.
        let button = [
            level("AXButton", "Run", &[]),
            level("AXGroup", "Terminal", &[]),
        ];
        assert_eq!(judge(&button, true).name, None);
        // Not to be told: nothing there, an app that didn't answer, a window or a group that
        // names nothing in it, an open menu.
        assert_eq!(judge(&[], true).known, None);
        assert_eq!(judge(&[field()], false).known, None);
        assert_eq!(known(&[window()]), None);
        assert_eq!(known(&[group(&[]), window()]), None);
        assert_eq!(known(&[level("AXMenuItem", "Paste", &[]), window()]), None);
        assert_eq!(known(&[level("AXMenuItem", "Paste", &[]), page()]), None);
        assert_eq!(known(&[page(), window()]), None);
        // (A group of a page is told by its classes.)
        assert_eq!(known(&[group(&[]), page()]), Some(false));
    }

    #[test]
    fn a_terminal_or_a_menu_is_one_place() {
        let g = |role: &str, class: &str| level(role, "", &[class]);
        let term = [
            g("AXTextArea", "xterm-helper-textarea"),
            g("AXGroup", "xterm-helpers"),
            g("AXGroup", "xterm"),
        ];
        assert_eq!(place_of(&term), 2);
        assert_eq!(place_of(&term[1..]), 1);
        let menu = ["AXMenuItem", "AXMenu", "AXMenuItem", "AXMenu", "AXWindow"];
        assert_eq!(place_of(&menu.map(|r| g(r, ""))), 3);
        assert_eq!(place_of(&[g("AXTextArea", ""), g("AXWindow", "")]), 0);
        assert_eq!(place_of(&[]), 0);
    }

    // Elements that stand for two terminals: made here, never asked anything.
    fn two() -> (Element, Element) {
        let me = std::process::id() as i32;
        (Element::application(me), Element::application(me + 1))
    }

    #[test]
    fn a_yes_for_one_terminal_is_none_for_another() {
        let (a, b) = two();
        let at = |e: &Element, known| Terminal {
            known,
            name: None,
            place: Some(e.clone()),
        };
        let yes = Some(true);
        assert!(covers(&at(&a, yes), &at(&a, yes), |_| false));
        // Another field, window, page or frame, or a new page in the same place: another element.
        assert!(!covers(&at(&a, yes), &at(&b, yes), |_| true));
        assert!(!covers(&at(&a, None), &at(&b, None), |_| false));
        assert!(!covers(&at(&a, yes), &at(&b, Some(false)), |_| true));
        assert!(!covers(&at(&a, yes), &Terminal::default(), |_| true));
        // The focus went to a field in the group that was named.
        assert!(covers(&at(&a, None), &at(&b, Some(false)), |_| true));
        // It couldn't be told of the group: no yes for a terminal that can be told in it.
        assert!(!covers(&at(&a, None), &at(&b, yes), |_| true));
        // Nothing had the focus: no yes for a terminal that can be told now.
        assert!(covers(&Terminal::default(), &at(&a, None), |_| false));
        assert!(!covers(&Terminal::default(), &at(&a, yes), |_| false));
    }

    #[test]
    fn a_focus_reported_late_is_waited_for() {
        // What each read finds, what `stayed` says, and the reads there is time for.
        let run = |reads: &[Option<i32>], stayed: bool, time: usize| {
            let (mut i, mut left) = (0, time);
            let got = settled_focus(
                Some(&1),
                |a, b| a == b,
                || {
                    i += 1;
                    reads[(i - 1).min(reads.len() - 1)]
                },
                || stayed,
                || {
                    left = left.saturating_sub(1);
                    left > 0
                },
            );
            (got, i)
        };
        // Still the old field three times, nothing for a moment, then the terminal (2).
        let late = [Some(1), Some(1), Some(1), None, Some(2), Some(2)];
        assert_eq!(run(&late, false, 20), (Some(2), 6));
        // It passed through something else (3) on the way.
        assert_eq!(run(&[Some(3), Some(2), Some(2)], false, 20).0, Some(2));
        // The key went into the field, so nothing is waited for.
        assert_eq!(run(&[Some(1)], true, 20), (Some(1), 2));
        // Never reported: what the last read found.
        assert_eq!(run(&[Some(1)], false, 5).0, Some(1));
    }

    #[test]
    fn what_became_a_terminal_since_it_was_checked_is_refused() {
        // (With no element nothing can be told, which this rule counts in one app only.)
        let rule = |app: &str, t: &Terminal| app == "editor" && t.known.is_none();
        let check = |allowed| TerminalCheck { rule, allowed };
        assert!(same_terminal("editor", None, None).is_ok());
        let yes = check(Some(Terminal::default()));
        assert!(same_terminal("editor", Some(&yes), None).is_ok());
        let no = check(None);
        assert!(same_terminal("other", Some(&no), None).is_ok());
        let e = same_terminal("editor", Some(&no), None).unwrap_err();
        assert!(matches!(e, EngineError::CheckChanged(_)), "{e}");
    }
}
