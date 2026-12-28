//! Finding, listing and launching apps.

use crate::EngineError;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication,
    NSWorkspace,
};
use objc2_foundation::{NSBundle, NSString, NSURL};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AppInfo {
    pub name: String,
    pub bundle_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<i32>,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Running apps with a Dock presence (regular activation policy).
pub fn running() -> Vec<AppInfo> {
    let ws = NSWorkspace::sharedWorkspace();
    let mut out = Vec::new();
    for app in ws.runningApplications().iter() {
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            continue;
        }
        let Some(bundle) = app.bundleIdentifier().map(|s| s.to_string()) else {
            continue;
        };
        out.push(AppInfo {
            name: app
                .localizedName()
                .map(|s| s.to_string())
                .unwrap_or_else(|| bundle.clone()),
            bundle_id: bundle,
            pid: Some(app.processIdentifier()),
            running: true,
            path: app
                .bundleURL()
                .and_then(|u| u.path())
                .map(|p| p.to_string()),
        });
    }
    out
}

/// `running`, the ones whose windows are most in front first (those with none on screen last).
pub fn running_front_first() -> Vec<AppInfo> {
    let front = anycu_input::window_owners();
    let mut v = running();
    v.sort_by_key(|a| {
        front
            .iter()
            .position(|p| Some(*p) == a.pid)
            .unwrap_or(usize::MAX)
    });
    v
}

/// The app macOS opens `https` links with, as installed (never with a pid).
pub fn default_for_web() -> Option<AppInfo> {
    let url = NSURL::URLWithString(&NSString::from_str("https://example.com"))?;
    let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&url)?;
    read_bundle(Path::new(&app.path()?.to_string()))
}

fn app_dirs() -> Vec<PathBuf> {
    let mut v = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        v.push(Path::new(&home).join("Applications"));
    }
    v
}

fn read_bundle(path: &Path) -> Option<AppInfo> {
    let ns = NSString::from_str(path.to_str()?);
    let bundle = NSBundle::bundleWithPath(&ns)?;
    let id = bundle.bundleIdentifier()?.to_string();
    let name = path.file_stem()?.to_string_lossy().into_owned();
    Some(AppInfo {
        name,
        bundle_id: id,
        pid: None,
        running: false,
        path: Some(path.to_string_lossy().into_owned()),
    })
}

type AppCache = Mutex<Option<(Instant, Vec<AppInfo>)>>;

/// Installed apps (cached for 60 s; scanning is ~50–150 ms).
pub fn installed() -> Vec<AppInfo> {
    static CACHE: OnceLock<AppCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Some((at, v)) = cache.lock().unwrap().as_ref()
        && at.elapsed() < Duration::from_secs(60)
    {
        return v.clone();
    }
    let mut out = Vec::new();
    for dir in app_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "app")
                && let Some(info) = read_bundle(&p)
            {
                out.push(info);
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.bundle_id == b.bundle_id);
    *cache.lock().unwrap() = Some((Instant::now(), out.clone()));
    out
}

/// Running apps first, then installed apps that are not running.
pub fn all() -> Vec<AppInfo> {
    let mut v = running();
    for app in installed() {
        if !v
            .iter()
            .any(|r| r.bundle_id.eq_ignore_ascii_case(&app.bundle_id))
        {
            v.push(app);
        }
    }
    v
}

/// Finds an app by bundle id, name, or `pid:N`. Prefers running apps.
pub fn find(query: &str) -> Result<AppInfo, EngineError> {
    let q = query.trim();
    if let Some(pid) = q.strip_prefix("pid:").and_then(|p| p.parse::<i32>().ok()) {
        return running()
            .into_iter()
            .find(|a| a.pid == Some(pid))
            .ok_or_else(|| EngineError::AppNotFound(q.into()));
    }
    let ql = q.to_lowercase();
    let ql_trim = ql.trim_end_matches(".app");
    let matches =
        |a: &AppInfo| a.bundle_id.to_lowercase() == ql || a.name.to_lowercase() == ql_trim;
    let found: Vec<AppInfo> = running().into_iter().filter(matches).collect();
    // Two copies of one app (another Chrome for Testing, a second Electron app): never
    // guess which one the agent means.
    if found.len() > 1 {
        return Err(EngineError::Ambiguous {
            query: q.to_string(),
            candidates: found,
        });
    }
    if let Some(a) = found.into_iter().next() {
        return Ok(a);
    }
    installed()
        .into_iter()
        .find(matches)
        .ok_or_else(|| EngineError::AppNotFound(q.into()))
}

/// The refusal for a name that several running apps answer to.
pub(crate) fn ambiguous(q: &str, found: &[AppInfo]) -> String {
    let list: Vec<String> = found
        .iter()
        .map(|a| {
            format!(
                "pid:{} ({})",
                a.pid.unwrap_or_default(),
                a.path.as_deref().unwrap_or("unknown location")
            )
        })
        .collect();
    format!(
        "{} running apps are called \"{q}\": {}. Nothing was done. Pass app=\"pid:N\" for the one you mean (ask the user if you're not sure).",
        found.len(),
        list.join(", ")
    )
}

/// The app macOS reports as active.
pub(crate) fn active_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier())
        .filter(|p| *p > 0)
}

/// Pid of the app that owns the user's frontmost window.
pub fn front_pid() -> Option<i32> {
    anycu_input::front_window_owner(active_pid())
}

/// Launches an app in the background (`open -g`), waits for it, and gives the
/// front back to the user's app if the launch stole it.
pub fn launch(app: &AppInfo) -> Result<i32, EngineError> {
    let front = front_pid();
    let status = std::process::Command::new("/usr/bin/open")
        .args(["-g", "-b", &app.bundle_id])
        .status()
        .map_err(|e| EngineError::Launch(format!("{}: {e}", app.name)))?;
    if !status.success() {
        return Err(EngineError::Launch(app.name.clone()));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let pid = loop {
        if let Some(pid) = running()
            .into_iter()
            .find(|a| a.bundle_id == app.bundle_id)
            .and_then(|a| a.pid)
        {
            break pid;
        }
        if Instant::now() > deadline {
            return Err(EngineError::Launch(format!("{} did not start", app.name)));
        }
        sleep(Duration::from_millis(100));
    };
    // Wait briefly for its first window, then undo any focus steal.
    let el = anycu_ax::Element::application(pid);
    let deadline = Instant::now() + Duration::from_secs(5);
    // (No use waiting when macOS doesn't let us see them.)
    while el.windows().is_empty()
        && el.attr("AXRole").err() != Some(anycu_ax::AxError::ApiDisabled)
        && Instant::now() < deadline
    {
        sleep(Duration::from_millis(100));
    }
    if let Some(prev) = front
        && prev != pid
        && front_pid() == Some(pid)
    {
        restore_front(prev);
    }
    Ok(pid)
}

/// Re-activates the user's previous front app (best effort).
pub fn restore_front(pid: i32) {
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        #[allow(deprecated)]
        app.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

/// Who signed a running process's code, from the system's view of that
/// process (it can't report this about itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// Signing identifier, e.g. `com.anthropic.claude-code`.
    pub identifier: Option<String>,
    /// Apple Developer team id, only when Apple's certificates vouch for it; `None` for Apple's
    /// own and unsigned code.
    pub team: Option<String>,
    /// Apple's own code (its certificates, not only a `com.apple.` identifier).
    pub apple: bool,
    /// The signature is intact (the code wasn't changed after signing).
    pub valid: bool,
    /// The signer's own certificate (the leaf, DER); `None` for an ad-hoc signature.
    pub cert: Option<Vec<u8>>,
}

/// Reads the code signature of process `pid`. `None` when the process is gone
/// or carries no signature at all.
pub fn signature(pid: i32) -> Option<Signature> {
    use anycu_sys::*;
    unsafe {
        let key = anycu_ax::cfstr("pid");
        let n = CFNumberCreate(
            std::ptr::null(),
            kCFNumberSInt32Type,
            (&raw const pid).cast(),
        );
        if n.is_null() {
            return None;
        }
        let keys = [key.as_ptr()];
        let vals = [n];
        let attrs = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            1,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        CFRelease(n);
        if attrs.is_null() {
            return None;
        }
        let mut code: CFTypeRef = std::ptr::null();
        let st = SecCodeCopyGuestWithAttributes(std::ptr::null(), attrs, 0, &mut code);
        CFRelease(attrs);
        if st != 0 || code.is_null() {
            return None;
        }
        let check = SecCodeCheckValidity(code, 0, std::ptr::null());
        if check == errSecCSStaticCodeChanged
            && let Some(s) = running_signature(pid)
        {
            CFRelease(code);
            return Some(s);
        }
        let valid = check == 0;
        let meets = |requirement: &str| {
            let text = anycu_ax::cfstr(requirement);
            let mut req: CFTypeRef = std::ptr::null();
            if SecRequirementCreateWithString(text.as_ptr(), 0, &mut req) != 0 || req.is_null() {
                return false;
            }
            let met = SecCodeCheckValidity(code, 0, req) == 0;
            CFRelease(req);
            met
        };
        let mut info: CFDictionaryRef = std::ptr::null();
        let st = SecCodeCopySigningInformation(code, kSecCSSigningInformation, &mut info);
        if st != 0 || info.is_null() {
            CFRelease(code);
            return None;
        }
        let get = |k: &str| {
            let key = anycu_ax::cfstr(k);
            let v = CFDictionaryGetValue(info, key.as_ptr());
            (!v.is_null() && CFGetTypeID(v) == CFStringGetTypeID())
                .then(|| anycu_ax::cf_string(v))
                .filter(|s| !s.is_empty())
        };
        let identifier = get("identifier");
        let team = get("teamid").filter(|t| team_requirement(t).is_some_and(|r| meets(&r)));
        let apple = meets("anchor apple");
        CFRelease(code);
        let certs = CFDictionaryGetValue(info, anycu_ax::cfstr("certificates").as_ptr());
        let mut cert = None;
        if !certs.is_null()
            && CFGetTypeID(certs) == CFArrayGetTypeID()
            && CFArrayGetCount(certs) > 0
        {
            let data = SecCertificateCopyData(CFArrayGetValueAtIndex(certs, 0));
            if !data.is_null() {
                let len = CFDataGetLength(data) as usize;
                cert = Some(std::slice::from_raw_parts(CFDataGetBytePtr(data), len).to_vec());
                CFRelease(data);
            }
        }
        CFRelease(info);
        if identifier.is_none() && team.is_none() {
            return None;
        }
        Some(Signature {
            identifier,
            team,
            apple,
            valid,
            cert,
        })
    }
}

/// What code must meet for its team id to count: Apple issued the certificate to that team, or
/// signed it for the App Store. The id alone is text anyone can sign a program with
/// (`codesign -s - --team-identifier …`), and such a signature is still an intact one.
fn team_requirement(team: &str) -> Option<String> {
    let plain = !team.is_empty() && team.bytes().all(|b| b.is_ascii_alphanumeric());
    plain.then(|| {
        format!(
            "anchor apple generic and (certificate leaf[subject.OU] = \"{team}\" or certificate leaf[field.1.2.840.113635.100.6.1.9] exists)"
        )
    })
}

/// The signature of a process whose file was replaced while it runs (Chrome updates itself this
/// way), from the kernel. The file can't be asked: a program could put another maker's app in its
/// own place. `None` unless macOS checked it as Developer ID or App Store code, whose team id is vouched for.
fn running_signature(pid: i32) -> Option<Signature> {
    use anycu_sys::*;
    let read = |op: u32, buf: &mut [u8]| unsafe {
        csops(pid, op, buf.as_mut_ptr().cast(), buf.len()) == 0
    };
    let number = |op| {
        let mut b = [0u8; 4];
        read(op, &mut b).then(|| u32::from_ne_bytes(b))
    };
    // Text comes after an 8-byte header and ends with a NUL.
    let text = |op| {
        let mut b = [0u8; 1024];
        read(op, &mut b)
            .then(|| {
                std::ffi::CStr::from_bytes_until_nul(&b[8..])
                    .ok()?
                    .to_str()
                    .ok()
            })
            .flatten()
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    if number(CS_OPS_STATUS)? & CS_VALID == 0
        || !matches!(
            number(CS_OPS_VALIDATION_CATEGORY)?,
            CS_VALIDATION_CATEGORY_DEVELOPER_ID | CS_VALIDATION_CATEGORY_APP_STORE
        )
    {
        return None;
    }
    Some(Signature {
        identifier: text(CS_OPS_IDENTITY),
        team: Some(text(CS_OPS_TEAMID)?),
        apple: false,
        valid: true,
        cert: None,
    })
}

#[cfg(test)]
mod signature_tests {
    /// A team id written into an ad-hoc signature is intact and not vouched for. (Only files are
    /// checked: the forged program is never started.)
    #[test]
    fn a_forged_team_is_not_vouched_for() {
        let file = std::env::temp_dir().join(format!("us-forged-{}", std::process::id()));
        std::fs::copy("/usr/bin/true", &file).unwrap();
        let codesign = |args: &[&str]| {
            let mut c = std::process::Command::new("/usr/bin/codesign");
            c.args(args).arg(&file).output().unwrap().status.success()
        };
        let team = "Q6L2SF6YDW";
        assert!(codesign(&["-f", "-s", "-", "--team-identifier", team]));
        assert!(codesign(&["-v"]), "the signature is intact");
        let vouched = super::team_requirement(team).unwrap();
        assert!(!codesign(&["-v", &format!("-R={vouched}")]));
        assert!(!codesign(&["-v", "-R=anchor apple"]));
        let _ = std::fs::remove_file(&file);
        assert_eq!(super::team_requirement("A\" or anchor apple"), None);
    }

    /// An ad-hoc program that puts a properly signed file in its own place stays untrusted.
    ///
    /// Runs in CI only. It starts a program, then replaces and deletes its file within milliseconds. macOS 27.3.1's
    /// `syspolicyd` checks a program just after it starts and crashes when the file is already gone; `tccd` then waits
    /// for it, WindowServer waits for `tccd`, and the watchdog kills WindowServer: the user is thrown to the login window.
    /// `cargo test -p anycu-engine a_replaced_file_lends_no_signature -- --ignored`
    #[test]
    #[ignore = "can crash syspolicyd and log the user out (macOS 27.3.1); CI only"]
    fn a_replaced_file_lends_no_signature() {
        let dir = std::env::temp_dir().join(format!("anycu-sig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, signed) = (dir.join("sleeper"), dir.join("signed"));
        std::fs::copy("/bin/sleep", &exe).unwrap();
        std::fs::copy("/bin/ls", &signed).unwrap();
        let status = std::process::Command::new("codesign")
            .args(["-f", "-s", "-"])
            .arg(&exe)
            .status()
            .unwrap();
        assert!(status.success());
        let mut child = std::process::Command::new(&exe).arg("30").spawn().unwrap();
        std::fs::rename(&signed, &exe).unwrap();
        let s = super::signature(child.id() as i32);
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!s.is_some_and(|s| s.valid));
    }

    /// Needs Chrome running after it updated itself: `ANYCU_TEST_PID=<pid> cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn an_app_that_updated_itself_keeps_its_signer() {
        let pid = std::env::var("ANYCU_TEST_PID").unwrap().parse().unwrap();
        let s = super::signature(pid).unwrap();
        assert!(s.valid);
        assert_eq!(s.team.as_deref(), Some("EQHXZ8M8AV"));
        assert_eq!(s.identifier.as_deref(), Some("com.google.Chrome"));
    }

    #[test]
    fn reads_a_signed_process() {
        // launchd (pid 1) is Apple-signed; this test binary may be ad-hoc signed.
        let s = super::signature(1).expect("launchd is signed");
        assert!(s.valid);
        assert!(
            s.identifier
                .as_deref()
                .is_some_and(|i| i.starts_with("com.apple."))
        );
        assert_eq!(s.team, None);
        assert!(s.cert.is_some_and(|c| !c.is_empty()));
    }
}

#[cfg(test)]
mod ambiguity_tests {
    #[test]
    fn two_copies_are_named_not_guessed() {
        let a = |pid, path: &str| super::AppInfo {
            name: "Google Chrome for Testing".into(),
            bundle_id: "com.google.chrome.for.testing".into(),
            pid: Some(pid),
            running: true,
            path: Some(path.into()),
        };
        let m = super::ambiguous(
            "Google Chrome for Testing",
            &[a(1, "/A/x.app"), a(2, "/B/y.app")],
        );
        assert!(m.starts_with("2 running apps are called"), "{m}");
        assert!(
            m.contains("pid:1 (/A/x.app)")
                && m.contains("pid:2 (/B/y.app)")
                && m.contains("Nothing was done")
        );
    }
}
