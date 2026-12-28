//! Private SkyLight paths for background pointer input.
//!
//! Plain `CGEventPostToPid` mouse events are ignored by inactive AppKit windows
//! and filtered by Chromium. This module:
//! 1. makes the target window AppKit-key **without raising it or activating the
//!    app** (a 248-byte focus record via `SLPSPostEventRecordTo`), and
//! 2. posts a stamped mouse sequence through `SLEventPostToPid`: a `mouseMoved`
//!    primer, an off-screen (-1,-1) primer click for Chromium's user-activation
//!    gate, then the real down/up pair.
//!
//! Technique credits (both MIT): yabai's focus-without-raise
//! (github.com/koekeishiya/yabai) and Cua Driver's SkyLight click recipe
//! (github.com/trycua/cua). See THIRD_PARTY_NOTICES.md. Everything here is
//! resolved at runtime with `dlsym`; when a symbol is missing the caller falls
//! back to public APIs.

use anycu_sys::*;
use std::ffi::{c_int, c_void};
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::Duration;

const RTLD_LAZY: c_int = 0x1;
const RTLD_GLOBAL: c_int = 0x8;
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

type PostToPidFn = unsafe extern "C" fn(i32, CGEventRef);
type SetIntFieldFn = unsafe extern "C" fn(CGEventRef, u32, i64);
type SetWindowLocFn = unsafe extern "C" fn(CGEventRef, f64, f64);
type SetAuthMsgFn = unsafe extern "C" fn(CGEventRef, *mut c_void);
type PostEventRecordToFn = unsafe extern "C" fn(*const c_void, *const u8) -> i32;
type GetProcessForPidFn = unsafe extern "C" fn(i32, *mut c_void) -> i32;
type MainConnectionFn = unsafe extern "C" fn() -> u32;
type GetWindowOwnerFn = unsafe extern "C" fn(u32, u32, *mut u32) -> i32;
type GetConnectionPsnFn = unsafe extern "C" fn(u32, *mut c_void) -> i32;
type AuthFactoryFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, c_int, u32) -> *mut c_void;

struct Syms {
    post_to_pid: Option<PostToPidFn>,
    set_int_field: Option<SetIntFieldFn>,
    set_window_loc: Option<SetWindowLocFn>,
    set_auth_msg: Option<SetAuthMsgFn>,
    post_event_record_to: Option<PostEventRecordToFn>,
    get_process_for_pid: Option<GetProcessForPidFn>,
    main_connection: Option<MainConnectionFn>,
    get_window_owner: Option<GetWindowOwnerFn>,
    get_connection_psn: Option<GetConnectionPsnFn>,
}

fn syms() -> &'static Syms {
    static SYMS: OnceLock<Syms> = OnceLock::new();
    SYMS.get_or_init(|| unsafe {
        dlopen(
            c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight".as_ptr(),
            RTLD_LAZY | RTLD_GLOBAL,
        );
        fn find<T: Copy>(name: &std::ffi::CStr) -> Option<T> {
            let p = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
            (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
        }
        Syms {
            post_to_pid: find(c"SLEventPostToPid"),
            set_int_field: find(c"SLEventSetIntegerValueField"),
            set_window_loc: find(c"CGEventSetWindowLocation"),
            set_auth_msg: find(c"SLEventSetAuthenticationMessage"),
            post_event_record_to: find(c"SLPSPostEventRecordTo"),
            get_process_for_pid: find(c"GetProcessForPID"),
            main_connection: find(c"SLSMainConnectionID").or_else(|| find(c"CGSMainConnectionID")),
            get_window_owner: find(c"SLSGetWindowOwner"),
            get_connection_psn: find(c"SLSGetConnectionPSN"),
        }
    })
}

/// Which private paths resolved on this macOS version.
#[derive(Debug, Clone, Copy)]
pub struct Availability {
    pub post_to_pid: bool,
    pub focus_without_raise: bool,
    pub window_location: bool,
    pub auth_message: bool,
}

pub fn availability() -> Availability {
    let s = syms();
    Availability {
        post_to_pid: s.post_to_pid.is_some() && s.set_int_field.is_some(),
        focus_without_raise: s.post_event_record_to.is_some()
            && (s.get_process_for_pid.is_some() || s.get_connection_psn.is_some()),
        window_location: s.set_window_loc.is_some(),
        auth_message: s.set_auth_msg.is_some(),
    }
}

/// 8-byte ProcessSerialNumber of the process that owns `wid`.
fn psn_for_window(pid: i32, wid: u32) -> Option<[u8; 8]> {
    let s = syms();
    let mut psn = [0u8; 8];
    if let (Some(main), Some(owner), Some(conn_psn)) =
        (s.main_connection, s.get_window_owner, s.get_connection_psn)
    {
        let mut cid = 0u32;
        unsafe {
            if owner(main(), wid, &mut cid) == 0
                && cid != 0
                && conn_psn(cid, psn.as_mut_ptr() as *mut c_void) == 0
            {
                return Some(psn);
            }
        }
    }
    let get = s.get_process_for_pid?;
    (unsafe { get(pid, psn.as_mut_ptr() as *mut c_void) } == 0).then_some(psn)
}

fn focus_record(wid: u32, focus: bool) -> [u8; 0xF8] {
    let mut buf = [0u8; 0xF8];
    buf[0x04] = 0xF8;
    buf[0x08] = 0x0D;
    buf[0x3C..0x40].copy_from_slice(&wid.to_le_bytes());
    buf[0x8A] = if focus { 0x01 } else { 0x02 };
    buf
}

/// Makes `wid` the key window of its app for event routing, without raising
/// it, activating the app, or changing Spaces. The user's front app keeps
/// keyboard focus (we deliberately do not post a defocus record to it).
///
/// Returns `Err(code)` from WindowServer; 1002 means this process is not a
/// bundled app (run it from the signed app bundle).
pub fn focus_without_raise(pid: i32, wid: u32) -> Result<(), i32> {
    let s = syms();
    let post = s.post_event_record_to.ok_or(-1)?;
    let psn = psn_for_window(pid, wid).ok_or(-2)?;
    let rec = focus_record(wid, true);
    match unsafe { post(psn.as_ptr() as *const c_void, rec.as_ptr()) } {
        0 => {
            // Let AppKit update key-window routing before events arrive.
            sleep(Duration::from_millis(50));
            Ok(())
        }
        e => Err(e),
    }
}

/// Undo `focus_without_raise` for `wid` (resign key status in its app).
pub fn unfocus(pid: i32, wid: u32) -> Result<(), i32> {
    let s = syms();
    let post = s.post_event_record_to.ok_or(-1)?;
    let psn = psn_for_window(pid, wid).ok_or(-2)?;
    let rec = focus_record(wid, false);
    match unsafe { post(psn.as_ptr() as *const c_void, rec.as_ptr()) } {
        0 => Ok(()),
        e => Err(e),
    }
}

fn macos_major() -> u32 {
    static V: OnceLock<u32> = OnceLock::new();
    *V.get_or_init(|| {
        let mut buf = [0u8; 32];
        let mut len = buf.len();
        let ok = unsafe {
            sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                buf.as_mut_ptr() as *mut c_void,
                &mut len,
                std::ptr::null(),
                0,
            )
        } == 0;
        if !ok {
            return 0;
        }
        String::from_utf8_lossy(&buf[..len.saturating_sub(1)])
            .split('.')
            .next()
            .and_then(|m| m.parse().ok())
            .unwrap_or(0)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Move,
    Down,
    Up,
}

struct Step {
    kind: Kind,
    at: CGPoint,
    stamp: CGPoint,
    phase: i64,
    click_state: i64,
    delay_ms: u64,
}

/// Maps a screen point to the window-location stamp this macOS expects.
struct Stamper {
    origin: CGPoint,
    local: bool,
}

impl Stamper {
    fn new(window_origin: CGPoint) -> Self {
        // macOS 27+ reads the stamp as window-local; earlier releases as screen.
        Self {
            origin: window_origin,
            local: macos_major() >= 27,
        }
    }
    fn stamp(&self, p: CGPoint) -> CGPoint {
        if p.x < 0.0 && p.y < 0.0 {
            return p; // off-screen primer stays (-1,-1)
        }
        if self.local {
            CGPoint {
                x: p.x - self.origin.x,
                y: p.y - self.origin.y,
            }
        } else {
            p
        }
    }
}

/// Whether a window should get the off-screen primer click now. Two primers
/// within the double-click interval read as a double-click on the window's
/// title bar (the primer lands just outside its corner), which zooms the
/// window. One primer is enough for the window to accept input for a while.
fn primer_due(pid: i32, wid: u32) -> bool {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Instant;
    static LAST: OnceLock<Mutex<HashMap<(i32, u32), Instant>>> = OnceLock::new();
    let mut last = LAST.get_or_init(Default::default).lock().unwrap();
    let now = Instant::now();
    last.retain(|_, t| now.duration_since(*t) < Duration::from_secs(5));
    if last
        .get(&(pid, wid))
        .is_some_and(|t| now.duration_since(*t) < Duration::from_millis(900))
    {
        return false;
    }
    last.insert((pid, wid), now);
    true
}

/// The system's double-click interval (Mouse settings), capped.
fn double_click_interval() -> Duration {
    static D: OnceLock<Duration> = OnceLock::new();
    *D.get_or_init(|| {
        let out = std::process::Command::new("/usr/bin/defaults")
            .args(["read", "-g", "com.apple.mouse.doubleClickThreshold"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.5);
        Duration::from_secs_f64(out.clamp(0.15, 1.5))
    })
}

type LastClick = std::sync::Mutex<Option<(i32, CGPoint, std::time::Instant)>>;
static LAST_CLICK: OnceLock<LastClick> = OnceLock::new();

/// Waits (without recording a click) until a single click at `at` can't be
/// read as a double-click with the previous one. Callers that borrow the
/// user's keyboard focus call this first, so the wait doesn't hold it.
pub fn wait_click_spacing(pid: i32, at: CGPoint, count: u8) {
    let gap = {
        let last = LAST_CLICK.get_or_init(Default::default).lock().unwrap();
        spacing_needed(&last, pid, at, count)
    };
    if let Some(g) = gap {
        sleep(g);
    }
}

fn spacing_needed(
    last: &Option<(i32, CGPoint, std::time::Instant)>,
    pid: i32,
    at: CGPoint,
    count: u8,
) -> Option<Duration> {
    if count == 1
        && let Some((p, q, t)) = *last
        && p == pid
        && (q.x - at.x).abs() < 6.0
        && (q.y - at.y).abs() < 6.0
    {
        // Measured in Finder: about 0.5 s apart still opened a folder, 1.1 s
        // didn't. Keep a margin past the system interval.
        let gap = (double_click_interval() * 2).max(Duration::from_millis(1000));
        let since = t.elapsed();
        if since < gap {
            return Some(gap - since);
        }
    }
    None
}

/// Waits, if needed, so a single click isn't taken as the second half of a
/// double-click with the previous click on the same process and spot.
fn space_single_clicks(pid: i32, at: CGPoint, count: u8) {
    use std::time::Instant;
    let mut last = LAST_CLICK.get_or_init(Default::default).lock().unwrap();
    if let Some(g) = spacing_needed(&last, pid, at, count) {
        sleep(g);
    }
    *last = Some((pid, at, Instant::now()));
}

fn click_group() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as i64)
        .unwrap_or(1)
}

/// Creates, stamps and posts one mouse event of `ty`.
#[allow(clippy::too_many_arguments)]
fn post_mouse(
    src: CGEventSourceRef,
    pid: i32,
    wid: u32,
    ty: u32,
    button: u32,
    at: CGPoint,
    stamp: CGPoint,
    phase: i64,
    click_state: i64,
    group: i64,
) -> Result<(), crate::InputError> {
    post_mouse_flags(
        src,
        pid,
        wid,
        ty,
        button,
        at,
        stamp,
        phase,
        click_state,
        group,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn post_mouse_flags(
    src: CGEventSourceRef,
    pid: i32,
    wid: u32,
    ty: u32,
    button: u32,
    at: CGPoint,
    stamp: CGPoint,
    phase: i64,
    click_state: i64,
    group: i64,
    flags: u64,
) -> Result<(), crate::InputError> {
    let s = syms();
    let ev = unsafe { CGEventCreateMouseEvent(src, ty, at, button) };
    if ev.is_null() {
        return Err(crate::InputError::EventCreation);
    }
    unsafe {
        CGEventSetFlags(ev, flags);
        let set = |f: u32, v: i64| match s.set_int_field {
            Some(sf) => sf(ev, f, v),
            None => CGEventSetIntegerValueField(ev, f, v),
        };
        set(0, phase); // gesture phase
        set(1, click_state); // kCGMouseEventClickState
        set(3, button as i64); // button number
        set(7, 3); // kCGMouseEventSubtype: NSEventSubtypeTouch
        set(40, pid as i64); // target pid (Chromium's synthetic-event filter)
        set(51, wid as i64); // window number
        set(91, wid as i64); // kCGMouseEventWindowUnderMousePointer
        set(92, wid as i64); // ...ThatCanHandleThisEvent
        set(58, group); // click group: one gesture
        if let Some(loc) = s.set_window_loc {
            loc(ev, stamp.x, stamp.y);
        }
        match s.post_to_pid {
            Some(post) => post(pid, ev),
            None => CGEventPostToPid(pid, ev),
        }
        CFRelease(ev as CFTypeRef);
    }
    Ok(())
}

struct Src(CGEventSourceRef);
impl Src {
    fn hid() -> Self {
        Self(unsafe { CGEventSourceCreate(kCGEventSourceStateHIDSystemState) })
    }
}
impl Drop for Src {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0 as CFTypeRef) }
        }
    }
}

/// Mouse button for background clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Background click at a screen point inside window `wid` of `pid`.
/// `window_origin` is the window's top-left in screen points. The user's
/// cursor never moves and the app is never activated. Left clicks include
/// the Chromium user-activation primer.
pub fn click(
    pid: i32,
    wid: u32,
    at: CGPoint,
    window_origin: CGPoint,
    button: MouseButton,
    count: u8,
) -> Result<(), crate::InputError> {
    click_with(
        pid,
        wid,
        at,
        window_origin,
        button,
        count,
        0,
        Duration::ZERO,
    )
}

/// `click` with modifier keys held (`kCGEventFlagMask…`), e.g. a ⌘-click that
/// adds a row to a selection or opens a link in a new tab, and the last press
/// held down for `hold` (a long press, "hold to confirm"). The button is
/// always released, even when an earlier event fails to post.
#[allow(clippy::too_many_arguments)]
pub fn click_with(
    pid: i32,
    wid: u32,
    at: CGPoint,
    window_origin: CGPoint,
    button: MouseButton,
    count: u8,
    flags: u64,
    hold: Duration,
) -> Result<(), crate::InputError> {
    // Two single clicks at the same spot within the double-click interval
    // read as a double-click (which opens a file): space them out.
    space_single_clicks(pid, at, count);
    let st = Stamper::new(window_origin);
    let off = CGPoint { x: -1.0, y: -1.0 };
    let mut steps = vec![Step {
        kind: Kind::Move,
        at,
        stamp: st.stamp(at),
        phase: 2,
        click_state: 0,
        delay_ms: 15,
    }];
    if button == MouseButton::Left && primer_due(pid, wid) {
        steps.push(Step {
            kind: Kind::Down,
            at: off,
            stamp: off,
            phase: 1,
            click_state: 1,
            delay_ms: 1,
        });
        steps.push(Step {
            kind: Kind::Up,
            at: off,
            stamp: off,
            phase: 2,
            click_state: 1,
            delay_ms: 100,
        });
    }
    let pairs = count.clamp(1, 3) as i64;
    for n in 1..=pairs {
        steps.push(Step {
            kind: Kind::Down,
            at,
            stamp: st.stamp(at),
            phase: 3,
            click_state: n,
            delay_ms: if n == pairs {
                (hold.as_millis() as u64).max(1)
            } else {
                1
            },
        });
        steps.push(Step {
            kind: Kind::Up,
            at,
            stamp: st.stamp(at),
            phase: 3,
            click_state: n,
            delay_ms: if n < pairs { 80 } else { 0 },
        });
    }
    let (down_t, up_t, btn) = match button {
        MouseButton::Left => (kCGEventLeftMouseDown, kCGEventLeftMouseUp, 0),
        MouseButton::Right => (kCGEventRightMouseDown, kCGEventRightMouseUp, 1),
        MouseButton::Middle => (kCGEventOtherMouseDown, kCGEventOtherMouseUp, 2),
    };
    let group = click_group();
    let src = Src::hid();
    let mut failed = None;
    for step in steps {
        // After a failure only releases go out: a button must never stay down.
        if failed.is_some() && !matches!(step.kind, Kind::Up) {
            continue;
        }
        let primer = step.at.x < 0.0;
        let (ty, b) = match step.kind {
            Kind::Move => (kCGEventMouseMoved, 0),
            Kind::Down if primer => (kCGEventLeftMouseDown, 0),
            Kind::Up if primer => (kCGEventLeftMouseUp, 0),
            Kind::Down => (down_t, btn),
            Kind::Up => (up_t, btn),
        };
        if let Err(e) = post_mouse_flags(
            src.0,
            pid,
            wid,
            ty,
            b,
            step.at,
            step.stamp,
            step.phase,
            step.click_state,
            group,
            if primer { 0 } else { flags },
        ) {
            failed.get_or_insert(e);
            continue;
        }
        if step.delay_ms > 0 {
            sleep(Duration::from_millis(step.delay_ms));
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Only the off-screen (-1,-1) primer click: tells Chromium/Electron the
/// window had user input, so it accepts keys sent next. Hits nothing on screen.
pub fn prime(pid: i32, wid: u32) -> Result<(), crate::InputError> {
    if !primer_due(pid, wid) {
        return Ok(());
    }
    let off = CGPoint { x: -1.0, y: -1.0 };
    let group = click_group();
    let src = Src::hid();
    post_mouse(
        src.0,
        pid,
        wid,
        kCGEventLeftMouseDown,
        0,
        off,
        off,
        1,
        1,
        group,
    )?;
    sleep(Duration::from_millis(1));
    post_mouse(
        src.0,
        pid,
        wid,
        kCGEventLeftMouseUp,
        0,
        off,
        off,
        2,
        1,
        group,
    )?;
    sleep(Duration::from_millis(30));
    Ok(())
}

/// Background left-button drag from `from` to `to` (screen points).
pub fn drag(
    pid: i32,
    wid: u32,
    from: CGPoint,
    to: CGPoint,
    window_origin: CGPoint,
) -> Result<(), crate::InputError> {
    drag_with(pid, wid, from, to, window_origin, 0)
}

/// `drag` with modifier keys held (e.g. ⌘ to move files across drives in Finder).
pub fn drag_with(
    pid: i32,
    wid: u32,
    from: CGPoint,
    to: CGPoint,
    window_origin: CGPoint,
    flags: u64,
) -> Result<(), crate::InputError> {
    let st = Stamper::new(window_origin);
    let group = click_group();
    let src = Src::hid();
    post_mouse_flags(
        src.0,
        pid,
        wid,
        kCGEventMouseMoved,
        0,
        from,
        st.stamp(from),
        2,
        0,
        group,
        flags,
    )?;
    sleep(Duration::from_millis(15));
    post_mouse_flags(
        src.0,
        pid,
        wid,
        kCGEventLeftMouseDown,
        0,
        from,
        st.stamp(from),
        3,
        1,
        group,
        flags,
    )?;
    sleep(Duration::from_millis(40));
    let steps = 24;
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let p = CGPoint {
            x: from.x + (to.x - from.x) * t,
            y: from.y + (to.y - from.y) * t,
        };
        post_mouse_flags(
            src.0,
            pid,
            wid,
            kCGEventLeftMouseDragged,
            0,
            p,
            st.stamp(p),
            3,
            1,
            group,
            flags,
        )?;
        sleep(Duration::from_millis(8));
    }
    sleep(Duration::from_millis(30));
    post_mouse_flags(
        src.0,
        pid,
        wid,
        kCGEventLeftMouseUp,
        0,
        to,
        st.stamp(to),
        3,
        1,
        group,
        flags,
    )?;
    Ok(())
}

/// Background scroll at a screen point. Positive `dy` scrolls content down
/// (towards the end), positive `dx` scrolls right. Units are pixels.
pub fn scroll(
    pid: i32,
    wid: u32,
    at: CGPoint,
    window_origin: CGPoint,
    dx: i32,
    dy: i32,
) -> Result<(), crate::InputError> {
    let s = syms();
    let st = Stamper::new(window_origin);
    let group = click_group();
    let src = Src::hid();
    post_mouse(
        src.0,
        pid,
        wid,
        kCGEventMouseMoved,
        0,
        at,
        st.stamp(at),
        2,
        0,
        group,
    )?;
    sleep(Duration::from_millis(15));
    let chunks = 8;
    for i in 0..chunks {
        // Wheel deltas are "content moves by"; scrolling down means a negative wheel.
        let cy = -(dy / chunks + if i == 0 { dy % chunks } else { 0 });
        let cx = -(dx / chunks + if i == 0 { dx % chunks } else { 0 });
        let ev =
            unsafe { CGEventCreateScrollWheelEvent2(src.0, kCGScrollEventUnitPixel, 2, cy, cx, 0) };
        if ev.is_null() {
            return Err(crate::InputError::EventCreation);
        }
        unsafe {
            CGEventSetLocation(ev, at);
            let set = |f: u32, v: i64| match s.set_int_field {
                Some(sf) => sf(ev, f, v),
                None => CGEventSetIntegerValueField(ev, f, v),
            };
            set(40, pid as i64);
            set(51, wid as i64);
            set(91, wid as i64);
            set(92, wid as i64);
            if let Some(loc) = s.set_window_loc {
                let p = st.stamp(at);
                loc(ev, p.x, p.y);
            }
            match s.post_to_pid {
                Some(post) => post(pid, ev),
                None => CGEventPostToPid(pid, ev),
            }
            CFRelease(ev as CFTypeRef);
        }
        sleep(Duration::from_millis(12));
    }
    Ok(())
}

/// Posts a keyboard event through SkyLight with an authentication message
/// attached, which Chromium requires for synthetic keys. Falls back to the
/// public path. Takes ownership of nothing; `ev` stays owned by the caller.
pub(crate) fn post_key(pid: i32, ev: CGEventRef) {
    let s = syms();
    let (Some(post), Some(set_auth)) = (s.post_to_pid, s.set_auth_msg) else {
        unsafe { CGEventPostToPid(pid, ev) };
        return;
    };
    unsafe {
        let cls = objc_getClass(c"SLSEventAuthenticationMessage".as_ptr());
        let sel = sel_registerName(c"messageWithEventRecord:pid:version:".as_ptr());
        if !cls.is_null() && class_respondsToSelector(cls, sel) {
            let record = event_record(ev);
            if !record.is_null() {
                let factory: AuthFactoryFn =
                    std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
                let msg = factory(cls, sel, record, pid, 0);
                if !msg.is_null() {
                    set_auth(ev, msg);
                }
            }
        }
        post(pid, ev);
    }
}

/// The SLSEventRecord pointer inside a CGEvent (`{CFRuntimeBase, u32, record*}`).
unsafe fn event_record(ev: CGEventRef) -> *mut c_void {
    for off in [24usize, 32, 16] {
        let p =
            unsafe { std::ptr::read_unaligned((ev as *const u8).add(off) as *const *mut c_void) };
        if !p.is_null() {
            return p;
        }
    }
    std::ptr::null_mut()
}
