#![allow(non_upper_case_globals)]
//! AX elements, attribute values and actions.

use crate::cf::{CfRef, array_items, cfstr, cfstr_array, string_from};
use anycu_sys::*;
use std::ffi::c_void;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxError {
    Failure,
    IllegalArgument,
    InvalidElement,
    CannotComplete,
    AttributeUnsupported,
    ActionUnsupported,
    NotImplemented,
    ApiDisabled,
    NoValue,
    Other(i32),
}

impl AxError {
    pub fn from_code(c: AXError) -> Option<Self> {
        Some(match c {
            kAXErrorSuccess => return None,
            kAXErrorFailure => Self::Failure,
            kAXErrorIllegalArgument => Self::IllegalArgument,
            kAXErrorInvalidUIElement => Self::InvalidElement,
            kAXErrorCannotComplete => Self::CannotComplete,
            kAXErrorAttributeUnsupported => Self::AttributeUnsupported,
            kAXErrorActionUnsupported => Self::ActionUnsupported,
            kAXErrorNotImplemented => Self::NotImplemented,
            kAXErrorAPIDisabled => Self::ApiDisabled,
            kAXErrorNoValue => Self::NoValue,
            other => Self::Other(other),
        })
    }
}

impl fmt::Display for AxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ApiDisabled => write!(f, "Accessibility permission is not granted"),
            Self::CannotComplete => write!(f, "the app did not respond in time"),
            Self::InvalidElement => write!(f, "the element no longer exists"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for AxError {}

fn check(code: AXError) -> Result<(), AxError> {
    match AxError::from_code(code) {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

/// A decoded attribute value.
#[derive(Debug, Clone)]
pub enum Value {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f64),
    Point(CGPoint),
    Size(CGSize),
    Rect(CGRect),
    Range {
        location: i64,
        length: i64,
    },
    Element(Element),
    Array(Vec<Value>),
    /// A URL: the POSIX path for `file:` URLs, else the absolute string.
    Url(String),
    Other,
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Int(i) => Some(*i != 0),
            _ => None,
        }
    }

    /// Text form for display (strings, numbers and bools only).
    pub fn display_text(&self) -> Option<String> {
        match self {
            Value::Str(s) => Some(s.clone()),
            Value::Int(i) => Some(i.to_string()),
            // Round long floats (scroll positions, sliders): 3 decimals is plenty.
            Value::Float(f) => {
                let t = format!("{f:.3}");
                Some(t.trim_end_matches('0').trim_end_matches('.').to_string())
            }
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }

    pub(crate) fn decode(r: &CfRef) -> Option<Value> {
        let t = r.type_id();
        let p = r.as_ptr();
        unsafe {
            if t == CFStringGetTypeID() {
                Some(Value::Str(string_from(p)))
            } else if t == CFBooleanGetTypeID() {
                Some(Value::Bool(CFBooleanGetValue(p) != 0))
            } else if t == CFNumberGetTypeID() {
                let mut i: i64 = 0;
                if CFNumberGetValue(p, kCFNumberSInt64Type, &mut i as *mut _ as *mut c_void) != 0 {
                    return Some(Value::Int(i));
                }
                let mut f: f64 = 0.0;
                CFNumberGetValue(p, kCFNumberFloat64Type, &mut f as *mut _ as *mut c_void);
                Some(Value::Float(f))
            } else if t == AXUIElementGetTypeID() {
                Some(Value::Element(Element(r.clone())))
            } else if t == CFArrayGetTypeID() {
                Some(Value::Array(
                    array_items(p).iter().filter_map(Value::decode).collect(),
                ))
            } else if t == CFURLGetTypeID() {
                let scheme = CfRef::from_owned(CFURLCopyScheme(p))
                    .map(|s| string_from(s.as_ptr()))
                    .unwrap_or_default();
                if scheme.eq_ignore_ascii_case("file") {
                    let path = CfRef::from_owned(CFURLCopyFileSystemPath(p, 0))
                        .map(|s| string_from(s.as_ptr()));
                    if let Some(path) = path {
                        return Some(Value::Url(path));
                    }
                }
                let s = CFURLGetString(p);
                (!s.is_null()).then(|| Value::Url(string_from(s)))
            } else if t == AXValueGetTypeID() {
                match AXValueGetType(p) {
                    kAXValueCGPointType => {
                        let mut v = CGPoint::default();
                        AXValueGetValue(p, kAXValueCGPointType, &mut v as *mut _ as *mut c_void);
                        Some(Value::Point(v))
                    }
                    kAXValueCGSizeType => {
                        let mut v = CGSize::default();
                        AXValueGetValue(p, kAXValueCGSizeType, &mut v as *mut _ as *mut c_void);
                        Some(Value::Size(v))
                    }
                    kAXValueCGRectType => {
                        let mut v = CGRect::default();
                        AXValueGetValue(p, kAXValueCGRectType, &mut v as *mut _ as *mut c_void);
                        Some(Value::Rect(v))
                    }
                    kAXValueCFRangeType => {
                        let mut v = [0isize; 2];
                        AXValueGetValue(p, kAXValueCFRangeType, v.as_mut_ptr() as *mut c_void);
                        Some(Value::Range {
                            location: v[0] as i64,
                            length: v[1] as i64,
                        })
                    }
                    // Missing attribute inside a multi-attribute fetch.
                    kAXValueAXErrorType => None,
                    _ => Some(Value::Other),
                }
            } else {
                Some(Value::Other)
            }
        }
    }
}

/// An accessibility element (app, window, control…).
#[derive(Clone)]
pub struct Element(pub(crate) CfRef);

impl fmt::Debug for Element {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Element({:p})", self.0.as_ptr())
    }
}

impl Element {
    /// The application element for a process. Sets a 1 s messaging timeout so a
    /// hung app cannot stall the engine.
    pub fn application(pid: i32) -> Self {
        let r = unsafe { AXUIElementCreateApplication(pid) };
        let el = Element(CfRef::from_owned(r).expect("AXUIElementCreateApplication"));
        el.set_timeout(1.0);
        el
    }

    pub fn system_wide() -> Self {
        Element(
            CfRef::from_owned(unsafe { AXUIElementCreateSystemWide() })
                .expect("AXUIElementCreateSystemWide"),
        )
    }

    pub fn set_timeout(&self, seconds: f32) {
        unsafe { AXUIElementSetMessagingTimeout(self.0.as_ptr(), seconds) };
    }

    pub fn pid(&self) -> Option<i32> {
        let mut pid = 0;
        check(unsafe { AXUIElementGetPid(self.0.as_ptr(), &mut pid) })
            .ok()
            .map(|_| pid)
    }

    /// The CGWindowID of a window element, or of the window an element is drawn in
    /// (`_AXUIElementGetWindow`, private). `None` when the app gives none or the call fails.
    pub fn window_id(&self) -> Option<u32> {
        let mut id = 0;
        check(unsafe { _AXUIElementGetWindow(self.0.as_ptr(), &mut id) })
            .ok()
            .filter(|_| id != 0)
            .map(|_| id)
    }

    pub fn attr(&self, name: &str) -> Result<Option<Value>, AxError> {
        let mut out: CFTypeRef = std::ptr::null();
        let code = unsafe {
            AXUIElementCopyAttributeValue(self.0.as_ptr(), cfstr(name).as_ptr(), &mut out)
        };
        match AxError::from_code(code) {
            None => Ok(CfRef::from_owned(out).and_then(|r| Value::decode(&r))),
            Some(AxError::NoValue | AxError::AttributeUnsupported) => Ok(None),
            Some(e) => Err(e),
        }
    }

    /// Fetches several attributes in one round trip to the app.
    pub fn attrs(&self, names: &[CfRef]) -> Result<Vec<Option<Value>>, AxError> {
        let arr = cfstr_array(names);
        let mut out: CFArrayRef = std::ptr::null();
        check(unsafe {
            AXUIElementCopyMultipleAttributeValues(self.0.as_ptr(), arr.as_ptr(), 0, &mut out)
        })?;
        let out = CfRef::from_owned(out).ok_or(AxError::Failure)?;
        let mut vals: Vec<Option<Value>> = array_items(out.as_ptr())
            .iter()
            .map(Value::decode)
            .collect();
        vals.resize(names.len(), None);
        Ok(vals)
    }

    /// Number of items in an array attribute (e.g. `AXRows`) without fetching them.
    pub fn count(&self, name: &str) -> Option<usize> {
        let mut n: CFIndex = 0;
        check(unsafe {
            AXUIElementGetAttributeValueCount(self.0.as_ptr(), cfstr(name).as_ptr(), &mut n)
        })
        .ok()
        .map(|_| n.max(0) as usize)
    }

    /// The element at `index` of an array attribute, without fetching the others.
    pub fn element_in(&self, name: &str, index: usize) -> Option<Element> {
        let mut out: CFArrayRef = std::ptr::null();
        check(unsafe {
            AXUIElementCopyAttributeValues(
                self.0.as_ptr(),
                cfstr(name).as_ptr(),
                index as CFIndex,
                1,
                &mut out,
            )
        })
        .ok()?;
        let items = array_items(CfRef::from_owned(out)?.as_ptr());
        items.into_iter().next().map(Element)
    }

    /// Sets an attribute to an array of elements (`AXSelectedRows`,
    /// `AXSelectedChildren`).
    pub fn set_elements(&self, attr: &str, els: &[Element]) -> Result<(), AxError> {
        let refs: Vec<CfRef> = els.iter().map(|e| e.0.clone()).collect();
        let arr = cfstr_array(&refs);
        check(unsafe {
            AXUIElementSetAttributeValue(self.0.as_ptr(), cfstr(attr).as_ptr(), arr.as_ptr())
        })
    }

    pub fn url_attr(&self, name: &str) -> Option<String> {
        match self.attr(name).ok().flatten() {
            Some(Value::Url(u)) => Some(u),
            _ => None,
        }
    }

    pub fn bool_attr(&self, name: &str) -> Option<bool> {
        self.attr(name).ok().flatten().and_then(|v| v.as_bool())
    }

    pub fn str_attr(&self, name: &str) -> Option<String> {
        self.attr(name)
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_owned))
    }

    pub fn element_attr(&self, name: &str) -> Option<Element> {
        match self.attr(name).ok().flatten() {
            Some(Value::Element(e)) => Some(e),
            _ => None,
        }
    }

    pub fn elements_attr(&self, name: &str) -> Vec<Element> {
        match self.attr(name).ok().flatten() {
            Some(Value::Array(v)) => v
                .into_iter()
                .filter_map(|v| {
                    if let Value::Element(e) = v {
                        Some(e)
                    } else {
                        None
                    }
                })
                .collect(),
            _ => vec![],
        }
    }

    pub fn action_names(&self) -> Vec<String> {
        let mut out: CFArrayRef = std::ptr::null();
        if unsafe { AXUIElementCopyActionNames(self.0.as_ptr(), &mut out) } != kAXErrorSuccess {
            return vec![];
        }
        match CfRef::from_owned(out) {
            Some(a) => array_items(a.as_ptr())
                .iter()
                .map(|s| string_from(s.as_ptr()))
                .collect(),
            None => vec![],
        }
    }

    /// Whether the app lets `attr` be set on this element. An error (the app
    /// didn't answer, the element is gone) counts as not settable.
    pub fn is_settable(&self, attr: &str) -> bool {
        let mut settable: Boolean = 0;
        let code = unsafe {
            AXUIElementIsAttributeSettable(self.0.as_ptr(), cfstr(attr).as_ptr(), &mut settable)
        };
        code == kAXErrorSuccess && settable != 0
    }

    /// The names of the attributes this element has (empty if they can't be read).
    pub fn attr_names(&self) -> Vec<String> {
        let mut out: CFArrayRef = std::ptr::null();
        if unsafe { AXUIElementCopyAttributeNames(self.0.as_ptr(), &mut out) } != kAXErrorSuccess {
            return vec![];
        }
        match CfRef::from_owned(out) {
            Some(a) => array_items(a.as_ptr())
                .iter()
                .map(|s| string_from(s.as_ptr()))
                .collect(),
            None => vec![],
        }
    }

    pub fn perform(&self, action: &str) -> Result<(), AxError> {
        check(unsafe { AXUIElementPerformAction(self.0.as_ptr(), cfstr(action).as_ptr()) })
    }

    pub fn set_string(&self, attr: &str, value: &str) -> Result<(), AxError> {
        check(unsafe {
            AXUIElementSetAttributeValue(
                self.0.as_ptr(),
                cfstr(attr).as_ptr(),
                cfstr(value).as_ptr(),
            )
        })
    }

    pub fn set_bool(&self, attr: &str, value: bool) -> Result<(), AxError> {
        let v = unsafe {
            if value {
                kCFBooleanTrue
            } else {
                kCFBooleanFalse
            }
        };
        check(unsafe { AXUIElementSetAttributeValue(self.0.as_ptr(), cfstr(attr).as_ptr(), v) })
    }

    pub fn set_number(&self, attr: &str, value: f64) -> Result<(), AxError> {
        let n = unsafe {
            CFNumberCreate(
                std::ptr::null(),
                kCFNumberFloat64Type,
                &value as *const f64 as *const c_void,
            )
        };
        let n = CfRef::from_owned(n).ok_or(AxError::Failure)?;
        check(unsafe {
            AXUIElementSetAttributeValue(self.0.as_ptr(), cfstr(attr).as_ptr(), n.as_ptr())
        })
    }

    /// Sets a CFRange attribute such as `AXSelectedTextRange` (UTF-16 units).
    pub fn set_range(&self, attr: &str, location: usize, length: usize) -> Result<(), AxError> {
        let range = [location as isize, length as isize];
        let v = unsafe { AXValueCreate(kAXValueCFRangeType, range.as_ptr() as *const c_void) };
        let v = CfRef::from_owned(v).ok_or(AxError::Failure)?;
        check(unsafe {
            AXUIElementSetAttributeValue(self.0.as_ptr(), cfstr(attr).as_ptr(), v.as_ptr())
        })
    }

    /// Sets a CGPoint attribute (`AXPosition`), in screen points from the top left.
    pub fn set_point(&self, attr: &str, x: f64, y: f64) -> Result<(), AxError> {
        let p = [x, y];
        let v = unsafe { AXValueCreate(kAXValueCGPointType, p.as_ptr() as *const c_void) };
        let v = CfRef::from_owned(v).ok_or(AxError::Failure)?;
        check(unsafe {
            AXUIElementSetAttributeValue(self.0.as_ptr(), cfstr(attr).as_ptr(), v.as_ptr())
        })
    }

    /// Sets a CGSize attribute (`AXSize`), in points.
    pub fn set_size(&self, attr: &str, w: f64, h: f64) -> Result<(), AxError> {
        let p = [w, h];
        let v = unsafe { AXValueCreate(kAXValueCGSizeType, p.as_ptr() as *const c_void) };
        let v = CfRef::from_owned(v).ok_or(AxError::Failure)?;
        check(unsafe {
            AXUIElementSetAttributeValue(self.0.as_ptr(), cfstr(attr).as_ptr(), v.as_ptr())
        })
    }

    /// The deepest element at a screen point, searched within this app element.
    pub fn element_at(&self, x: f64, y: f64) -> Option<Element> {
        let mut out: AXUIElementRef = std::ptr::null();
        let code = unsafe {
            AXUIElementCopyElementAtPosition(self.0.as_ptr(), x as f32, y as f32, &mut out)
        };
        if code != kAXErrorSuccess {
            return None;
        }
        CfRef::from_owned(out).map(Element)
    }

    /// Asks a Chromium or Electron app to build its web accessibility tree.
    /// Electron honours `AXManualAccessibility`; Chrome-family browsers build it
    /// when they see an assistive client (`AXEnhancedUserInterface`). Only call
    /// this for those apps: `AXEnhancedUserInterface` upsets native AppKit apps.
    pub fn enable_web_accessibility(&self, chromium_browser: bool) -> bool {
        let manual = self.set_bool("AXManualAccessibility", true).is_ok();
        let enhanced = chromium_browser && self.set_bool("AXEnhancedUserInterface", true).is_ok();
        manual || enhanced
    }

    /// Undoes `enable_web_accessibility`'s `AXEnhancedUserInterface`.
    pub fn disable_enhanced_ui(&self) -> bool {
        self.set_bool("AXEnhancedUserInterface", false).is_ok()
    }

    pub fn hash(&self) -> usize {
        unsafe { CFHash(self.0.as_ptr()) }
    }

    /// The same accessibility element (CFEqual).
    pub fn same(&self, other: &Element) -> bool {
        unsafe { CFEqual(self.0.as_ptr(), other.0.as_ptr()) != 0 }
    }

    /// Windows of an application element. `AXWindows` lists only the windows on the Space the user
    /// is in (none at all while they are in a full-screen app), so the main and focused windows are
    /// added, then the windows the window server has for the process that are still missing.
    pub fn windows(&self) -> Vec<Element> {
        let mut wins = self.elements_attr("AXWindows");
        for attr in ["AXMainWindow", "AXFocusedWindow"] {
            if let Some(w) = self.element_attr(attr)
                && !wins.iter().any(|x| x.same(&w))
            {
                wins.push(w);
            }
        }
        if let Some(pid) = self.pid() {
            let more = elsewhere(pid, &wins);
            wins.extend(more);
        }
        wins
    }
}

/// Window-server ids found to be no Accessibility window (apps keep hidden helper windows), so the
/// search in `elsewhere` runs once for a new window, not on every listing.
// shortcut: never shrinks (4 bytes a window, cleared at 4096); key by pid too if an id is ever reused.
static NOT_WINDOWS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// The 20 bytes `_AXUIElementCreateWithRemoteToken` takes for element `id` of process `pid`.
fn remote_token(pid: i32, id: u64) -> [u8; 20] {
    let mut t = [0u8; 20];
    t[0..4].copy_from_slice(&pid.to_ne_bytes());
    t[8..12].copy_from_slice(&0x636f_636fi32.to_ne_bytes());
    t[12..20].copy_from_slice(&id.to_ne_bytes());
    t
}

/// The process's normal (layer 0) windows as the window server lists them, on every Space.
fn server_windows(pid: i32) -> Vec<u32> {
    let mut ids = Vec::new();
    unsafe {
        let list = CGWindowListCopyWindowInfo(
            kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
            0,
        );
        if list.is_null() {
            return ids;
        }
        let num = |d: *const c_void, key: CFStringRef| {
            let (v, mut n) = (CFDictionaryGetValue(d, key), -1i64);
            (!v.is_null()
                && CFNumberGetValue(v, kCFNumberSInt64Type, &mut n as *mut _ as *mut c_void) != 0)
                .then_some(n)
        };
        for i in 0..CFArrayGetCount(list) {
            let d = CFArrayGetValueAtIndex(list, i);
            if num(d, kCGWindowOwnerPID) == Some(pid as i64)
                && num(d, kCGWindowLayer) == Some(0)
                && let Some(id) = num(d, kCGWindowNumber)
            {
                ids.push(id as u32);
            }
        }
        CFRelease(list);
    }
    ids
}

/// The app's windows that `have` lacks: the ones on another Space. Accessibility gives no list of
/// them, so the app's elements are tried by number (they are small and handed out in order; 1000
/// and 150 ms are the bounds, as in AltTab) until each missing window-server id has its window.
fn elsewhere(pid: i32, have: &[Element]) -> Vec<Element> {
    let known: Vec<u32> = have.iter().filter_map(Element::window_id).collect();
    let mut missing = server_windows(pid);
    {
        let skip = NOT_WINDOWS.lock().unwrap();
        missing.retain(|id| !known.contains(id) && !skip.contains(id));
    }
    let mut found = Vec::new();
    if missing.is_empty() {
        return found;
    }
    let start = std::time::Instant::now();
    let mut complete = true;
    for id in 0..1000u64 {
        if missing.is_empty() {
            break;
        }
        if start.elapsed() > std::time::Duration::from_millis(150) {
            complete = false;
            break;
        }
        let token = remote_token(pid, id);
        let Some(data) =
            CfRef::from_owned(unsafe { CFDataCreate(std::ptr::null(), token.as_ptr(), 20) })
        else {
            continue;
        };
        let Some(el) =
            CfRef::from_owned(unsafe { _AXUIElementCreateWithRemoteToken(data.as_ptr()) })
        else {
            continue;
        };
        let el = Element(el);
        // A hung app must not stall the listing: one slow answer ends the search.
        el.set_timeout(0.2);
        let Some(pos) = el
            .window_id()
            .and_then(|w| missing.iter().position(|m| *m == w))
        else {
            continue;
        };
        // An element inside a window answers with that window's id too.
        if el.str_attr("AXRole").as_deref() == Some("AXWindow") {
            missing.swap_remove(pos);
            el.set_timeout(1.0);
            found.push(el);
        }
    }
    if complete {
        let mut skip = NOT_WINDOWS.lock().unwrap();
        if skip.len() > 4096 {
            skip.clear();
        }
        skip.extend(missing);
    }
    found
}

unsafe extern "C" fn noop_observer(
    _o: AXObserverRef,
    _e: AXUIElementRef,
    _n: CFStringRef,
    _r: *mut c_void,
) {
}

/// An AX observer kept alive to tell Chromium/Electron that an assistive
/// client is listening, so their trees stay live when windows are hidden or
/// on another Space. Uses the private remote-aware registration when present.
pub struct KeepAlive(#[allow(dead_code)] CfRef);

impl Element {
    pub fn keep_tree_alive(&self) -> Option<KeepAlive> {
        let pid = self.pid()?;
        let mut obs: AXObserverRef = std::ptr::null();
        if unsafe { AXObserverCreate(pid, noop_observer, &mut obs) } != kAXErrorSuccess {
            return None;
        }
        let obs = CfRef::from_owned(obs)?;
        type AddFn = unsafe extern "C" fn(
            AXObserverRef,
            AXUIElementRef,
            CFStringRef,
            *mut c_void,
        ) -> AXError;
        let remote: Option<AddFn> = unsafe {
            let p = dlsym(
                -2isize as *mut c_void,
                c"_AXObserverAddNotificationAndCheckRemote".as_ptr(),
            );
            (!p.is_null()).then(|| std::mem::transmute::<*mut c_void, AddFn>(p))
        };
        for n in [
            "AXFocusedUIElementChanged",
            "AXValueChanged",
            "AXLayoutChanged",
        ] {
            let name = cfstr(n);
            unsafe {
                match remote {
                    Some(f) => f(
                        obs.as_ptr(),
                        self.0.as_ptr(),
                        name.as_ptr(),
                        std::ptr::null_mut(),
                    ),
                    None => AXObserverAddNotification(
                        obs.as_ptr(),
                        self.0.as_ptr(),
                        name.as_ptr(),
                        std::ptr::null_mut(),
                    ),
                };
            }
        }
        Some(KeepAlive(obs))
    }
}

pub fn is_trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Which apps macOS lets this process control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    None,
    /// Only apps the user chose (macOS 27.3 and later).
    Chosen,
    All,
}

/// Whether this macOS lets the user give access to chosen apps only (27.3 and later).
pub fn has_per_app_access() -> bool {
    ax_target_check().is_some()
}

/// Which apps this process may control now. Access can change at any time: ask again, don't
/// keep the answer. A process that was running when the user changed it can still get the old
/// answer (seen by AltTab on 27.3); a new process gets the right one.
pub fn access() -> Access {
    let all = ax_target_check().map(|(key, all)| unsafe { trusted_with(&[(key, all)]) });
    access_from(is_trusted(), all)
}

/// `any`: `AXIsProcessTrusted`. `all`: the all-apps check, `None` where macOS has none
/// (before 27.3 being trusted means all apps).
fn access_from(any: bool, all: Option<bool>) -> Access {
    match (any, all) {
        (_, Some(true)) | (true, None) => Access::All,
        (true, Some(false)) => Access::Chosen,
        (false, _) => Access::None,
    }
}

/// Whether this process may control the app with this bundle id. Advisory: an app set to
/// "Ask First" is decided by macOS when it is first used.
pub fn may_control(bundle_id: &str) -> bool {
    match ax_target_check() {
        Some((key, _)) => unsafe { trusted_with(&[(key, cfstr(bundle_id).as_ptr())]) },
        None => is_trusted(),
    }
}

/// Asks macOS for access to all apps. Before 27.3 this shows the system prompt, which adds the
/// app to Privacy & Security → Accessibility. From 27.3 nothing may be shown.
pub fn request_trust() -> bool {
    unsafe {
        let mut options = vec![(kAXTrustedCheckOptionPrompt, kCFBooleanTrue)];
        options.extend(ax_target_check());
        trusted_with(&options)
    }
}

/// `AXIsProcessTrustedWithOptions`. Every key and value must be a live CF object.
unsafe fn trusted_with(options: &[(CFTypeRef, CFTypeRef)]) -> bool {
    let (keys, vals): (Vec<_>, Vec<_>) = options.iter().copied().unzip();
    unsafe {
        let dict = CfRef::from_owned(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            keys.len() as CFIndex,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        ));
        dict.is_some_and(|d| AXIsProcessTrustedWithOptions(d.as_ptr()) != 0)
    }
}

#[cfg(test)]
mod access_tests {
    use super::{Access, access_from};

    #[test]
    fn three_states_from_the_two_answers() {
        // Before macOS 27.3: trusted means all apps.
        assert_eq!(access_from(true, None), Access::All);
        assert_eq!(access_from(false, None), Access::None);
        // From 27.3 `AXIsProcessTrusted` is also true for a single app.
        assert_eq!(access_from(true, Some(true)), Access::All);
        assert_eq!(access_from(true, Some(false)), Access::Chosen);
        assert_eq!(access_from(false, Some(false)), Access::None);
        assert_eq!(access_from(false, Some(true)), Access::All);
    }
}

#[cfg(test)]
mod remote_token_tests {
    #[test]
    fn layout() {
        let t = super::remote_token(0x0102_0304, 7);
        assert_eq!(t[0..4], 0x0102_0304i32.to_ne_bytes());
        assert_eq!(t[4..8], [0; 4]);
        assert_eq!(t[8..12], 0x636f_636fi32.to_ne_bytes());
        assert_eq!(t[12..20], 7u64.to_ne_bytes());
    }
}
