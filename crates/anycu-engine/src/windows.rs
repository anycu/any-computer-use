//! The agent's window: which one it is, the app's other windows, closing, and window frames.

use super::*;

impl Engine {
    /// The window this session's workspace in `app` is bound to: `(window id, title)`,
    /// with `None` when it has none yet. For callers that show or lease the target.
    pub fn bound_window(&self, query: &str) -> Option<(i32, u32, String)> {
        let app = apps::find(query).ok()?;
        let map = self.inner.ctx.lock().unwrap();
        let c = map.get(&self.key(&app))?;
        Some((c.pid, c.wid, c.title.clone()))
    }

    /// The app's standard windows other than `current`, as `(window id, title)`, leaving
    /// out the windows other sessions opened for themselves.
    pub fn other_windows(&self, query: &str, current: u32) -> Vec<(u32, String)> {
        let Some(pid) = apps::find(query).ok().and_then(|a| a.pid) else {
            return Vec::new();
        };
        let others = self.owned_by_others(pid);
        standard_windows(&Element::application(pid))
            .into_iter()
            .filter(|(id, _)| *id != current && !others.contains(id))
            .map(|(id, w)| (id, preview(&w.str_attr("AXTitle").unwrap_or_default())))
            .collect()
    }

    /// Windows of `pid` that `open_window` created for other sessions.
    pub(super) fn owned_by_others(&self, pid: i32) -> Vec<u32> {
        self.inner
            .owned
            .lock()
            .unwrap()
            .iter()
            .filter(|((p, _), o)| *p == pid && *o.ns != *self.ns)
            .map(|((_, w), _)| *w)
            .collect()
    }

    /// What to say when the latest read of a browser's window had no page in it; `None` when
    /// it had one, or the app is no browser. See `Ctx::no_page`.
    pub fn no_page(&self, query: &str) -> Option<&'static str> {
        self.with_ctx(query, |c| Ok(c.no_page())).ok().flatten()
    }

    /// Whether an `open_window` created window `wid` of `pid` (for any session): the
    /// only windows a cleanup may close.
    pub fn created_window(&self, pid: i32, wid: u32) -> bool {
        self.inner.owned.lock().unwrap().contains_key(&(pid, wid))
    }

    /// Whether `open_window` of this session created window `wid` of `pid`.
    pub fn owns_window(&self, pid: i32, wid: u32) -> bool {
        self.inner
            .owned
            .lock()
            .unwrap()
            .get(&(pid, wid))
            .is_some_and(|o| *o.ns == *self.ns)
    }

    /// Current frame of the window an app's context points at.
    pub fn window_rect(&self, query: &str) -> Option<Rect> {
        self.with_ctx(query, |c| Ok(window_frame(&c.window).map(Rect::from)))
            .ok()
            .flatten()
    }

    /// The addresses of the pages the bound window shows now, and with `last_read` also those
    /// its latest read listed (whose rows a caller holds). Pages only, not the frames inside
    /// them. An empty string stands for a page whose address can't be read, or for a window
    /// in which no page was found; no entry at all means there can be none (an app with no
    /// window open, a system panel).
    pub fn page_urls(&self, query: &str, last_read: bool) -> Result<Vec<String>> {
        self.with_ctx(query, |c| {
            // A sheet is judged by the page it is on.
            let win = c.parent.as_ref().unwrap_or(&c.window);
            if c.wid == 0 || (c.remote && c.parent.is_none()) {
                return Ok(Vec::new());
            }
            let mut urls: Vec<String> = find_role(win, "AXWebArea", 1500)
                .iter()
                .map(|p| p.url_attr("AXURL").unwrap_or_default())
                .collect();
            if last_read {
                urls.extend(top_pages(&c.snap));
            }
            if urls.is_empty() {
                urls.push(String::new());
            }
            urls.sort();
            urls.dedup();
            Ok(urls)
        })
    }

    /// The addresses of the pages in this session's latest read of the app (`get_app_state`,
    /// `find`, or the read after an action), as `page_urls` gives them, with nothing asked of the
    /// app. Empty when nothing was read yet or no page was in it.
    pub fn read_pages(&self, query: &str) -> Vec<String> {
        let Ok(app) = apps::find(query) else {
            return Vec::new();
        };
        let map = self.inner.ctx.lock().unwrap();
        map.get(&self.key(&app))
            .map(Ctx::read_pages)
            .unwrap_or_default()
    }

    /// Whether the latest read of the bound window shows a password field that could be filled
    /// in: one with a size, inside the window (pages keep hidden ones elsewhere). `None`: that
    /// read is not all of the window (the time limit or the node budget), so it can't be told.
    pub fn password_shown(&self, query: &str) -> Result<Option<bool>> {
        self.with_ctx(query, |c| Ok(password_in(&c.snap, window_frame(&c.window))))
    }

    /// Whether such a password field shows now near what an action touches: its target, or
    /// (`None`) the element its keys go to, or else the window. All of the window on most pages,
    /// the nearest 3,000 elements of a large one (`Snapshot::password_near`). `None`: something
    /// there couldn't be read.
    pub fn password_near(&self, query: &str, target: Option<Target>) -> Result<Option<bool>> {
        self.with_ctx(query, |c| {
            c.password_from = match target {
                Some(t) => self.target_element(c, t)?,
                None => keys_target(c).filter(|e| coexist::in_window(e, &c.window)),
            };
            Ok(search_password(c))
        })
    }

    /// The names, of those `wanted` accepts, of the buttons Return in a field of a web page may
    /// press: the ones the page shows (scrolled out of view or not) that can belong to the field's
    /// form (`same_form`). The field is what an action touches (`None`: the element its keys go
    /// to); none when `field` doesn't accept it. A button whose name `minor` accepts too doesn't
    /// count in a footer with a field of its own (`own_corner`: a newsletter's).
    /// `None`: the field or the page couldn't be read.
    // shortcut: the first 6,000 elements of the page; look nearest to the field first (as
    // `password_near`) if a button beyond them matters.
    pub fn form_buttons(
        &self,
        query: &str,
        target: Option<Target>,
        field: impl Fn(&Node) -> bool,
        wanted: impl Fn(&str) -> bool,
        minor: impl Fn(&str) -> bool,
    ) -> Result<Option<Vec<String>>> {
        self.with_ctx(query, |c| {
            let el = match target {
                Some(t) => self.target_element(c, t)?,
                None => keys_target(c).filter(|e| coexist::in_window(e, &c.window)),
            };
            let Some((el, node)) = el.and_then(|e| {
                let n = anycu_ax::read_node(&e)?;
                Some((e, n))
            }) else {
                return Ok(None);
            };
            if !field(&node) {
                return Ok(Some(vec![]));
            }
            // The outermost page: a form can be in a frame of it, or its button beside one.
            let Some((page, around)) = landmarks(&el) else {
                return Ok(None);
            };
            let whole = frame_of(&page);
            let limits = Limits {
                max_nodes: 6000,
                ..self.limits(&c.app.bundle_id)
            };
            let snap = Snapshot::capture(&page, limits.clone());
            // A named form without a button in it is sent by one outside it, if by any: its field is
            // then judged as one in no form.
            let mut bare = false;
            if let Some((form, _)) = around.iter().find(|(_, s)| s == "AXLandmarkForm") {
                let form = Snapshot::capture(form, limits);
                if form.slow || form.nodes.is_empty() {
                    return Ok(None);
                }
                bare = !form.truncated && !form.nodes.iter().any(|n| button_name(n).is_some());
            }
            let around: Vec<_> = around
                .into_iter()
                .filter(|(_, s)| !(bare && s == "AXLandmarkForm"))
                .collect();
            let fields = std::cell::OnceCell::new();
            let fields = || {
                fields.get_or_init(|| {
                    snap.nodes
                        .iter()
                        .filter(|n| matches!(n.role.as_str(), "AXTextField" | "AXComboBox"))
                        .filter_map(|n| Some(landmarks(&n.element)?.1))
                        .collect::<Vec<_>>()
                })
            };
            let names: Vec<String> = snap
                .nodes
                .iter()
                .filter(|n| {
                    // (Pages keep hidden controls without a size, or off to the side.)
                    n.frame.is_some_and(|f| {
                        f.size.width >= 2.0
                            && f.size.height >= 2.0
                            && whole.is_none_or(|w| {
                                f.origin.x + f.size.width > w.origin.x
                                    && f.origin.x < w.origin.x + w.size.width
                            })
                    })
                })
                .filter_map(|n| Some((n, button_name(n)?.filter(|l| wanted(l))?.to_string())))
                // (One whose place can't be told counts.)
                .filter(|(n, name)| {
                    landmarks(&n.element).is_none_or(|(_, at)| {
                        same_form(&around, &at, Element::same)
                            && !(minor(name) && own_corner(&around, &at, fields(), Element::same))
                    })
                })
                .map(|(_, name)| name)
                .collect();
            let read = !snap.slow && !snap.nodes.is_empty();
            Ok((read || !names.is_empty()).then_some(names))
        })
    }

    /// The same again while the user is busy in the window: asks only the field found last. When
    /// that is gone, or with none found if `search` says so, it searches again from where
    /// `password_near` began.
    pub fn password_still(&self, query: &str, search: bool) -> Result<Option<bool>> {
        self.with_ctx(query, |c| {
            let Some(el) = &c.password else {
                return Ok(if search {
                    search_password(c)
                } else {
                    Some(false)
                });
            };
            let win = window_frame(&c.window);
            match anycu_ax::read_node(el) {
                Some(n) if n.secure && shows(&n, win) => Ok(Some(true)),
                // Busy, not gone.
                None if matches!(el.attr("AXRole"), Err(anycu_ax::AxError::CannotComplete)) => {
                    Ok(None)
                }
                _ => Ok(search_password(c)),
            }
        })
    }

    /// The user took over or resumed: the next action re-checks everything
    /// anyway (refs are verified live), so this only drops `find` results.
    pub fn invalidate_all(&self) {
        for c in self.inner.ctx.lock().unwrap().values_mut() {
            c.extra.clear();
        }
    }

    /// Brings an app to the front for the user (Take over).
    pub fn bring_to_front(&self, pid: i32) {
        // As in `show_window`: an activation asked by an app not in front is often ignored.
        let _ = Element::application(pid).set_bool("AXFrontmost", true);
        apps::restore_front(pid);
    }

    /// A window's title, and whether it shows nothing: a browser window on a new tab or a
    /// blank page, or an untitled document with no text. `None`: the window is gone.
    pub fn window_summary(&self, pid: i32, wid: u32) -> Option<(String, bool)> {
        let win = Element::application(pid)
            .windows()
            .into_iter()
            .find(|w| w.window_id() == Some(wid))?;
        let title = win.str_attr("AXTitle").unwrap_or_default();
        let blank = window_blank(&win, &title);
        Some((title, blank))
    }

    /// Closes a window with its own close button (Accessibility, no input) and checks it
    /// went away. Only for windows that show nothing (see `window_summary`), checked again
    /// here; never while the Mac is locked.
    pub fn close_window(&self, pid: i32, wid: u32) -> bool {
        let find = || {
            Element::application(pid)
                .windows()
                .into_iter()
                .find(|w| w.window_id() == Some(wid))
        };
        let Some(win) = find() else { return true };
        // Checked again right before: it may have changed since `window_summary`.
        if input::screen_locked()
            || !window_blank(&win, &win.str_attr("AXTitle").unwrap_or_default())
        {
            return false;
        }
        press_close(pid, &win, || find().is_none())
    }

    /// Closes a browser window `open_window` created, whatever it shows, now that its agent is
    /// done. Left open (`false`) when the user has a part in it: they used it since the agent
    /// last read it, it is the window in front, or it has a tab the agent didn't open; also when
    /// closing brings up a question (a page that asks before leaving), and while the Mac is
    /// locked. Never a window the agent didn't open.
    pub fn close_own_window(&self, pid: i32, wid: u32) -> bool {
        self.see_tabs(pid, wid, false);
        let Some(o) = self.inner.owned.lock().unwrap().get(&(pid, wid)).cloned() else {
            return false;
        };
        let find = || {
            Element::application(pid)
                .windows()
                .into_iter()
                .find(|w| w.window_id() == Some(wid))
        };
        let Some(win) = find() else { return true };
        let touched = self.inner.touched.lock().unwrap().contains(&wid);
        let in_front = || {
            coexist::may_be_front(pid)
                && Element::application(pid)
                    .element_attr("AXFocusedWindow")
                    .is_none_or(|f| f.same(&win))
        };
        if input::screen_locked() || users_part(touched, o.others_tab, in_front()) {
            return false;
        }
        press_close(pid, &win, || find().is_none())
    }

    /// A window the agent opened is the user's from now on: never parked, reused for another page
    /// or closed for the agent again.
    pub fn disown(&self, pid: i32, wid: u32) {
        self.unpark(pid, wid);
        self.inner.owned.lock().unwrap().remove(&(pid, wid));
    }

    /// Keeps count of the tabs of a window `open_window` created. `acted`: an action of the
    /// agent just ended, so the tabs there now are its own; else tabs that are new since then
    /// are someone else's.
    // shortcut: a browser whose tabs Accessibility doesn't list (or lists only from the second
    // one on) counts as one tab; the user's use of the window still keeps it open.
    pub(super) fn see_tabs(&self, pid: i32, wid: u32, acted: bool) {
        let Some(o) = self.inner.owned.lock().unwrap().get(&(pid, wid)).cloned() else {
            return;
        };
        let strip = o
            .strip
            .filter(|s| !element_gone(s))
            .or_else(|| tab_strip(&o.win));
        let now = strip.as_ref().map_or(1, count_tabs);
        if let Some(o) = self.inner.owned.lock().unwrap().get_mut(&(pid, wid)) {
            o.strip = strip;
            (o.tabs, o.others_tab) = tabs_seen(o.tabs, o.others_tab, now, acted);
        }
    }

    /// Latest snapshot id per app (for callers tracking freshness).
    pub fn snapshot_id(&self, query: &str) -> Option<u64> {
        self.with_ctx(query, |c| Ok(c.snap_id)).ok()
    }

    /// The window an app's context points at (pid, window id).
    pub fn target_window(&self, query: &str) -> Option<(i32, u32)> {
        self.with_ctx(query, |c| Ok((c.pid, c.wid))).ok()
    }
}

/// What is known of a window's tabs after counting `now` of them (see `Engine::see_tabs`).
fn tabs_seen(known: usize, others: bool, now: usize, acted: bool) -> (usize, bool) {
    (now, others || (!acted && now > known))
}

/// Whether the user has a part in an agent's own window, so that it isn't closed for the agent.
fn users_part(touched: bool, others_tab: bool, in_front: bool) -> bool {
    touched || others_tab || in_front
}

/// What holds a browser window's tabs: the parent of the first one found outside its page.
fn tab_strip(win: &Element) -> Option<Element> {
    let mut queue = std::collections::VecDeque::from([win.clone()]);
    for _ in 0..200 {
        let el = queue.pop_front()?;
        if el.str_attr("AXRole").as_deref() == Some("AXWebArea") {
            continue;
        }
        let children = el.elements_attr("AXChildren");
        if children.iter().any(coexist::is_tab) {
            return Some(el);
        }
        queue.extend(children);
    }
    None
}

fn count_tabs(strip: &Element) -> usize {
    let children = strip.elements_attr("AXChildren");
    children
        .iter()
        .filter(|c| coexist::is_tab(c))
        .count()
        .max(1)
}

/// Presses a window's own close button (Accessibility, no input) and says whether the window
/// went. A question that comes up instead is answered with its Cancel, never its default; one
/// that can't be stays up, and the window with it.
fn press_close(pid: i32, win: &Element, gone: impl Fn() -> bool) -> bool {
    let before = Element::application(pid).windows();
    let Some(button) = win.element_attr("AXCloseButton") else {
        return false;
    };
    if button.perform("AXPress").is_err() {
        return false;
    }
    let mut asked = false;
    for _ in 0..20 {
        sleep(Duration::from_millis(50));
        if gone() {
            return true;
        }
        // This window's own (a sheet), or an alert that came up since the press: Chrome's belongs
        // to the app, not to the window, and holds up all of its windows until it is answered.
        let own = win.elements_attr("AXChildren").into_iter().find(|k| {
            k.str_attr("AXRole").as_deref() == Some("AXSheet")
                || k.str_attr("AXSubrole").as_deref() == Some("AXDialog")
        });
        let question = own.or_else(|| {
            Element::application(pid).windows().into_iter().find(|w| {
                !before.iter().any(|b| b.same(w))
                    && (w.element_attr("AXParent").is_some_and(|p| p.same(win)) || asks(w))
            })
        });
        match question {
            // Tried again while it is up: a sheet still sliding in may not have its buttons yet.
            Some(q) => {
                asked = true;
                if let Some(cancel) = q.element_attr("AXCancelButton") {
                    _ = cancel.perform("AXPress");
                }
            }
            None if asked => return false,
            None => {}
        }
    }
    false
}

/// Whether a window is an alert that asks for a yes or no: a dialog with no close button and just
/// two buttons, one of them its Cancel. A Save panel or a browser window is none.
fn asks(w: &Element) -> bool {
    w.str_attr("AXSubrole").as_deref() == Some("AXDialog")
        && w.element_attr("AXCloseButton").is_none()
        && w.element_attr("AXCancelButton").is_some()
        && w.elements_attr("AXChildren")
            .iter()
            .filter(|k| k.str_attr("AXRole").as_deref() == Some("AXButton"))
            .count()
            == 2
}

pub(super) fn shows(n: &Node, win: Option<CGRect>) -> bool {
    n.frame.zip(win).is_some_and(|(f, w)| in_view(f, w))
}

/// The outermost web page `el` is in, and the landmarks (subroles) around `el` inside it.
/// `None`: an element on the way couldn't be read, or there is no page.
#[allow(clippy::type_complexity)]
fn landmarks(el: &Element) -> Option<(Element, Vec<(Element, String)>)> {
    let (mut cur, mut page, mut around) = (el.clone(), None, vec![]);
    for _ in 0..200 {
        let up = cur.element_attr("AXParent")?;
        match up.attr("AXRole").ok()?.as_ref().and_then(Value::as_str) {
            Some("AXWebArea") => page = Some(up.clone()),
            Some("AXWindow") => return Some((page?, around)),
            _ => {
                if let Some(s) = up.str_attr("AXSubrole")
                    && s.starts_with("AXLandmark")
                {
                    around.push((up.clone(), s));
                }
            }
        }
        cur = up;
    }
    None
}

/// Whether a button can belong to the form of a field, by the landmarks around each. Accessibility
/// shows a form only when the page names it: both are in the same one, or neither is in any.
/// A button in a page's header or navigation belongs to no form outside that.
fn same_form<E>(
    field: &[(E, String)],
    button: &[(E, String)],
    same: impl Fn(&E, &E) -> bool,
) -> bool {
    let missing = |a: &[(E, String)], b: &[(E, String)], kinds: &[&str]| {
        a.iter()
            .filter(|(_, s)| kinds.contains(&s.as_str()))
            .any(|(e, _)| !b.iter().any(|(o, _)| same(e, o)))
    };
    let form = ["AXLandmarkForm", "AXLandmarkSearch"];
    let bars = ["AXLandmarkBanner", "AXLandmarkNavigation"];
    !missing(field, button, &form)
        && !missing(button, field, &form)
        && (field.iter().any(|(_, s)| form.contains(&s.as_str())) || !missing(button, field, &bars))
}

/// The name of `n` when it is a button that can send a form (`Some(None)`: one without a name).
/// One that opens a menu is by its name only, not by the option a pop-up shows. A link that leads
/// somewhere is none; a submit button can call itself a link or a menu item.
fn button_name(n: &Node) -> Option<Option<&str>> {
    match n.role.as_str() {
        "AXButton" | "AXMenuItem" => Some(n.label()),
        "AXLink" if n.url.is_none() => Some(n.label()),
        "AXPopUpButton" | "AXMenuButton" => Some(n.title.as_deref().or(n.description.as_deref())),
        _ => None,
    }
}

/// Whether a button is in a footer that the field is outside of and that has a text
/// field of its own (`fields`: the landmarks around each of the page's).
fn own_corner<E>(
    field: &[(E, String)],
    button: &[(E, String)],
    fields: &[Vec<(E, String)>],
    same: impl Fn(&E, &E) -> bool,
) -> bool {
    let within = |l: &[(E, String)], e: &E| l.iter().any(|(o, _)| same(o, e));
    button
        .iter()
        .filter(|(_, s)| s == "AXLandmarkContentInfo")
        .any(|(e, _)| !within(field, e) && fields.iter().any(|f| within(f, e)))
}

/// Searches around `password_from` and keeps the field in view it finds.
fn search_password(c: &mut Ctx) -> Option<bool> {
    let started = Instant::now();
    let win = window_frame(&c.window);
    let from = c.password_from.as_ref().unwrap_or(&c.window);
    let near = Snapshot::password_near(from, &c.window, |n| shows(n, win));
    trace(
        &format!("password search of {} elements", near.visited),
        started,
    );
    c.password = near
        .nodes
        .iter()
        .find(|n| shows(n, win))
        .map(|n| n.element.clone());
    password_in(&near, win)
}

/// See `Ctx::no_page` and `Ctx::browser_window`.
pub(super) fn no_page(browser: bool, snap: &Snapshot) -> Option<&'static str> {
    (browser
        && !snap.slow
        && !snap.truncated
        && !snap.nodes.iter().any(|n| n.role == "AXWebArea"))
    .then_some("The page in this window can't be read right now: the browser gives AnyCU no content for it (it may still be loading, have crashed, or not be drawn while its window is covered). Don't take it for an empty page. Try get_app_state again in a moment, or reload it with press_key cmd+r; if it stays like this, tell the user.")
}

/// See `Engine::password_shown`.
fn password_in(snap: &Snapshot, win: Option<CGRect>) -> Option<bool> {
    let mut told = !snap.truncated;
    for n in snap.nodes.iter().filter(|n| n.secure) {
        match n.frame.zip(win) {
            Some((f, w)) if in_view(f, w) => return Some(true),
            Some(_) => {}
            None => told = false,
        }
    }
    told.then_some(false)
}

impl Ctx {
    /// Said when a browser window shows no page to Accessibility: that is not an empty page.
    /// None for a read that is not all of the window.
    pub(super) fn no_page(&self) -> Option<&'static str> {
        no_page(self.browser_window(), &self.snap)
    }

    /// A window of a Chromium browser, no sheet on one and not its menu bar alone.
    pub(super) fn browser_window(&self) -> bool {
        self.chromium && self.wid != 0 && self.parent.is_none()
    }

    /// Keeps the pages a `find` went through. One limited to an element (`within`) saw only
    /// what is inside it: the pages of the latest read stay.
    pub(super) fn found_pages(&mut self, mut pages: Vec<String>, within: bool) {
        if within {
            pages.extend(self.read_pages());
            pages.sort();
            pages.dedup();
        }
        self.found = pages;
    }

    /// See `Engine::read_pages`.
    pub(super) fn read_pages(&self) -> Vec<String> {
        if self.found.is_empty() {
            top_pages(&self.snap)
        } else {
            self.found.clone()
        }
    }
}

/// The addresses of the pages in a read, not of the frames inside them; "" for a page without one.
pub(super) fn top_pages(snap: &Snapshot) -> Vec<String> {
    top_nodes(snap)
        .map(|n| n.url.clone().unwrap_or_default())
        .collect()
}

/// The pages in a read, not the frames inside them.
pub(super) fn top_nodes(snap: &Snapshot) -> impl Iterator<Item = &Node> {
    snap.nodes
        .iter()
        .filter(|n| n.role == "AXWebArea" && !is_frame(snap, n))
}

/// Whether a window shows nothing an agent or the user could lose: a browser window whose
/// only tab is a new tab or blank, or an untitled, unedited document with no text.
/// Fails closed: anything that can't be read counts as content.
fn window_blank(win: &Element, title: &str) -> bool {
    let pages = find_role(win, "AXWebArea", 400);
    if !pages.is_empty() {
        // Tabs in the tab strip (a browser that hides the strip for one tab shows none,
        // so its window is kept: not positively a single tab).
        let tabs = ["AXRadioButton", "AXTab"]
            .iter()
            .flat_map(|r| find_role(win, r, 400))
            .filter(coexist::is_tab)
            .count();
        let urls: Vec<Option<String>> = pages.iter().map(|p| p.url_attr("AXURL")).collect();
        return blank_browser(tabs, &urls);
    }
    if title.trim().to_lowercase().starts_with("untitled") {
        let texts: Vec<Option<String>> = find_role(win, "AXTextArea", 200)
            .iter()
            .map(|a| a.str_attr("AXValue"))
            .collect();
        return blank_untitled(win.bool_attr("AXEdited"), &texts);
    }
    false
}

/// A browser window is blank when exactly one tab is seen and every page's URL was read
/// and is a new tab or blank page (an unreadable URL is not blank).
pub(super) fn blank_browser(tabs: usize, urls: &[Option<String>]) -> bool {
    let blank_url = |u: &str| {
        let u = u.trim_end_matches('/');
        u == "about:blank"
            || u.starts_with("chrome://newtab")
            || u.starts_with("chrome://new-tab-page")
            || u.starts_with("edge://newtab")
            || u.starts_with("about:newtab")
            || u.starts_with("favorites://")
    };
    tabs == 1 && !urls.is_empty() && urls.iter().all(|u| u.as_deref().is_some_and(blank_url))
}

/// An untitled document is blank when it isn't marked edited and it has text areas, each
/// read and empty.
pub(super) fn blank_untitled(edited: Option<bool>, texts: &[Option<String>]) -> bool {
    edited != Some(true)
        && !texts.is_empty()
        && texts
            .iter()
            .all(|v| v.as_deref().is_some_and(|v| v.trim().is_empty()))
}

/// The app's standard windows with their ids: document and browser windows, not the
/// tooltips, bubbles, dialogs and menus an app also lists as windows for a moment.
pub(super) fn standard_windows(app: &Element) -> Vec<(u32, Element)> {
    app.windows()
        .into_iter()
        .filter(|w| {
            w.str_attr("AXRole").as_deref() == Some("AXWindow")
                && is_standard_subrole(w.str_attr("AXSubrole").as_deref())
        })
        .filter_map(|w| Some((w.window_id()?, w)))
        .collect()
}

/// A window that can be an agent's workspace. No subrole at all counts (some apps give
/// none); a named other kind (dialog, floating panel, help tag) doesn't.
pub(super) fn is_standard_subrole(subrole: Option<&str>) -> bool {
    matches!(subrole, None | Some("AXStandardWindow"))
}

/// Whether a window shows what `open_window` was asked for. `None`: it can't be told
/// (a page still loading, a folder with a common name).
pub(super) fn shows_dest(win: &Element, dest: &Dest) -> Option<bool> {
    let title = win.str_attr("AXTitle").unwrap_or_default();
    match dest {
        Dest::Url(u) => {
            let pages = find_role(win, "AXWebArea", 400);
            let urls: Vec<String> = pages.iter().filter_map(|p| p.url_attr("AXURL")).collect();
            if urls.is_empty() {
                return None;
            }
            if urls.iter().any(|x| same_address(x, u)) {
                return Some(true);
            }
            // A page still on its way (blank, or the new-tab page) may yet load it.
            let coming = urls.iter().all(|x| {
                let x = x.trim_end_matches('/');
                x.is_empty()
                    || x == "about:blank"
                    || x.contains("://newtab")
                    || x.contains("://new-tab-page")
            });
            if coming { None } else { Some(false) }
        }
        Dest::Folder(f) => Some(title == files::file_name(f)),
        Dest::Blank => Some(window_blank(win, &title)),
    }
}

/// Two addresses for the same page: equal apart from a trailing slash, a fragment and
/// percent-encoding of spaces.
fn same_address(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.split('#').next().unwrap_or(s);
        s.trim().trim_end_matches('/').replace("%20", " ")
    };
    norm(a) == norm(b)
}

/// The window an app offers when the agent names none and has none yet: its focused
/// window, else its main window, else its first.
pub(super) fn default_window(app: &Element) -> Option<Element> {
    app.element_attr("AXFocusedWindow")
        .or_else(|| app.element_attr("AXMainWindow"))
        .or_else(|| app.windows().into_iter().next())
}

/// How a window selector is read: digits only are a window id and match ids only (a
/// title that happens to contain those digits is not it); anything else is a title.
#[derive(Debug, PartialEq, Eq)]
enum WindowWant<'a> {
    Id(u32),
    Title(&'a str),
}

fn window_want(want: &str) -> WindowWant<'_> {
    let w = want.trim();
    match w.parse::<u32>() {
        Ok(id) if !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()) => WindowWant::Id(id),
        _ => WindowWant::Title(w),
    }
}

/// Which of `titles` a title selector means: the one equal to it (ignoring case), else
/// the one containing it. `Err` lists the positions when several match equally well.
fn match_title(titles: &[String], want: &str) -> std::result::Result<Option<usize>, Vec<usize>> {
    let w = want.trim().to_lowercase();
    let exact: Vec<usize> = (0..titles.len())
        .filter(|i| titles[*i].to_lowercase() == w)
        .collect();
    let hits = if exact.is_empty() {
        (0..titles.len())
            .filter(|i| titles[*i].to_lowercase().contains(&w))
            .collect()
    } else {
        exact
    };
    match hits.len() {
        0 => Ok(None),
        1 => Ok(Some(hits[0])),
        _ => Err(hits),
    }
}

/// The window `want` names. `Ok(None)`: no such window (yet). Several windows with a
/// matching title: the choices, never a pick.
pub(super) fn choose_window(app: &Element, want: &str) -> Result<Option<Element>> {
    let wins = app.windows();
    match window_want(want) {
        WindowWant::Id(id) => Ok(wins.into_iter().find(|w| w.window_id() == Some(id))),
        WindowWant::Title(t) => {
            let titles: Vec<String> = wins
                .iter()
                .map(|w| w.str_attr("AXTitle").unwrap_or_default())
                .collect();
            match match_title(&titles, t) {
                Ok(i) => Ok(i.map(|i| wins[i].clone())),
                Err(hits) => {
                    let list: Vec<String> = hits
                        .iter()
                        .map(|i| {
                            format!(
                                "\"{}\" (window id {})",
                                preview(&titles[*i]),
                                wins[*i]
                                    .window_id()
                                    .map(|id| id.to_string())
                                    .unwrap_or_else(|| "unknown".into())
                            )
                        })
                        .collect();
                    Err(EngineError::WindowChoice(format!(
                        "{} windows match \"{t}\": {}. Nothing was chosen. Pass one of these window ids as window.",
                        hits.len(),
                        list.join(", ")
                    )))
                }
            }
        }
    }
}

/// Whether an element is gone for good (its window closed). An app that merely doesn't
/// answer in time is not "gone": a hung app must not look like a closed window.
pub(super) fn element_gone(el: &Element) -> bool {
    matches!(el.attr("AXRole"), Err(anycu_ax::AxError::InvalidElement))
}

/// The app's windows, dialogs and panels (with a window id), with their titles: not the
/// passing windows (tooltips, correction bubbles) an app also lists.
pub(super) fn real_windows(pid: i32) -> Vec<(u32, String)> {
    Element::application(pid)
        .windows()
        .iter()
        // A window, dialog or panel by its own word: correction bubbles, tooltips and
        // other passing windows give no such subrole.
        .filter(|w| {
            matches!(
                w.str_attr("AXSubrole").as_deref(),
                Some("AXStandardWindow" | "AXDialog" | "AXSystemDialog" | "AXFloatingWindow")
            )
        })
        .filter_map(|w| Some((w.window_id()?, w.str_attr("AXTitle").unwrap_or_default())))
        .collect()
}

/// The app's standard windows now, for a message: `"Title" (window id N)`.
fn window_list(pid: i32) -> Vec<String> {
    Element::application(pid)
        .windows()
        .iter()
        .filter(|w| w.str_attr("AXRole").as_deref() == Some("AXWindow"))
        .filter_map(|w| {
            let id = w.window_id()?;
            Some(format!(
                "\"{}\" (window id {id})",
                preview(&w.str_attr("AXTitle").unwrap_or_default())
            ))
        })
        .take(8)
        .collect()
}

/// What to tell an agent whose bound window closed.
pub(super) fn closed_message(c: &Ctx) -> String {
    let now = window_list(c.pid);
    let rest = if now.is_empty() {
        format!("{} has no window open now", c.app.name)
    } else {
        format!("{}'s windows now: {}", c.app.name, now.join(", "))
    };
    format!(
        "The window you were working in (\"{}\", window id {}) has closed. Nothing was done. {rest}. Call get_app_state(\"{}\") to look again (window=<id> picks one), or open_window for a window of your own.",
        preview(&c.title),
        c.wid,
        c.app.name
    )
}

pub(super) fn frame_of(el: &Element) -> Option<CGRect> {
    let p = match el.attr("AXPosition").ok().flatten()? {
        Value::Point(p) => p,
        _ => return None,
    };
    let s = match el.attr("AXSize").ok().flatten()? {
        Value::Size(s) => s,
        _ => return None,
    };
    Some(CGRect { origin: p, size: s })
}

/// Whether an element at `f` takes up space inside a window at `w`.
pub(super) fn in_view(f: CGRect, w: CGRect) -> bool {
    f.size.width >= 2.0
        && f.size.height >= 2.0
        && f.origin.x < w.origin.x + w.size.width
        && f.origin.x + f.size.width > w.origin.x
        && f.origin.y < w.origin.y + w.size.height
        && f.origin.y + f.size.height > w.origin.y
}

pub(super) fn window_frame(win: &Element) -> Option<CGRect> {
    frame_of(win)
}

/// The window plus any sheet attached to it (or, for a sheet, plus its parent
/// window). ScreenCaptureKit captures them together, so screenshots and x,y
/// clicks use this frame.
pub(super) fn group_frame(win: &Element) -> Option<CGRect> {
    let mut r = window_frame(win)?;
    let is = |e: &Element, role: &str| e.str_attr("AXRole").as_deref() == Some(role);
    let others: Vec<Element> = if is(win, "AXSheet") {
        win.element_attr("AXParent")
            .filter(|p| is(p, "AXWindow"))
            .into_iter()
            .collect()
    } else {
        win.elements_attr("AXChildren")
            .into_iter()
            .filter(|k| is(k, "AXSheet"))
            .collect()
    };
    for f in others.iter().filter_map(window_frame) {
        let (x0, y0) = (r.origin.x.min(f.origin.x), r.origin.y.min(f.origin.y));
        let x1 = (r.origin.x + r.size.width).max(f.origin.x + f.size.width);
        let y1 = (r.origin.y + r.size.height).max(f.origin.y + f.size.height);
        r = CGRect {
            origin: CGPoint { x: x0, y: y0 },
            size: anycu_sys::CGSize {
                width: x1 - x0,
                height: y1 - y0,
            },
        };
    }
    Some(r)
}

/// Waits (up to 1.5 s) until the window's frame holds still for one interval:
/// sheets slide open and windows animate when they appear or resize.
pub(super) fn settle(win: &Element) -> Option<CGRect> {
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut last = group_frame(win);
    loop {
        sleep(Duration::from_millis(70));
        let now = group_frame(win);
        if now == last || Instant::now() > deadline {
            return now;
        }
        last = now;
    }
}

pub(super) fn center(r: CGRect) -> CGPoint {
    CGPoint {
        x: r.origin.x + r.size.width / 2.0,
        y: r.origin.y + r.size.height / 2.0,
    }
}

pub(super) fn contains(f: CGRect, p: CGPoint) -> bool {
    p.x >= f.origin.x
        && p.y >= f.origin.y
        && p.x < f.origin.x + f.size.width
        && p.y < f.origin.y + f.size.height
}

pub(super) fn intersects(a: CGRect, b: CGRect) -> bool {
    a.origin.x < b.origin.x + b.size.width
        && b.origin.x < a.origin.x + a.size.width
        && a.origin.y < b.origin.y + b.size.height
        && b.origin.y < a.origin.y + a.size.height
}

#[cfg(test)]
mod form_tests {
    #[test]
    fn a_button_belongs_to_the_field_s_form_or_to_none() {
        let at = |l: &[(u32, &str)]| -> Vec<(u32, String)> {
            l.iter()
                .map(|(i, s)| (*i, format!("AXLandmark{s}")))
                .collect()
        };
        let same =
            |f: &[(u32, &str)], b: &[(u32, &str)]| super::same_form(&at(f), &at(b), |a, b| a == b);
        let main = (1, "Main");
        // No form is named: anything beside the page's bars may be the form's button.
        assert!(same(&[], &[]));
        assert!(same(&[main], &[(2, "Complementary")]));
        assert!(same(&[main], &[(3, "ContentInfo")]));
        assert!(!same(&[main], &[(4, "Banner")]));
        assert!(!same(&[main], &[(5, "Navigation"), (4, "Banner")]));
        assert!(same(&[(4, "Banner")], &[(4, "Banner")]));
        // A named form keeps to itself.
        let form = (6, "Form");
        assert!(same(&[form, main], &[form, main]));
        assert!(same(&[form], &[(4, "Banner"), form]));
        assert!(!same(&[form, main], &[main]));
        assert!(!same(&[main], &[form, main]));
        assert!(!same(&[form], &[(7, "Form")]));
        assert!(!same(&[(8, "Search")], &[]));
    }

    #[test]
    fn a_newsletter_in_the_footer_is_its_own_form() {
        let at = |l: &[(u32, &str)]| -> Vec<(u32, String)> {
            l.iter()
                .map(|(i, s)| (*i, format!("AXLandmark{s}")))
                .collect()
        };
        let (main, foot, side) = ((1, "Main"), (2, "ContentInfo"), (3, "Complementary"));
        let own = |field: &[(u32, &str)], button: &[(u32, &str)], fields: &[&[(u32, &str)]]| {
            let fields: Vec<_> = fields.iter().map(|f| at(f)).collect();
            super::own_corner(&at(field), &at(button), &fields, |a, b| a == b)
        };
        assert!(own(&[main], &[foot], &[&[main], &[foot]]));
        // Not in a side bar: a checkout has its button there, with a field for a promo code.
        assert!(!own(&[main], &[side], &[&[main], &[side]]));
        // The footer has no field of its own: its button can be the form's.
        assert!(!own(&[main], &[foot], &[&[main]]));
        // The field is in it too, or the button is in neither.
        assert!(!own(&[foot], &[foot], &[&[foot]]));
        assert!(!own(&[main], &[main], &[&[main], &[foot]]));
    }

    #[test]
    fn a_button_that_opens_a_menu_or_is_a_menu_item_can_send_a_form() {
        let node = |role: &str, title: Option<&str>, value: Option<&str>, url| {
            let mut n = crate::test_node(role, url);
            (n.title, n.value) = (title.map(String::from), value.map(String::from));
            n
        };
        for role in [
            "AXButton",
            "AXMenuItem",
            "AXPopUpButton",
            "AXMenuButton",
            "AXLink",
        ] {
            let n = node(role, Some("Pay now"), None, None);
            assert_eq!(super::button_name(&n), Some(Some("Pay now")), "{role}");
        }
        // What a pop-up shows is its option, not what it does.
        let select = node("AXPopUpButton", None, Some("Pay monthly"), None);
        assert_eq!(super::button_name(&select), Some(None));
        let link = node(
            "AXLink",
            Some("Buy a gift card"),
            None,
            Some("https://a.example/"),
        );
        assert_eq!(super::button_name(&link), None);
        assert_eq!(
            super::button_name(&node("AXCheckBox", Some("Pay"), None, None)),
            None
        );
    }
}

#[cfg(test)]
mod workspace_tests {
    use super::*;

    #[test]
    fn a_number_is_a_window_id_and_never_a_title() {
        assert_eq!(window_want("170"), WindowWant::Id(170));
        assert_eq!(window_want(" 170 "), WindowWant::Id(170));
        // Not only digits: a title.
        assert_eq!(window_want("170 notes"), WindowWant::Title("170 notes"));
        assert_eq!(window_want("+170"), WindowWant::Title("+170"));
        assert_eq!(window_want("Invoice"), WindowWant::Title("Invoice"));
    }

    #[test]
    fn titles_match_one_window_or_list_the_choices() {
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let wins = t(&["Report 170 — Draft", "Report", "Budget"]);
        // An exact title wins over one that merely contains it.
        assert_eq!(match_title(&wins, "report"), Ok(Some(1)));
        assert_eq!(match_title(&wins, "Budget"), Ok(Some(2)));
        assert_eq!(match_title(&wins, "draft"), Ok(Some(0)));
        assert_eq!(match_title(&wins, "nothing"), Ok(None));
        // Two windows contain it and none is it: both, never the first.
        assert_eq!(
            match_title(&t(&["Notes A", "Notes B"]), "notes"),
            Err(vec![0, 1])
        );
        // Two windows with the very same title.
        assert_eq!(
            match_title(&t(&["Untitled", "Untitled"]), "Untitled"),
            Err(vec![0, 1])
        );
    }

    #[test]
    fn only_standard_windows_can_be_a_new_workspace() {
        assert!(is_standard_subrole(Some("AXStandardWindow")));
        assert!(is_standard_subrole(None));
        for other in [
            "AXDialog",
            "AXSystemDialog",
            "AXFloatingWindow",
            "AXUnknown",
            "AXHelpTag",
        ] {
            assert!(!is_standard_subrole(Some(other)), "{other}");
        }
    }

    #[test]
    fn addresses_compare_apart_from_slash_fragment_and_spaces() {
        assert!(same_address(
            "http://127.0.0.1:8000/form.html",
            "http://127.0.0.1:8000/form.html#top"
        ));
        assert!(same_address("https://example.com/", "https://example.com"));
        assert!(same_address(
            "file:///tmp/a%20b.html",
            "file:///tmp/a b.html"
        ));
        assert!(!same_address(
            "https://example.com/a",
            "https://example.com/b"
        ));
    }

    #[test]
    fn commands_that_ask_more_are_waited_for() {
        assert!(opens_dialog("Pressed [12] Button \"Save…\""));
        assert!(opens_dialog(
            "Pressed cmd+s (menu: Save…) in window \"Untitled\""
        ));
        assert!(opens_dialog("Clicked [4] MenuItem \"Export...\""));
        assert!(!opens_dialog("Pressed [12] Button \"Save\""));
        // Text that merely ends with an ellipsis is not a command.
        assert!(!opens_dialog(
            "Typed \"and so on…\" into [3] TextField \"Notes\""
        ));
    }

    #[test]
    fn an_error_after_input_is_not_withheld() {
        let e = EngineError::NotActionable("Focus moved. Nothing was done.".into());
        assert!(e.withheld());
        let e = partly_sent(e, &["\"Agenda\"".to_string()]);
        assert!(!e.withheld());
        assert!(!e.to_string().contains("Nothing was done"));
        // What was checked changed before any input: withheld, and typed as such.
        assert!(EngineError::CheckChanged("x".into()).withheld());
        assert!(EngineError::TargetClosed("x".into()).withheld());
    }

    #[test]
    fn a_password_field_is_missing_only_from_a_whole_read() {
        let rect = |x: f64| CGRect {
            origin: CGPoint { x, y: 10.0 },
            size: anycu_sys::CGSize {
                width: 200.0,
                height: 24.0,
            },
        };
        let win = Some(CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: anycu_sys::CGSize {
                width: 800.0,
                height: 600.0,
            },
        });
        // (whether there is a password field and where, cut at the budget or the time limit)
        let read = |field: Option<Option<CGRect>>, cut: bool| {
            let mut snap = Snapshot::from_nodes(
                field
                    .map(|frame| {
                        let mut n = test_node("AXTextField", None);
                        n.secure = true;
                        n.frame = frame;
                        n
                    })
                    .into_iter()
                    .collect(),
            );
            snap.truncated = cut;
            snap
        };
        assert_eq!(password_in(&read(None, false), win), Some(false));
        assert_eq!(password_in(&read(None, true), win), None);
        // One that is there counts, however much of the window was read.
        assert_eq!(
            password_in(&read(Some(Some(rect(10.0))), true), win),
            Some(true)
        );
        // Hidden off the page, also in a cut read.
        let off = Some(Some(rect(-900.0)));
        assert_eq!(password_in(&read(off, false), win), Some(false));
        assert_eq!(password_in(&read(off, true), win), None);
        // Its place or the window's can't be read.
        assert_eq!(password_in(&read(Some(None), false), win), None);
        assert_eq!(
            password_in(&read(Some(Some(rect(10.0))), false), None),
            None
        );
        // What a search found: one in view decides, whatever the others and the rest are.
        let search = |frames: &[Option<CGRect>], cut: bool| {
            let field = |frame: &Option<CGRect>| {
                let mut n = test_node("AXTextField", None);
                (n.secure, n.frame) = (true, *frame);
                n
            };
            let mut snap = Snapshot::from_nodes(frames.iter().map(field).collect());
            snap.truncated = cut;
            password_in(&snap, win)
        };
        let (here, away) = (Some(rect(10.0)), Some(rect(-900.0)));
        assert_eq!(search(&[away, None, here], true), Some(true));
        assert_eq!(search(&[away, away], false), Some(false));
        assert_eq!(search(&[away, None], false), None);
        assert_eq!(search(&[away, away], true), None);
    }

    #[test]
    fn a_hidden_password_field_is_not_in_view() {
        let r = |x: f64, y: f64, w: f64, h: f64| CGRect {
            origin: CGPoint { x, y },
            size: anycu_sys::CGSize {
                width: w,
                height: h,
            },
        };
        let win = r(100.0, 100.0, 800.0, 600.0);
        assert!(in_view(r(200.0, 300.0, 240.0, 30.0), win));
        // Collapsed, or moved off the page (Google keeps one on its first sign-in page).
        assert!(!in_view(r(200.0, 300.0, 1.0, 1.0), win));
        assert!(!in_view(r(-9999.0, 300.0, 240.0, 30.0), win));
        assert!(!in_view(r(200.0, 900.0, 240.0, 30.0), win));
    }
}

#[cfg(test)]
mod own_window_tests {
    use super::*;

    #[test]
    fn a_tab_that_came_without_the_agent_keeps_its_window_open() {
        // The agent opened two more pages: its own.
        assert_eq!(tabs_seen(1, false, 3, true), (3, false));
        // One it closed, or the user did.
        assert_eq!(tabs_seen(3, false, 2, false), (2, false));
        // One that is there before its next action: not its own, and that stays so.
        assert_eq!(tabs_seen(2, false, 3, false), (3, true));
        assert_eq!(tabs_seen(3, true, 3, true), (3, true));
        assert_eq!(tabs_seen(3, true, 1, false), (1, true));
    }

    #[test]
    fn an_own_window_is_closed_only_when_the_user_has_no_part_in_it() {
        assert!(!users_part(false, false, false));
        assert!(users_part(true, false, false));
        assert!(users_part(false, true, false));
        assert!(users_part(false, false, true));
    }
}
