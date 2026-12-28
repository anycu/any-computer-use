//! Window screenshots for agents, through ScreenCaptureKit.
//!
//! Captures one window (even when it is behind other windows), scales it so the
//! long edge fits a limit, and encodes JPEG. No policy here.

use anycu_sys::*;
use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_core_graphics::CGImage;
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
};
use std::ffi::c_void;
use std::fmt;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    NoPermission,
    WindowNotFound(u32),
    Timeout,
    Failed(String),
    Encode,
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPermission => write!(f, "Screen Recording permission is not granted"),
            Self::WindowNotFound(w) => write!(f, "window {w} is not available to capture"),
            Self::Timeout => write!(f, "capture timed out"),
            Self::Failed(m) => write!(f, "capture failed: {m}"),
            Self::Encode => write!(f, "could not encode the image"),
        }
    }
}

impl std::error::Error for CaptureError {}

/// An encoded window image and how it maps to screen points.
#[derive(Clone)]
pub struct Shot {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Window frame in screen points (top-left origin).
    pub frame: CGRect,
    /// Image pixels per screen point (`width / frame.width`).
    pub scale: f64,
    pub elapsed: Duration,
}

impl Shot {
    /// Converts a point in this image to screen coordinates.
    pub fn to_screen(&self, x: f64, y: f64) -> CGPoint {
        CGPoint {
            x: self.frame.origin.x + x / self.scale,
            y: self.frame.origin.y + y / self.scale,
        }
    }

    /// Converts a screen point to this image's coordinates.
    pub fn to_image(&self, p: CGPoint) -> (f64, f64) {
        (
            (p.x - self.frame.origin.x) * self.scale,
            (p.y - self.frame.origin.y) * self.scale,
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Longest image edge in pixels.
    pub max_edge: u32,
    /// JPEG quality 0.0–1.0.
    pub quality: f32,
}

impl Default for Options {
    fn default() -> Self {
        // ~1.15 MP at 16:10, in the range vision models handle without resampling.
        Self {
            max_edge: 1456,
            quality: 0.75,
        }
    }
}

pub fn has_permission() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// Shows the system Screen Recording prompt if not yet decided.
pub fn request_permission() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

/// Whether the window server shows this process the title of another app's window on screen,
/// which it does only with the Screen Recording permission. Asks nothing of the user, and
/// follows a change of the permission at once (`has_permission` can keep the answer the
/// process got at launch).
pub fn sees_titles() -> bool {
    let me = std::process::id() as i64;
    unsafe {
        let list = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            0,
        );
        if list.is_null() {
            return false;
        }
        let num = |d: *const c_void, key: CFStringRef| {
            let (v, mut n) = (CFDictionaryGetValue(d, key), -1i64);
            (!v.is_null()
                && CFNumberGetValue(v, kCFNumberSInt64Type, &mut n as *mut _ as *mut c_void) != 0)
                .then_some(n)
        };
        let seen = (0..CFArrayGetCount(list)).any(|i| {
            let d = CFArrayGetValueAtIndex(list, i);
            let name = CFDictionaryGetValue(d, kCGWindowName);
            // Some system windows on other layers always show their name.
            num(d, kCGWindowLayer) == Some(0)
                && num(d, kCGWindowOwnerPID).is_some_and(|p| p != me)
                && !name.is_null()
                && CFStringGetLength(name) > 0
        });
        CFRelease(list);
        seen
    }
}

/// Whether ScreenCaptureKit really answers with something to capture. `None`: it didn't answer
/// in time. Takes 20 to 60 ms and up to 4 s: never on the main thread. Without the permission it
/// can show the system prompt, so call it only when `has_permission` or `sees_titles` says yes.
pub fn probe() -> Option<bool> {
    match fresh_content() {
        Ok(c) => Some(unsafe { c.displays() }.count() > 0),
        Err(CaptureError::Timeout) => None,
        Err(_) => Some(false),
    }
}

struct SendPtr<T>(Retained<T>);
unsafe impl<T> Send for SendPtr<T> {}

const WAIT: Duration = Duration::from_secs(4);

type ContentCache = Mutex<Option<(Instant, SendPtr<SCShareableContent>)>>;

/// Shareable content is expensive to list (~20–60 ms); reuse it briefly.
fn shareable_content() -> Result<Retained<SCShareableContent>, CaptureError> {
    let cache = CONTENT_CACHE.get_or_init(|| Mutex::new(None));
    if let Some((at, c)) = cache.lock().unwrap().as_ref()
        && at.elapsed() < Duration::from_millis(750)
    {
        return Ok(c.0.clone());
    }
    let (tx, rx) = mpsc::channel::<Result<SendPtr<SCShareableContent>, String>>();
    let tx = Mutex::new(Some(tx));
    let block = RcBlock::new(move |content: *mut SCShareableContent, err: *mut NSError| {
        let res = match unsafe { Retained::retain(content) } {
            Some(c) => Ok(SendPtr(c)),
            None => Err(unsafe { err.as_ref() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_default()),
        };
        if let Some(tx) = tx.lock().unwrap().take() {
            let _ = tx.send(res);
        }
    });
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, false, &block,
        );
    }
    match rx.recv_timeout(WAIT) {
        Ok(Ok(c)) => {
            *cache.lock().unwrap() = Some((Instant::now(), SendPtr(c.0.clone())));
            Ok(c.0)
        }
        Ok(Err(m)) if !has_permission() || m.to_lowercase().contains("declined") => {
            Err(CaptureError::NoPermission)
        }
        Ok(Err(m)) => Err(CaptureError::Failed(m)),
        Err(_) => Err(CaptureError::Timeout),
    }
}

/// On-screen windows of `pid` that show one of the open menus or pop-overs whose frames
/// are `frames` (screen points, top-left origin): only windows at pop-up levels whose
/// frame matches one of those rects (each covers at least 80% of the other), so a pop-up
/// merely near or over the agent's window (the user's autofill list, a menu the user
/// opened in another window) and the app's status items are left out. Listed fresh (a
/// menu opened a moment ago is not in the cached list).
pub fn popup_windows(pid: i32, frames: &[CGRect]) -> Vec<u32> {
    let Ok(content) = fresh_content() else {
        return Vec::new();
    };
    let windows = unsafe { content.windows() };
    let mut out = Vec::new();
    for w in windows.iter() {
        let owner = unsafe { w.owningApplication() }.map(|a| unsafe { a.processID() });
        let layer = unsafe { w.windowLayer() } as i64;
        let f = unsafe { w.frame() };
        let frame = CGRect {
            origin: CGPoint {
                x: f.origin.x,
                y: f.origin.y,
            },
            size: CGSize {
                width: f.size.width,
                height: f.size.height,
            },
        };
        if owner == Some(pid)
            && unsafe { w.isOnScreen() }
            && popup_level(layer)
            && f.size.width >= 24.0
            && f.size.height >= 24.0
            && frames.iter().any(|r| frames_match(frame, *r))
        {
            out.push(unsafe { w.windowID() });
        }
    }
    out
}

/// Window levels of menus, pop-up lists and pop-overs: floating (3) up to pop-up menu (101)
/// and overlay (102), but not the Dock (20), the menu bar (24) or status items (25).
fn popup_level(layer: i64) -> bool {
    (3..=102).contains(&layer) && !matches!(layer, 20 | 24 | 25)
}

/// Whether two rects show the same thing: their overlap covers at least 80% of each (a
/// pop-over's window adds its arrow and a margin to the element's frame).
fn frames_match(a: CGRect, b: CGRect) -> bool {
    let area = |r: CGRect| r.size.width.max(0.0) * r.size.height.max(0.0);
    let w = (a.origin.x + a.size.width).min(b.origin.x + b.size.width) - a.origin.x.max(b.origin.x);
    let h =
        (a.origin.y + a.size.height).min(b.origin.y + b.size.height) - a.origin.y.max(b.origin.y);
    if w <= 0.0 || h <= 0.0 {
        return false;
    }
    let overlap = w * h;
    overlap >= 0.8 * area(a) && overlap >= 0.8 * area(b) && area(a) > 0.0 && area(b) > 0.0
}

/// The shareable content listed now, refreshing the cache.
fn fresh_content() -> Result<Retained<SCShareableContent>, CaptureError> {
    if let Some(cache) = CONTENT_CACHE.get() {
        *cache.lock().unwrap() = None;
    }
    shareable_content()
}

static CONTENT_CACHE: OnceLock<ContentCache> = OnceLock::new();

fn find_window(wid: u32) -> Result<Retained<SCWindow>, CaptureError> {
    let content = shareable_content()?;
    let windows = unsafe { content.windows() };
    for w in windows.iter() {
        if unsafe { w.windowID() } == wid {
            return Ok(w);
        }
    }
    Err(CaptureError::WindowNotFound(wid))
}

/// Captures one window by CGWindowID.
pub fn capture_window(wid: u32, opts: Options) -> Result<Shot, CaptureError> {
    capture_window_in(wid, None, opts)
}

/// Captures one window, where `bounds` (screen points) is the area the
/// capture really covers when that differs from the window's own frame:
/// ScreenCaptureKit draws a window together with its attached sheet (or a
/// sheet together with its parent window), scaled into the image. With the
/// right bounds the image has their proportions and `Shot::frame` maps its
/// pixels to the screen correctly.
pub fn capture_window_in(
    wid: u32,
    bounds: Option<CGRect>,
    opts: Options,
) -> Result<Shot, CaptureError> {
    take(wid, bounds, opts)?.encode(&[])
}

/// A window's picture before it is encoded.
pub struct Picture {
    image: SendCg,
    frame: CGRect,
    opts: Options,
    started: Instant,
}

impl Picture {
    /// The picture as a JPEG, with `fields` (screen points) covered.
    pub fn encode(&self, fields: &[CGRect]) -> Result<Shot, CaptureError> {
        let image = self.image.0;
        let (width, height) = unsafe { (CGImageGetWidth(image), CGImageGetHeight(image)) };
        let (quality, edge) = (self.opts.quality, self.opts.max_edge);
        Ok(Shot {
            jpeg: encode_covered(image, quality, edge, self.frame, fields)
                .ok_or(CaptureError::Encode)?,
            width: width as u32,
            height: height as u32,
            scale: width as f64 / self.frame.size.width,
            frame: self.frame,
            elapsed: self.started.elapsed(),
        })
    }
}

/// `capture_window_in`, not encoded yet.
pub fn take(wid: u32, bounds: Option<CGRect>, opts: Options) -> Result<Picture, CaptureError> {
    let started = Instant::now();
    if !has_permission() {
        return Err(CaptureError::NoPermission);
    }
    let window = find_window(wid)?;
    let own = unsafe { window.frame() };
    let (ox, oy, fw, fh) = match bounds {
        Some(b) if b.size.width >= 1.0 && b.size.height >= 1.0 => {
            (b.origin.x, b.origin.y, b.size.width, b.size.height)
        }
        _ => (
            own.origin.x,
            own.origin.y,
            own.size.width.max(1.0),
            own.size.height.max(1.0),
        ),
    };
    let filter = unsafe {
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
    };
    let px_scale = unsafe { filter.pointPixelScale() } as f64;
    let native = (fw * px_scale, fh * px_scale);
    let fit = (opts.max_edge as f64 / native.0.max(native.1)).min(1.0);
    let (w, h) = (
        (native.0 * fit).round().max(1.0) as usize,
        (native.1 * fit).round().max(1.0) as usize,
    );

    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setWidth(w);
        config.setHeight(h);
        config.setShowsCursor(false);
        config.setIgnoreShadowsSingleWindow(true);
        config.setScalesToFit(true);
    }

    let (tx, rx) = mpsc::channel::<Result<SendCg, String>>();
    let tx = Mutex::new(Some(tx));
    let block = RcBlock::new(move |image: *mut CGImage, err: *mut NSError| {
        let res = if image.is_null() {
            Err(unsafe { err.as_ref() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_default())
        } else {
            unsafe { CFRetain(image as CFTypeRef) };
            Ok(SendCg(image as *const c_void))
        };
        if let Some(tx) = tx.lock().unwrap().take() {
            let _ = tx.send(res);
        }
    });
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            &filter,
            &config,
            Some(&block),
        )
    };
    let image = match rx.recv_timeout(WAIT) {
        Ok(Ok(i)) => i,
        Ok(Err(m)) => return Err(CaptureError::Failed(m)),
        Err(_) => return Err(CaptureError::Timeout),
    };
    let frame = CGRect {
        origin: CGPoint { x: ox, y: oy },
        size: CGSize {
            width: fw,
            height: fh,
        },
    };
    Ok(Picture {
        image,
        frame,
        opts,
        started,
    })
}

/// An image this process owns.
struct SendCg(*const c_void);
unsafe impl Send for SendCg {}

impl Drop for SendCg {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

/// Where `field` is in a picture of `area` that is `size` pixels: 2 points larger than it on each
/// side, whole pixels, cut at the picture's edge. `None`: not in the picture.
fn pixels(field: CGRect, area: CGRect, size: (usize, usize)) -> Option<CGRect> {
    let (w, h) = (size.0 as f64, size.1 as f64);
    let (sx, sy) = (w / area.size.width, h / area.size.height);
    let (x, y) = (
        field.origin.x - area.origin.x,
        field.origin.y - area.origin.y,
    );
    let (x0, y0) = (
        ((x - 2.0) * sx).floor().max(0.0),
        ((y - 2.0) * sy).floor().max(0.0),
    );
    let (x1, y1) = (
        ((x + field.size.width + 2.0) * sx).ceil().min(w),
        ((y + field.size.height + 2.0) * sy).ceil().min(h),
    );
    (x1 > x0 && y1 > y0).then_some(CGRect {
        origin: CGPoint { x: x0, y: y0 },
        size: CGSize {
            width: x1 - x0,
            height: y1 - y0,
        },
    })
}

/// `encode_jpeg` of a picture of `area`, with `fields` (in the units of `area`) filled in grey.
/// `None` also when they can't be covered: never a picture without its covers.
fn encode_covered(
    image: *const c_void,
    quality: f32,
    max_edge: u32,
    area: CGRect,
    fields: &[CGRect],
) -> Option<Vec<u8>> {
    let size = unsafe { (CGImageGetWidth(image), CGImageGetHeight(image)) };
    let covers: Vec<CGRect> = fields
        .iter()
        .filter_map(|f| pixels(*f, area, size))
        .collect();
    if covers.is_empty() {
        return encode_jpeg(image, quality, max_edge);
    }
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        let context = CGBitmapContextCreate(
            std::ptr::null_mut(),
            size.0,
            size.1,
            8,
            0,
            space,
            kCGImageAlphaNoneSkipLast,
        );
        CFRelease(space);
        if context.is_null() {
            return None;
        }
        let all = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: size.0 as f64,
                height: size.1 as f64,
            },
        };
        CGContextDrawImage(context, all, image);
        CGContextSetRGBFillColor(context, 0.5, 0.5, 0.5, 1.0);
        for mut c in covers {
            // The context counts from the bottom.
            c.origin.y = all.size.height - c.origin.y - c.size.height;
            CGContextFillRect(context, c);
        }
        let covered = CGBitmapContextCreateImage(context);
        CFRelease(context);
        if covered.is_null() {
            return None;
        }
        encode_jpeg(SendCg(covered).0, quality, max_edge)
    }
}

/// An encoded image as a JPEG whose long edge is at most `max_edge` pixels (never enlarged), with
/// `fields` covered. They and `area`, what the image shows, are in the same units.
pub fn shrink(
    image: &[u8],
    max_edge: u32,
    quality: f32,
    area: CGRect,
    fields: &[CGRect],
) -> Option<Vec<u8>> {
    unsafe {
        let data = CFDataCreate(std::ptr::null(), image.as_ptr(), image.len() as CFIndex);
        if data.is_null() {
            return None;
        }
        let source = CGImageSourceCreateWithData(data, std::ptr::null());
        CFRelease(data);
        if source.is_null() {
            return None;
        }
        let image = CGImageSourceCreateImageAtIndex(source, 0, std::ptr::null());
        CFRelease(source);
        if image.is_null() {
            return None;
        }
        let image = SendCg(image);
        encode_covered(image.0, quality, max_edge, area, fields)
    }
}

fn encode_jpeg(image: *const c_void, quality: f32, max_edge: u32) -> Option<Vec<u8>> {
    unsafe {
        let data = CFDataCreateMutable(std::ptr::null(), 0);
        if data.is_null() {
            return None;
        }
        let ty = cfstr("public.jpeg");
        let dest = CGImageDestinationCreateWithData(data, ty, 1, std::ptr::null());
        CFRelease(ty);
        if dest.is_null() {
            CFRelease(data);
            return None;
        }
        let q = quality as f64;
        let qnum = CFNumberCreate(
            std::ptr::null(),
            kCFNumberFloat64Type,
            &q as *const f64 as *const c_void,
        );
        // ImageIO enlarges a smaller image to the "max" size.
        let edge = CGImageGetWidth(image)
            .max(CGImageGetHeight(image))
            .min(max_edge as usize) as f64;
        let edgenum = CFNumberCreate(
            std::ptr::null(),
            kCFNumberFloat64Type,
            &edge as *const f64 as *const c_void,
        );
        let keys = [
            kCGImageDestinationLossyCompressionQuality,
            kCGImageDestinationImageMaxPixelSize,
        ];
        let vals = [qnum, edgenum];
        let props = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            2,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        CGImageDestinationAddImage(dest, image, props);
        let ok = CGImageDestinationFinalize(dest);
        let out = ok.then(|| {
            let len = CFDataGetLength(data) as usize;
            std::slice::from_raw_parts(CFDataGetBytePtr(data), len).to_vec()
        });
        CFRelease(props);
        CFRelease(qnum);
        CFRelease(edgenum);
        CFRelease(dest);
        CFRelease(data);
        out
    }
}

fn cfstr(s: &str) -> CFStringRef {
    unsafe {
        CFStringCreateWithBytes(
            std::ptr::null(),
            s.as_ptr(),
            s.len() as CFIndex,
            kCFStringEncodingUTF8,
            0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white 40×20 24-bit BMP.
    fn white() -> Vec<u8> {
        let mut bmp = b"BM".to_vec();
        for n in [
            54 + 2400u32,
            0,
            54,
            40,
            40,
            20,
            1 | 24 << 16,
            0,
            2400,
            0,
            0,
            0,
            0,
        ] {
            bmp.extend(n.to_le_bytes());
        }
        bmp.resize(54 + 2400, 255);
        bmp
    }

    /// The agent's clicks map through the picture's size, so it must be exactly what was asked.
    #[test]
    fn shrinks_and_never_enlarges() {
        let bmp = white();
        let none = rect(0.0, 0.0, 40.0, 20.0);
        let size = |jpeg: Vec<u8>| unsafe {
            let data = CFDataCreate(std::ptr::null(), jpeg.as_ptr(), jpeg.len() as CFIndex);
            let source = CGImageSourceCreateWithData(data, std::ptr::null());
            let image = CGImageSourceCreateImageAtIndex(source, 0, std::ptr::null());
            let size = (CGImageGetWidth(image), CGImageGetHeight(image));
            CFRelease(image);
            CFRelease(source);
            CFRelease(data);
            size
        };
        assert_eq!(size(shrink(&bmp, 10, 0.6, none, &[]).unwrap()), (10, 5));
        assert_eq!(size(shrink(&bmp, 900, 0.6, none, &[]).unwrap()), (40, 20));
        assert!(shrink(b"not an image", 10, 0.6, none, &[]).is_none());
    }

    #[test]
    fn a_field_is_found_in_the_picture_of_its_window() {
        // A 400×200 pt window at (100, 50), pictured at 2 pixels a point.
        let area = rect(100.0, 50.0, 400.0, 200.0);
        let at = |f: CGRect| {
            pixels(f, area, (800, 400)).map(|r| {
                let (o, s) = (r.origin, r.size);
                (o.x, o.y, s.width, s.height)
            })
        };
        // 2 pt larger on each side.
        assert_eq!(
            at(rect(110.0, 60.0, 100.0, 20.0)),
            Some((16.0, 16.0, 208.0, 48.0))
        );
        // Partly out of view: cut at the edges.
        assert_eq!(
            at(rect(80.0, 40.0, 40.0, 20.0)),
            Some((0.0, 0.0, 44.0, 24.0))
        );
        assert_eq!(
            at(rect(490.0, 240.0, 40.0, 20.0)),
            Some((776.0, 376.0, 24.0, 24.0))
        );
        // Scrolled away, or in another window.
        assert_eq!(at(rect(110.0, 300.0, 100.0, 20.0)), None);
        assert_eq!(at(rect(-300.0, 60.0, 100.0, 20.0)), None);
    }

    #[test]
    fn a_covered_field_cannot_be_seen_and_the_rest_can() {
        let area = rect(0.0, 0.0, 40.0, 20.0);
        let jpeg = shrink(&white(), 40, 1.0, area, &[rect(4.0, 4.0, 10.0, 4.0)]).unwrap();
        // Read back pixel by pixel, the top row first.
        let mut px = [0u8; 40 * 20 * 4];
        unsafe {
            let data = CFDataCreate(std::ptr::null(), jpeg.as_ptr(), jpeg.len() as CFIndex);
            let source = CGImageSourceCreateWithData(data, std::ptr::null());
            let image = CGImageSourceCreateImageAtIndex(source, 0, std::ptr::null());
            let space = CGColorSpaceCreateDeviceRGB();
            let context = CGBitmapContextCreate(
                px.as_mut_ptr() as *mut c_void,
                40,
                20,
                8,
                160,
                space,
                kCGImageAlphaNoneSkipLast,
            );
            CGContextDrawImage(context, area, image);
            for r in [context, space, image, source, data] {
                CFRelease(r);
            }
        }
        let grey = |x: usize, y: usize| px[(y * 40 + x) * 4] < 190;
        // The field and 2 pt around it: x 2 to 16, y 2 to 10.
        for (x, y) in [(3, 3), (14, 3), (3, 8), (14, 8), (9, 5)] {
            assert!(grey(x, y), "{x},{y}");
        }
        for (x, y) in [(0, 0), (9, 14), (20, 5), (39, 19), (9, 17)] {
            assert!(!grey(x, y), "{x},{y}");
        }
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
        CGRect {
            origin: CGPoint { x, y },
            size: CGSize {
                width: w,
                height: h,
            },
        }
    }

    /// Only a pop-up window whose frame matches one of the agent's own menus or pop-overs
    /// counts; one merely over or next to the agent's window (the user's) does not, nor do
    /// status items or tooltips.
    #[test]
    fn popups_matching_the_agents_menus_only() {
        let menu = rect(300.0, 200.0, 200.0, 150.0);
        assert!(frames_match(menu, menu));
        // A pop-over window with its arrow (13 pt) and a small margin.
        assert!(frames_match(rect(296.0, 187.0, 208.0, 167.0), menu));
        // The user's pop-up over the agent's window, touching or partly over the menu.
        let agent = rect(100.0, 100.0, 800.0, 600.0);
        assert!(!frames_match(rect(300.0, 200.0, 200.0, 150.0), agent));
        assert!(!frames_match(rect(500.0, 200.0, 200.0, 150.0), menu));
        assert!(!frames_match(rect(350.0, 200.0, 200.0, 150.0), menu));
        assert!(!frames_match(rect(300.0, 200.0, 200.0, 300.0), menu));
        assert!(!frames_match(
            rect(300.0, 200.0, 0.0, 0.0),
            rect(300.0, 200.0, 0.0, 0.0)
        ));
        assert!(popup_level(101) && popup_level(3) && popup_level(8));
        assert!(!popup_level(0) && !popup_level(24) && !popup_level(25) && !popup_level(200));
    }
}
