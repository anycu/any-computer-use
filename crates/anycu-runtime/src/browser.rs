//! The link to AnyCU's Chrome extension (`extension/`). Chrome starts the bridge as
//! the extension's native messaging host; the bridge connects to the agent socket and
//! says `Browser`. From then on the runtime asks and the extension answers, with
//! Chrome's own APIs (tab groups today).

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

/// Tells Google Chrome where the extension's native messaging host is: the bridge at
/// `mcp`, for AnyCU's extension only. Chrome reads it from its own folder; nothing
/// is written when Chrome was never run by this user.
pub(crate) fn install_host(mcp: &str) -> std::io::Result<()> {
    if !chrome_folder().is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(chrome_folder().join("NativeMessagingHosts"))?;
    let manifest = json!({
        "name": anycu_protocol::CHROME_HOST,
        "description": "AnyCU",
        "path": mcp,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{}/", anycu_protocol::CHROME_EXTENSION_ID)],
    });
    std::fs::write(
        host_file(),
        serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    )
}

/// Takes that file out again.
pub(crate) fn remove_host() -> std::io::Result<()> {
    match std::fs::remove_file(host_file()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub(crate) fn host_file() -> std::path::PathBuf {
    let name = format!("{}.json", anycu_protocol::CHROME_HOST);
    chrome_folder().join("NativeMessagingHosts").join(name)
}

fn chrome_folder() -> std::path::PathBuf {
    crate::agents::home().join("Library/Application Support/Google/Chrome")
}

#[derive(Default)]
pub(crate) struct Browser {
    /// The browser process the extension runs in, and the way to it.
    link: Mutex<Option<(i32, UnixStream)>>,
    waiting: Mutex<HashMap<u64, Sender<Value>>>,
    seq: AtomicU64,
    /// The connected extension's version, as it said when it connected (shown in Settings).
    version: Mutex<Option<String>>,
}

impl Browser {
    pub(crate) fn attach(&self, pid: i32, to: UnixStream) {
        *self.link.lock().unwrap() = Some((pid, to));
        *self.version.lock().unwrap() = None;
    }

    /// Asks the newly connected extension its version (off the connection's own thread,
    /// which reads the answer).
    pub(crate) fn ask_version(&self, pid: i32) {
        let v = self.call(pid, "ping", json!({})).ok();
        if self.pid() == Some(pid) {
            *self.version.lock().unwrap() = v.and_then(|v| v["version"].as_str().map(String::from));
        }
    }

    /// After an update of the app Chrome still runs the extension's old code: asks it to load the
    /// files at `bundled` (the app's copy of the extension, from which the user installed it) again
    /// when they differ from the ones of the last connection, kept at `record`. Asked once for
    /// each change, whatever comes of it, so it can't loop.
    pub(crate) fn reload_if_new(&self, pid: i32, bundled: &Path, record: &Path) {
        let files = ["manifest.json", "background.js"].map(|f| std::fs::read(bundled.join(f)));
        let [Ok(mut now), Ok(code)] = files else {
            return;
        };
        now.extend(code);
        let before = std::fs::read(record).ok();
        // Not noted: not asked (it would be asked again at every connection).
        if before.as_ref() == Some(&now) || std::fs::write(record, &now).is_err() {
            return;
        }
        // The first connection ever: the user just added it from these files.
        if before.is_some() {
            let _ = self.call(pid, "reload", json!({}));
        }
    }

    /// The connected extension's version, once known.
    pub(crate) fn version(&self) -> Option<String> {
        self.pid().and(self.version.lock().unwrap().clone())
    }

    pub(crate) fn detach(&self, pid: i32) {
        let mut link = self.link.lock().unwrap();
        if link.as_ref().is_some_and(|(p, _)| *p == pid) {
            *link = None;
        }
    }

    /// The browser process whose extension is connected (shown in Settings).
    pub(crate) fn pid(&self) -> Option<i32> {
        self.link.lock().unwrap().as_ref().map(|(p, _)| *p)
    }

    /// One answer from the extension.
    pub(crate) fn reply(&self, line: &str) {
        if let Ok(v) = serde_json::from_str::<Value>(line)
            && let Some(tx) = v["id"]
                .as_u64()
                .and_then(|id| self.waiting.lock().unwrap().remove(&id))
        {
            let _ = tx.send(v);
        }
    }

    /// Asks the extension in browser process `pid` to run `cmd`. An error when no
    /// extension is connected there, it refuses, or it doesn't answer within 5 s.
    pub(crate) fn call(&self, pid: i32, cmd: &str, args: Value) -> Result<Value, String> {
        let id = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = channel();
        self.waiting.lock().unwrap().insert(id, tx);
        let sent = match self.link.lock().unwrap().as_mut() {
            Some((p, to)) if *p == pid => {
                writeln!(to, "{}", json!({"id": id, "cmd": cmd, "args": args})).is_ok()
            }
            _ => false,
        };
        let answer = sent
            .then(|| rx.recv_timeout(Duration::from_secs(5)).ok())
            .flatten();
        self.waiting.lock().unwrap().remove(&id);
        let v = answer.ok_or("no answer from the browser extension")?;
        match v["ok"].as_bool() {
            Some(true) => Ok(v["result"].clone()),
            _ => Err(v["error"].as_str().unwrap_or("refused").to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_and_gets_the_answer_for_its_own_id() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let b = std::sync::Arc::new(Browser::default());
        b.attach(7, ours);
        assert!(
            b.call(8, "open", json!({})).is_err(),
            "another browser process"
        );
        let b2 = b.clone();
        let t = std::thread::spawn(move || b2.call(7, "open", json!({"url": "x"})));
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(&mut theirs), &mut line).unwrap();
        let asked: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(asked["cmd"], "open");
        b.reply(&json!({"id": 999, "ok": true}).to_string());
        b.reply(&json!({"id": asked["id"], "ok": true, "result": {"tabId": 3}}).to_string());
        assert_eq!(t.join().unwrap().unwrap()["tabId"], 3);
        b.detach(7);
        assert_eq!(b.pid(), None);
    }

    #[test]
    fn the_extension_reloads_once_for_each_change_of_its_files() {
        let dir = std::env::temp_dir().join(format!("us-ext-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (record, code) = (dir.join("loaded"), dir.join("background.js"));
        std::fs::write(dir.join("manifest.json"), "{}").unwrap();
        std::fs::write(&code, "one").unwrap();
        // Each connection: what the extension is asked before the connection ends.
        let connect = || {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let b = std::sync::Arc::new(Browser::default());
            b.attach(7, ours);
            let answers = b.clone();
            let t = std::thread::spawn(move || {
                let mut asked = Vec::new();
                for line in std::io::BufRead::lines(std::io::BufReader::new(theirs)) {
                    let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
                    asked.push(v["cmd"].as_str().unwrap().to_string());
                    answers.reply(&json!({"id": v["id"], "ok": true}).to_string());
                }
                asked
            });
            b.reload_if_new(7, &dir, &record);
            b.detach(7);
            t.join().unwrap()
        };
        assert!(connect().is_empty(), "just installed");
        assert!(connect().is_empty(), "nothing new");
        std::fs::write(&code, "two").unwrap();
        assert_eq!(connect(), ["reload"]);
        assert!(connect().is_empty(), "asked once");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
