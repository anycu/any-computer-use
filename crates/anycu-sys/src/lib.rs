//! Raw, dependency-free bindings for the few macOS C APIs the engine needs.
//!
//! Only the C surface lives here (CoreFoundation, Accessibility, CoreGraphics
//! events). Safe wrappers live in `anycu-ax` and `anycu-input`.
#![allow(
    non_upper_case_globals,
    non_camel_case_types,
    non_snake_case,
    clippy::missing_safety_doc
)]

use std::ffi::{c_char, c_int, c_void};

pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFAllocatorRef = *const c_void;
pub type CFIndex = isize;
pub type CFTypeID = usize;
pub type Boolean = u8;
pub type pid_t = i32;

pub type AXUIElementRef = *const c_void;
pub type AXValueRef = *const c_void;
pub type AXError = i32;
pub type AXObserverRef = *const c_void;
pub type AXObserverCallback = unsafe extern "C" fn(
    observer: AXObserverRef,
    el: AXUIElementRef,
    notification: CFStringRef,
    refcon: *mut c_void,
);

pub type CGEventRef = *mut c_void;
pub type CGEventSourceRef = *mut c_void;
pub type CGKeyCode = u16;
pub type CGWindowID = u32;

pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;
pub const kCFNumberSInt64Type: i32 = 4;
pub const kCFNumberFloat64Type: i32 = 6;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

/// Opaque `CFArrayCallBacks`; only its address is used.
#[repr(C)]
pub struct CFArrayCallBacks {
    _private: [u8; 0],
}

/// Opaque `CFDictionary{Key,Value}CallBacks`; only their addresses are used.
#[repr(C)]
pub struct CFDictionaryCallBacks {
    _private: [u8; 0],
}

// AXError codes
pub const kAXErrorSuccess: AXError = 0;
pub const kAXErrorFailure: AXError = -25200;
pub const kAXErrorIllegalArgument: AXError = -25201;
pub const kAXErrorInvalidUIElement: AXError = -25202;
pub const kAXErrorCannotComplete: AXError = -25204;
pub const kAXErrorAttributeUnsupported: AXError = -25205;
pub const kAXErrorActionUnsupported: AXError = -25206;
pub const kAXErrorNotImplemented: AXError = -25208;
pub const kAXErrorAPIDisabled: AXError = -25211;
pub const kAXErrorNoValue: AXError = -25212;

// AXValueType
pub const kAXValueCGPointType: u32 = 1;
pub const kAXValueCGSizeType: u32 = 2;
pub const kAXValueCGRectType: u32 = 3;
pub const kAXValueCFRangeType: u32 = 4;
pub const kAXValueAXErrorType: u32 = 5;

// CGWindowListOption
/// Every window, on any Space, on screen or not.
pub const kCGWindowListOptionAll: u32 = 0;
pub const kCGWindowListOptionOnScreenOnly: u32 = 1 << 0;
/// With no other option: only the window asked about, on screen or not.
pub const kCGWindowListOptionIncludingWindow: u32 = 1 << 3;
pub const kCGWindowListExcludeDesktopElements: u32 = 1 << 4;

// CGEventSourceStateID
pub const kCGEventSourceStatePrivate: i32 = -1;
pub const kCGEventSourceStateHIDSystemState: i32 = 1;

// CGEventType
pub const kCGEventLeftMouseDown: u32 = 1;
pub const kCGEventLeftMouseUp: u32 = 2;
pub const kCGEventRightMouseDown: u32 = 3;
pub const kCGEventRightMouseUp: u32 = 4;
pub const kCGEventMouseMoved: u32 = 5;
pub const kCGEventLeftMouseDragged: u32 = 6;
pub const kCGEventRightMouseDragged: u32 = 7;
pub const kCGEventScrollWheel: u32 = 22;
pub const kCGEventKeyDown: u32 = 10;
pub const kCGEventOtherMouseDown: u32 = 25;
pub const kCGEventOtherMouseUp: u32 = 26;

// CGScrollEventUnit
pub const kCGScrollEventUnitPixel: u32 = 0;
pub const kCGScrollEventUnitLine: u32 = 1;

// CGEventField
pub const kCGMouseEventClickState: u32 = 1;
pub const kCGMouseEventWindowUnderMousePointer: u32 = 91;
pub const kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent: u32 = 92;

// CGEventFlags
pub const kCGEventFlagMaskShift: u64 = 0x0002_0000;
pub const kCGEventFlagMaskControl: u64 = 0x0004_0000;
pub const kCGEventFlagMaskAlternate: u64 = 0x0008_0000;
pub const kCGEventFlagMaskCommand: u64 = 0x0010_0000;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFBooleanTrue: CFTypeRef;
    pub static kCFBooleanFalse: CFTypeRef;
    pub static kCFTypeArrayCallBacks: CFArrayCallBacks;
    pub static kCFTypeDictionaryKeyCallBacks: CFDictionaryCallBacks;
    pub static kCFTypeDictionaryValueCallBacks: CFDictionaryCallBacks;

    pub fn CFDictionaryCreate(
        alloc: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: CFIndex,
        key_callbacks: *const CFDictionaryCallBacks,
        value_callbacks: *const CFDictionaryCallBacks,
    ) -> CFDictionaryRef;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    pub fn CFHash(cf: CFTypeRef) -> usize;
    pub fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> Boolean;

    pub fn CFStringGetTypeID() -> CFTypeID;
    pub fn CFArrayGetTypeID() -> CFTypeID;
    pub fn CFBooleanGetTypeID() -> CFTypeID;
    pub fn CFNumberGetTypeID() -> CFTypeID;

    pub fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: u32,
        is_external: Boolean,
    ) -> CFStringRef;
    pub fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    pub fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
    pub fn CFStringGetCString(
        s: CFStringRef,
        buf: *mut c_char,
        size: CFIndex,
        encoding: u32,
    ) -> Boolean;
    pub fn CFStringGetCStringPtr(s: CFStringRef, encoding: u32) -> *const c_char;

    pub fn CFArrayCreate(
        alloc: CFAllocatorRef,
        values: *const *const c_void,
        num_values: CFIndex,
        callbacks: *const CFArrayCallBacks,
    ) -> CFArrayRef;
    pub fn CFArrayGetCount(a: CFArrayRef) -> CFIndex;
    pub fn CFArrayGetValueAtIndex(a: CFArrayRef, idx: CFIndex) -> *const c_void;

    pub fn CFDictionaryGetValue(d: CFDictionaryRef, key: *const c_void) -> *const c_void;
    pub fn CFDataCreateMutable(alloc: CFAllocatorRef, capacity: CFIndex) -> CFTypeRef;
    pub fn CFDataCreate(alloc: CFAllocatorRef, bytes: *const u8, length: CFIndex) -> CFTypeRef;
    pub fn CFDataGetLength(d: CFTypeRef) -> CFIndex;
    pub fn CFDataGetBytePtr(d: CFTypeRef) -> *const u8;
    pub fn CFNumberCreate(alloc: CFAllocatorRef, the_type: i32, value: *const c_void) -> CFTypeRef;
    pub fn CFBooleanGetValue(b: CFTypeRef) -> Boolean;
    pub fn CFNumberGetValue(n: CFTypeRef, the_type: i32, out: *mut c_void) -> Boolean;
    pub fn CFURLGetTypeID() -> CFTypeID;
    pub static kCFRunLoopDefaultMode: CFStringRef;
    /// Runs the current thread's run loop for up to `seconds`.
    pub fn CFRunLoopRunInMode(mode: CFStringRef, seconds: f64, return_after_source: Boolean)
    -> i32;
    /// Get rule (not retained).
    pub fn CFURLGetString(url: CFTypeRef) -> CFStringRef;
    /// Copy rule. `style` 0 = POSIX.
    pub fn CFURLCopyFileSystemPath(url: CFTypeRef, style: CFIndex) -> CFStringRef;
    pub fn CFURLCopyScheme(url: CFTypeRef) -> CFStringRef;
}

/// `SecCodeCheckValidity`: the file on disk was replaced since the process started (an app updated itself).
pub const errSecCSStaticCodeChanged: i32 = -67034;

// `csops` operations and values (xnu `kern/cs_blobs.h`, `sys/codesign.h`).
pub const CS_OPS_STATUS: u32 = 0;
pub const CS_OPS_IDENTITY: u32 = 11;
pub const CS_OPS_TEAMID: u32 = 14;
pub const CS_OPS_VALIDATION_CATEGORY: u32 = 17;
pub const CS_VALID: u32 = 1;
pub const CS_VALIDATION_CATEGORY_APP_STORE: u32 = 4;
pub const CS_VALIDATION_CATEGORY_DEVELOPER_ID: u32 = 6;

unsafe extern "C" {
    /// The kernel's own record of a running process's code signature (libSystem; not in the SDK headers).
    pub fn csops(pid: i32, op: u32, buf: *mut c_void, size: usize) -> i32;
}

// Code signing (Security.framework): who signed a running process.
#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    pub fn SecCodeCopyGuestWithAttributes(
        host: CFTypeRef,
        attributes: CFDictionaryRef,
        flags: u32,
        guest: *mut CFTypeRef,
    ) -> i32;
    pub fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> i32;
    /// Compiles a code requirement (the caller releases it).
    pub fn SecRequirementCreateWithString(
        text: CFTypeRef,
        flags: u32,
        requirement: *mut CFTypeRef,
    ) -> i32;
    /// The certificate as DER bytes (a CFData the caller releases).
    pub fn SecCertificateCopyData(cert: CFTypeRef) -> CFTypeRef;
    pub fn SecCodeCopySigningInformation(
        code: CFTypeRef,
        flags: u32,
        information: *mut CFDictionaryRef,
    ) -> i32;
}
/// `kSecCSSigningInformation`: include the signer (team id) in the information.
pub const kSecCSSigningInformation: u32 = 1 << 1;
/// `kCFNumberSInt32Type`.
pub const kCFNumberSInt32Type: i32 = 3;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub static kAXTrustedCheckOptionPrompt: CFStringRef;
    pub fn AXIsProcessTrusted() -> Boolean;
    pub fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
    pub fn AXUIElementGetTypeID() -> CFTypeID;
    pub fn AXUIElementCreateApplication(pid: pid_t) -> AXUIElementRef;
    pub fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    pub fn AXUIElementCopyAttributeValue(
        el: AXUIElementRef,
        attr: CFStringRef,
        out: *mut CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementCopyMultipleAttributeValues(
        el: AXUIElementRef,
        attrs: CFArrayRef,
        options: u32,
        out: *mut CFArrayRef,
    ) -> AXError;
    pub fn AXUIElementCopyAttributeNames(el: AXUIElementRef, out: *mut CFArrayRef) -> AXError;
    /// Whether `attr` can be set on `el` (`settable` is written only on success).
    pub fn AXUIElementIsAttributeSettable(
        el: AXUIElementRef,
        attr: CFStringRef,
        settable: *mut Boolean,
    ) -> AXError;
    pub fn AXUIElementCopyAttributeValues(
        element: AXUIElementRef,
        attribute: CFStringRef,
        index: CFIndex,
        max_values: CFIndex,
        values: *mut CFArrayRef,
    ) -> AXError;
    pub fn AXUIElementGetAttributeValueCount(
        el: AXUIElementRef,
        attr: CFStringRef,
        count: *mut CFIndex,
    ) -> AXError;
    pub fn AXUIElementCopyActionNames(el: AXUIElementRef, out: *mut CFArrayRef) -> AXError;
    pub fn AXUIElementPerformAction(el: AXUIElementRef, action: CFStringRef) -> AXError;
    pub fn AXUIElementSetAttributeValue(
        el: AXUIElementRef,
        attr: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementSetMessagingTimeout(el: AXUIElementRef, seconds: f32) -> AXError;
    pub fn AXUIElementGetPid(el: AXUIElementRef, pid: *mut pid_t) -> AXError;

    pub fn AXUIElementCopyElementAtPosition(
        app: AXUIElementRef,
        x: f32,
        y: f32,
        out: *mut AXUIElementRef,
    ) -> AXError;
    pub fn AXValueCreate(the_type: u32, value: *const c_void) -> AXValueRef;
    pub fn AXObserverCreate(
        pid: pid_t,
        callback: AXObserverCallback,
        out: *mut AXObserverRef,
    ) -> AXError;
    pub fn AXObserverAddNotification(
        observer: AXObserverRef,
        el: AXUIElementRef,
        notification: CFStringRef,
        refcon: *mut c_void,
    ) -> AXError;
    pub fn AXValueGetTypeID() -> CFTypeID;
    pub fn AXValueGetType(v: AXValueRef) -> u32;
    pub fn AXValueGetValue(v: AXValueRef, the_type: u32, out: *mut c_void) -> Boolean;

    /// Private but long-stable: the CGWindowID behind an AX window element.
    pub fn _AXUIElementGetWindow(el: AXUIElementRef, out: *mut CGWindowID) -> AXError;
    /// Private (window switchers such as AltTab use it the same way): the element behind a 20-byte
    /// "remote token" (pid i32, 0 i32, 0x636f636f i32, element id u64). The only way to an app's
    /// windows on another Space: `AXWindows` lists the current Space's only. The caller owns the result.
    /// Fallback when it is gone: those windows stay unlisted, as before.
    pub fn _AXUIElementCreateWithRemoteToken(token: CFTypeRef) -> AXUIElementRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGEventSourceCreate(state: i32) -> CGEventSourceRef;
    pub fn CGEventCreate(source: CGEventSourceRef) -> CGEventRef;
    pub fn CGEventGetLocation(ev: CGEventRef) -> CGPoint;
    pub fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        key: CGKeyCode,
        key_down: bool,
    ) -> CGEventRef;
    pub fn CGEventKeyboardSetUnicodeString(ev: CGEventRef, len: usize, s: *const u16);
    pub fn CGEventKeyboardGetUnicodeString(
        ev: CGEventRef,
        max_len: usize,
        actual_len: *mut usize,
        s: *mut u16,
    );
    pub fn CGEventCreateMouseEvent(
        source: CGEventSourceRef,
        ty: u32,
        at: CGPoint,
        button: u32,
    ) -> CGEventRef;
    pub fn CGEventSetFlags(ev: CGEventRef, flags: u64);
    pub fn CGEventSetLocation(ev: CGEventRef, at: CGPoint);
    pub fn CGEventCreateScrollWheelEvent2(
        source: CGEventSourceRef,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    pub fn CGEventSetIntegerValueField(ev: CGEventRef, field: u32, value: i64);
    pub fn CGEventPostToPid(pid: pid_t, ev: CGEventRef);
    /// Seconds since the last event of `ty` from `state` (HID: the user's own hardware).
    pub fn CGEventSourceSecondsSinceLastEventType(state: i32, ty: u32) -> f64;
    /// How many events of `ty` `state` has seen (HID: the user's own hardware), a
    /// running counter.
    pub fn CGEventSourceCounterForEventType(state: i32, ty: u32) -> u32;
    /// Whether mouse button `button` (0 left, 1 right, 2 other) is down.
    pub fn CGEventSourceButtonState(state: i32, button: u32) -> Boolean;
    /// Whether the key `key` (a virtual key code) is down.
    pub fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    /// The modifier keys held now (a `CGEventFlags` mask).
    pub fn CGEventSourceFlagsState(state: i32) -> u64;
    pub fn CGPreflightScreenCaptureAccess() -> bool;
    pub fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
    pub fn CGRequestScreenCaptureAccess() -> bool;
    pub fn CGImageGetWidth(image: *const c_void) -> usize;
    pub fn CGImageGetHeight(image: *const c_void) -> usize;
    /// The colour space, the context and the image made from it are the caller's to release.
    pub fn CGColorSpaceCreateDeviceRGB() -> CFTypeRef;
    /// With no `data`, the context keeps its own pixels (origin at the bottom left).
    pub fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CFTypeRef,
        bitmap_info: u32,
    ) -> CFTypeRef;
    pub fn CGBitmapContextCreateImage(context: CFTypeRef) -> *const c_void;
    pub fn CGContextDrawImage(context: CFTypeRef, rect: CGRect, image: *const c_void);
    pub fn CGContextSetRGBFillColor(context: CFTypeRef, r: f64, g: f64, b: f64, a: f64);
    pub fn CGContextFillRect(context: CFTypeRef, rect: CGRect);
    pub fn CGWindowListCopyWindowInfo(option: u32, relative_to: CGWindowID) -> CFArrayRef;
    pub static kCGWindowLayer: CFStringRef;
    pub static kCGWindowOwnerPID: CFStringRef;
    pub static kCGWindowNumber: CFStringRef;
    pub static kCGWindowName: CFStringRef;
    /// A CFBoolean, left out for a window that isn't on screen.
    pub static kCGWindowIsOnscreen: CFStringRef;
    /// Fills `displays` (room for `max`) with the active displays; 0 on success.
    pub fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    /// A display's frame in global points (origin at the main display's top left).
    pub fn CGDisplayBounds(display: u32) -> CGRect;
}

/// `CGImageAlphaInfo`: four bytes a pixel, the last one unused.
pub const kCGImageAlphaNoneSkipLast: u32 = 5;

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    pub static kCGImageDestinationLossyCompressionQuality: CFStringRef;
    pub static kCGImageDestinationImageMaxPixelSize: CFStringRef;
    /// The source and the image it creates are the caller's to release.
    pub fn CGImageSourceCreateWithData(data: CFTypeRef, options: CFDictionaryRef) -> CFTypeRef;
    pub fn CGImageSourceCreateImageAtIndex(
        source: CFTypeRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> *const c_void;
    pub fn CGImageDestinationCreateWithData(
        data: CFTypeRef,
        ty: CFStringRef,
        count: usize,
        options: CFDictionaryRef,
    ) -> CFTypeRef;
    pub fn CGImageDestinationAddImage(
        dest: CFTypeRef,
        image: *const c_void,
        properties: CFDictionaryRef,
    );
    pub fn CGImageDestinationFinalize(dest: CFTypeRef) -> bool;
}

// Carbon (HIToolbox): secure keyboard entry.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    /// Whether some process has turned on secure event input (a password field
    /// or Terminal's Secure Keyboard Entry). Whether this is system-wide or per
    /// front app is not settled here; callers decide what it means.
    pub fn IsSecureEventInputEnabled() -> Boolean;
}

// libSystem
unsafe extern "C" {
    /// `kill(2)`; with `sig` 0 it only checks that `pid` exists.
    pub fn kill(pid: i32, sig: i32) -> i32;
    pub fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    pub fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    /// `notify(3)`: a token whose `notify_check` tells whether `name` was posted since the last check.
    pub fn notify_register_check(name: *const c_char, token: *mut c_int) -> u32;
    pub fn notify_check(token: c_int, posted: *mut c_int) -> u32;
    pub fn sysctlbyname(
        name: *const c_char,
        old: *mut c_void,
        oldlen: *mut usize,
        new: *const c_void,
        newlen: usize,
    ) -> c_int;
    pub fn getentropy(buf: *mut c_void, len: usize) -> i32;
    /// CommonCrypto; `alg` 2 is kCCHmacAlgSHA256.
    pub fn CCHmac(
        alg: u32,
        key: *const c_void,
        key_len: usize,
        data: *const c_void,
        data_len: usize,
        out: *mut c_void,
    );
    // Objective-C runtime (libobjc is part of libSystem's umbrella).
    pub fn objc_getClass(name: *const c_char) -> *mut c_void;
    pub fn sel_registerName(name: *const c_char) -> *mut c_void;
    pub fn class_respondsToSelector(cls: *mut c_void, sel: *mut c_void) -> bool;
    pub fn objc_msgSend();
}

/// Whether process `pid` still exists (`kill(pid, 0)` didn't fail with ESRCH).
pub fn process_alive(pid: i32) -> bool {
    pid > 0
        && (unsafe { kill(pid, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() != Some(3))
}

/// The option key and the "all applications" value for a per-app `AXIsProcessTrustedWithOptions`
/// check: `(kAXTrustedCheckOptionTargetBundleIdentifier, kAXTrustedCheckTargetAllApplications)`.
/// `None` before macOS 27.3, which has neither, so they are looked up at run time.
pub fn ax_target_check() -> Option<(CFStringRef, CFStringRef)> {
    let get = |name: &std::ffi::CStr| unsafe {
        // -2 is RTLD_DEFAULT. The symbol is the address of the CFStringRef.
        let p = dlsym(-2isize as *mut c_void, name.as_ptr()) as *const CFStringRef;
        (!p.is_null()).then(|| *p).filter(|s| !s.is_null())
    };
    Some((
        get(c"kAXTrustedCheckOptionTargetBundleIdentifier")?,
        get(c"kAXTrustedCheckTargetAllApplications")?,
    ))
}
