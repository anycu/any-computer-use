//! Background input: events are posted to one process (`CGEventPostToPid`),
//! never to the global HID stream, so the user's cursor and front app stay put.
//!
//! Scope: plain per-pid posting. Focus-without-raise (SkyLight) for apps
//! that ignore input while inactive comes next.

pub mod skylight;

use anycu_sys::*;
use std::fmt;
use std::thread::sleep;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    UnknownKey(String),
    EventCreation,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKey(k) => write!(f, "unknown key \"{k}\""),
            Self::EventCreation => write!(f, "could not create the input event"),
        }
    }
}

impl std::error::Error for InputError {}

struct Event(CGEventRef);

impl Event {
    fn new(r: CGEventRef) -> Result<Self, InputError> {
        if r.is_null() {
            Err(InputError::EventCreation)
        } else {
            Ok(Self(r))
        }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0 as CFTypeRef) }
    }
}

struct Source(CGEventSourceRef);

impl Source {
    /// A private event source: our events never merge with the user's live
    /// modifier state, and theirs never leak into ours.
    fn private() -> Self {
        Self(unsafe { CGEventSourceCreate(kCGEventSourceStatePrivate) })
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0 as CFTypeRef) }
        }
    }
}

/// Keyboard route: SkyLight with an authentication message (accepted by
/// Chromium) unless `ANYCU_PUBLIC_KEYS=1`, then `CGEventPostToPid`.
fn post_key(pid: i32, ev: CGEventRef) {
    static PUBLIC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *PUBLIC
        .get_or_init(|| std::env::var("ANYCU_PUBLIC_KEYS").is_ok_and(|v| !v.is_empty() && v != "0"))
    {
        unsafe { CGEventPostToPid(pid, ev) };
    } else {
        skylight::post_key(pid, ev);
    }
}

/// Small gap between events so apps process them in order.
const GAP: Duration = Duration::from_millis(2);

/// Types text into the process's focused text field. Works for any Unicode
/// text, independent of keyboard layout: up to 20 characters per key event,
/// which text views insert whole (fast, and in order with later actions).
pub fn type_text(pid: i32, text: &str) -> Result<(), InputError> {
    let units: Vec<u16> = text.encode_utf16().collect();
    // CGEventKeyboardSetUnicodeString accepts at most 20 UTF-16 units per event.
    post_unicode(pid, units.chunks(20).map(|c| (0, c.to_vec())))
}

/// Types text one key per character, for apps that read keys rather than text
/// (Calculator, games, custom views read only the first character of an event).
/// Plain ASCII letters and digits also carry their US key code.
pub fn type_keys(pid: i32, text: &str) -> Result<(), InputError> {
    let mut buf = [0u16; 2];
    let events: Vec<(CGKeyCode, Vec<u16>)> = text
        .chars()
        .map(|ch| {
            let code = if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
                char_keycode(ch).unwrap_or(0)
            } else {
                0
            };
            (code, ch.encode_utf16(&mut buf).to_vec())
        })
        .collect();
    post_unicode(pid, events.into_iter())
}

fn post_unicode(
    pid: i32,
    events: impl Iterator<Item = (CGKeyCode, Vec<u16>)>,
) -> Result<(), InputError> {
    let src = Source::private();
    for (code, units) in events {
        for down in [true, false] {
            let ev = Event::new(unsafe { CGEventCreateKeyboardEvent(src.0, code, down) })?;
            unsafe {
                CGEventSetFlags(ev.0, 0);
                CGEventKeyboardSetUnicodeString(ev.0, units.len(), units.as_ptr());
                post_key(pid, ev.0);
            }
        }
        sleep(GAP);
    }
    Ok(())
}

/// A key with modifiers, parsed from forms like `cmd+shift+s`, `Return`, `ctrl+Tab`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCombo {
    pub key: CGKeyCode,
    pub flags: u64,
}

impl KeyCombo {
    pub fn parse(spec: &str) -> Result<Self, InputError> {
        let mut flags = 0u64;
        let mut key = None;
        for part in spec.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "cmd" | "command" | "super" | "meta" => flags |= kCGEventFlagMaskCommand,
                "shift" => flags |= kCGEventFlagMaskShift,
                "alt" | "option" | "opt" => flags |= kCGEventFlagMaskAlternate,
                "ctrl" | "control" => flags |= kCGEventFlagMaskControl,
                other => {
                    key = Some(
                        keycode(other).ok_or_else(|| InputError::UnknownKey(part.to_string()))?,
                    )
                }
            }
        }
        let key = key.ok_or_else(|| InputError::UnknownKey(spec.to_string()))?;
        Ok(Self { key, flags })
    }
}

/// Presses and releases a key combination in the process.
pub fn press_key(pid: i32, combo: KeyCombo) -> Result<(), InputError> {
    press_key_for(pid, combo, Duration::ZERO)
}

/// `press_key` with the key held down for `hold` between press and release.
/// Both events are made before the press goes out, so the release always follows.
/// shortcut: no auto-repeat key-downs while held (a real held key repeats); add
/// them if an app needs repeats rather than a long press.
pub fn press_key_for(pid: i32, combo: KeyCombo, hold: Duration) -> Result<(), InputError> {
    let src = Source::private();
    let down = Event::new(unsafe { CGEventCreateKeyboardEvent(src.0, combo.key, true) })?;
    let up = Event::new(unsafe { CGEventCreateKeyboardEvent(src.0, combo.key, false) })?;
    for (ev, wait) in [(down, hold.max(GAP)), (up, GAP)] {
        unsafe {
            CGEventSetFlags(ev.0, combo.flags);
            post_key(pid, ev.0);
        }
        sleep(wait);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

/// Clicks at a screen point inside a window of the process. The real cursor
/// does not move. `window_id` lets the app route the event without being frontmost.
pub fn click(
    pid: i32,
    window_id: Option<u32>,
    at: CGPoint,
    button: Button,
    count: u8,
) -> Result<(), InputError> {
    let src = Source::private();
    let (down_t, up_t, btn) = match button {
        Button::Left => (kCGEventLeftMouseDown, kCGEventLeftMouseUp, 0),
        Button::Right => (kCGEventRightMouseDown, kCGEventRightMouseUp, 1),
    };
    for n in 1..=count.max(1) {
        for ty in [down_t, up_t] {
            let ev = Event::new(unsafe { CGEventCreateMouseEvent(src.0, ty, at, btn) })?;
            unsafe {
                CGEventSetIntegerValueField(ev.0, kCGMouseEventClickState, n as i64);
                if let Some(w) = window_id {
                    CGEventSetIntegerValueField(
                        ev.0,
                        kCGMouseEventWindowUnderMousePointer,
                        w as i64,
                    );
                    CGEventSetIntegerValueField(
                        ev.0,
                        kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent,
                        w as i64,
                    );
                }
                CGEventPostToPid(pid, ev.0);
            }
            sleep(GAP);
        }
    }
    Ok(())
}

/// The user's real cursor position (for parity checks).
pub fn cursor_location() -> CGPoint {
    unsafe {
        let ev = CGEventCreate(std::ptr::null_mut());
        if ev.is_null() {
            return CGPoint::default();
        }
        let p = CGEventGetLocation(ev);
        CFRelease(ev as CFTypeRef);
        p
    }
}

/// Frames of the active displays, in global points.
pub fn displays() -> Vec<CGRect> {
    let mut ids = [0u32; 16];
    let mut n = 0u32;
    unsafe {
        if CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) != 0 {
            return Vec::new();
        }
        ids[..n as usize]
            .iter()
            .map(|d| CGDisplayBounds(*d))
            .collect()
    }
}

/// Owner pid of the frontmost normal (layer 0) on-screen window: the app the
/// user is working in. Uses the window server's front-to-back order, so it is
/// always current and needs no permission or run loop. `active` is the app macOS
/// reports as active: this process's own windows count only when that is this process.
pub fn front_window_owner(active: Option<i32>) -> Option<i32> {
    front_owner(&windows_by_layer(), std::process::id() as i32, active)
}

/// The rule of `front_window_owner`, over (owner, layer) of the windows front to back. A process that
/// works in other apps may lay a window of its own over theirs (a drawn cursor): the user is in the app below it.
fn front_owner(windows: &[(i32, i64)], us: i32, active: Option<i32>) -> Option<i32> {
    windows
        .iter()
        .find(|(pid, layer)| *layer == 0 && (*pid != us || active == Some(us)))
        .map(|(pid, _)| *pid)
}

/// Owner pids of the normal on-screen windows, front to back, one per window.
pub fn window_owners() -> Vec<i32> {
    windows_by_layer()
        .into_iter()
        .filter(|(_, layer)| *layer == 0)
        .map(|(pid, _)| pid)
        .collect()
}

/// Whether process `pid` has a menu on the screen: a window at the level of pop-up menus. Such a menu
/// takes every key the user types, whatever app they are in; one a web page draws itself takes none.
pub fn menu_on_screen(pid: i32) -> bool {
    windows_by_layer().contains(&(pid, 101))
}

/// Whether window `wid` is on the screen, covered or not: false on a desktop that isn't showing (the
/// user is in a full-screen app, say), minimized, or of a hidden app. `None`: the window server
/// knows no such window.
pub fn on_screen(wid: u32) -> Option<bool> {
    unsafe {
        let list = CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, wid);
        if !list.is_null() {
            let shown = (CFArrayGetCount(list) > 0).then(|| {
                let v = CFDictionaryGetValue(CFArrayGetValueAtIndex(list, 0), kCGWindowIsOnscreen);
                !v.is_null() && CFGetTypeID(v) == CFBooleanGetTypeID() && CFBooleanGetValue(v) != 0
            });
            CFRelease(list);
            if shown.is_some() {
                return shown;
            }
        }
    }
    // That answer is empty for a minimized window and for the windows of a hidden app (measured,
    // macOS 27.3); the list of all windows still has them (about 3 ms for 150 windows).
    listed_windows(kCGWindowListOptionAll)
        .iter()
        .any(|(_, _, id)| *id == wid)
        .then_some(false)
}

/// Window-server ids of process `pid`'s normal (layer 0) windows that are on the screen, covered or
/// not, front to back.
pub fn windows_on_screen(pid: i32) -> Vec<u32> {
    listed_windows(ON_SCREEN)
        .into_iter()
        .filter(|(owner, layer, _)| *owner == pid && *layer == 0)
        .map(|(_, _, id)| id)
        .collect()
}

/// (Owner pid, layer) of every on-screen window, front to back.
fn windows_by_layer() -> Vec<(i32, i64)> {
    listed_windows(ON_SCREEN)
        .into_iter()
        .map(|(pid, layer, _)| (pid, layer))
        .collect()
}

const ON_SCREEN: u32 = kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements;

/// (Owner pid, layer, window-server id) of every window `option` lists, front to back.
fn listed_windows(option: u32) -> Vec<(i32, i64, u32)> {
    unsafe {
        let list = CGWindowListCopyWindowInfo(option, 0);
        if list.is_null() {
            return Vec::new();
        }
        let mut found = Vec::new();
        for i in 0..CFArrayGetCount(list) {
            let d = CFArrayGetValueAtIndex(list, i);
            let (mut layer, mut pid, mut id) = (-1i64, 0i64, 0i64);
            let l = CFDictionaryGetValue(d, kCGWindowLayer);
            let p = CFDictionaryGetValue(d, kCGWindowOwnerPID);
            let n = CFDictionaryGetValue(d, kCGWindowNumber);
            if l.is_null() || p.is_null() || n.is_null() {
                continue;
            }
            CFNumberGetValue(
                l,
                kCFNumberSInt64Type,
                &mut layer as *mut _ as *mut std::ffi::c_void,
            );
            CFNumberGetValue(
                p,
                kCFNumberSInt64Type,
                &mut pid as *mut _ as *mut std::ffi::c_void,
            );
            CFNumberGetValue(
                n,
                kCFNumberSInt64Type,
                &mut id as *mut _ as *mut std::ffi::c_void,
            );
            found.push((pid as i32, layer, id as u32));
        }
        CFRelease(list);
        found
    }
}

/// True while the Mac's screen is locked (or the session is not on the console).
pub fn screen_locked() -> bool {
    unsafe {
        let d = CGSessionCopyCurrentDictionary();
        if d.is_null() {
            return true;
        }
        let key = CFStringCreateWithBytes(
            std::ptr::null(),
            b"CGSSessionScreenIsLocked".as_ptr(),
            24,
            kCFStringEncodingUTF8,
            0,
        );
        let v = CFDictionaryGetValue(d, key);
        let locked =
            !v.is_null() && CFGetTypeID(v) == CFBooleanGetTypeID() && CFBooleanGetValue(v) != 0;
        CFRelease(key);
        CFRelease(d);
        locked
    }
}

/// US-ANSI virtual key codes for named and single-character keys.
pub fn keycode(name: &str) -> Option<CGKeyCode> {
    let n = name.to_ascii_lowercase();
    let code = match n.as_str() {
        "return" | "enter" => 36,
        "tab" => 48,
        "space" => 49,
        "delete" | "backspace" => 51,
        "escape" | "esc" => 53,
        "forwarddelete" | "del" => 117,
        "home" => 115,
        "end" => 119,
        "pageup" => 116,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        s if s.chars().count() == 1 => return char_keycode(s.chars().next()?),
        _ => return None,
    };
    Some(code)
}

/// The character `code` types with the keyboard layout in use now (an app reads key
/// events with that layout, so on AZERTY the US "a" key types "q"). `None` if unknown.
pub fn layout_char(code: CGKeyCode) -> Option<char> {
    let src = Source::private();
    let ev = Event::new(unsafe { CGEventCreateKeyboardEvent(src.0, code, true) }).ok()?;
    let mut buf = [0u16; 4];
    let mut n = 0usize;
    unsafe { CGEventKeyboardGetUnicodeString(ev.0, buf.len(), &mut n, buf.as_mut_ptr()) };
    char::decode_utf16(buf[..n.min(4)].iter().copied())
        .next()?
        .ok()
        .map(|c| c.to_ascii_lowercase())
}

/// The character a US-ANSI key code types, for matching menu key equivalents.
pub fn key_char(code: CGKeyCode) -> Option<char> {
    "abcdefghijklmnopqrstuvwxyz0123456789=-][';\\,./`"
        .chars()
        .find(|c| char_keycode(*c) == Some(code))
}

fn char_keycode(c: char) -> Option<CGKeyCode> {
    Some(match c {
        'a' => 0,
        's' => 1,
        'd' => 2,
        'f' => 3,
        'h' => 4,
        'g' => 5,
        'z' => 6,
        'x' => 7,
        'c' => 8,
        'v' => 9,
        'b' => 11,
        'q' => 12,
        'w' => 13,
        'e' => 14,
        'r' => 15,
        'y' => 16,
        't' => 17,
        '1' => 18,
        '2' => 19,
        '3' => 20,
        '4' => 21,
        '6' => 22,
        '5' => 23,
        '=' => 24,
        '9' => 25,
        '7' => 26,
        '-' => 27,
        '8' => 28,
        '0' => 29,
        ']' => 30,
        'o' => 31,
        'u' => 32,
        '[' => 33,
        'i' => 34,
        'p' => 35,
        'l' => 37,
        'j' => 38,
        '\'' => 39,
        'k' => 40,
        ';' => 41,
        '\\' => 42,
        ',' => 43,
        '/' => 44,
        'n' => 45,
        'm' => 46,
        '.' => 47,
        '`' => 50,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_window_over_another_apps_is_not_the_front_one() {
        let (us, app, other) = (1, 2, 3);
        // Our overlay on the user's window, a menu bar item and a floating panel above both.
        let list = [(9, 25), (us, 3), (us, 0), (app, 0), (other, 0)];
        assert_eq!(front_owner(&list, us, Some(app)), Some(app));
        assert_eq!(front_owner(&list, us, None), Some(app));
        // Our own window (settings) in front, as the active app.
        assert_eq!(front_owner(&list, us, Some(us)), Some(us));
        // Without a window of ours: the frontmost one, whatever macOS says is active.
        assert_eq!(front_owner(&list[3..], us, Some(other)), Some(app));
        assert_eq!(front_owner(&[(us, 0)], us, Some(app)), None);
    }

    #[test]
    fn parses_combos() {
        assert_eq!(
            KeyCombo::parse("cmd+s").unwrap(),
            KeyCombo {
                key: 1,
                flags: kCGEventFlagMaskCommand
            }
        );
        assert_eq!(
            KeyCombo::parse("Cmd+Shift+Z").unwrap(),
            KeyCombo {
                key: 6,
                flags: kCGEventFlagMaskCommand | kCGEventFlagMaskShift
            }
        );
        assert_eq!(KeyCombo::parse("Return").unwrap().key, 36);
        assert!(KeyCombo::parse("cmd+").is_err());
        assert!(KeyCombo::parse("hyper").is_err());
    }
}
