//! The real bridge replacing itself (`execv`) when AnyCU calls it outdated, against a fake AnyCU.
//! Its file is never replaced or deleted (AGENTS.md, Verify): it becomes the same program again.

use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(20);

/// The built bridge at a path inside an "app": a link to its folder, which stays (one for each
/// folder cargo builds it in, so it never leads to an older build).
fn in_an_app() -> PathBuf {
    let built = Path::new(env!("CARGO_BIN_EXE_anycu-mcp"));
    let mut h = DefaultHasher::new();
    built.hash(&mut h);
    let app = format!("Test-{:x}.app/Contents", h.finish());
    let contents = Path::new(env!("CARGO_TARGET_TMPDIR")).join(app);
    std::fs::create_dir_all(&contents).unwrap();
    let _ = std::os::unix::fs::symlink(built.parent().unwrap(), contents.join("MacOS"));
    contents.join("MacOS/anycu-mcp")
}

struct Setup {
    bridge: Child,
    agent: ChildStdin,
    answers: Receiver<Value>,
    apps: Receiver<(BufReader<UnixStream>, Value)>,
    socket: PathBuf,
}

/// Starts the bridge at `program`; every connection to the fake AnyCU comes with its hello.
fn start(name: &str, program: &Path) -> Setup {
    let socket = std::env::temp_dir().join(format!("anycu-{name}-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    let mut bridge = Command::new(program)
        .env("ANYCU_SOCKET", &socket)
        .env_remove("ANYCU_AGENT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let agent = bridge.stdin.take().unwrap();
    let out = BufReader::new(bridge.stdout.take().unwrap());
    let ((to_answers, answers), (to_apps, apps)) = (channel(), channel());
    std::thread::spawn(move || {
        for l in out.lines().map_while(Result::ok) {
            let _ = to_answers.send(serde_json::from_str(&l).unwrap());
        }
    });
    std::thread::spawn(move || {
        for s in listener.incoming().map_while(Result::ok) {
            s.set_read_timeout(Some(LIMIT)).unwrap();
            let mut s = BufReader::new(s);
            let hello = read(&mut s);
            let _ = to_apps.send((s, hello));
        }
    });
    Setup {
        bridge,
        agent,
        answers,
        apps,
        socket,
    }
}

impl Setup {
    fn say(&mut self, text: &str) {
        self.agent.write_all(text.as_bytes()).unwrap();
    }

    fn answer(&self) -> Value {
        self.answers.recv_timeout(LIMIT).expect("an answer")
    }

    fn end(mut self) {
        drop(self.agent);
        self.bridge.wait().unwrap();
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn read(s: &mut BufReader<UnixStream>) -> Value {
    let mut l = String::new();
    s.read_line(&mut l).unwrap();
    serde_json::from_str(&l).unwrap_or(Value::Null)
}

fn line(id: u64, method: &str, params: Value) -> String {
    format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    )
}

fn list(id: u64) -> String {
    line(id, "tools/call", json!({"name": "list_apps"}))
}

fn refuse(s: &mut BufReader<UnixStream>) {
    let r = json!({"ok": false, "proto": 1, "run": "", "error": "restart me", "stale": true});
    writeln!(s.get_mut(), "{r}").unwrap();
}

fn accept(s: &mut BufReader<UnixStream>, boot: &str) {
    let r = json!({"ok": true, "proto": 1, "run": "r", "boot": boot});
    writeln!(s.get_mut(), "{r}").unwrap();
}

/// Answers the next call, which must be operation `op`, and returns it.
fn serve(s: &mut BufReader<UnixStream>, op: &str) -> Value {
    let call = read(s);
    assert_eq!(call["op_id"], op);
    let r =
        json!({"id": call["id"], "content": [{"type": "text", "text": "done"}], "isError": false});
    writeln!(s.get_mut(), "{r}").unwrap();
    call
}

fn text(answer: &Value) -> String {
    answer["result"]["content"].to_string()
}

#[test]
fn the_session_goes_on_in_the_new_program() {
    let mut t = start("renew", &in_an_app());
    let init = json!({"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}},
                      "clientInfo": {"name": "claude-code", "version": "2.1"}});
    t.say(&line(1, "initialize", init));
    assert_eq!(t.answer()["id"], 1);

    // A call that works, then AnyCU quits for an update.
    t.say(&list(2));
    let (mut app, first) = t.apps.recv_timeout(LIMIT).unwrap();
    accept(&mut app, "old");
    // The agent's app can show questions in its chat, which the new program says too (below).
    assert_eq!(first["elicits"], true);
    let session = first["session"].as_str().unwrap().to_string();
    serve(&mut app, &format!("{session}:1"));
    assert_eq!(t.answer()["id"], 2);
    app.get_ref().shutdown(std::net::Shutdown::Both).unwrap();

    // The next call, one more behind it, and half a message, when the new AnyCU refuses.
    let last = list(5);
    let (half, rest) = last.split_at(20);
    t.say(&format!("{}{}{half}", list(3), line(4, "ping", json!({}))));
    let (mut app, hello) = t.apps.recv_timeout(LIMIT).unwrap();
    assert_eq!(hello, first);
    std::thread::sleep(Duration::from_millis(200));
    refuse(&mut app);

    // The new program: the same process, agent and session, and the same operation.
    let (mut app, hello) = t.apps.recv_timeout(LIMIT).unwrap();
    assert_eq!(hello, first);
    accept(&mut app, "new");
    let call = serve(&mut app, &format!("{session}:2"));
    // It never went to the AnyCU that had quit.
    assert_eq!(call["resend"], false);
    let a = t.answer();
    assert_eq!(
        (&a["id"], &a["result"]["isError"]),
        (&json!(3), &json!(false))
    );
    assert!(text(&a).contains("done") && text(&a).contains("was updated"));
    assert_eq!(t.answer()["id"], 4);
    t.say(rest);
    serve(&mut app, &format!("{session}:3"));
    let a = t.answer();
    assert_eq!(a["id"], 5);
    assert!(!text(&a).contains("was updated"));

    // Once accepted, it can be replaced again at the next update. This call was already with
    // the AnyCU that quit: the new one is asked about it, not told to run it.
    t.say(&list(6));
    assert_eq!(read(&mut app)["op_id"], format!("{session}:4"));
    app.get_ref().shutdown(std::net::Shutdown::Both).unwrap();
    refuse(&mut t.apps.recv_timeout(LIMIT).unwrap().0);
    let (mut app, _) = t.apps.recv_timeout(LIMIT).unwrap();
    accept(&mut app, "newer");
    let call = serve(&mut app, &format!("{session}:4"));
    assert_eq!(
        (&call["resend"], &call["first_boot"]),
        (&json!(true), &json!("new"))
    );
    assert_eq!(t.answer()["id"], 6);
    t.end();
}

#[test]
fn it_is_replaced_once_and_only_inside_an_app() {
    // (hellos per try, program): refused twice in a row inside an app, once outside.
    let built = PathBuf::from(env!("CARGO_BIN_EXE_anycu-mcp"));
    for (n, program) in [(2, in_an_app()), (1, built)] {
        let mut t = start(&format!("refused{n}"), &program);
        t.say(&list(1));
        for _ in 0..n {
            refuse(&mut t.apps.recv_timeout(LIMIT).unwrap().0);
        }
        let a = t.answer();
        assert_eq!(
            (&a["id"], &a["result"]["isError"]),
            (&json!(1), &json!(true))
        );
        assert!(text(&a).contains("restart me"));
        assert!(t.apps.try_recv().is_err());
        t.end();
    }
}

#[test]
fn a_refused_call_says_what_is_known() {
    let mut t = start("words", Path::new(env!("CARGO_BIN_EXE_anycu-mcp")));
    // Quit between two calls: the second was never sent. Quit during one: nobody knows.
    for (id, during) in [(1, false), (3, true)] {
        t.say(&list(id));
        let (mut app, _) = t.apps.recv_timeout(LIMIT).unwrap();
        accept(&mut app, "old");
        let op = read(&mut app)["id"].clone();
        let r = json!({"id": op, "content": [], "isError": false});
        writeln!(app.get_mut(), "{r}").unwrap();
        assert_eq!(t.answer()["id"], id);
        if during {
            t.say(&list(id + 1));
            assert_eq!(read(&mut app)["op"], "call");
        }
        app.get_ref().shutdown(std::net::Shutdown::Both).unwrap();
        if !during {
            t.say(&list(id + 1));
        }
        refuse(&mut t.apps.recv_timeout(LIMIT).unwrap().0);
        let a = text(&t.answer());
        assert!(a.contains("restart me"), "{a}");
        assert_eq!(a.contains("Nothing was done."), !during, "{a}");
        assert_eq!(a.contains("may or may not"), during, "{a}");
    }
    t.end();
}
