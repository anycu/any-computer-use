//! After an update of AnyCU this program still runs from a file that is gone, so the app can't
//! check its signature and refuses it. It then replaces itself with the file now at its own path
//! (`execv`: same process, same stdin and stdout), and hands the new program what the agent's
//! session needs to go on. The app judges the new program like any other bridge.

use serde_json::{Value, json};
use std::ffi::{CString, OsString};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::Path;

/// `--handover <descriptor>`: always the last two arguments, only ever added by `exec`.
pub const FLAG: &str = "--handover";

/// What goes along. Read by a *newer* version than the one that wrote it: names stay, and
/// something missing counts as empty.
#[derive(Debug, Default, PartialEq)]
pub struct Carried {
    /// The params of the agent's `initialize`.
    pub init: Value,
    pub session: String,
    /// The last operation number used, not counting the call in flight: it keeps its identity.
    pub next: u64,
    /// The runtime the call in flight was first sent to, if it was.
    pub first_boot: Option<String>,
    /// Requests still to be answered, the one in flight first.
    pub queue: Vec<Value>,
    /// The beginning of a message whose rest is still to be read.
    pub partial: Vec<u8>,
}

impl Carried {
    /// One line of JSON (which never holds a line break itself), then `partial` as it is.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let head = json!({
            "init": self.init, "session": self.session, "next": self.next,
            "first_boot": self.first_boot, "queue": self.queue,
        });
        let mut b = head.to_string().into_bytes();
        b.push(b'\n');
        b.extend(&self.partial);
        b
    }

    pub(crate) fn decode(b: &[u8]) -> Option<Carried> {
        let at = b.iter().position(|c| *c == b'\n')?;
        let mut v: Value = serde_json::from_slice(&b[..at])
            .ok()
            .filter(Value::is_object)?;
        Some(Carried {
            init: v["init"].take(),
            session: v["session"].as_str().filter(|s| !s.is_empty())?.into(),
            next: v["next"].as_u64()?,
            first_boot: v["first_boot"].as_str().map(Into::into),
            queue: v["queue"].as_array_mut().map(std::mem::take)?,
            partial: b[at + 1..].to_vec(),
        })
    }
}

/// The bridge inside an app: `<name>.app/Contents/MacOS/anycu-mcp`, a regular file.
fn replaceable(path: &Path) -> bool {
    let dir = path.parent().unwrap_or(path);
    path.is_absolute()
        && path.ends_with("Contents/MacOS/anycu-mcp")
        && dir
            .ancestors()
            .nth(2)
            .and_then(Path::extension)
            .is_some_and(|e| e == "app")
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Becomes the program now at this one's own path. Returns only when that isn't possible;
/// nothing has changed then.
pub fn exec(carried: &Carried) {
    // (macOS gives the path this program was started with, wherever its file went since.)
    let Some(path) = std::env::current_exe().ok().filter(|p| replaceable(p)) else {
        return;
    };
    let Some(state) = send(&carried.encode()) else {
        return;
    };
    let mut args: Vec<OsString> = std::env::args_os().collect();
    if let Some(i) = args.iter().position(|a| a == FLAG) {
        args.truncate(i);
    }
    args.extend([FLAG.into(), state.as_raw_fd().to_string().into()]);
    let c = |s: OsString| CString::new(s.into_vec()).ok();
    let (Some(path), Some(args)) = (
        c(path.into()),
        args.into_iter().map(c).collect::<Option<Vec<_>>>(),
    ) else {
        return;
    };
    let mut argv: Vec<_> = args.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    // `execv` itself, not `CommandExt::exec`, which resets signal handling even when it fails.
    // SAFETY: the descriptor is open; `path` and `argv` (ended by a null) outlive the call.
    unsafe {
        if libc::fcntl(state.as_raw_fd(), libc::F_SETFD, 0) == 0 {
            libc::execv(path.as_ptr(), argv.as_ptr());
        }
    }
}

/// The reading end of a private connection that already holds all of `bytes`; None when they
/// don't fit.
// shortcut: about 4 MB (one huge paste or more); beyond that the agent is asked to restart.
fn send(bytes: &[u8]) -> Option<UnixStream> {
    let (mut to, from) = UnixStream::pair().ok()?;
    let size: libc::c_int = 4 << 20;
    for (s, what) in [(&to, libc::SO_SNDBUF), (&from, libc::SO_RCVBUF)] {
        // SAFETY: an open socket and a c_int of the length given. If it fails, less fits.
        unsafe {
            libc::setsockopt(
                s.as_raw_fd(),
                libc::SOL_SOCKET,
                what,
                (&raw const size).cast(),
                std::mem::size_of_val(&size) as libc::socklen_t,
            );
        }
    }
    // Nobody reads yet: what doesn't fit must fail, not wait.
    to.set_nonblocking(true).ok()?;
    to.write_all(bytes).ok()?;
    Some(from)
}

/// What the program before this one left on descriptor `fd`.
pub fn receive(fd: &str) -> Option<Carried> {
    let fd: i32 = fd.parse().ok().filter(|f| *f > 2)?;
    // SAFETY: checked to be open; it was opened for this and nothing else here knows it.
    let mut from = unsafe {
        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) == -1 {
            return None;
        }
        UnixStream::from_raw_fd(fd)
    };
    let mut b = Vec::new();
    from.read_to_end(&mut b).ok()?;
    Carried::decode(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carried(text: &str) -> Carried {
        Carried {
            init: json!({"clientInfo": {"name": "claude-code", "version": "2"}, "capabilities": {"x": {}}}),
            session: "s".into(),
            next: 4,
            first_boot: Some("boot".into()),
            queue: vec![
                json!({"id": 5, "method": "tools/call", "params": {"text": text}}),
                json!({"id": 6, "method": "ping"}),
            ],
            // Cut in the middle of a letter, and with a line break of its own.
            partial: b"{\"id\":7,\n\xc3".to_vec(),
        }
    }

    #[test]
    fn everything_arrives_as_it_was_or_nothing_is_sent() {
        // A large call is more than a pipe holds.
        for text in ["a\nb \u{2028} é", &"x".repeat(1 << 20)] {
            let c = carried(text);
            let from = send(&c.encode()).expect("fits");
            let mut b = Vec::new();
            (&from).read_to_end(&mut b).unwrap();
            assert!(Carried::decode(&b).as_ref() == Some(&c));
        }
        assert!(send(&carried(&"x".repeat(8 << 20)).encode()).is_none());
        for bad in ["", "{}\n", "not json\n", "{\"session\":\"s\"}"] {
            assert_eq!(Carried::decode(bad.as_bytes()), None);
        }
        for bad in ["", "x", "0", "1", "-1", "9999"] {
            assert_eq!(receive(bad), None);
        }
    }

    #[test]
    fn what_is_no_handover_is_refused() {
        for b in ["\"x\"\n", "[1]\n", "7\n", "{}\n"] {
            assert_eq!(Carried::decode(b.as_bytes()), None, "{b}");
        }
    }

    #[test]
    fn only_a_bridge_inside_an_app_is_replaced() {
        let root = std::env::temp_dir().join(format!("anycu-handover-{}", std::process::id()));
        let file = |dir: &str| {
            let dir = root.join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let f = dir.join("anycu-mcp");
            std::fs::write(&f, "").unwrap();
            f
        };
        let good = file("A.app/Contents/MacOS");
        assert!(replaceable(&good));
        assert!(!replaceable(&file("A/Contents/MacOS")));
        assert!(!replaceable(&file("B.app/Contents/Other")));
        assert!(!replaceable(Path::new("A.app/Contents/MacOS/anycu-mcp")));
        assert!(!replaceable(&good.with_file_name("AnyCU")));
        let link = root.join("C.app/Contents/MacOS/anycu-mcp");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&good, &link).unwrap();
        assert!(!replaceable(&link));
        std::fs::remove_file(&good).unwrap();
        assert!(!replaceable(&good));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
