//! The local socket agents connect to (through `anycu-mcp`). User-only
//! (0600 inside a 0700 folder), and the peer must be the same user.

use crate::Runtime;
use anycu_engine::apps::{Signature, signature};
use anycu_protocol::{PROTO, Reply, Request, STALE_BRIDGE};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

/// Google's signing team: the program behind the extension's bridge must be Chrome.
const CHROME_TEAM: &str = "team:EQHXZ8M8AV";

/// How soon a bridge whose connection dropped has asked about its call again (it reconnects
/// after 0.2 s, then every 0.25 s).
const ASKS_AGAIN: std::time::Duration = std::time::Duration::from_secs(3);

pub(crate) fn serve(rt: Runtime, path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.exists()
    {
        std::fs::create_dir_all(dir)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    // Another running copy owns the socket: don't take it over.
    if UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "AnyCU is already running",
        ));
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    std::thread::Builder::new()
        .name("anycu-socket".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if !same_user(&stream) {
                    continue;
                }
                let rt = rt.clone();
                let _ = std::thread::Builder::new()
                    .name("anycu-agent".into())
                    .spawn(move || handle(rt, stream));
            }
        })?;
    Ok(())
}

fn same_user(s: &UnixStream) -> bool {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    let ok = unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) } == 0;
    ok && uid == unsafe { libc::getuid() }
}

pub(crate) fn send(w: &mut UnixStream, r: &Reply) -> bool {
    let mut line = serde_json::to_vec(r).unwrap_or_default();
    line.push(b'\n');
    w.write_all(&line).is_ok()
}

/// The program behind a connection, found from the socket's peer process
/// (which the agent can't fake).
pub(crate) struct Peer {
    /// Path and signer, for people: `~/.local/share/claude/versions/2.1 (signed: com.anthropic.claude-code, team Q6L2SF6YDW)`.
    pub program: String,
    /// What per-agent rules are bound to: `team:<id>` for developer-signed code,
    /// `apple:<identifier>` for Apple's, else `path:<path>`.
    pub identity: String,
    /// The agent process (0: unknown). One agent session's connections and its hooks share it.
    pub pid: i32,
    /// The connection comes from AnyCU's own bridge (checked by its signature).
    pub bridge: bool,
    /// A bridge whose file an update replaced while it ran: what it is can't be checked any more,
    /// so neither can the agent behind it. It is told to replace itself, and nobody is asked.
    pub stale: bool,
}

/// For the MCP bridge (checked by its signature), the agent process that
/// launched it, skipping shells and wrappers; for anything else, the peer itself.
fn peer(s: &UnixStream) -> Peer {
    let none = Peer {
        program: String::new(),
        identity: String::new(),
        pid: 0,
        bridge: false,
        stale: false,
    };
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SOL_LOCAL = 0, LOCAL_PEERPID = 2 (sys/un.h).
    let ok = unsafe { libc::getsockopt(s.as_raw_fd(), 0, 2, (&raw mut pid).cast(), &mut len) } == 0;
    if !ok || pid <= 0 {
        return none;
    }
    let path = pid_path(pid);
    // The bridge is ours only when it carries the certificate this app is signed with: the
    // identifier alone is a string anyone can sign a program with.
    static OWN_CERT: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    let own = OWN_CERT.get_or_init(|| signature(std::process::id() as i32).and_then(|s| s.cert));
    let sig = match &path {
        Some(p) if p.ends_with("/anycu-mcp") => signature(pid),
        _ => None,
    };
    if stale_bridge(path.as_deref(), sig.as_ref()) {
        return Peer {
            stale: true,
            ..none
        };
    }
    let Some(path) = path else { return none };
    let is_bridge = path.ends_with("/anycu-mcp")
        && sig.is_some_and(|s| {
            s.valid
                && s.identifier.as_deref() == Some("io.github.anycu.mac.mcp")
                && s.cert.is_some()
                && s.cert == *own
        });
    if !is_bridge {
        return describe(pid, &path);
    }
    let mut cur = pid;
    for _ in 0..4 {
        let Some(parent) = parent_pid(cur).filter(|p| *p > 1) else {
            break;
        };
        let Some(path) = pid_path(parent) else { break };
        let name = path.rsplit('/').next().unwrap_or_default();
        if !matches!(
            name,
            "sh" | "bash" | "zsh" | "dash" | "fish" | "env" | "npx" | "uvx" | "timeout"
        ) {
            return Peer {
                bridge: true,
                ..describe(parent, &path)
            };
        }
        cur = parent;
    }
    Peer {
        bridge: true,
        ..none
    }
}

/// A bridge by its name, with a signature that no longer holds (see `Peer::stale`). Taken for the
/// agent itself, one answer would let in every agent with such a bridge. A running program
/// without a path counts too: macOS gives none once the file is deleted, which is what the
/// installer does with the old app half a minute after an update.
fn stale_bridge(path: Option<&str>, sig: Option<&Signature>) -> bool {
    path.is_none_or(|p| p.ends_with("/anycu-mcp") && !sig.is_some_and(|s| s.valid))
}

fn describe(pid: libc::pid_t, path: &str) -> Peer {
    let sig = signature(pid);
    let (identity, signer) = match &sig {
        Some(s) if s.valid && s.team.is_some() => (
            format!("team:{}", s.team.as_deref().unwrap_or_default()),
            format!(
                "signed: {}, team {}",
                s.identifier.as_deref().unwrap_or("?"),
                s.team.as_deref().unwrap_or_default()
            ),
        ),
        Some(s)
            if s.valid
                && s.apple
                && s.identifier
                    .as_deref()
                    .is_some_and(|i| i.starts_with("com.apple.")) =>
        {
            (
                format!("apple:{}", s.identifier.as_deref().unwrap_or_default()),
                "signed by Apple".to_string(),
            )
        }
        Some(s) if !s.valid => (format!("path:{path}"), "signature not valid".to_string()),
        _ => (
            format!("path:{path}"),
            "not signed by a developer".to_string(),
        ),
    };
    Peer {
        program: format!("{} ({signer})", tidy(path)),
        identity,
        pid,
        bridge: false,
        stale: false,
    }
}

fn pid_path(pid: libc::pid_t) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

fn parent_pid(pid: libc::pid_t) -> Option<libc::pid_t> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (n == size).then_some(info.pbi_ppid as libc::pid_t)
}

/// The full executable path, with only the home folder shortened to `~`.
/// Never shortened further: a name like "Claude.app" could come from any folder,
/// and this text exists so the user can tell programs apart.
fn tidy(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && path.starts_with(&format!("{h}/")) => {
            format!("~{}", &path[h.len()..])
        }
        _ => path.to_string(),
    }
}

fn handle(rt: Runtime, stream: UnixStream) {
    let peer = peer(&stream);
    handle_from(rt, stream, peer)
}

fn handle_from(rt: Runtime, stream: UnixStream, peer: Peer) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(stream);
    let mut run: Option<String> = None;
    // Set once this connection is the Chrome extension's: its lines are answers.
    let mut browser: Option<i32> = None;
    // The bridge's token, and the call it waits for: run on a thread of its own, so a
    // `Cancel` for it, or an answer to its card, is read meanwhile.
    let mut token = String::new();
    let mut call: Option<(String, std::thread::JoinHandle<()>)> = None;
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if browser.is_some() {
            rt.inner.browser.reply(&line);
            continue;
        }
        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(_) => continue,
        };
        // Everything but what is about the call in flight is answered in order.
        if !matches!(req, Request::Cancel { .. } | Request::Answered { .. })
            && let Some((_, h)) = call.take()
        {
            let _ = h.join();
        }
        match req {
            // Only a call of this session (an operation is `<token>:<number>`).
            Request::Cancel { op_id } => {
                if !token.is_empty() && op_id.rsplit_once(':').is_some_and(|(t, _)| t == token) {
                    rt.cancel_call(&op_id);
                }
            }
            // Only for a card of this connection's own call, and only from AnyCU's own bridge
            // (any other program gets no `Ask`: it isn't bound to one below).
            Request::Answered { ask, action } => {
                if let Some(r) = run.as_ref().filter(|_| peer.bridge) {
                    rt.answer_in_chat(r, ask, &action);
                }
            }
            Request::Hello {
                proto,
                agent,
                client,
                turn_end_hook,
                session,
                elicits,
                ..
            } => {
                // A bridge of another version, or from before an update: no session. It replaces
                // itself with the new one; if it can't, its agent hears why on every call.
                if proto != PROTO || peer.stale {
                    let _ = send(
                        &mut writer,
                        &Reply::Hello {
                            ok: false,
                            proto: PROTO,
                            run: String::new(),
                            error: STALE_BRIDGE.into(),
                            stale: true,
                            boot: String::new(),
                        },
                    );
                    break;
                }
                if run.is_none() {
                    run = Some(rt.start_run_from(&agent, &client, &peer.program, &peer.identity));
                    if let Some(r) = &run {
                        rt.bind_run(r, peer.pid, turn_end_hook);
                        rt.bind_bridge(r, &session);
                        let to = elicits.filter(|_| peer.bridge);
                        let to = to.and_then(|_| writer.try_clone().ok());
                        rt.bind_chat(r, to, elicits == Some(true));
                    }
                    token = session;
                }
                let ok = send(
                    &mut writer,
                    &Reply::Hello {
                        ok: true,
                        proto: PROTO,
                        run: run.clone().unwrap_or_default(),
                        error: String::new(),
                        stale: false,
                        boot: rt.inner.ops.boot().to_string(),
                    },
                );
                if !ok {
                    break;
                }
            }
            // Only AnyCU's own bridge, started by Google Chrome (its native
            // messaging host), is the extension. Anything else is not answered.
            Request::Browser {} => {
                // (Dev builds: also a test's own browser, which Google didn't sign.)
                let scoped = rt.scope().is_some_and(|s| s.pids.contains(&peer.pid));
                if !(peer.bridge && peer.pid > 0 && (peer.identity == CHROME_TEAM || scoped)) {
                    break;
                }
                let Ok(to) = writer.try_clone() else { break };
                rt.inner.browser.attach(peer.pid, to);
                let (r, pid) = (rt.clone(), peer.pid);
                std::thread::spawn(move || {
                    r.inner.browser.ask_version(pid);
                    let exe = std::env::current_exe().unwrap_or_default();
                    if let Some(contents) = exe.ancestors().nth(2) {
                        r.inner.browser.reload_if_new(
                            pid,
                            &contents.join("Resources/chrome-extension"),
                            &r.dir().join("chrome-extension.loaded"),
                        );
                    }
                });
                browser = Some(peer.pid);
                continue;
            }
            // Only AnyCU's own bridge may say a turn ended, and only for the agent
            // process behind it (its hook runs as that agent's child).
            Request::TurnEnded {} => {
                let ended = if peer.bridge && peer.pid > 0 {
                    rt.turn_ended(peer.pid)
                } else {
                    0
                };
                if !send(&mut writer, &Reply::TurnEnded { ended }) {
                    break;
                }
            }
            Request::Call {
                id,
                tool,
                args,
                op_id: op,
                resend,
                first_boot,
                sent_ms,
            } => {
                let Ok(mut writer) = writer.try_clone() else {
                    break;
                };
                rt.call_arrived(&op);
                let (rt, run, key) = (rt.clone(), run.clone(), op.clone());
                let work = move || {
                    // Test faults (dev builds; `Runtime::take_fault`).
                    let fault = rt.take_fault(&tool);
                    let fault = fault.as_deref();
                    if fault == Some("drop_during") {
                        let _ = writer.shutdown(std::net::Shutdown::Both);
                    }
                    let (content, is_error, meta) = match &run {
                        Some(r) => call_once(
                            &rt,
                            r,
                            &tool,
                            &args,
                            &op,
                            resend,
                            &first_boot,
                            sent_ms,
                            fault,
                        ),
                        None => (
                            vec![anycu_protocol::Content::text("Say hello first.")],
                            true,
                            serde_json::Value::Null,
                        ),
                    };
                    rt.call_ended(&op);
                    if fault == Some("drop_reply") {
                        let _ = writer.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                    // A reply that can't be delivered is not lost: the operation's result
                    // stays with its identity, for the bridge's next connection.
                    let _ = send(
                        &mut writer,
                        &Reply::Call {
                            id,
                            content,
                            is_error,
                            meta,
                        },
                    );
                };
                match std::thread::Builder::new()
                    .name("anycu-call".into())
                    .spawn(work)
                {
                    Ok(h) => call = Some((key, h)),
                    Err(_) => break,
                }
            }
        }
    }
    if let Some(pid) = browser {
        rt.inner.browser.detach(pid);
    }
    if let Some((op, h)) = call {
        rt.caller_left(&op, ASKS_AGAIN);
        let _ = h.join();
    }
    if let Some(r) = run {
        rt.end_run(&r);
    }
}

/// Runs a call at most once per operation identity (see `ops`): a call that arrives
/// again gets the result it already had, waits for the run still in flight, or (after a
/// restart) is told its outcome is unknown. It never acts a second time.
#[allow(clippy::too_many_arguments)]
pub(crate) fn call_once(
    rt: &Runtime,
    run: &str,
    tool: &str,
    args: &serde_json::Value,
    op: &str,
    resend: bool,
    first_boot: &str,
    sent_ms: u64,
    fault: Option<&str>,
) -> (Vec<anycu_protocol::Content>, bool, serde_json::Value) {
    use crate::ops::Begin;
    use anycu_protocol::Content;
    use serde_json::json;
    let now_ms = (crate::journal::now() * 1000.0) as u64;
    let info = crate::CallInfo {
        op: (!op.is_empty()).then(|| op.to_string()),
        // The same machine's clock on both ends; a resend's first send time says nothing.
        bridge_ms: (sent_ms > 0 && !resend).then(|| now_ms.saturating_sub(sent_ms)),
    };
    match rt.inner.ops.begin(op, tool, resend, first_boot) {
        Begin::Run => {
            let (content, is_error, meta) = rt.call_tool_full(run, tool, args, &info);
            if fault == Some("exit_before_end") {
                // A crash between the input and the record that the call ended.
                std::process::exit(86);
            }
            rt.inner.ops.finish(op, tool, &content, is_error, &meta);
            if fault == Some("exit_after_end") {
                std::process::exit(86);
            }
            (content, is_error, meta)
        }
        Begin::Replay(content, is_error, meta) => {
            rt.log_entry(crate::journal::Entry {
                ts: crate::journal::now(),
                run: run.to_string(),
                tool: tool.to_string(),
                summary: "The reply to this call was lost; its result was sent again (the call was not run twice)".into(),
                decision: "info".into(),
                op: Some(op.to_string()),
                status: Some("replayed".into()),
                ..Default::default()
            });
            (content, is_error, meta)
        }
        Begin::EndedBefore(status) => {
            // What the activity log recorded for it (summaries only).
            let done: Vec<String> = rt
                .activity(2, 4000)
                .into_iter()
                .filter(|e| e.op.as_deref() == Some(op) && e.tool != "task")
                .map(|e| e.summary)
                .collect();
            let mut text =
                "This call had already finished before AnyCU restarted; it was not run again."
                    .to_string();
            if !done.is_empty() {
                let mut v = done;
                v.reverse();
                text.push_str(&format!(" What it did then: {}", v.join(" | ")));
            }
            text.push_str(
                " The rows it returned are gone: call get_app_state for the current state.",
            );
            (
                vec![Content::text(text)],
                false,
                json!({"status": status, "replayed": true, "tool": tool}),
            )
        }
        Begin::Unknown => {
            let done: Vec<String> = rt
                .activity(2, 4000)
                .into_iter()
                .filter(|e| e.op.as_deref() == Some(op) && e.tool != "task")
                .map(|e| e.summary)
                .collect();
            let mut text = "AnyCU restarted while this call was in flight, so its outcome is unknown: its input may or may not have reached the app. It was not run again.".to_string();
            if !done.is_empty() {
                let mut v = done;
                v.reverse();
                text.push_str(&format!(" Recorded before the restart: {}", v.join(" | ")));
            }
            text.push_str(" Look at the app (get_app_state) and go on from what you see; don't repeat the call blindly.");
            rt.log_entry(crate::journal::Entry {
                ts: crate::journal::now(),
                run: run.to_string(),
                tool: tool.to_string(),
                summary:
                    "Outcome unknown: AnyCU restarted while the call was in flight (not run again)"
                        .into(),
                decision: "failed".into(),
                op: Some(op.to_string()),
                status: Some("unknown".into()),
                ..Default::default()
            });
            (
                vec![Content::text(text)],
                true,
                json!({"status": "unknown", "tool": tool}),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::until;
    use std::time::Duration;

    #[test]
    fn a_bridge_an_update_replaced_is_no_agent() {
        let sig = |valid| Signature {
            identifier: Some("io.github.anycu.mac.mcp".into()),
            team: None,
            apple: false,
            valid,
            cert: None,
        };
        let bridge = "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp";
        let bridge = Some(bridge);
        assert!(stale_bridge(bridge, Some(&sig(false))));
        assert!(stale_bridge(bridge, None));
        assert!(!stale_bridge(bridge, Some(&sig(true))));
        assert!(!stale_bridge(Some("/opt/homebrew/bin/node"), None));
        // Seen 2026-12-29: the old app deleted, no path for its bridge, and the agent got the
        // card of a new program instead of a bridge that replaces itself.
        assert!(stale_bridge(None, None));
    }

    struct Conn(BufReader<UnixStream>);

    impl Conn {
        fn new(rt: &Runtime, session: &str) -> Conn {
            Conn::of(rt, session, None, None)
        }
        /// `bridge`: as if the connection came from AnyCU's own bridge, checked by its signature.
        fn of(rt: &Runtime, session: &str, bridge: Option<bool>, elicits: Option<bool>) -> Conn {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let rt = rt.clone();
            std::thread::spawn(move || {
                let peer = peer(&theirs);
                let bridge = bridge.unwrap_or(peer.bridge);
                handle_from(rt, theirs, Peer { bridge, ..peer })
            });
            let mut c = Conn(BufReader::new(ours));
            c.send(&Request::Hello {
                proto: PROTO,
                agent: "Test".into(),
                client: "test".into(),
                client_version: String::new(),
                pid: 0,
                turn_end_hook: false,
                session: session.into(),
                elicits,
            });
            assert!(matches!(c.reply(5000), Some(Reply::Hello { ok: true, .. })));
            c
        }
        fn send(&mut self, r: &Request) {
            let line = serde_json::to_string(r).unwrap();
            writeln!(self.0.get_mut(), "{line}").unwrap();
        }
        fn call(&mut self, op: &str, resend: bool) {
            self.send(&Request::Call {
                id: 1,
                tool: "list_apps".into(),
                args: serde_json::json!({}),
                op_id: op.into(),
                resend,
                first_boot: String::new(),
                sent_ms: 0,
            });
        }
        fn cancel(&mut self, op: &str) {
            self.send(&Request::Cancel { op_id: op.into() });
        }
        fn reply(&mut self, ms: u64) -> Option<Reply> {
            let t = Some(Duration::from_millis(ms));
            self.0.get_ref().set_read_timeout(t).unwrap();
            let mut line = String::new();
            self.0.read_line(&mut line).ok()?;
            serde_json::from_str(&line).ok()
        }
        fn gave_up(&mut self) -> bool {
            matches!(self.reply(10_000), Some(Reply::Call { content, is_error: true, .. })
                if matches!(&content[0], anycu_protocol::Content::Text { text } if text == crate::GAVE_UP))
        }
    }

    /// A paused AnyCU holds each call right before it would act.
    #[test]
    fn only_its_own_session_cancels_a_call() {
        let dir = std::env::temp_dir().join(format!("us-cancel-{}", std::process::id()));
        let rt = Runtime::new_unsigned(&dir);
        rt.pause_all();
        let (mut a, mut b) = (Conn::new(&rt, "a"), Conn::new(&rt, "b"));
        a.call("a:1", false);
        b.cancel("a:1");
        a.cancel("a:9");
        assert!(a.reply(400).is_none(), "still waiting");
        a.cancel("a:1");
        assert!(a.gave_up());
        // The result stays with the operation, and the connection goes on.
        let mut again = Conn::new(&rt, "a");
        again.call("a:1", true);
        assert!(again.gave_up());
        // Its connection drops and the bridge asks again on another: the call goes on, and is
        // cancelled there. When nobody asks again, it is cancelled by itself.
        let here = |op: &str| rt.inner.state.lock().unwrap().calls.contains_key(op);
        a.call("a:2", false);
        until(|| here("a:2"));
        drop(a);
        again.call("a:2", true);
        assert!(again.reply(ASKS_AGAIN.as_millis() as u64 + 500).is_none());
        again.cancel("a:2");
        assert!(again.gave_up());
        b.call("b:1", false);
        until(|| here("b:1"));
        drop(b);
        until(|| !here("b:1"));
        let mut late = Conn::new(&rt, "b");
        late.call("b:1", true);
        assert!(late.gave_up());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answer_from_the_chat_counts_once_and_only_from_its_own_session() {
        use crate::{Answer, AskKind};
        let dir = std::env::temp_dir().join(format!("us-chat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = Runtime::new_unsigned(&dir);
        rt.set_listener(Some(std::sync::Arc::new(|_: &crate::Event| {})));
        let allow = |on| {
            rt.update_settings(|s| {
                s.agents.new_agents = anycu_policy::NewAgents::Allow;
                for r in s.agents.rules.values_mut() {
                    r.answers_in_chat = on;
                }
            })
        };
        allow(true);
        // The run of the connection that comes next.
        let conn = |session: &str, bridge, elicits| {
            let had: Vec<_> = rt.runs().into_iter().map(|r| r.id).collect();
            let c = Conn::of(&rt, session, Some(bridge), elicits);
            let new = rt.runs().into_iter().find(|r| !had.contains(&r.id));
            (c, new.unwrap())
        };
        let (mut a, run) = conn("a", true, Some(true));
        let (mut b, _) = conn("b", true, Some(true));
        allow(false);
        let card = |run: &crate::RunInfo, kind| {
            let (rt, run) = (rt.clone(), run.clone());
            std::thread::spawn(move || {
                let app = "com.apple.Notes";
                rt.ask(&run, "Notes", app, kind, "Click “Send”?", "Why.", true)
            })
        };
        let risky = || AskKind::Risky { critical: None };
        let asked = |c: &mut Conn| match c.reply(5000) {
            Some(Reply::Ask { ask, message, .. }) => (ask, message),
            r => panic!("no question: {r:?}"),
        };
        let done = |c: &mut Conn, id| {
            let r = c.reply(5000);
            assert!(
                matches!(r, Some(Reply::AskDone { ask_done }) if ask_done == id),
                "{r:?}"
            );
        };
        let say = |c: &mut Conn, ask, action: &str| {
            let action = action.into();
            c.send(&Request::Answered { ask, action });
            // (A turn's end is answered in order: what came before it was read.)
            c.send(&Request::TurnEnded {});
        };
        let read = |c: &mut Conn| {
            assert!(matches!(c.reply(5000), Some(Reply::TurnEnded { .. })));
        };
        let open = |id| rt.pending_approvals().iter().any(|p| p.id == id);

        // Off: the bridge hears that a card waits, and an answer it makes up counts for nothing.
        let h = card(&run, risky());
        let (id, message) = asked(&mut a);
        assert_eq!(message, "");
        say(&mut a, id, "accept");
        read(&mut a);
        assert!(open(id));
        rt.answer(id, Answer::Deny);
        done(&mut a, id);
        assert_eq!(h.join().unwrap(), (Answer::Deny, "declined"));

        // On: another session's answer, "cancel" and an unknown card change nothing.
        allow(true);
        let h = card(&run, risky());
        let (id, message) = asked(&mut a);
        assert_eq!(
            message,
            "Click “Send”?\nWhy.\nConnected through ".to_string()
                + message.split("Connected through ").nth(1).unwrap()
        );
        assert!(
            message.ends_with("\n\nAnyCU also shows this on your Mac. The first answer counts.")
        );
        say(&mut b, id, "accept");
        read(&mut b);
        say(&mut a, id, "cancel");
        read(&mut a);
        say(&mut a, id + 1, "accept");
        read(&mut a);
        assert!(open(id));
        // Its own counts, as "once"; a second one, or a click after it, is too late.
        say(&mut a, id, "accept");
        let once = (Answer::AllowOnce, "approved once, in the agent's chat");
        assert_eq!(h.join().unwrap(), once);
        assert!(!rt.answer(id, Answer::Deny));
        assert!(!rt.answer_in_chat(&run.id, id, "decline"));
        let mut seen = [a.reply(5000), a.reply(5000)];
        seen.sort_by_key(|r| matches!(r, Some(Reply::AskDone { .. })));
        assert!(matches!(
            seen,
            [Some(Reply::TurnEnded { .. }), Some(Reply::AskDone { .. })]
        ));

        let h = card(&run, risky());
        let (id, _) = asked(&mut a);
        a.send(&Request::Answered {
            ask: id,
            action: "decline".into(),
        });
        let no = (Answer::Deny, "declined, in the agent's chat");
        assert_eq!(h.join().unwrap(), no);
        done(&mut a, id);

        // Answered on the Mac first: the chat's answer comes too late.
        let h = card(&run, risky());
        let (id, _) = asked(&mut a);
        assert!(rt.answer(id, Answer::Deny));
        say(&mut a, id, "accept");
        assert_eq!(h.join().unwrap(), (Answer::Deny, "declined"));
        a.reply(5000);
        a.reply(5000);

        // Turned off while it waits.
        let h = card(&run, risky());
        let (id, _) = asked(&mut a);
        allow(false);
        say(&mut a, id, "accept");
        read(&mut a);
        assert!(open(id));
        rt.answer(id, Answer::Deny);
        h.join().unwrap();
        done(&mut a, id);
        allow(true);

        // So is what let the chat answer a question that every mode asks.
        let all = |on| {
            rt.update_settings(|s| {
                for r in s.agents.rules.values_mut() {
                    r.answers_all_in_chat = on;
                }
            })
        };
        all(true);
        let h = card(&run, risky());
        let (id, _) = asked(&mut a);
        all(false);
        say(&mut a, id, "accept");
        read(&mut a);
        assert!(open(id));
        rt.answer(id, Answer::Deny);
        h.join().unwrap();
        done(&mut a, id);

        // These kinds never go there, whatever the caller says.
        for kind in [
            AskKind::AppAccess,
            AskKind::NewAgent,
            AskKind::HandOff {
                can_continue: true,
                asked: false,
            },
        ] {
            let h = card(&run, kind);
            let (id, message) = asked(&mut a);
            assert_eq!(message, "");
            say(&mut a, id, "accept");
            read(&mut a);
            assert!(open(id));
            rt.answer(id, Answer::Deny);
            h.join().unwrap();
            done(&mut a, id);
        }

        // A program that isn't AnyCU's bridge, a bridge from before this, and one whose agent
        // shows no questions.
        for (session, bridge, elicits, hears) in [
            ("c", false, Some(true), false),
            ("d", true, None, false),
            ("e", true, Some(false), true),
        ] {
            let (mut c, run) = conn(session, bridge, elicits);
            assert!(!run.elicits, "{session}");
            let h = card(&run, risky());
            until(|| !rt.pending_approvals().is_empty());
            let id = rt.pending_approvals()[0].id;
            if hears {
                assert_eq!(asked(&mut c), (id, String::new()), "{session}");
            }
            say(&mut c, id, "accept");
            read(&mut c);
            assert!(open(id), "{session}");
            rt.answer(id, Answer::Deny);
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn program_names() {
        let home = std::env::var("HOME").unwrap();
        // Full paths: a short name could be faked by any folder.
        for p in [
            "/Applications/Codex.app/Contents/MacOS/codex",
            "/tmp/x/Claude.app/Contents/MacOS/claude",
            "/usr/bin/python3",
        ] {
            assert_eq!(tidy(p), p);
        }
        assert_eq!(
            tidy(&format!("{home}/.local/bin/claude")),
            "~/.local/bin/claude"
        );
        assert_eq!(tidy(&format!("{home}x/evil")), format!("{home}x/evil"));
        // The test process itself: a real path and parent for our own pid.
        assert!(pid_path(std::process::id() as libc::pid_t).is_some());
        assert!(parent_pid(std::process::id() as libc::pid_t).is_some_and(|p| p > 0));
    }
}
