//! Browser windows that aren't showing: on a desktop the user has left, or minimized.

use super::*;

/// How long Chromium takes to report a page's changes once asked (measured: under 30 ms).
const SETTLE: Duration = Duration::from_millis(40);

/// Whether window `wid` of a Chromium or Electron app (`web`) isn't on the screen. Can't tell
/// counts as showing.
pub(super) fn is_unseen(web: bool, wid: u32) -> bool {
    web && wid != 0 && input::on_screen(wid) == Some(false)
}

/// The outermost pages of a read, not the frames inside them.
pub(super) fn top_pages(snap: &Snapshot) -> Vec<Element> {
    windows::top_nodes(snap)
        .map(|n| n.element.clone())
        .collect()
}

/// Makes Chromium report what changed on `pages` (the outermost ones) since they were last drawn.
/// True when at least one took the request; the changes are there `SETTLE` later.
///
/// A page whose window isn't showing takes clicks and keys, but reports no change of itself until
/// any accessibility action is sent to it. Reading attributes doesn't do it, and a hit test can't
/// reach such a window. Of the actions only this one leaves the page as it is (measured with Chrome
/// 158, fixtures/web/hidden.html): on the outermost page it scrolls nothing and causes no event.
/// AXIncrement and AXDecrement count as a click of the user's for the page, setting AXFocused
/// causes blur and focus events, and on a frame's page this action scrolls the page around it. So
/// frames, which report only after an action inside them, stay as they were (`frame_refusal`).
fn wake(pages: &[Element]) -> bool {
    let mut took = false;
    for p in pages {
        took |= p.perform("AXScrollToVisible").is_ok();
    }
    took
}

/// Keeps the pages of an unseen window reporting while a call runs. It ends with its value, without
/// waiting for a request on its way.
pub(super) struct Awake {
    ended: Arc<AtomicBool>,
    pages: Arc<Mutex<Vec<Element>>>,
}

impl Awake {
    pub(super) fn start(wid: u32, pages: Vec<Element>) -> Awake {
        let awake = Awake {
            ended: Arc::default(),
            pages: Arc::new(Mutex::new(pages)),
        };
        let (ended, pages) = (awake.ended.clone(), awake.pages.clone());
        let began = Instant::now();
        let ask = move || {
            loop {
                sleep(every(began.elapsed()));
                if ended.load(Ordering::Relaxed) {
                    return;
                }
                if is_unseen(true, wid) {
                    let now = pages.lock().unwrap().clone();
                    wake(&now);
                }
            }
        };
        let _ = std::thread::Builder::new()
            .name("anycu-awake".into())
            .spawn(ask);
        awake
    }

    /// Asks now, and waits until the changes are there.
    pub(super) fn wake(&self) {
        let pages = self.pages.lock().unwrap().clone();
        if wake(&pages) {
            sleep(SETTLE);
        }
    }

    /// `capture` with every page in it awake: when it lists one that wasn't asked before (the
    /// window went to another page), that one is asked and `capture` runs once more.
    pub(super) fn read(&self, capture: impl Fn() -> Snapshot) -> Snapshot {
        self.wake();
        let mut snap = capture();
        let mut now = top_pages(&snap);
        let new: Vec<Element> = {
            let asked = self.pages.lock().unwrap();
            now.iter()
                .filter(|p| !asked.iter().any(|a| a.same(p)))
                .cloned()
                .collect()
        };
        if wake(&new) {
            sleep(SETTLE);
            snap = capture();
            now = top_pages(&snap);
        }
        *self.pages.lock().unwrap() = now;
        snap
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Relaxed);
    }
}

/// How long after the last request the next one goes out, `since` the call began: often while an
/// action's effect is waited for, seldom in a long wait.
fn every(since: Duration) -> Duration {
    Duration::from_millis(if since < Duration::from_secs(2) {
        25
    } else {
        150
    })
}

/// For one `anycu_ax::held`, which asks about each page on the way up from an element: withholds
/// the element when a second page is around the first, so when it is in a frame.
pub(super) fn frame_refusal(app: &str) -> FrameRule {
    let refusal = format!(
        "This is inside a frame, and {app} reports nothing new about a frame while its window isn't showing (the user is in a full-screen app or on another desktop, or the window is minimized or its app hidden). Nothing was done. The page's own elements still work; this one works again when the window shows."
    );
    let pages = AtomicU64::new(0);
    Arc::new(move |_| {
        (pages.fetch_add(1, Ordering::Relaxed) == 1).then(|| Held {
            row: String::new(),
            refusal: refusal.clone(),
        })
    })
}

/// A scroll posted to a page that isn't showing is kept and moves the page only once its window
/// shows again (measured with Chrome 158: two scrolls of half a page, both there 30 s later), so
/// none is sent.
pub(super) fn no_scroll(app: &str) -> String {
    format!(
        "{app} keeps a scroll for later while its window isn't showing (the user is in a full-screen app or on another desktop): the page would move only when the window shows again. Nothing was done. You don't need to scroll there: the read lists the page's elements, also the ones out of view, and an action by element_index brings its element into view first."
    )
}

/// A window that is minimized, or whose app is hidden, is on no screen at all: no posted click, scroll
/// or key reaches it (measured with Chrome 158: a click on a button there never got to the page, and
/// no field took the keyboard; reading and `set_value` still work). What it is and how it comes back;
/// `None` while it can take input.
pub(super) fn put_away(win: &Element, pid: i32, app: &str) -> Option<(String, String)> {
    if win.bool_attr("AXMinimized") == Some(true) {
        Some((
            "This window is minimized".into(),
            "Ask the user to bring it back, or open another window (open_window with additional=true).".into(),
        ))
    } else if Element::application(pid).bool_attr("AXHidden") == Some(true) {
        Some((
            format!("{app} is hidden"),
            format!("Ask the user to show {app} again."),
        ))
    } else {
        None
    }
}

/// Refuses, before any input, what a window that is `put_away` can't take.
pub(super) fn takes_input(c: &Ctx) -> Result<()> {
    match put_away(&c.window, c.pid, &c.app.name) {
        Some((state, back)) => Err(EngineError::NotActionable(format!(
            "{state}: no click, scroll or key reaches it there. Nothing was done. Reading it still works, and so does set_value. {back}"
        ))),
        None => Ok(()),
    }
}

impl Ctx {
    /// Whether the window wasn't showing when this call began (see `Awake`).
    pub(super) fn unseen(&self) -> bool {
        self.awake.is_some()
    }

    /// At a call's start: when the window isn't showing, its pages report their changes from here on.
    pub(super) fn stay_awake(&mut self) {
        self.awake =
            is_unseen(self.web, self.wid).then(|| Awake::start(self.wid, top_pages(&self.snap)));
        // (One tool call is several calls here.)
        let just = self
            .woken
            .is_some_and(|t| t.elapsed() < Duration::from_millis(100));
        if let Some(a) = self.awake.as_ref().filter(|_| !just) {
            a.wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_asked_often_at_first_then_seldom() {
        let ms = |since| every(Duration::from_millis(since)).as_millis();
        assert_eq!([ms(0), ms(1999), ms(2000), ms(60_000)], [25, 25, 150, 150]);
    }

    #[test]
    fn an_element_is_in_a_frame_when_a_second_page_is_around_it() {
        let rule = frame_refusal("Chrome");
        assert_eq!(rule("https://frame.example/"), None);
        let held = rule("https://page.example/").unwrap();
        assert!(held.refusal.contains("Chrome reports nothing new"));
    }
}
