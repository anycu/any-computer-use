//! Operation identity: one tool call runs at most once, however often its request arrives.
//!
//! The bridge gives every tool call an identity (`Request::Call::op`) and keeps it when it
//! has to send the call again: its connection dropped, or AnyCU restarted, before the
//! reply came. The runtime then answers from what it knows instead of acting again:
//!
//! - the operation finished here: its stored result is returned (kept for
//!   `OP_LIFETIME_SECS` after it finished);
//! - it is still running here (on the connection that dropped): the new connection waits
//!   for it and gets that result;
//! - it is unknown here and was first sent to *this* runtime: the request never arrived,
//!   so it runs now;
//! - it was first sent to an earlier runtime (AnyCU restarted since): a small file
//!   (`ops.jsonl`: one line when an operation that can have an effect starts, one when it
//!   ends) says what happened there. Ended: said so, with what the activity log recorded,
//!   and not run again. Started and never ended: the outcome is unknown, and it is not run
//!   again. Never started: it runs now.
//!
//! Tools that change nothing by being repeated (`REPEATABLE_TOOLS`) simply run again.
//! The file holds identities, tool names, times and a status word: no app content.

use anycu_protocol::{Content, OP_LIFETIME_SECS, REPEATABLE_TOOLS};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

enum Rec {
    Running,
    Done {
        at: Instant,
        content: Vec<Content>,
        is_error: bool,
        meta: Value,
    },
}

pub(crate) struct Ops {
    map: Mutex<HashMap<String, Rec>>,
    cv: Condvar,
    /// This runtime process.
    boot: String,
    file: PathBuf,
    file_lock: Mutex<()>,
}

/// What to do with a call that arrived.
pub(crate) enum Begin {
    /// Run it (and call `finish` with its result).
    Run,
    /// It already ran: this is its result.
    Replay(Vec<Content>, bool, Value),
    /// It ended in an earlier runtime: say so (the caller adds what the activity log has).
    EndedBefore(String),
    /// It started in an earlier runtime and never ended: its outcome is unknown.
    Unknown,
}

fn now_secs() -> f64 {
    crate::journal::now()
}

/// A random token (for the runtime's boot identity).
pub(crate) fn token() -> String {
    let mut b = [0u8; 16];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b))
        .is_ok();
    if !ok {
        // No randomness to read: still unique per start (time and process).
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        b[..8].copy_from_slice(&(t as u64).to_le_bytes());
        b[8..12].copy_from_slice(&std::process::id().to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Ops {
    pub(crate) fn new(dir: &Path) -> Ops {
        let ops = Ops {
            map: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
            boot: token(),
            file: dir.join("ops.jsonl"),
            file_lock: Mutex::new(()),
        };
        ops.prune_file();
        ops
    }

    pub(crate) fn boot(&self) -> &str {
        &self.boot
    }

    /// Keeps only the lines young enough to matter to a bridge that asks again.
    fn prune_file(&self) {
        let _g = self.file_lock.lock().unwrap();
        let Ok(text) = std::fs::read_to_string(&self.file) else {
            return;
        };
        let cutoff = now_secs() - OP_LIFETIME_SECS as f64;
        let kept: Vec<&str> = text
            .lines()
            .filter(|l| {
                serde_json::from_str::<Value>(l)
                    .ok()
                    .and_then(|v| v.get("ts").and_then(Value::as_f64))
                    .is_some_and(|ts| ts >= cutoff)
            })
            .collect();
        let mut out = kept.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = std::fs::write(&self.file, out);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o600));
        }
    }

    fn append(&self, line: Value) {
        let _g = self.file_lock.lock().unwrap();
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
        {
            let mut l = line.to_string();
            l.push('\n');
            let _ = f.write_all(l.as_bytes());
            // On disk before the app is touched: a crash after this is "started".
            let _ = f.sync_data();
        }
    }

    /// What the file says of an operation of an earlier runtime: `(started, ended status)`.
    fn on_file(&self, op: &str) -> (bool, Option<String>) {
        let _g = self.file_lock.lock().unwrap();
        let Ok(text) = std::fs::read_to_string(&self.file) else {
            return (false, None);
        };
        let (mut started, mut ended) = (false, None);
        for v in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            if v.get("op").and_then(Value::as_str) != Some(op) {
                continue;
            }
            match v.get("at").and_then(Value::as_str) {
                Some("start") => started = true,
                Some("end") => {
                    ended = Some(
                        v.get("status")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string(),
                    );
                }
                _ => {}
            }
        }
        (started, ended)
    }

    /// A call arrived. `resend`: the bridge sent it before and got no reply; `first_boot`:
    /// the runtime it was first sent to.
    pub(crate) fn begin(&self, op: &str, tool: &str, resend: bool, first_boot: &str) -> Begin {
        if op.is_empty() {
            return Begin::Run;
        }
        let repeatable = REPEATABLE_TOOLS.contains(&tool);
        let mut map = self.map.lock().unwrap();
        let keep = Duration::from_secs(OP_LIFETIME_SECS);
        map.retain(|_, r| match r {
            Rec::Running => true,
            Rec::Done { at, .. } => at.elapsed() < keep,
        });
        loop {
            match map.get(op) {
                Some(Rec::Done {
                    content,
                    is_error,
                    meta,
                    ..
                }) => {
                    let mut meta = meta.clone();
                    if let Some(m) = meta.as_object_mut() {
                        m.insert("replayed".into(), Value::Bool(true));
                    }
                    return Begin::Replay(content.clone(), *is_error, meta);
                }
                // Still running on the connection that dropped: wait for its result.
                Some(Rec::Running) => {
                    map = self
                        .cv
                        .wait_timeout(map, Duration::from_millis(500))
                        .unwrap()
                        .0;
                }
                None => break,
            }
        }
        if resend && !repeatable && !first_boot.is_empty() && first_boot != self.boot {
            // Sent to a runtime that is gone: only the file knows what it did.
            match self.on_file(op) {
                (_, Some(status)) => return Begin::EndedBefore(status),
                (true, None) => return Begin::Unknown,
                (false, None) => {}
            }
        }
        map.insert(op.to_string(), Rec::Running);
        drop(map);
        if !repeatable {
            self.append(json!({"op": op, "at": "start", "tool": tool, "ts": now_secs()}));
        }
        Begin::Run
    }

    /// The operation's result, kept for a bridge that asks again.
    pub(crate) fn finish(
        &self,
        op: &str,
        tool: &str,
        content: &[Content],
        is_error: bool,
        meta: &Value,
    ) {
        if op.is_empty() {
            return;
        }
        if !REPEATABLE_TOOLS.contains(&tool) {
            self.append(json!({
                "op": op,
                "at": "end",
                "tool": tool,
                "ts": now_secs(),
                "status": meta.get("status").and_then(Value::as_str).unwrap_or("unknown"),
            }));
        }
        self.map.lock().unwrap().insert(
            op.to_string(),
            Rec::Done {
                at: Instant::now(),
                content: content.to_vec(),
                is_error,
                meta: meta.clone(),
            },
        );
        self.cv.notify_all();
    }

    /// Test hook: a runtime with this boot identity reads the same file (a restart).
    #[cfg(test)]
    pub(crate) fn restarted(&self) -> Ops {
        Ops {
            map: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
            boot: token(),
            file: self.file.clone(),
            file_lock: Mutex::new(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("us-ops-{}", token()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn text(c: &[Content]) -> String {
        match &c[0] {
            Content::Text { text } => text.clone(),
            _ => String::new(),
        }
    }

    #[test]
    fn a_call_sent_twice_runs_once() {
        let ops = Ops::new(&dir());
        let boot = ops.boot().to_string();
        assert!(matches!(
            ops.begin("s:1", "click", false, &boot),
            Begin::Run
        ));
        ops.finish(
            "s:1",
            "click",
            &[Content::text("Pressed OK")],
            false,
            &json!({"status": "verified"}),
        );
        // The reply was lost: the bridge asks again, on a new connection.
        match ops.begin("s:1", "click", true, &boot) {
            Begin::Replay(c, err, meta) => {
                assert_eq!(text(&c), "Pressed OK");
                assert!(!err);
                assert_eq!(meta["replayed"], true);
                assert_eq!(meta["status"], "verified");
            }
            _ => panic!("ran again"),
        }
        // Another call is another operation.
        assert!(matches!(
            ops.begin("s:2", "click", false, &boot),
            Begin::Run
        ));
    }

    #[test]
    fn a_resend_waits_for_the_call_still_running() {
        let ops = std::sync::Arc::new(Ops::new(&dir()));
        let boot = ops.boot().to_string();
        assert!(matches!(
            ops.begin("s:1", "type_text", false, &boot),
            Begin::Run
        ));
        let o = ops.clone();
        let b = boot.clone();
        let waiter = std::thread::spawn(move || o.begin("s:1", "type_text", true, &b));
        std::thread::sleep(Duration::from_millis(150));
        assert!(!waiter.is_finished(), "it must wait, not run a second time");
        ops.finish(
            "s:1",
            "type_text",
            &[Content::text("Typed")],
            false,
            &json!({}),
        );
        assert!(matches!(waiter.join().unwrap(), Begin::Replay(..)));
    }

    #[test]
    fn a_request_that_never_arrived_runs() {
        let ops = Ops::new(&dir());
        let boot = ops.boot().to_string();
        // The bridge believes it sent it (to this runtime); nothing is known here.
        assert!(matches!(ops.begin("s:9", "click", true, &boot), Begin::Run));
    }

    #[test]
    fn after_a_restart_nothing_with_an_effect_runs_twice() {
        let before = Ops::new(&dir());
        let old = before.boot().to_string();
        // One call ended, one was in flight when AnyCU went away, one never arrived.
        assert!(matches!(
            before.begin("s:1", "click", false, &old),
            Begin::Run
        ));
        before.finish(
            "s:1",
            "click",
            &[Content::text("x")],
            false,
            &json!({"status": "changed"}),
        );
        assert!(matches!(
            before.begin("s:2", "paste", false, &old),
            Begin::Run
        ));
        let after = before.restarted();
        assert_ne!(after.boot(), old);
        match after.begin("s:1", "click", true, &old) {
            Begin::EndedBefore(status) => assert_eq!(status, "changed"),
            _ => panic!("an ended call must not run again"),
        }
        assert!(matches!(
            after.begin("s:2", "paste", true, &old),
            Begin::Unknown
        ));
        assert!(matches!(
            after.begin("s:3", "click", true, &old),
            Begin::Run
        ));
        // A read is simply done again.
        assert!(matches!(
            after.begin("s:4", "get_app_state", true, &old),
            Begin::Run
        ));
        // The file holds no content: identities, tools, times, a status word.
        let file = std::fs::read_to_string(&after.file).unwrap();
        assert!(!file.contains("\"x\""));
    }
}
