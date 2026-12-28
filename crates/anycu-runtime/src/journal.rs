//! The activity log: one JSON line per action or decision, one file per day,
//! with optional screenshots. Kept for `privacy.keep_days`.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    /// Seconds since 1970 (UTC), with milliseconds.
    pub ts: f64,
    pub run: String,
    pub agent: String,
    pub app: String,
    pub tool: String,
    pub summary: String,
    /// ok, failed, denied, refused, approved, stopped, info…
    pub decision: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub shot: Option<String>,
    /// How long the call took, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ms: Option<u64>,
    /// What is known about an action's result: verified, changed, no_change, unconfirmed,
    /// withheld, partial, unverified, unknown.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub status: Option<String>,
    /// Milliseconds from the call's arrival until the engine was called (checks, an
    /// approval, a wait for another agent's window).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub queue_ms: Option<u64>,
    /// …until its input had gone out to the app.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub input_ms: Option<u64>,
    /// …until the first change was seen in the app.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub effect_ms: Option<u64>,
    /// Milliseconds the bridge's request took to arrive (bridge clock to runtime clock).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bridge_ms: Option<u64>,
    /// Milliseconds since this connection's previous call returned: the agent's own time.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub think_ms: Option<u64>,
    /// Size of the reply's text, in bytes (never the text itself).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bytes: Option<u64>,
    /// The window the call ran in.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub window: Option<u32>,
    /// The operation's identity (stable across a reconnect of the bridge).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub op: Option<String>,
}

pub struct Journal {
    dir: PathBuf,
    lock: Mutex<()>,
    /// Bytes of screenshots taken under the size cap, when known.
    capped_bytes: Mutex<Option<u64>>,
}

/// Screenshots taken before the size cap existed are left alone (they still go after
/// `keep_days`): the cap counts and removes only shots taken after this marker's time.
const CAP_MARKER: &str = ".cap-since";

/// The time (ms since 1970) a shot file was taken, from its name (`<ms hex>-<x>.jpg`).
fn shot_ms(name: &str) -> Option<u64> {
    let stem = name.strip_suffix(".jpg")?;
    u64::from_str_radix(stem.split('-').next()?, 16).ok()
}

/// The cap marker's time in `shots`, if it is there and reads as one.
fn read_marker(shots: &Path) -> Option<u64> {
    std::fs::read_to_string(shots.join(CAP_MARKER))
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Local calendar date `YYYY-MM-DD` for a unix time.
pub fn local_date(ts: f64) -> String {
    let t = ts as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

fn private_dir(p: &Path) {
    let _ = std::fs::create_dir_all(p);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    }
}

impl Journal {
    pub fn new(dir: PathBuf) -> Self {
        private_dir(&dir);
        private_dir(&dir.join("shots"));
        // Missing or unreadable (a write cut short): start the cap now. Written whole or
        // not at all (temp file, then rename).
        let shots = dir.join("shots");
        if read_marker(&shots).is_none() {
            let tmp = shots.join(format!("{CAP_MARKER}.{}", std::process::id()));
            if std::fs::write(&tmp, format!("{}", (now() * 1000.0) as u64)).is_ok() {
                let _ = std::fs::rename(&tmp, shots.join(CAP_MARKER));
            }
            let _ = std::fs::remove_file(&tmp);
        }
        Self {
            dir,
            lock: Mutex::new(()),
            capped_bytes: Mutex::new(None),
        }
    }

    /// When the size cap started (ms since 1970): older shots don't count toward it.
    /// Fails closed: with the marker missing or unreadable, no shot counts (none is
    /// removed by the cap; `keep_days` still applies).
    fn cap_since(&self) -> u64 {
        read_marker(&self.dir.join("shots")).unwrap_or(u64::MAX)
    }

    /// Whether a stored screenshot (a name `save_shot` returned) is still on disk.
    pub fn has_shot(&self, name: &str) -> bool {
        !name.contains(['/', '\\'])
            && shot_ms(name).is_some()
            && self.dir.join("shots").join(name).is_file()
    }

    /// Shots taken under the cap, oldest first: (taken ms, path, bytes).
    fn capped_shots(&self) -> Vec<(u64, PathBuf, u64)> {
        let since = self.cap_since();
        let mut v: Vec<(u64, PathBuf, u64)> = std::fs::read_dir(self.dir.join("shots"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let ms = shot_ms(&e.file_name().to_string_lossy())?;
                (ms >= since).then(|| (ms, e.path(), e.metadata().map(|m| m.len()).unwrap_or(0)))
            })
            .collect();
        v.sort();
        v
    }

    /// Keeps the screenshots taken under the cap within `max_mb`: removes the oldest of
    /// them until they fit in 90 % of it. Shots from before the cap are not touched.
    pub fn enforce_cap(&self, max_mb: u32) {
        let max = max_mb as u64 * 1024 * 1024;
        let mut known = self.capped_bytes.lock().unwrap();
        let total = *known.get_or_insert_with(|| self.capped_shots().iter().map(|s| s.2).sum());
        if max == 0 || total <= max {
            return;
        }
        let mut total = 0;
        let shots = self.capped_shots();
        let all: u64 = shots.iter().map(|s| s.2).sum();
        let mut over = all.saturating_sub(max * 9 / 10);
        for (_, p, len) in &shots {
            if over == 0 {
                total += len;
                continue;
            }
            if std::fs::remove_file(p).is_ok() {
                over = over.saturating_sub(*len);
            } else {
                total += len;
            }
        }
        *known = Some(total);
    }

    /// Bytes of all stored screenshots, and of those from before the cap.
    pub fn shot_bytes(&self) -> (u64, u64) {
        let since = self.cap_since();
        let (mut all, mut before) = (0, 0);
        for e in std::fs::read_dir(self.dir.join("shots"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Some(ms) = shot_ms(&e.file_name().to_string_lossy()) else {
                continue;
            };
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            all += len;
            if ms < since {
                before += len;
            }
        }
        (all, before)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Saves a screenshot; returns its file name.
    pub fn save_shot(&self, jpeg: &[u8]) -> Option<String> {
        let name = format!(
            "{:x}-{:x}.jpg",
            (now() * 1000.0) as u64,
            std::process::id() ^ (jpeg.len() as u32)
        );
        let path = self.dir.join("shots").join(&name);
        std::fs::write(&path, jpeg).ok()?;
        if let Some(t) = self.capped_bytes.lock().unwrap().as_mut() {
            *t += jpeg.len() as u64;
        }
        Some(name)
    }

    pub fn append(&self, e: &Entry) {
        let _g = self.lock.lock().unwrap();
        let path = self.dir.join(format!("{}.jsonl", local_date(e.ts)));
        let new = !path.exists();
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            if let Ok(mut line) = serde_json::to_vec(e) {
                line.push(b'\n');
                let _ = f.write_all(&line);
            }
            #[cfg(unix)]
            if new {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }

    /// Entries from the last `days` days, newest first.
    pub fn entries(&self, days: u32, limit: usize) -> Vec<Entry> {
        let mut out = Vec::new();
        let now = now();
        for d in 0..days.max(1) {
            let date = local_date(now - d as f64 * 86_400.0);
            let Ok(text) = std::fs::read_to_string(self.dir.join(format!("{date}.jsonl"))) else {
                continue;
            };
            out.extend(
                text.lines()
                    .filter_map(|l| serde_json::from_str::<Entry>(l).ok()),
            );
        }
        out.sort_by(|a, b| b.ts.total_cmp(&a.ts));
        out.truncate(limit);
        out
    }

    /// Deletes logs and screenshots older than `days`.
    pub fn prune(&self, days: u32) {
        let cutoff = SystemTime::now() - Duration::from_secs(days.max(1) as u64 * 86_400);
        for dir in [self.dir.clone(), self.dir.join("shots")] {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
                if !matches!(ext, "jsonl" | "jpg") {
                    continue;
                }
                if e.metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|m| m < cutoff)
                {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        *self.capped_bytes.lock().unwrap() = None;
    }

    /// Deletes everything in the log.
    pub fn clear(&self) {
        let _g = self.lock.lock().unwrap();
        for dir in [self.dir.clone(), self.dir.join("shots")] {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.flatten() {
                    if e.path().is_file() && e.file_name() != CAP_MARKER {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
        *self.capped_bytes.lock().unwrap() = Some(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_read_back() {
        let dir = std::env::temp_dir().join(format!("us-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let j = Journal::new(dir.clone());
        let e = Entry {
            ts: now() - 1.0,
            run: "r1".into(),
            agent: "Claude Code".into(),
            app: "TextEdit".into(),
            tool: "click".into(),
            summary: "Pressed [3] Button \"Bold\"".into(),
            decision: "ok".into(),
            shot: None,
            ms: None,
            ..Entry::default()
        };
        j.append(&e);
        j.append(&Entry {
            summary: "second".into(),
            ts: e.ts + 1.0,
            ..e.clone()
        });
        // (Two days: midnight may fall between them.)
        let got = j.entries(2, 10);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].summary, "second");
        j.clear();
        assert!(j.entries(2, 10).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn screenshot_cap_spares_older_shots() {
        let dir = std::env::temp_dir().join(format!("us-journal-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        // A shot from before the cap existed (a user's existing screenshots).
        let old = dir.join("shots").join(format!("{:x}-1.jpg", 1_000u64));
        std::fs::write(&old, vec![0u8; 600 * 1024]).unwrap();
        let j = Journal::new(dir.clone());
        let mut names = Vec::new();
        for _ in 0..6 {
            names.push(j.save_shot(&vec![1u8; 300 * 1024]).unwrap());
            std::thread::sleep(Duration::from_millis(3));
        }
        j.enforce_cap(1); // 1 MB: keeps the newest shots within 0.9 MB
        let left: Vec<_> = names
            .iter()
            .filter(|n| dir.join("shots").join(n).exists())
            .collect();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(
            dir.join("shots").join(names.last().unwrap()).exists(),
            "newest kept"
        );
        assert!(
            !dir.join("shots").join(&names[0]).exists(),
            "oldest removed"
        );
        assert!(old.exists(), "shots from before the cap are not touched");
        assert_eq!(j.shot_bytes(), (600 * 1024 + 3 * 300 * 1024, 600 * 1024));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A cap marker cut short is rewritten, and while none can be read the cap removes
    /// nothing (it never reaches shots from before it).
    #[test]
    fn unreadable_cap_marker_fails_closed() {
        let dir = std::env::temp_dir().join(format!("us-journal-marker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        let marker = dir.join("shots").join(CAP_MARKER);
        std::fs::write(&marker, "17x").unwrap();
        let old = dir.join("shots").join(format!("{:x}-1.jpg", 1_000u64));
        std::fs::write(&old, vec![0u8; 600 * 1024]).unwrap();
        let j = Journal::new(dir.clone());
        let since = read_marker(&dir.join("shots")).expect("marker rewritten");
        assert!(since > 1_000);
        j.enforce_cap(1);
        assert!(old.exists(), "a shot from before the cap is kept");
        // The marker gone (or unreadable) later: nothing counts toward the cap.
        std::fs::remove_file(&marker).unwrap();
        let j = Journal {
            dir: dir.clone(),
            lock: Mutex::new(()),
            capped_bytes: Mutex::new(None),
        };
        assert_eq!(j.cap_since(), u64::MAX);
        let newer = j.save_shot(&vec![1u8; 1200 * 1024]).unwrap();
        j.enforce_cap(1);
        assert!(
            old.exists() && j.has_shot(&newer),
            "no marker: the cap removes nothing"
        );
        assert!(!j.has_shot("../x.jpg") && !j.has_shot("gone-1.jpg"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dates() {
        assert_eq!(local_date(now()).len(), 10);
    }
}
