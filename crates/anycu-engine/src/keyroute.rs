//! Whether posted keys can be trusted to reach a background app.
//!
//! Keys posted to a process follow the window server's key routing for it. That routing
//! was seen to go stale for an app that was running while the screen was locked: its keys
//! (SkyLight's authenticated route and `CGEventPostToPid` alike) were delivered to the app
//! holding the keyboard, and nothing the app reports showed it.
//! So after a lock ends, a process that already existed is *uncertain* until
//! the window server has demonstrably given it the keyboard again: it is in front now, or
//! it was seen in front since the unlock (the user activated it). A process started after
//! the unlock is fine.
//!
//! This holds no policy: it only answers "is the route known to work". The engine
//! withholds posted keys while it is not, and says how the user can hand the app back.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct State {
    /// The screen was locked at the last poll.
    locked: bool,
    /// When a lock last ended (seconds since 1970); `None`: no lock seen by this engine.
    last_unlock: Option<u64>,
    /// When each process was last seen holding the front window.
    fronted: HashMap<i32, u64>,
    /// Test hook (dev builds): treat every background process as uncertain, or as certain.
    forced: Option<bool>,
}

pub(crate) struct Routes {
    state: Arc<Mutex<State>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// When process `pid` started (seconds since 1970).
pub(crate) fn process_start(pid: i32) -> Option<u64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (n == size).then_some(info.pbi_start_tvsec)
}

/// The decision, apart from the system readings (unit-tested).
fn uncertain_at(
    last_unlock: Option<u64>,
    started: Option<u64>,
    fronted: Option<u64>,
    in_front: bool,
) -> bool {
    if in_front {
        return false;
    }
    let Some(unlock) = last_unlock else {
        return false;
    };
    // Started after the unlock: its routing was set up on an unlocked screen. A start
    // time that can't be read counts as "already existed" (fail closed).
    if started.is_some_and(|s| s > unlock) {
        return false;
    }
    !fronted.is_some_and(|f| f >= unlock)
}

impl Routes {
    /// Starts watching the screen lock (every 3 s, a cheap session query: a lock can't
    /// begin and end faster than that, and the engine refuses to act while the Mac is
    /// locked anyway). The front app is polled only after a lock has been seen: before
    /// that nothing is uncertain.
    pub(crate) fn start() -> Routes {
        let state = Arc::new(Mutex::new(State {
            locked: anycu_input::screen_locked(),
            ..State::default()
        }));
        let weak: Weak<Mutex<State>> = Arc::downgrade(&state);
        let _ = std::thread::Builder::new()
            .name("anycu-keyroute".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(3));
                    let Some(state) = weak.upgrade() else { return };
                    let locked = anycu_input::screen_locked();
                    let watch_front = {
                        let mut st = state.lock().unwrap();
                        if st.locked && !locked {
                            st.last_unlock = Some(now());
                        }
                        st.locked = locked;
                        st.last_unlock.is_some() && !locked
                    };
                    if watch_front && let Some(pid) = crate::apps::front_pid() {
                        let mut st = state.lock().unwrap();
                        st.fronted.insert(pid, now());
                        if st.fronted.len() > 512 {
                            let unlock = st.last_unlock.unwrap_or(0);
                            st.fronted.retain(|_, t| *t >= unlock);
                        }
                    }
                }
            });
        Routes { state }
    }

    /// `Some(why)` when keys posted to background process `pid` can't be trusted to reach
    /// it. `in_front`: the process holds the front window right now.
    pub(crate) fn uncertain(&self, pid: i32, in_front: bool) -> Option<&'static str> {
        let mut st = self.state.lock().unwrap();
        if in_front {
            st.fronted.insert(pid, now());
        }
        match st.forced {
            Some(true) if !in_front => return Some("a test marked this app's key route uncertain"),
            Some(false) => return None,
            _ => {}
        }
        // Locked right now, or a lock this poll hasn't seen end yet.
        if st.locked && !in_front {
            return Some("the Mac was locked a moment ago");
        }
        uncertain_at(
            st.last_unlock,
            process_start(pid),
            st.fronted.get(&pid).copied(),
            in_front,
        )
        .then_some("it was running while the Mac was locked and hasn't been in front since")
    }

    /// Test hook: `Some(true)` every background process is uncertain, `Some(false)` none is.
    pub(crate) fn force(&self, uncertain: Option<bool>) {
        self.state.lock().unwrap().forced = uncertain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncertain_only_for_processes_that_lived_through_a_lock() {
        // No lock seen: nothing is uncertain.
        assert!(!uncertain_at(None, Some(100), None, false));
        // Running across the lock, never in front since: uncertain.
        assert!(uncertain_at(Some(1000), Some(900), None, false));
        assert!(uncertain_at(Some(1000), Some(900), Some(950), false));
        // Launched during the lock (the incident's TextEdit): uncertain too.
        assert!(uncertain_at(Some(1000), Some(999), None, false));
        // In front since the unlock, or right now: the window server routed keys to it.
        assert!(!uncertain_at(Some(1000), Some(900), Some(1000), false));
        assert!(!uncertain_at(Some(1000), Some(900), None, true));
        // Started after the unlock.
        assert!(!uncertain_at(Some(1000), Some(1001), None, false));
        // A start time that can't be read fails closed.
        assert!(uncertain_at(Some(1000), None, None, false));
    }

    #[test]
    fn reads_this_process_start() {
        let s = process_start(std::process::id() as i32).unwrap();
        assert!(s > 1_500_000_000 && s <= now());
    }
}
