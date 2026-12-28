//! Working next to the user, in the same apps, at the same time.
//!
//! An app has one key window: the one that gets typed keys. Background input
//! sometimes has to make the agent's window key (a real click, typing into a
//! web page, a menu command). If the user is working in another window of
//! that app, that would steal their keyboard. So:
//!
//! - Accessibility routes come first: they don't touch keyboard focus. In the
//!   browser the user has in front, text for a plain web text field goes in
//!   only through Accessibility (its value is set; the page's focus, the key
//!   window and the keyboard are never touched). What that route can't do is
//!   refused, never sent as keys instead.
//! - Every other borrow of keyboard focus goes through one place
//!   (`Engine::borrow_key`): in the app the user has in front, it waits until
//!   the user pauses (no key press for a moment, no mouse button held, their
//!   field holding still), never while it holds their focus, refuses while
//!   they are in a password field, and moves focus only then. Right before each
//!   post the user's key count is checked: keys pressed after focus moved make
//!   it give focus back and wait again; keys pressed between the agent's post
//!   and the give-back are counted and reported (never recovered).
//! - Focus is held only while the agent's input is handled, then the user's
//!   key window, main window, focused field and caret are restored.
//! - In an app in the background, the key and main window the user left are
//!   restored after every action, so the user comes back to their own window.
//! - Keys go out only when the agent's own window holds keyboard focus.
//! - The tab the user is looking at is never switched.
//! - If the app brings itself to the front because of an action (a browser
//!   opening a tab), the user's front app is given back.
//!
//! The user's activity is read from the hardware event state, which counts
//! the user's own keyboard and mouse, never events posted to a process.

use crate::is_text_role;
use anycu_ax::{Element, Value};
use anycu_input::skylight;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The user counts as paused after this long without a key press.
pub const PAUSE: Duration = Duration::from_millis(350);
/// How long an action waits for the user to pause before giving up.
pub const PAUSE_WAIT: Duration = Duration::from_secs(5);
/// A key press this recent: the user is writing something, and the next key may come any moment.
pub const TYPING: Duration = Duration::from_secs(3);

/// The app whose window the user is working in. Two independent readings
/// (the frontmost app, and the owner of the frontmost window) must agree:
/// a stale reading must never make AnyCU bring some other app forward.
pub fn front_app() -> Option<i32> {
    let ws = crate::apps::active_pid();
    let win = anycu_input::front_window_owner(ws);
    match (ws, win) {
        (Some(a), Some(b)) if a == b => Some(a),
        _ => None,
    }
}

/// Whether the user may be in app `pid`: unknown counts as yes. Not unknown is two readings that differ and
/// both name another app: one of macOS's own alerts is up (it has the keyboard, over the user's app).
pub fn may_be_front(pid: i32) -> bool {
    let ws = crate::apps::active_pid();
    names_or_unknown(ws, anycu_input::front_window_owner(ws), pid)
}

fn names_or_unknown(active: Option<i32>, owner: Option<i32>, pid: i32) -> bool {
    [active, owner].iter().any(|p| p.is_none_or(|p| p == pid))
}

#[test]
fn an_alert_of_macos_does_not_put_the_browser_in_front() {
    let (browser, theirs, alert) = (1, 2, 3);
    assert!(!names_or_unknown(Some(alert), Some(theirs), browser));
    assert!(!names_or_unknown(Some(theirs), Some(theirs), browser));
    assert!(names_or_unknown(Some(browser), Some(browser), browser));
    // One reading is behind, or there is none.
    assert!(names_or_unknown(Some(theirs), Some(browser), browser));
    assert!(names_or_unknown(Some(browser), Some(theirs), browser));
    assert!(names_or_unknown(None, Some(theirs), browser));
    assert!(names_or_unknown(Some(theirs), None, browser));
}

/// Time since the user's last key press (hardware keyboard only).
pub fn keyboard_idle() -> Duration {
    let s = unsafe {
        anycu_sys::CGEventSourceSecondsSinceLastEventType(
            anycu_sys::kCGEventSourceStateHIDSystemState,
            anycu_sys::kCGEventKeyDown,
        )
    };
    let mut idle = if s.is_finite() && s >= 0.0 {
        Duration::from_secs_f64(s.min(1e6))
    } else {
        Duration::from_secs(1_000_000)
    };
    // Tests only: a simulated user (the dev typist, which posts keys to a
    // process, so the hardware state can't see it) touches this file before
    // each key it types.
    if let Some(stamp) = std::env::var_os("ANYCU_DEV_TYPIST_STAMP")
        && let Ok(age) = std::fs::metadata(stamp)
            .and_then(|m| m.modified())
            .map(|m| m.elapsed())
        && let Ok(age) = age
    {
        idle = idle.min(age);
    }
    idle
}

/// A running count of the user's key presses (hardware keyboard), for
/// noticing keys pressed while the agent holds keyboard focus. Only
/// differences between two readings mean anything.
pub fn key_count() -> u64 {
    let hw = unsafe {
        anycu_sys::CGEventSourceCounterForEventType(
            anycu_sys::kCGEventSourceStateHIDSystemState,
            anycu_sys::kCGEventKeyDown,
        )
    } as u64;
    // Tests only: the dev typist appends one byte to this file per key it
    // types (see `keyboard_idle`). Like the stamp there, it can only make the
    // engine more careful.
    let dev = std::env::var_os("ANYCU_DEV_TYPIST_STAMP")
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    hw + dev
}

/// Whether the user's focused element is a password field: `None` when that
/// can't be told (their focus, or its role or subrole, couldn't be read), which
/// callers treat as "maybe" (fail closed).
pub fn user_in_secure_field(f: &Focus) -> Option<bool> {
    if f.unreadable {
        return None;
    }
    let Some(e) = &f.element else {
        // Nothing has keyboard focus (keys go to the window): no field.
        return Some(false);
    };
    let read = |name: &str| match e.attr(name) {
        Ok(v) => Some(v.as_ref().and_then(Value::as_str).map(str::to_owned)),
        Err(_) => None,
    };
    let role = read("AXRole")?;
    let sub = read("AXSubrole")?;
    Some(
        role.as_deref() == Some("AXSecureTextField") || sub.as_deref() == Some("AXSecureTextField"),
    )
}

/// `before` with `text` put in place of the UTF-16 range `(location, length)`
/// (an Accessibility text range). With no range, or one that splits a
/// character, `text` is appended. `None` when the range runs past the end.
pub fn splice_utf16(before: &str, range: Option<(usize, usize)>, text: &str) -> Option<String> {
    let units: Vec<u16> = before.encode_utf16().collect();
    let Some((loc, len)) = range else {
        return Some(format!("{before}{text}"));
    };
    let end = loc.checked_add(len)?;
    if end > units.len() {
        return None;
    }
    let head = String::from_utf16(&units[..loc]);
    let tail = String::from_utf16(&units[end..]);
    match (head, tail) {
        (Ok(h), Ok(t)) => Some(format!("{h}{text}{t}")),
        // The range splits a surrogate pair: not a real caret position.
        _ => Some(format!("{before}{text}")),
    }
}

/// Line breaks as a text area stores them: `\r\n`, `\r`, U+2028 and U+2029
/// all become `\n`.
pub fn normalize_breaks(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n")
}

/// Whether the user may have brought an app forward themselves within the
/// last `d`: they pressed a mouse button (a click on its window or the Dock),
/// or hold ⌘ now (the app switcher). Hardware events only. Typing alone
/// doesn't count: keys typed into the user's own app are exactly when a
/// stolen front must be given back.
pub fn user_switched_within(d: Duration) -> bool {
    use anycu_sys::{
        kCGEventFlagMaskCommand, kCGEventLeftMouseDown, kCGEventOtherMouseDown,
        kCGEventRightMouseDown, kCGEventSourceStateHIDSystemState as HID,
    };
    let clicked = [
        kCGEventLeftMouseDown,
        kCGEventRightMouseDown,
        kCGEventOtherMouseDown,
    ]
    .into_iter()
    .any(|t| {
        let s = unsafe { anycu_sys::CGEventSourceSecondsSinceLastEventType(HID, t) };
        s.is_finite() && s >= 0.0 && s < d.as_secs_f64()
    });
    let cmd_held =
        unsafe { anycu_sys::CGEventSourceFlagsState(HID) } & kCGEventFlagMaskCommand != 0;
    clicked || cmd_held
}

/// The user is in the app switcher right now (⌘ and Tab are down). The app they choose comes to
/// the front only once ⌘ is up again, so whoever judges that change must have looked before.
pub fn in_app_switcher() -> bool {
    use anycu_sys::{kCGEventFlagMaskCommand, kCGEventSourceStateHIDSystemState as HID};
    const TAB: u16 = 48;
    unsafe {
        anycu_sys::CGEventSourceFlagsState(HID) & kCGEventFlagMaskCommand != 0
            && anycu_sys::CGEventSourceKeyState(HID, TAB)
    }
}

/// Hardware counters of the user's pointer (clicks, scroll) and key presses.
fn touch_counts() -> (u32, u32) {
    use anycu_sys::*;
    let n = |t| unsafe { CGEventSourceCounterForEventType(kCGEventSourceStateHIDSystemState, t) };
    let ptr = [
        kCGEventLeftMouseDown,
        kCGEventRightMouseDown,
        kCGEventOtherMouseDown,
        kCGEventScrollWheel,
    ]
    .into_iter()
    .fold(0u32, |a, t| a.wrapping_add(n(t)));
    (ptr, n(kCGEventKeyDown))
}

/// How often the touch sampler looks, in ms: while a task is open, and while one that ended
/// idle left a window (see `Engine::set_touch_active`).
pub(crate) const TOUCH_WORKING: u64 = 100;
const TOUCH_RESTING: u64 = 300;

impl super::Engine {
    /// Whether a task is `open`, or else one that ended idle `left` a window that is closed for
    /// it later: the sampler that notices the user touching a window runs only then, slower for
    /// the second (an idle app must cost nothing).
    pub fn set_touch_active(&self, open: bool, left: bool) {
        use std::sync::atomic::Ordering::SeqCst;
        let every = match (open, left) {
            (true, _) => TOUCH_WORKING,
            (_, true) => TOUCH_RESTING,
            _ => 0,
        };
        self.inner.touch_every.store(every, SeqCst);
        if every > 0 {
            self.watch_touch();
        }
    }

    /// Starts the sampler that notices the user touching an agent's window, unless it
    /// runs. It runs only while some session holds a workspace, then ends itself.
    pub(crate) fn watch_touch(&self) {
        use std::sync::atomic::Ordering::SeqCst;
        if self.inner.watching.swap(true, SeqCst) {
            return;
        }
        let e = self.clone();
        let _ = std::thread::Builder::new()
            .name("touch".into())
            .spawn(move || e.sample_touch());
    }

    fn sample_touch(&self) {
        let mut last = touch_counts();
        // Tests only: a file holding a pid; each rewrite marks that app's windows touched
        // (the hardware counters can't be driven by a test). Only makes the engine
        // more careful, like the dev typist stamp.
        let dev = std::env::var_os("ANYCU_DEV_TOUCH_FILE");
        let mtime = || {
            dev.as_ref()
                .and_then(|f| std::fs::metadata(f).ok()?.modified().ok())
        };
        let mut dev_seen = mtime();
        loop {
            let every = self
                .inner
                .touch_every
                .load(std::sync::atomic::Ordering::SeqCst);
            sleep(Duration::from_millis(every.max(TOUCH_WORKING)));
            // The windows agents work in, and the ones they opened (one can have several).
            let mut wins: Vec<(i32, u32, Element)> = {
                let map = self.inner.ctx.lock().unwrap();
                map.values()
                    .map(|c| (c.pid, c.wid, c.window.clone()))
                    .collect()
            };
            {
                let owned = self.inner.owned.lock().unwrap();
                for ((pid, wid), o) in owned.iter() {
                    if !wins.iter().any(|w| w.1 == *wid) {
                        wins.push((*pid, *wid, o.win.clone()));
                    }
                }
            }
            if wins.is_empty() || every == 0 {
                self.inner
                    .watching
                    .store(false, std::sync::atomic::Ordering::SeqCst);
                return;
            }
            if mtime() != dev_seen {
                dev_seen = mtime();
                let pid = dev.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
                if let Some(pid) = pid.and_then(|p| p.trim().parse::<i32>().ok()) {
                    let mut t = self.inner.touched.lock().unwrap();
                    t.extend(wins.iter().filter(|w| w.0 == pid).map(|w| w.1));
                }
            }
            let now = touch_counts();
            let (pointer, keys) = (now.0 != last.0, now.1 != last.1);
            last = now;
            if !(pointer || keys) {
                continue;
            }
            // Only an app an agent works in is asked anything: a call to another one would fail,
            // or bring up macOS's "Allow AnyCU to control …?" while the user types there.
            let Some(front) = front_app().filter(|f| wins.iter().any(|w| w.0 == *f)) else {
                continue;
            };
            let at = anycu_input::cursor_location();
            let focused = keys
                .then(|| Element::application(front).element_attr("AXFocusedWindow"))
                .flatten();
            for (_, wid, window) in wins.iter().filter(|w| w.0 == front) {
                let in_pointer = pointer
                    && super::group_frame(window).is_some_and(|r| {
                        at.x >= r.origin.x
                            && at.x < r.origin.x + r.size.width
                            && at.y >= r.origin.y
                            && at.y < r.origin.y + r.size.height
                    });
                let in_keys = focused.as_ref().is_some_and(|f| f.same(window));
                if in_pointer || in_keys {
                    self.inner.touched.lock().unwrap().insert(*wid);
                }
            }
        }
    }

    /// Refuses a pixel action in a window the user touched since the agent last read it.
    pub(crate) fn check_untouched(&self, c: &super::Ctx) -> super::Result<()> {
        if self.inner.touched.lock().unwrap().contains(&c.wid) {
            return Err(super::EngineError::Stale(format!(
                "The user changed {} since you last looked. Nothing was done. Call get_app_state and work from what is there now.",
                c.app.name
            )));
        }
        Ok(())
    }
}

/// Whether the user holds a mouse button (a drag or selection in progress).
pub fn mouse_held() -> bool {
    (0..3).any(|b| unsafe {
        anycu_sys::CGEventSourceButtonState(anycu_sys::kCGEventSourceStateHIDSystemState, b) != 0
    })
}

/// Waits until the user isn't typing or holding the mouse. Returns how long
/// it waited, or `None` if they kept going for `max`. Typing is seen two ways:
/// the hardware keyboard's idle time, and the text of the user's focused field
/// (`watch`) holding still, which also catches typing that doesn't come from
/// the hardware (dictation, remote input, synthesized keys).
pub fn wait_for_pause(max: Duration, watch: Option<&Element>) -> Option<Duration> {
    let started = Instant::now();
    let read = |e: &Element| e.str_attr("AXValue");
    let mut last = watch.map(read);
    let mut changed_at = started - PAUSE;
    loop {
        if let Some(w) = watch {
            let now = Some(read(w));
            if now != last {
                last = now;
                changed_at = Instant::now();
            }
        }
        let idle = keyboard_idle();
        if idle >= PAUSE && !mouse_held() && changed_at.elapsed() >= PAUSE {
            return Some(started.elapsed());
        }
        if started.elapsed() > max {
            return None;
        }
        sleep(Duration::from_millis(30));
    }
}

/// An app's keyboard focus: key window, main window, focused element and
/// its caret/selection.
#[derive(Clone, Default)]
pub struct Focus {
    pub window: Option<Element>,
    pub main: Option<Element>,
    pub element: Option<Element>,
    pub range: Option<(usize, usize)>,
    /// The focused field's text when read (the caret is put back only if the
    /// text is still the same).
    pub value: Option<String>,
    /// The app's focused element couldn't be read (an error, not "nothing has
    /// focus"): `element` is `None` but something may have focus.
    pub unreadable: bool,
}

pub fn read_focus(pid: i32) -> Focus {
    let app = Element::application(pid);
    let (element, unreadable) = match app.attr("AXFocusedUIElement") {
        Ok(Some(Value::Element(e))) => (Some(e), false),
        Ok(_) => (None, false),
        Err(_) => (None, true),
    };
    let range = element
        .as_ref()
        .and_then(|e| match e.attr("AXSelectedTextRange").ok().flatten() {
            Some(Value::Range { location, length }) if location >= 0 && length >= 0 => {
                Some((location as usize, length as usize))
            }
            _ => None,
        });
    let value = element.as_ref().and_then(|e| e.str_attr("AXValue"));
    Focus {
        window: app.element_attr("AXFocusedWindow"),
        main: app.element_attr("AXMainWindow"),
        element,
        range,
        value,
        unreadable,
    }
}

/// Whether `el` is (in) the window `win`: the window itself, a sheet on it,
/// its parent window (when `win` is a sheet), or something inside them. Excel's editor in a
/// cell has neither a window nor a parent: see `drawn_in`.
pub fn in_window(el: &Element, win: &Element) -> bool {
    if el.same(win) {
        return true;
    }
    let parent_of_win = win
        .element_attr("AXParent")
        .filter(|p| p.str_attr("AXRole").as_deref() == Some("AXWindow"));
    let matches = |x: &Element| x.same(win) || parent_of_win.as_ref().is_some_and(|p| x.same(p));
    if let Some(w) = el.element_attr("AXWindow") {
        if matches(&w) {
            return true;
        }
        if let Some(pw) = w.element_attr("AXParent")
            && matches(&pw)
        {
            return true;
        }
    }
    let mut cur = el.clone();
    for _ in 0..40 {
        match cur.element_attr("AXParent") {
            Some(p) => {
                if matches(&p) {
                    return true;
                }
                if p.str_attr("AXRole").as_deref() == Some("AXApplication") {
                    return false;
                }
                cur = p;
            }
            None => return cur.same(el) && drawn_in(el, win),
        }
    }
    false
}

/// Whether `el`, an element that says it has neither a window nor a parent (Excel's editor in a
/// cell, seen 2026-12-26), is drawn in the window `win`: by the window id macOS gives for both
/// (private call), and only while it has the app's keyboard focus: an editor that was closed may
/// keep its last id. An attribute that couldn't be read, or no id, is a no.
fn drawn_in(el: &Element, win: &Element) -> bool {
    stands_alone(el)
        && same_window_id(el.window_id(), win.window_id())
        && el
            .pid()
            .and_then(|pid| Element::application(pid).element_attr("AXFocusedUIElement"))
            .is_some_and(|f| f.same(el))
}

/// Whether `el` says it has neither a parent nor a window. An attribute that couldn't be read is a no.
pub fn stands_alone(el: &Element) -> bool {
    let has_none = |name: &str| matches!(el.attr(name), Ok(None));
    has_none("AXParent") && has_none("AXWindow")
}

fn same_window_id(a: Option<u32>, b: Option<u32>) -> bool {
    a.is_some() && a == b
}

/// Apps with one entry for all their windows. In Excel a formula can point into another workbook,
/// so a click or key there, while a cell is being edited, goes into that entry or ends it.
const ONE_ENTRY: [&str; 1] = ["com.microsoft.Excel"];

pub fn one_entry(bundle: &str) -> bool {
    ONE_ENTRY.iter().any(|b| b.eq_ignore_ascii_case(bundle))
}

/// Whether `focused`, the element with the app's keyboard focus, is an entry being typed in
/// another window than `win` (`None`: in any), in an app with one entry for all its windows.
/// By its role: Excel's grid has a text selection too, with nothing being entered.
pub fn entry_elsewhere(bundle: &str, focused: &Element, win: Option<&Element>) -> bool {
    one_entry(bundle)
        && focused.str_attr("AXRole").is_some_and(|r| is_text_role(&r))
        && !win.is_some_and(|w| in_window(focused, w))
}

/// Gives keyboard focus back: the window that was key, the main window, the
/// focused element and its caret. Returns whether the key window is back.
pub fn restore(pid: i32, f: &Focus) -> bool {
    let Some(win) = &f.window else { return true };
    if let Some(wid) = win.window_id() {
        let _ = skylight::focus_without_raise(pid, wid);
    }
    if let Some(m) = &f.main
        && m.bool_attr("AXMain") == Some(false)
    {
        let _ = m.set_bool("AXMain", true);
    }
    if let Some(e) = &f.element {
        if e.bool_attr("AXFocused") == Some(false) {
            let _ = e.set_bool("AXFocused", true);
        }
        if let Some((loc, len)) = f.range
            && e.str_attr("AXValue") == f.value
        {
            let _ = e.set_range("AXSelectedTextRange", loc, len);
        }
    }
    // Check (briefly) that the app's key window is the user's again.
    let deadline = Instant::now() + Duration::from_millis(150);
    loop {
        let now = Element::application(pid).element_attr("AXFocusedWindow");
        if now.as_ref().is_some_and(|n| n.same(win)) {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        sleep(Duration::from_millis(10));
    }
}

/// Whether `el` is a tab in a browser's tab strip.
pub fn is_tab(el: &Element) -> bool {
    let role = el.str_attr("AXRole").unwrap_or_default();
    let sub = el.str_attr("AXSubrole").unwrap_or_default();
    if role == "AXTab" || sub == "AXTabButton" {
        return true;
    }
    if role != "AXRadioButton" {
        return false;
    }
    let mut cur = el.clone();
    for _ in 0..3 {
        let Some(p) = cur.element_attr("AXParent") else {
            return false;
        };
        let r = p.str_attr("AXRole").unwrap_or_default();
        if r == "AXTabGroup" {
            return true;
        }
        if r == "AXWebArea" || r == "AXWindow" {
            return false;
        }
        cur = p;
    }
    false
}

/// Keys that switch, open or close tabs or windows in a browser (they would
/// change what the user is looking at in their window).
pub fn switches_tabs(flags: u64, key: u16) -> bool {
    use anycu_sys::{
        kCGEventFlagMaskAlternate as ALT, kCGEventFlagMaskCommand as CMD,
        kCGEventFlagMaskControl as CTRL, kCGEventFlagMaskShift as SHIFT,
    };
    let m = flags & (CMD | ALT | CTRL | SHIFT);
    let ch = anycu_input::key_char(key);
    const TAB: u16 = 48;
    const LEFT: u16 = 123;
    const RIGHT: u16 = 124;
    // ctrl+Tab, ctrl+shift+Tab: next/previous tab.
    if key == TAB && m & CTRL != 0 {
        return true;
    }
    if m & CMD == 0 {
        return false;
    }
    // cmd+1…9 select a tab; cmd+T/W/N new tab, close, new window;
    // cmd+shift+[ ] and cmd+option+←/→ previous/next tab; cmd+shift+T reopen.
    matches!(ch, Some('1'..='9' | 't' | 'w' | 'n' | '[' | ']'))
        || (m & ALT != 0 && (key == LEFT || key == RIGHT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splices_in_utf16_units() {
        // No range: append.
        assert_eq!(splice_utf16("abc", None, "X").as_deref(), Some("abcX"));
        // Caret, replace a range.
        assert_eq!(
            splice_utf16("abc", Some((1, 0)), "X").as_deref(),
            Some("aXbc")
        );
        assert_eq!(
            splice_utf16("abc", Some((1, 2)), "X").as_deref(),
            Some("aX")
        );
        assert_eq!(
            splice_utf16("", Some((0, 0)), "Ann").as_deref(),
            Some("Ann")
        );
        // Accents and emoji count in UTF-16 units (é is 1, 😀 is 2).
        assert_eq!(
            splice_utf16("é😀z", Some((3, 0)), "-").as_deref(),
            Some("é😀-z")
        );
        assert_eq!(
            splice_utf16("é😀z", Some((1, 2)), "o").as_deref(),
            Some("éoz")
        );
        assert_eq!(
            splice_utf16("a😀", Some((3, 0)), "b").as_deref(),
            Some("a😀b")
        );
        // A range inside a surrogate pair isn't a caret position: append.
        assert_eq!(
            splice_utf16("a😀", Some((2, 0)), "b").as_deref(),
            Some("a😀b")
        );
        // Past the end: unknown.
        assert_eq!(splice_utf16("abc", Some((4, 0)), "X"), None);
        assert_eq!(splice_utf16("abc", Some((2, 5)), "X"), None);
        assert_eq!(splice_utf16("abc", Some((usize::MAX, 2)), "X"), None);
    }

    #[test]
    fn only_excel_has_one_entry_for_all_its_windows() {
        assert!(one_entry("com.microsoft.Excel") && one_entry("com.microsoft.excel"));
        for other in ["com.apple.iWork.Numbers", "com.microsoft.Word", ""] {
            assert!(!one_entry(other), "{other}");
        }
        // A focus that can't be read (no such process) blocks nothing, nor does Excel's grid.
        let gone = Element::application(2_000_000_004);
        assert!(!entry_elsewhere("com.microsoft.Excel", &gone, None));
        assert!(is_text_role("AXTextArea") && !is_text_role("AXLayoutArea"));
    }

    #[test]
    fn a_window_id_counts_only_when_both_are_known_and_equal() {
        assert!(same_window_id(Some(7), Some(7)));
        assert!(!same_window_id(Some(7), Some(8)));
        assert!(!same_window_id(None, Some(7)));
        assert!(!same_window_id(Some(7), None));
        assert!(!same_window_id(None, None));
        // An element that can't be read (no such process) is in no window.
        let gone = Element::application(2_000_000_004);
        let win = Element::application(2_000_000_005);
        assert!(!drawn_in(&gone, &win) && !in_window(&gone, &win));
    }

    #[test]
    fn normalizes_line_breaks() {
        assert_eq!(normalize_breaks("a\r\nb"), "a\nb");
        assert_eq!(normalize_breaks("a\rb"), "a\nb");
        assert_eq!(normalize_breaks("a\u{2028}b\u{2029}c"), "a\nb\nc");
        assert_eq!(normalize_breaks("a\n\r\n\rb"), "a\n\n\nb");
        assert_eq!(normalize_breaks("plain"), "plain");
    }

    #[test]
    fn tab_keys() {
        use anycu_sys::{kCGEventFlagMaskCommand as CMD, kCGEventFlagMaskControl as CTRL};
        let k = |s: &str| anycu_input::KeyCombo::parse(s).unwrap();
        for s in [
            "cmd+t",
            "cmd+w",
            "cmd+2",
            "ctrl+tab",
            "cmd+shift+]",
            "cmd+option+right",
        ] {
            let c = k(s);
            assert!(switches_tabs(c.flags, c.key), "{s}");
        }
        for s in ["cmd+c", "Return", "tab", "cmd+l", "cmd+a"] {
            let c = k(s);
            assert!(!switches_tabs(c.flags, c.key), "{s}");
        }
        let _ = (CMD, CTRL);
    }
}
