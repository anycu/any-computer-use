//! anycu-mcp: the MCP server agents launch (stdio, JSON-RPC 2.0).
//!
//! It holds no permissions and no policy: every tool call is forwarded to
//! AnyCU.app over its user-only socket, which applies the rules, asks for
//! approvals and acts. If the app is not running, it is started in the
//! background; if that fails, tools return a clear error (they fail closed).

mod handover;

use anycu_protocol::{self as proto, Content, Reply, Request};
use handover::Carried;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How often the agent hears that its call is still going.
const PROGRESS_EVERY: Duration = Duration::from_secs(15);

struct Link {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    /// The runtime process on the other end (a new one after AnyCU restarts).
    boot: String,
}

/// Why there is no connection.
struct NoLink {
    why: String,
    /// AnyCU was updated and this program is the old one.
    stale: bool,
}

impl<S: Into<String>> From<S> for NoLink {
    fn from(why: S) -> Self {
        NoLink {
            why: why.into(),
            stale: false,
        }
    }
}

/// A random token for this bridge process: what makes its reconnects the same session,
/// and its operations its own.
fn session_token() -> String {
    let mut b = [0u8; 16];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b))
        .is_ok();
    if !ok {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        b[..8].copy_from_slice(&(t as u64).to_le_bytes());
        b[8..12].copy_from_slice(&std::process::id().to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Link {
    fn connect(
        agent: &str,
        client: &str,
        version: &str,
        hook: bool,
        session: &str,
        elicits: bool,
    ) -> Result<Link, NoLink> {
        let path = proto::socket_path();
        let stream = match UnixStream::connect(&path) {
            Ok(s) => s,
            Err(_) if std::env::var_os("ANYCU_SOCKET").is_some() => {
                return Err(format!("AnyCU is not listening on {}.", path.display()).into());
            }
            Err(_) => {
                // Start AnyCU in the background and wait for its socket.
                // The app this bridge ships in (so a dev build elsewhere is never
                // picked), else whichever copy LaunchServices knows.
                let own = std::env::current_exe().ok().and_then(|p| {
                    let app = p.parent()?.parent()?.parent()?.to_path_buf();
                    (app.extension()? == "app").then_some(app)
                });
                let mut open = std::process::Command::new("/usr/bin/open");
                match own {
                    Some(app) => open.arg("-g").arg(app),
                    None => open.args(["-g", "-b", proto::BUNDLE_ID]),
                };
                let _ = open.status();
                let deadline = Instant::now() + Duration::from_secs(10);
                loop {
                    if let Ok(s) = UnixStream::connect(&path) {
                        break s;
                    }
                    if Instant::now() > deadline {
                        return Err("AnyCU is not running. Ask the user to open AnyCU.".into());
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        };
        let mut link = Link {
            writer: stream.try_clone().map_err(|e| e.to_string())?,
            reader: BufReader::new(stream),
            boot: String::new(),
        };
        let hello = Request::Hello {
            proto: proto::PROTO,
            agent: agent.to_string(),
            client: client.to_string(),
            client_version: version.to_string(),
            pid: std::process::id(),
            turn_end_hook: hook,
            session: session.to_string(),
            elicits: Some(elicits),
        };
        link.send(&hello)?;
        match link.recv(&mut || {})? {
            Reply::Hello { ok: true, boot, .. } => {
                link.boot = boot;
                let _ = link.writer.set_read_timeout(Some(PROGRESS_EVERY));
                Ok(link)
            }
            Reply::Hello { error, stale, .. } => Err(NoLink { why: error, stale }),
            _ => Err("Unexpected reply from AnyCU.".into()),
        }
    }

    /// AnyCU closed this connection. Only asked between calls, when it has nothing to say:
    /// anything to read is the end.
    fn closed(&self) -> bool {
        let mut p = libc::pollfd {
            fd: self.writer.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one pollfd, and it doesn't wait.
        unsafe { libc::poll(&raw mut p, 1, 0) != 0 }
    }

    fn send(&mut self, r: &Request) -> Result<(), String> {
        send(&mut self.writer, r)
    }

    /// The next reply; `waiting` runs each time the socket's read timeout passes without one.
    fn recv(&mut self, waiting: &mut dyn FnMut()) -> Result<Reply, String> {
        // Bytes, not a String: they survive a timeout in the middle of a line.
        let mut line = Vec::new();
        loop {
            match self.reader.read_until(b'\n', &mut line) {
                Ok(_) if line.is_empty() => return Err("AnyCU closed the connection.".into()),
                Ok(_) => return serde_json::from_slice(&line).map_err(|e| e.to_string()),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    waiting();
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

fn send(to: &mut UnixStream, r: &Request) -> Result<(), String> {
    let mut line = serde_json::to_vec(r).map_err(|e| e.to_string())?;
    line.push(b'\n');
    to.write_all(&line).map_err(|e| e.to_string())
}

/// What the agent sent and is still to be answered. A thread reads the agent's messages into
/// it, so a cancellation is seen while a call is in flight.
#[derive(Default)]
struct Inbox {
    queue: VecDeque<Value>,
    /// The beginning of a message whose rest hasn't come yet.
    partial: Vec<u8>,
    /// The agent closed its end.
    closed: bool,
    call: Option<InFlight>,
}

/// The `tools/call` being answered.
struct InFlight {
    request: Value,
    cancelled: bool,
    /// Once it was sent: its operation, and the connection it went to.
    sent: Option<(String, UnixStream)>,
    /// The card it waits on.
    card: Option<Card>,
}

/// A question of AnyCU's, waiting for the user.
struct Card {
    ask: u64,
    /// The request that shows it in the agent's chat, while that is unanswered.
    chat: Option<String>,
}

impl InFlight {
    /// What the agent hears with the progress of a call that waits for the user.
    fn waits_for(&self) -> Option<&'static str> {
        Some(match self.card.as_ref()?.chat {
            Some(_) => "Waiting for your answer in this chat or on the Mac.",
            None => "Waiting for your answer on the Mac.",
        })
    }
}

/// Whether the agent's app can show a question in its chat (the params of its `initialize`). An
/// empty object means forms, as before there were modes.
fn elicits(init: &Value) -> bool {
    let e = init.pointer("/capabilities/elicitation");
    e.and_then(Value::as_object)
        .is_some_and(|e| e.is_empty() || e.contains_key("form"))
}

fn is_call(m: &Value) -> bool {
    m["method"] == "tools/call"
}

impl Inbox {
    /// The agent gave up on call `id` (None: it is gone, so on every call). One still queued is
    /// dropped; the one in flight is cancelled in AnyCU.
    fn cancel(&mut self, id: Option<&Value>) {
        let hit = |x: &Value| id.is_none_or(|i| i == x);
        self.queue.retain(|m| !(is_call(m) && hit(&m["id"])));
        if let Some(c) = self
            .call
            .as_mut()
            .filter(|c| !c.cancelled && hit(&c.request["id"]))
        {
            c.cancelled = true;
            if let Some((op, to)) = &mut c.sent {
                let _ = send(to, &Request::Cancel { op_id: op.clone() });
            }
        }
    }

    /// The call `op` waits on card `ask`. Returns the request that shows it in the agent's chat,
    /// when it goes there. `n`: the call's number.
    fn card_opens(&mut self, n: u64, op: &str, ask: u64, message: &str) -> Option<Value> {
        let c = self.call.as_mut().filter(|c| !c.cancelled)?;
        c.sent.as_ref().filter(|(o, _)| o == op)?;
        // (An app that restarted counts its cards from 1 again; `n` keeps the id unique.)
        let id = (!message.is_empty()).then(|| format!("anycu-ask-{n}-{ask}"));
        c.card = Some(Card {
            ask,
            chat: id.clone(),
        });
        Some(
            json!({"jsonrpc": "2.0", "id": id?, "method": "elicitation/create", "params": {
            "mode": "form", "message": message,
            "requestedSchema": {"type": "object", "properties": {}}}}),
        )
    }

    /// Card `ask` (None: any) is gone. Returns what takes its question out of the agent's chat.
    fn card_closes(&mut self, ask: Option<u64>) -> Option<Value> {
        let card = &mut self.call.as_mut()?.card;
        let gone = card.take_if(|c| ask.is_none_or(|a| a == c.ask))?;
        Some(
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {
            "requestId": gone.chat?, "reason": "Answered or closed on the Mac"}}),
        )
    }

    /// The agent's app answered request `m["id"]`: passed on when that is the open question.
    fn answered(&mut self, m: &Value) {
        if let Some(c) = &mut self.call
            && let (Some(card), Some((_, to))) = (&mut c.card, &mut c.sent)
            && card.chat.take_if(|id| m["id"] == id.as_str()).is_some()
        {
            // (An error is no answer, like "cancel".)
            let action = m.pointer("/result/action").and_then(Value::as_str);
            let answer = Request::Answered {
                ask: card.ask,
                action: action.unwrap_or("cancel").into(),
            };
            let _ = send(to, &answer);
        }
    }

    /// Takes what was read: whole lines are messages, the rest waits in `partial`.
    fn feed(&mut self, bytes: &[u8]) {
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            self.partial.extend(piece);
            if piece.ends_with(b"\n") {
                self.message();
            }
        }
    }

    /// The message in `partial`, now complete.
    fn message(&mut self) {
        let Ok(msg) = serde_json::from_slice::<Value>(&std::mem::take(&mut self.partial)) else {
            return;
        };
        // Notifications (no id) need no reply, nor do answers to what the bridge asked.
        if msg.get("method").is_none()
            && (msg.get("result").is_some() || msg.get("error").is_some())
        {
            self.answered(&msg);
        } else if msg.get("id").is_some() {
            self.queue.push_back(msg);
        } else if msg["method"] == "notifications/cancelled"
            && let Some(id) = msg.pointer("/params/requestId")
        {
            self.cancel(Some(id));
        }
    }
}

type Shared = Arc<(Mutex<Inbox>, Condvar)>;

/// Reads the agent's messages until it closes its end. It waits for input without taking any and
/// reads only while it holds the inbox: whoever holds that knows nothing read is anywhere else
/// (`Bridge::renew`). So `input` must not have a buffer of its own.
fn read_agent(mut input: impl Read + AsFd, inbox: &Shared) {
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let mut ready = libc::pollfd {
            fd: input.as_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one pollfd. Whatever it answers, the read below says what is there.
        unsafe { libc::poll(&raw mut ready, 1, -1) };
        if ready.revents == 0 {
            continue;
        }
        let mut b = inbox.0.lock().unwrap();
        match input.read(&mut buf) {
            Ok(n) if n > 0 => b.feed(&buf[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            _ => {
                b.message();
                b.closed = true;
                b.cancel(None);
                inbox.1.notify_all();
                return;
            }
        }
        inbox.1.notify_all();
    }
}

/// The next request to answer; None when the agent is gone and nothing is left.
fn next_request(inbox: &Shared) -> Option<Value> {
    let mut b = inbox.0.lock().unwrap();
    loop {
        if let Some(m) = b.queue.pop_front() {
            b.call = is_call(&m).then(|| InFlight {
                request: m.clone(),
                cancelled: false,
                sent: None,
                card: None,
            });
            return Some(m);
        }
        if b.closed {
            return None;
        }
        b = inbox.1.wait(b).unwrap();
    }
}

struct Bridge {
    agent: String,
    /// `agent` was given, not what the agent calls itself.
    named: bool,
    /// The params of the agent's `initialize`.
    init: Value,
    client: String,
    client_version: String,
    /// The agent signals each turn's end (`turn-ended`), see `--turn-end-hook`.
    hook: bool,
    link: Option<Link>,
    next: u64,
    /// This bridge process (see `session_token`).
    session: String,
    inbox: Shared,
    /// This program took over from the one before an update, and AnyCU hasn't accepted it yet:
    /// it is not replaced again until then, so an AnyCU that always refuses can't make a loop.
    renewed: bool,
    /// The call in flight at that moment had been sent, to this runtime.
    sent_before: Option<String>,
}

/// What a tool call came to.
struct Called {
    content: Vec<Content>,
    is_error: bool,
    /// Facts about the call (status, window, timings); `Null` from an older AnyCU.
    meta: Value,
}

impl Bridge {
    fn new(name: Option<String>, hook: bool) -> Bridge {
        Bridge {
            named: name.is_some(),
            agent: name.unwrap_or_else(|| "Agent".into()),
            init: Value::Null,
            client: String::new(),
            client_version: String::new(),
            hook,
            link: None,
            next: 0,
            session: session_token(),
            inbox: Shared::default(),
            renewed: false,
            sent_before: None,
        }
    }

    /// Who the agent says it is (the params of its `initialize`).
    fn introduce(&mut self, init: Value) {
        let info = |k: &str| {
            let v = init.pointer(&format!("/clientInfo/{k}"));
            v.and_then(Value::as_str).unwrap_or_default().to_string()
        };
        self.client = info("name");
        self.client_version = info("version");
        if !self.named {
            self.agent = proto::agent_display_name(&self.client);
        }
        self.init = init;
    }

    /// Goes on where the program before the update stopped.
    fn take_over(&mut self, c: Carried) {
        self.introduce(c.init);
        self.session = c.session;
        self.next = c.next;
        self.sent_before = c.first_boot;
        self.renewed = true;
        let mut b = self.inbox.0.lock().unwrap();
        b.queue = c.queue.into();
        b.partial = c.partial;
    }

    /// AnyCU was updated: this program becomes the new one (`handover`), which answers the call
    /// in flight. Returns only when that isn't possible.
    fn renew(&self, first_boot: &Option<String>) {
        // Held to the end: nothing is read from the agent meanwhile.
        let b = self.inbox.0.lock().unwrap();
        let Some(call) = b.call.as_ref().filter(|c| !c.cancelled && !self.renewed) else {
            return;
        };
        handover::exec(&Carried {
            init: self.init.clone(),
            session: self.session.clone(),
            next: self.next - 1,
            first_boot: first_boot.clone(),
            queue: std::iter::once(&call.request)
                .chain(&b.queue)
                .cloned()
                .collect(),
            partial: b.partial.clone(),
        });
    }

    /// Sends one tool call and returns its result. The call has one identity for all its
    /// sends: when the connection drops before the reply (AnyCU restarted, a socket
    /// error), the bridge connects again and asks about *that operation*. AnyCU
    /// answers with the result it already has, lets the run in flight finish, or says the
    /// outcome is unknown; it never acts twice for one call. If AnyCU can't be
    /// reached again, the bridge says the outcome is unknown instead of guessing.
    /// `say` runs with each message for the agent, and with None every `PROGRESS_EVERY` until the
    /// reply comes.
    fn call(&mut self, tool: &str, args: Value, say: &mut dyn FnMut(Option<Value>)) -> Called {
        self.next += 1;
        let op = format!("{}:{}", self.session, self.next);
        let id = self.next;
        // After a send that may have arrived: the runtime it went to.
        let mut first_boot = self.sent_before.take();
        let mut updated = false;
        // AnyCU quit since the last call: this one is not sent there, so it isn't in doubt.
        if self.link.as_ref().is_some_and(Link::closed) {
            self.link = None;
        }
        for attempt in 0..3 {
            if self.link.is_none() {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(200));
                }
                // A call in doubt is worth waiting for: AnyCU may be coming back
                // up (it restarted), and only it can say what the call did.
                let give_up = Instant::now() + Duration::from_secs(8);
                let link = loop {
                    match Link::connect(
                        &self.agent,
                        &self.client,
                        &self.client_version,
                        self.hook,
                        &self.session,
                        elicits(&self.init),
                    ) {
                        Err(e) if !e.stale && first_boot.is_some() && Instant::now() < give_up => {
                            std::thread::sleep(Duration::from_millis(250));
                        }
                        r => break r,
                    }
                };
                match link {
                    Ok(l) => {
                        self.link = Some(l);
                        updated |= std::mem::take(&mut self.renewed);
                    }
                    Err(e) => {
                        if e.stale {
                            self.renew(&first_boot);
                        }
                        return match &first_boot {
                            // Nothing was sent: the call simply didn't happen.
                            None => Called {
                                content: vec![Content::text(if e.stale {
                                    format!("Nothing was done. {}", e.why)
                                } else {
                                    e.why
                                })],
                                is_error: true,
                                meta: json!({"status": "withheld", "tool": tool}),
                            },
                            Some(_) => unknown_outcome(tool, &e.why),
                        };
                    }
                }
            }
            let link = self.link.as_mut().expect("connected");
            let boot = link.boot.clone();
            let sent = {
                // Under the lock: a cancellation comes either before the call is sent, which
                // then isn't, or after it on the same connection.
                let mut inbox = self.inbox.0.lock().unwrap();
                if let Some(c) = &mut inbox.call {
                    if c.cancelled {
                        // The connection the cancellation went to may have been the lost one.
                        if first_boot.is_some() {
                            let _ = link.send(&Request::Cancel { op_id: op });
                        }
                        return unknown_outcome(tool, "the call was cancelled");
                    }
                    c.sent = link.writer.try_clone().ok().map(|w| (op.clone(), w));
                }
                link.send(&Request::Call {
                    id,
                    tool: tool.to_string(),
                    args: args.clone(),
                    op_id: op.clone(),
                    resend: first_boot.is_some(),
                    first_boot: first_boot.clone().unwrap_or_default(),
                    sent_ms: now_ms(),
                })
            };
            let reply = sent.and_then(|_| {
                loop {
                    let msg = match link.recv(&mut || say(None))? {
                        Reply::Ask {
                            ask,
                            op_id,
                            message,
                        } => {
                            let mut inbox = self.inbox.0.lock().unwrap();
                            inbox.card_opens(id, &op_id, ask, &message)
                        }
                        Reply::AskDone { ask_done } => {
                            self.inbox.0.lock().unwrap().card_closes(Some(ask_done))
                        }
                        reply => return Ok(reply),
                    };
                    if msg.is_some() {
                        say(msg);
                    }
                }
            });
            match reply {
                Ok(Reply::Call {
                    mut content,
                    is_error,
                    meta,
                    ..
                }) => {
                    if updated {
                        content.push(Content::text(
                            "(AnyCU was updated since your last call. Nothing for you to do.)",
                        ));
                    }
                    return Called {
                        content,
                        is_error,
                        meta,
                    };
                }
                Ok(_) => {
                    return Called {
                        content: vec![Content::text("Unexpected reply from AnyCU.")],
                        is_error: true,
                        meta: json!({"status": "unknown", "tool": tool}),
                    };
                }
                Err(_) => {
                    // The request may have arrived (even a failed write can have been
                    // complete): from here on this is a question about the operation,
                    // never a second request.
                    self.link = None;
                    first_boot.get_or_insert(boot);
                    // An answer counts only on the connection that asked.
                    let msg = self.inbox.0.lock().unwrap().card_closes(None);
                    if msg.is_some() {
                        say(msg);
                    }
                }
            }
        }
        unknown_outcome(tool, "the connection kept dropping")
    }
}

/// The reply to a call that may have run and whose result can't be fetched.
fn unknown_outcome(tool: &str, why: &str) -> Called {
    Called {
        content: vec![Content::text(format!(
            "AnyCU's reply to this call was lost and it couldn't be asked again ({}), so the outcome is unknown: the action may or may not have happened. It was not sent a second time. Don't repeat it blindly: call get_app_state and go on from what you see.",
            why.trim_end_matches('.')
        ))],
        is_error: true,
        meta: json!({"status": "unknown", "tool": tool}),
    }
}

/// `anycu-mcp turn-ended [--then <program> <args>…]`, run by an agent's hook when its
/// turn ends (Claude Code's `Stop` hook, Codex's `notify`). Tells AnyCU, which ends that
/// agent session's task (the preview closes, the window is released). Never starts
/// AnyCU, never prints (a hook's output can mean something to the agent), and gives up
/// after a second. With `--then`, runs that program afterwards with the remaining
/// arguments plus any the agent appended (Codex's `notify` passes one JSON argument), so a
/// `notify` program that was already set keeps working.
fn turn_ended(rest: Vec<String>) {
    if let Ok(stream) = UnixStream::connect(proto::socket_path()) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        if let Ok(writer) = stream.try_clone() {
            let mut link = Link {
                writer,
                reader: BufReader::new(stream),
                boot: String::new(),
            };
            if link.send(&Request::TurnEnded {}).is_ok() {
                // One read timeout ends it (see above).
                let _ = link.reader.read_line(&mut String::new());
            }
        }
    }
    if let Some(i) = rest.iter().position(|a| a == "--then")
        && let Some(program) = rest.get(i + 1)
    {
        let _ = std::process::Command::new(program)
            .args(&rest[i + 2..])
            .stdin(std::process::Stdio::null())
            .status();
    }
}

/// Whether this bridge runs inside `host`, for entries limited with `--only-in <host>`.
/// T3 Code sets `T3CODE_THREAD_ID` for every agent session it runs (its terminals don't
/// inherit it); Claude sessions it runs also say `CLAUDE_CODE_ENTRYPOINT=t3-code`.
fn inside(host: &str) -> bool {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    match host {
        "t3-code" => {
            !env("T3CODE_THREAD_ID").is_empty() || env("CLAUDE_CODE_ENTRYPOINT") == "t3-code"
        }
        _ => false,
    }
}

fn host_name(host: &str) -> &str {
    match host {
        "t3-code" => "T3 Code",
        h => h,
    }
}

/// Chrome started this program as the native messaging host of AnyCU's extension:
/// messages are passed on unchanged between Chrome (stdin/stdout, each with a 4-byte
/// length) and the app's socket (one per line). Ends when either side closes; never
/// starts the app.
fn chrome_host() {
    use std::io::{Read, Write};
    let Ok(stream) = UnixStream::connect(proto::socket_path()) else {
        return;
    };
    let Ok(mut to_app) = stream.try_clone() else {
        return;
    };
    let hello = serde_json::to_string(&Request::Browser {}).unwrap_or_default();
    if writeln!(to_app, "{hello}").is_err() {
        return;
    }
    std::thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let sent = out
                .write_all(&(line.len() as u32).to_le_bytes())
                .and_then(|_| out.write_all(line.as_bytes()))
                .and_then(|_| out.flush());
            if sent.is_err() {
                break;
            }
        }
        std::process::exit(0);
    });
    let mut input = std::io::stdin().lock();
    let mut len = [0u8; 4];
    while input.read_exact(&mut len).is_ok() {
        // A page's tree or picture can be several MB; anything larger is not ours.
        let len = u32::from_le_bytes(len) as usize;
        if len > 64 << 20 {
            break;
        }
        let mut msg = vec![0u8; len];
        if input.read_exact(&mut msg).is_err() {
            break;
        }
        // One message per line (a line break inside JSON is only ever spacing).
        msg.iter_mut()
            .filter(|b| **b == b'\n')
            .for_each(|b| *b = b' ');
        msg.push(b'\n');
        if to_app.write_all(&msg).is_err() {
            break;
        }
    }
}

fn main() {
    proto::note_start();
    let all: Vec<String> = std::env::args().skip(1).collect();
    if all
        .first()
        .is_some_and(|a| a.starts_with("chrome-extension://"))
    {
        chrome_host();
        return;
    }
    if all.first().map(String::as_str) == Some("turn-ended") {
        turn_ended(all[1..].to_vec());
        return;
    }
    let mut args = all.into_iter();
    let mut agent_override: Option<String> = std::env::var("ANYCU_AGENT").ok();
    let mut hook = false;
    // `--only-in <host>`: serve tools only inside that host; elsewhere this is an empty
    // server, so the agent keeps its own tools there.
    let mut only_in: Option<String> = None;
    let mut structured = false;
    let mut carried = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--agent" => agent_override = args.next(),
            "--only-in" => only_in = args.next(),
            "--turn-end-hook" => hook = true,
            "--structured" => structured = true,
            handover::FLAG => carried = args.next().and_then(|fd| handover::receive(&fd)),
            "--version" => {
                println!("anycu-mcp {}", proto::VERSION);
                return;
            }
            "--help" | "-h" => {
                println!(
                    "anycu-mcp: AnyCU's MCP server (stdio). Add it to your agent's MCP config."
                );
                return;
            }
            _ => {}
        }
    }
    let off = only_in.as_deref().filter(|h| !inside(h)).map(host_name);
    let mut bridge = Bridge::new(agent_override, hook);
    if let Some(c) = carried {
        bridge.take_over(c);
    }
    // `--structured` (or ANYCU_STRUCTURED=1): also return the call's facts as MCP
    // `structuredContent`. Off by default: some clients show the model only the
    // structured part when there is one, which would hide the tree and the screenshot.
    // The facts always travel in the result's `_meta`, which clients may ignore.
    let structured =
        structured || std::env::var("ANYCU_STRUCTURED").is_ok_and(|v| !v.is_empty() && v != "0");

    let inbox = bridge.inbox.clone();
    // Not `stdin()` itself: that has a buffer (see `read_agent`).
    let Ok(input) = std::io::stdin().as_fd().try_clone_to_owned() else {
        return;
    };
    std::thread::spawn(move || read_agent(std::fs::File::from(input), &inbox));
    serve(&mut bridge, &mut std::io::stdout().lock(), off, structured);
}

/// Answers the agent's requests in order until it is gone. `off`: the only host this bridge
/// serves, when it isn't running there.
fn serve(bridge: &mut Bridge, out: &mut impl Write, off: Option<&str>, structured: bool) {
    let inbox = bridge.inbox.clone();
    while let Some(msg) = next_request(&inbox) {
        let id = msg["id"].clone();
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => {
                let asked = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(PROTOCOLS[0]);
                let version = if PROTOCOLS.contains(&asked) {
                    asked
                } else {
                    PROTOCOLS[0]
                };
                let mut r = json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": proto::SERVER_NAME, "title": "AnyCU", "version": proto::VERSION},
                });
                if off.is_none() {
                    r["instructions"] = json!(proto::instructions(
                        // (Next to the socket, unless a test put that elsewhere.)
                        &std::fs::read_to_string(
                            proto::socket_path().with_file_name("settings.json")
                        )
                        .unwrap_or_default()
                    ));
                }
                bridge.introduce(params);
                Ok(r)
            }
            "ping" => Ok(json!({})),
            "tools/list" if off.is_some() => Ok(json!({"tools": []})),
            "tools/list" => Ok(json!({"tools": proto::tools()})),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if let Some(host) = off {
                    Err((-32602, format!("AnyCU is set up for {host} only.")))
                } else if !proto::TOOL_NAMES.contains(&name.as_str()) {
                    Err((-32602, format!("Unknown tool: {name}")))
                } else {
                    let token = params.pointer("/_meta/progressToken").cloned();
                    let mut progress = 0;
                    let mut going = || {
                        let b = inbox.0.lock().unwrap();
                        let (t, call) = (token.as_ref()?, b.call.as_ref());
                        if call.is_some_and(|c| c.cancelled) {
                            return None;
                        }
                        progress += 1;
                        let mut n = json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": t, "progress": progress}});
                        if let Some(m) = call.and_then(InFlight::waits_for) {
                            n["params"]["message"] = m.into();
                        }
                        Some(n)
                    };
                    let r = bridge.call(&name, arguments, &mut |msg| {
                        if let Some(n) = msg.or_else(&mut going) {
                            let _ = writeln!(out, "{n}").and_then(|_| out.flush());
                        }
                    });
                    let mut out = json!({"content": r.content, "isError": r.is_error});
                    if r.meta.is_object() {
                        out["_meta"] = json!({"io.github.anycu/result": r.meta});
                        if structured {
                            out["structuredContent"] = r.meta.clone();
                        }
                    }
                    Ok(out)
                }
            }
            "resources/list" => Ok(json!({"resources": []})),
            "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            other => Err((-32601, format!("Method not found: {other}"))),
        };
        // A cancelled call gets no reply.
        let call = inbox.0.lock().unwrap().call.take();
        if call.is_some_and(|c| c.cancelled) {
            continue;
        }
        let reply = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        };
        let mut s = reply.to_string();
        s.push('\n');
        if out
            .write_all(s.as_bytes())
            .and_then(|_| out.flush())
            .is_err()
        {
            break;
        }
    }
}

/// What the targets in `fuzz/` call.
#[cfg(fuzzing)]
pub mod fuzzing {
    use super::*;

    /// What the bridge writes to an agent that sends `input`, in pieces of `piece` bytes, and quits.
    pub fn answer(input: &[u8], piece: usize) -> Vec<u8> {
        let mut bridge = Bridge::new(None, false);
        {
            let mut b = bridge.inbox.0.lock().unwrap();
            input.chunks(piece.max(1)).for_each(|c| b.feed(c));
            b.message();
            b.closed = true;
        }
        let mut out = Vec::new();
        serve(&mut bridge, &mut out, None, true);
        out
    }

    /// Whether what is handed over at an update arrives as it was. None: it can't be read.
    pub fn handed_over(bytes: &[u8]) -> Option<bool> {
        let c = Carried::decode(bytes)?;
        Some(Carried::decode(&c.encode()).as_ref() == Some(&c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bridge between an agent (what it sends, what it reads) and a fake AnyCU, whose read
    /// timeout stands in for `PROGRESS_EVERY`.
    fn bridge() -> (UnixStream, BufReader<UnixStream>, BufReader<UnixStream>) {
        let pair = || UnixStream::pair().unwrap();
        let ((agent_in, input), (mut output, agent_out), (ours, app)) = (pair(), pair(), pair());
        ours.set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        for s in [&agent_out, &app] {
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        }
        let mut b = Bridge::new(Some("Test".into()), false);
        b.session = "s".into();
        b.link = Some(Link {
            writer: ours.try_clone().unwrap(),
            reader: BufReader::new(ours),
            boot: "boot".into(),
        });
        let inbox = b.inbox.clone();
        std::thread::spawn(move || read_agent(input, &inbox));
        std::thread::spawn(move || serve(&mut b, &mut output, None, false));
        (agent_in, BufReader::new(agent_out), BufReader::new(app))
    }

    fn call(id: u64, meta: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
               "params": {"name": "list_apps", "arguments": {}, "_meta": meta}})
    }

    fn cancel(id: u64) -> Value {
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}})
    }

    fn read(from: &mut BufReader<UnixStream>) -> Value {
        let mut l = String::new();
        from.read_line(&mut l).expect("a line within 5 s");
        serde_json::from_str(&l).unwrap_or(Value::Null)
    }

    fn tell(app: &mut BufReader<UnixStream>, r: &Reply) {
        writeln!(app.get_mut(), "{}", serde_json::to_string(r).unwrap()).unwrap();
    }

    fn reply(app: &mut BufReader<UnixStream>, id: u64) {
        let r = Reply::Call {
            id,
            content: vec![],
            is_error: false,
            meta: Value::Null,
        };
        tell(app, &r);
    }

    fn ask(app: &mut BufReader<UnixStream>, ask: u64, op: &str, message: &str) {
        let r = Reply::Ask {
            ask,
            op_id: op.into(),
            message: message.into(),
        };
        tell(app, &r);
    }

    #[test]
    fn a_cancelled_call_is_passed_on_and_not_answered() {
        let (mut agent, mut answers, mut app) = bridge();
        writeln!(agent, "{}", call(7, Value::Null)).unwrap();
        assert_eq!(read(&mut app)["op_id"], "s:1");
        // Another id sends nothing: the next line AnyCU gets is the cancellation of this call.
        // A call still queued never goes out once it is cancelled.
        for m in [cancel(99), call(8, Value::Null), cancel(8), cancel(7)] {
            writeln!(agent, "{m}").unwrap();
        }
        assert_eq!(read(&mut app), json!({"op": "cancel", "op_id": "s:1"}));
        writeln!(agent, "{}", call(9, Value::Null)).unwrap();
        reply(&mut app, 1);
        let next = read(&mut app);
        assert_eq!(
            (&next["op"], &next["op_id"]),
            (&json!("call"), &json!("s:2"))
        );
        reply(&mut app, 2);
        assert_eq!(read(&mut answers)["id"], 9);
    }

    #[test]
    fn an_agent_that_quits_cancels_its_call() {
        let (agent, _answers, mut app) = bridge();
        writeln!(&agent, "{}", call(7, Value::Null)).unwrap();
        assert_eq!(read(&mut app)["op"], "call");
        drop(agent);
        assert_eq!(read(&mut app), json!({"op": "cancel", "op_id": "s:1"}));
    }

    #[test]
    fn only_an_app_that_shows_forms_can_be_asked_in_its_chat() {
        for (capabilities, yes) in [
            (json!({}), false),
            (json!({"elicitation": null}), false),
            (json!({"elicitation": {}}), true),
            (json!({"elicitation": {"form": {}, "url": {}}}), true),
            (json!({"elicitation": {"url": {}}}), false),
        ] {
            assert_eq!(
                elicits(&json!({ "capabilities": capabilities })),
                yes,
                "{capabilities}"
            );
        }
    }

    #[test]
    fn a_question_goes_to_the_chat_and_its_answer_back() {
        let (mut agent, mut answers, mut app) = bridge();
        writeln!(agent, "{}", call(1, Value::Null)).unwrap();
        read(&mut app);
        let answer = |id: &str, v: Value| {
            let mut m = json!({"jsonrpc": "2.0", "id": id});
            m.as_object_mut().unwrap().extend([("result".into(), v)]);
            m
        };
        // One for another call is none of this one's.
        ask(&mut app, 6, "s:9", "Not this call");
        ask(&mut app, 7, "s:1", "Click “Send”?");
        let shown = read(&mut answers);
        assert_eq!(
            shown,
            json!({"jsonrpc": "2.0", "id": "anycu-ask-1-7", "method": "elicitation/create",
                   "params": {"mode": "form", "message": "Click “Send”?",
                              "requestedSchema": {"type": "object", "properties": {}}}})
        );
        // An unknown id is dropped, and so is a second answer: the next line AnyCU gets is the
        // one for the next question.
        for m in [
            answer("anycu-ask-1-6", json!({"action": "accept"})),
            answer("anycu-ask-1-7", json!({"action": "decline", "content": {}})),
            answer("anycu-ask-1-7", json!({"action": "accept"})),
        ] {
            writeln!(agent, "{m}").unwrap();
        }
        assert_eq!(
            read(&mut app),
            json!({"op": "answered", "ask": 7, "action": "decline"})
        );
        // Answered in the chat, it isn't taken back there.
        tell(&mut app, &Reply::AskDone { ask_done: 7 });
        ask(&mut app, 8, "s:1", "Again?");
        assert_eq!(read(&mut answers)["id"], "anycu-ask-1-8");
        // An error is no answer.
        let e = json!({"jsonrpc": "2.0", "id": "anycu-ask-1-8", "error": {"code": -1, "message": "no"}});
        writeln!(agent, "{e}").unwrap();
        assert_eq!(
            read(&mut app),
            json!({"op": "answered", "ask": 8, "action": "cancel"})
        );
        tell(&mut app, &Reply::AskDone { ask_done: 8 });
        // Answered on the Mac: taken back, and an answer after that is dropped.
        ask(&mut app, 9, "s:1", "And again?");
        assert_eq!(read(&mut answers)["id"], "anycu-ask-1-9");
        tell(&mut app, &Reply::AskDone { ask_done: 9 });
        let gone = read(&mut answers);
        assert_eq!(gone["method"], "notifications/cancelled");
        assert_eq!(gone["params"]["requestId"], "anycu-ask-1-9");
        let late = answer("anycu-ask-1-9", json!({"action": "accept"}));
        writeln!(agent, "{late}").unwrap();
        reply(&mut app, 1);
        assert_eq!(read(&mut answers)["id"], 1);
        writeln!(agent, "{}", call(2, Value::Null)).unwrap();
        assert_eq!(read(&mut app)["op"], "call");
    }

    #[test]
    fn progress_says_where_the_user_can_answer() {
        let (mut agent, mut answers, mut app) = bridge();
        writeln!(agent, "{}", call(1, json!({"progressToken": "t"}))).unwrap();
        read(&mut app);
        let mut says = |want: Option<&str>| {
            // (Progress on its way from before is skipped.)
            (0..20).any(|_| {
                let p = read(&mut answers);
                p["method"] == "notifications/progress" && p["params"]["message"].as_str() == want
            })
        };
        assert!(says(None));
        // One that stays on the Mac is no question in the chat.
        ask(&mut app, 7, "s:1", "");
        assert!(says(Some("Waiting for your answer on the Mac.")));
        tell(&mut app, &Reply::AskDone { ask_done: 7 });
        assert!(says(None));
        ask(&mut app, 8, "s:1", "Click?");
        assert!(says(Some(
            "Waiting for your answer in this chat or on the Mac."
        )));
        let no = json!({"jsonrpc": "2.0", "id": "anycu-ask-1-8", "result": {"action": "cancel"}});
        writeln!(agent, "{no}").unwrap();
        assert!(says(Some("Waiting for your answer on the Mac.")));
    }

    #[test]
    fn progress_is_sent_only_with_a_token() {
        let (mut agent, mut answers, mut app) = bridge();
        writeln!(agent, "{}", call(1, json!({"progressToken": "t"}))).unwrap();
        read(&mut app);
        for n in 1..=2 {
            let p = read(&mut answers);
            assert_eq!(p["method"], "notifications/progress");
            assert_eq!(p["params"], json!({"progressToken": "t", "progress": n}));
        }
        reply(&mut app, 1);
        while read(&mut answers)["id"] != 1 {}
        writeln!(agent, "{}", call(2, Value::Null)).unwrap();
        read(&mut app);
        std::thread::sleep(Duration::from_millis(200));
        reply(&mut app, 2);
        assert_eq!(read(&mut answers)["id"], 2);
    }
}
