//! Browser windows: a window of the agent's own (open_window), keeping a covered
//! window drawing (parking), and reading a whole page.

use super::*;

impl Engine {
    /// Whether browser windows agents open are kept drawing (see `keep_drawing`).
    pub fn set_keep_drawing(&self, on: bool) {
        self.inner.park.store(on, Ordering::Relaxed);
    }

    /// Keeps a browser window an agent opened drawing while the user works in front of
    /// it. A Chromium window that is completely covered counts as hidden: the page
    /// stops drawing, so anything that loads as it scrolls into view never loads and
    /// screenshots go blank. One uncovered spot is enough to keep the whole page live,
    /// so the window is parked with only `SLIVER` points on screen, in a corner of the
    /// screen: a window in front, even a maximized one, has rounded corners and leaves
    /// that spot open. Reading, screenshots and input work the same there, and it is
    /// out of the user's way. Each parked window gets a corner of its own (top right,
    /// bottom right, top left, bottom left) and keeps it. Only windows `open_window`
    /// created are ever moved; `unpark` puts one back. Known gap: a window lying over
    /// that corner with its own corner elsewhere (one hanging off the screen edge)
    /// covers the spot. The window list can't tell an opaque window from a clear
    /// overlay, so nothing is guessed from it.
    pub(super) fn keep_drawing(&self, pid: i32, wid: u32, win: &Element) {
        if !self.inner.park.load(Ordering::Relaxed) {
            return;
        }
        // The user brought this window forward (a click, Mission Control): it is theirs to
        // look at. It goes back where it was and is left alone until they leave it; a
        // window in front draws anyway.
        if coexist::front_app() == Some(pid) && win.bool_attr("AXMain") == Some(true) {
            self.unpark(pid, wid);
            return;
        }
        let Some(f) = frame_of(win) else { return };
        let ds = input::displays();
        let right = ds
            .iter()
            .max_by(|a, b| (a.origin.x + a.size.width).total_cmp(&(b.origin.x + b.size.width)));
        let left = ds.iter().min_by(|a, b| a.origin.x.total_cmp(&b.origin.x));
        let (Some(right), Some(left)) = (right, left) else {
            return;
        };
        // The system keeps the title bar on screen: asking for the very top or bottom
        // gives the highest or lowest place a window may have.
        let place = |spot: u8| match spot {
            0 => (right.origin.x + right.size.width - SLIVER, right.origin.y),
            1 => (
                right.origin.x + right.size.width - SLIVER,
                right.origin.y + right.size.height,
            ),
            2 => (left.origin.x - f.size.width + SLIVER, left.origin.y),
            _ => (
                left.origin.x - f.size.width + SLIVER,
                left.origin.y + left.size.height,
            ),
        };
        let spot = {
            let mut owned = self.inner.owned.lock().unwrap();
            if !owned.get(&(pid, wid)).is_some_and(|o| o.browser) {
                return;
            }
            let taken: Vec<u8> = owned
                .iter()
                .filter(|(k, _)| **k != (pid, wid))
                .filter_map(|(_, o)| o.spot)
                .collect();
            let o = owned.get_mut(&(pid, wid)).expect("checked above");
            if o.home.is_none() {
                o.home = Some((f.origin.x, f.origin.y));
            }
            // One corner per window, kept for as long as it is parked: a window that
            // changed corners while the agent works would jump across the screen.
            let spot = o
                .spot
                .unwrap_or_else(|| (0..4).find(|i| !taken.contains(i)).unwrap_or(0));
            o.spot = Some(spot);
            spot
        };
        let (x, y) = place(spot);
        // Already there (the system's own limit decides the exact y)?
        let parked = (f.origin.x - x).abs() <= 0.5
            && if spot % 2 == 0 {
                f.origin.y - right.origin.y.min(left.origin.y) < 60.0
            } else {
                (f.origin.y - y).abs() < 80.0
            };
        if !parked {
            let _ = win.set_point("AXPosition", x, y);
        }
    }

    /// `keep_drawing` for the window this session's workspace in `query` is bound to.
    pub(super) fn keep_bound_drawing(&self, query: &str) {
        let Ok(app) = apps::find(query) else { return };
        let bound = {
            let map = self.inner.ctx.lock().unwrap();
            map.get(&self.key(&app))
                .map(|c| (c.pid, c.wid, c.window.clone()))
        };
        if let Some((pid, wid, win)) = bound {
            self.keep_drawing(pid, wid, &win);
        }
    }

    /// Puts a parked window back where it was (a task ended and left it open for the
    /// user).
    pub fn unpark(&self, pid: i32, wid: u32) {
        let home = self
            .inner
            .owned
            .lock()
            .unwrap()
            .get_mut(&(pid, wid))
            .and_then(|o| {
                o.spot = None;
                o.home.take()
            });
        if let Some((x, y)) = home
            && let Some(w) = Element::application(pid)
                .windows()
                .into_iter()
                .find(|w| w.window_id() == Some(wid))
        {
            let _ = w.set_point("AXPosition", x, y);
        }
    }

    /// Brings one window to the front for the user (they clicked its preview): a parked
    /// window goes back where it was, a minimized one comes out of the Dock.
    pub fn show_window(&self, pid: i32, wid: u32) {
        self.unpark(pid, wid);
        if let Some(w) = Element::application(pid)
            .windows()
            .into_iter()
            .find(|w| w.window_id() == Some(wid))
        {
            let _ = w.set_bool("AXMinimized", false);
            let _ = w.perform("AXRaise");
            let _ = w.set_bool("AXMain", true);
        }
        // The app brings itself forward: an activation asked by another app that is not in
        // front is often ignored (seen 2026-12-21: a click on the preview left the window behind).
        let _ = Element::application(pid).set_bool("AXFrontmost", true);
        apps::restore_front(pid);
    }

    /// Gives the agent a window of its own without taking the user's place, and binds the
    /// session's workspace in that app to it. Chrome-family browsers: a new browser window
    /// (same profile), loading `url` if given. Finder: a window showing the folder `path`.
    /// Other apps: their New Window (⌘N) command. The user's window keeps keyboard focus
    /// and stays on top, unless the app brings itself forward as it opens the window: then the front is
    /// given back, the user's window is asked for if macOS left its desktop, and the result says what was
    /// seen of it (`Opened::came_forward` and a note).
    ///
    /// Asking again for what the session already has is not a second window: a window of
    /// its own that still shows the same address or folder (or is still blank) is returned
    /// as it is, and an earlier call whose window was never confirmed is reconciled first
    /// (the window it did create is found and taken). `additional` opens another one
    /// regardless.
    ///
    /// The window is known and tracked before it is read: when reading fails, the result
    /// still names the window (`Opened::state` holds the reason), so nothing invites a
    /// second create.
    #[allow(clippy::too_many_arguments)]
    pub fn open_window(
        &self,
        query: &str,
        url: Option<&str>,
        path: Option<&str>,
        screenshot: bool,
        additional: bool,
        tabs: bool,
    ) -> Result<Opened> {
        let mut app = apps::find(query)?;
        let opened = app.pid.is_none();
        let pid = match app.pid {
            Some(p) => p,
            None => {
                let p = apps::launch(&app)?;
                app.pid = Some(p);
                app.running = true;
                p
            }
        };
        let q = format!("pid:{pid}");
        let key = self.key(&app);
        let el = Element::application(pid);
        refused(el.attr("AXRole"), &app, opened)?;
        let finder = files::is_finder(&app.bundle_id);
        let kind = web_kind(app.path.as_deref());
        let url = url.map(str::trim).filter(|u| !u.is_empty());
        // What is asked for, checked before anything is opened.
        let mut folder = None;
        if finder {
            let p = path
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .ok_or_else(|| {
                    EngineError::NotActionable(
                        "Pass path: the folder the new Finder window should show.".into(),
                    )
                })?;
            // A plain folder only: an app or other bundle is a directory too, and
            // opening one would launch it (a blocked app, even).
            let canon = std::fs::canonicalize(p)
                .map_err(|_| EngineError::NotActionable(format!("\"{p}\" is not a folder.")))?;
            let is_package = canon.ancestors().any(|a| {
                a.join("Contents/Info.plist").exists()
                    || a.extension().is_some_and(|e| {
                        matches!(
                            e.to_string_lossy().to_lowercase().as_str(),
                            "app"
                                | "bundle"
                                | "framework"
                                | "plugin"
                                | "kext"
                                | "pkg"
                                | "mpkg"
                                | "prefpane"
                                | "appex"
                                | "xpc"
                        )
                    })
            });
            // What Finder itself treats as a package (by type, not just name).
            let is_package = is_package
                || canon.ancestors().any(|a| {
                    a.to_str().is_some_and(|s| {
                        objc2_app_kit::NSWorkspace::sharedWorkspace()
                            .isFilePackageAtPath(&objc2_foundation::NSString::from_str(s))
                    })
                });
            if !canon.is_dir() || is_package {
                return Err(EngineError::NotActionable(format!(
                    "\"{p}\" is not a plain folder (apps and other bundles can't be opened this way)."
                )));
            }
            folder = Some(canon.to_string_lossy().trim_end_matches('/').to_string());
        }
        let dest = match (&folder, url) {
            (Some(f), _) => Dest::Folder(f.clone()),
            (None, Some(u)) => Dest::Url(u.to_string()),
            (None, None) => Dest::Blank,
        };
        // One open at a time: a window appearing while this call waits is its own (or
        // the user's), never another session's.
        let opening = self.inner.opening.lock().unwrap();
        {
            // Forget windows that are gone, and opens too old to reconcile.
            let live: Vec<u32> = el.windows().iter().filter_map(Element::window_id).collect();
            self.inner
                .owned
                .lock()
                .unwrap()
                .retain(|(p, w), _| *p != pid || live.contains(w));
            self.inner
                .opens
                .lock()
                .unwrap()
                .retain(|_, p| p.at.elapsed() < PENDING_OPEN);
        }
        let mut found: Option<(Element, bool, bool)> = None; // (window, created, reused)
        let mut in_tab = false;
        if !additional {
            // An earlier open of this session that was never confirmed: the window it
            // created is taken, instead of opening another.
            let pending = self
                .inner
                .opens
                .lock()
                .unwrap()
                .get(&key)
                .filter(|p| p.dest == dest)
                .map(|p| p.before.clone());
            if let Some(before) = pending {
                let others = self.owned_by_others(pid);
                let new: Vec<(u32, Element)> = standard_windows(&el)
                    .into_iter()
                    .filter(|(id, _)| !before.contains(id) && !others.contains(id))
                    .collect();
                let fits: Vec<&(u32, Element)> = new
                    .iter()
                    .filter(|(_, w)| shows_dest(w, &dest) != Some(false))
                    .collect();
                match fits.len() {
                    0 => {}
                    1 => found = Some((fits[0].1.clone(), true, true)),
                    _ => {
                        let list: Vec<String> = fits
                            .iter()
                            .map(|(id, w)| {
                                format!(
                                    "\"{}\" (window id {id})",
                                    preview(&w.str_attr("AXTitle").unwrap_or_default())
                                )
                            })
                            .collect();
                        return Err(EngineError::WindowChoice(format!(
                            "An earlier open_window of yours wasn't confirmed, and {} new {} windows could be the one it opened: {}. Nothing new was opened. Call get_app_state(\"{}\", window=<id>) for the one that is yours, or open_window with additional=true for another.",
                            fits.len(),
                            app.name,
                            list.join(", "),
                            app.name
                        )));
                    }
                }
            }
            // A window of its own that still shows what is asked for.
            if found.is_none() {
                let mine: Vec<u32> = self
                    .inner
                    .owned
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|((p, _), o)| *p == pid && *o.ns == *self.ns && o.dest == dest)
                    .map(|((_, w), _)| *w)
                    .collect();
                found = standard_windows(&el)
                    .into_iter()
                    .find(|(id, w)| mine.contains(id) && shows_dest(w, &dest) == Some(true))
                    .map(|(_, w)| (w, false, true));
            }
            // Another page, in a browser where the session already has a window of
            // its own: it goes into a new tab there (`tabs`), not one more window.
            if found.is_none() && tabs && kind == WebKind::Chromium && matches!(dest, Dest::Url(_))
            {
                let mine: Vec<u32> = self
                    .inner
                    .owned
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|((p, _), o)| *p == pid && *o.ns == *self.ns)
                    .map(|((_, w), _)| *w)
                    .collect();
                // The newest of them (window ids grow), whatever the map's order.
                found = standard_windows(&el)
                    .into_iter()
                    .filter(|(id, _)| mine.contains(id))
                    .max_by_key(|(id, _)| *id)
                    .map(|(_, w)| (w, false, false));
                in_tab = found.is_some();
            }
        }
        let mut notes: Vec<String> = Vec::new();
        let mut loaded_url = false;
        // Lives to the end of the call, so the result can say where the user is.
        let mut front_guard = None;
        // The user's own full-screen window of this app, and when the new window was asked for.
        let mut own_full_screen = None;
        // Which app is in front couldn't be told: nothing is said about the user's place.
        let mut front_unknown = false;
        if found.is_none() {
            let before_els = el.windows();
            let before_ids: Vec<u32> = before_els.iter().filter_map(Element::window_id).collect();
            let user = coexist::read_focus(pid);
            let front = coexist::front_app();
            if front == Some(pid)
                && coexist::wait_for_pause(coexist::PAUSE_WAIT, user.element.as_ref()).is_none()
            {
                return Err(EngineError::NotActionable(format!(
                    "The user is typing in {} right now; AnyCU waits for a pause before it opens a window next to them. Nothing was done. Try again in a moment.",
                    app.name
                )));
            }
            // What the user has after their pause (their caret moved while typing).
            let user = if front == Some(pid) {
                coexist::read_focus(pid)
            } else {
                user
            };
            if user
                .element
                .as_ref()
                .is_some_and(|f| coexist::entry_elsewhere(&app.bundle_id, f, None))
            {
                return Err(EngineError::NotActionable(format!(
                    "{} is in the middle of an entry in one of its windows, and a new window would take the keyboard from it. Nothing was opened. Try again when that entry is finished.",
                    app.name
                )));
            }
            // The new window takes keyboard focus as it opens. A watcher of its own gives
            // it back to the user's window the moment that happens (every few
            // milliseconds, whatever the search for the new window below is doing), so
            // keys the user types meanwhile still reach their own window.
            let guard_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let guard = (front == Some(pid) && user.window.is_some()).then(|| {
                let (stop, user) = (guard_stop.clone(), user.clone());
                std::thread::spawn(move || {
                    let app = Element::application(pid);
                    while !stop.load(Ordering::Relaxed) {
                        let stolen = app
                            .element_attr("AXFocusedWindow")
                            .zip(user.window.as_ref())
                            .is_some_and(|(k, u)| !k.same(u));
                        if stolen {
                            coexist::restore(pid, &user);
                        }
                        sleep(Duration::from_millis(4));
                    }
                })
            });
            let end_guard = |g: Option<std::thread::JoinHandle<()>>| {
                guard_stop.store(true, Ordering::Relaxed);
                if let Some(g) = g {
                    let _ = g.join();
                }
            };
            // The user is in another app: that one stays in front. (A Chromium browser asked for
            // a window from its command line may activate itself, up to about a second after
            // the window is there.)
            front_guard = front
                .filter(|f| *f != pid)
                .map(|f| FrontGuard::start(pid, f));
            front_unknown = front.is_none();
            // In the user's own app nothing takes the front from them. But a new window can't open in
            // their full-screen view: it opens on a desktop, and the app making it its key window
            // takes macOS there (`session::back_in_view`).
            if front == Some(pid)
                && let Some(w) = &user.window
                && w.bool_attr("AXFullScreen") == Some(true)
                && let Some(id) = w.window_id()
            {
                own_full_screen = Some((id, Instant::now()));
            }
            // Recorded before the app is asked for anything: whatever happens to this
            // call, the next one knows which windows were there.
            self.inner.opens.lock().unwrap().insert(
                key.clone(),
                PendingOpen {
                    before: before_ids.clone(),
                    dest: dest.clone(),
                    at: Instant::now(),
                },
            );
            let withdrawn = |me: &Engine| {
                me.inner.opens.lock().unwrap().remove(&key);
                guard_stop.store(true, Ordering::Relaxed);
            };
            if let Some(f) = &folder {
                // `open -g -a Finder -- <folder>`: shown by Finder, in the background.
                let ok = std::process::Command::new("/usr/bin/open")
                    .arg("-g")
                    .arg("-a")
                    .arg("Finder")
                    .arg("--")
                    .arg(f)
                    .status()
                    .is_ok_and(|s| s.success());
                if !ok {
                    withdrawn(self);
                    return Err(EngineError::Launch(format!("a Finder window for {f}")));
                }
            } else if let Some(u) = url
                && kind == WebKind::Chromium
                && let Some(cmd) = chromium_new_window(pid, app.path.as_deref(), u)
            {
                // A Chromium browser opens the page in a new window of the running
                // instance (same profile) from its command line: nothing is typed
                // into an address bar, so no keyboard focus is borrowed at all.
                let ok = std::process::Command::new("/usr/bin/open")
                    .args(&cmd)
                    .status()
                    .is_ok_and(|s| s.success());
                if !ok {
                    withdrawn(self);
                    return Err(EngineError::Launch(format!("a new {} window", app.name)));
                }
                loaded_url = true;
            } else {
                let combo = KeyCombo::parse("cmd+n").expect("valid combo");
                let Some(item) = menu_item_for(pid, combo) else {
                    withdrawn(self);
                    return Err(EngineError::Unsupported(format!(
                        "{} has no New Window command AnyCU can use.",
                        app.name
                    )));
                };
                // An app that doesn't confirm in time may still be opening the window:
                // it is looked for below either way, and never asked twice.
                if let MenuPress::NotDone = menu_press(item.perform("AXPress")) {
                    withdrawn(self);
                    return Err(EngineError::Ax(format!(
                        "{}'s New Window command couldn't be pressed. Nothing was opened.",
                        app.name
                    )));
                }
            }
            // The new window: a standard window that wasn't there before (never a
            // tooltip, bubble or menu, which apps also list as windows for a moment).
            // In Finder, else the window already showing that folder.
            let deadline = Instant::now() + Duration::from_secs(4);
            let others = self.owned_by_others(pid);
            let mut several: Vec<(u32, Element)> = Vec::new();
            let miss = std::mem::take(&mut self.inner.dev_hooks.lock().unwrap().open_miss);
            loop {
                // Only windows that weren't there before are looked at closely.
                let new: Vec<(u32, Element)> = el
                    .windows()
                    .into_iter()
                    .filter(|w| !miss && !before_els.iter().any(|b| b.same(w)))
                    .filter(|w| {
                        w.str_attr("AXRole").as_deref() == Some("AXWindow")
                            && is_standard_subrole(w.str_attr("AXSubrole").as_deref())
                    })
                    .filter_map(|w| Some((w.window_id()?, w)))
                    .filter(|(id, _)| !before_ids.contains(id) && !others.contains(id))
                    .collect();
                match new.len() {
                    0 => {}
                    1 => {
                        found = Some((new[0].1.clone(), true, false));
                        break;
                    }
                    _ => {
                        // Several arrived at once (the user opened one too): only what
                        // each shows can tell them apart.
                        let fits: Vec<&(u32, Element)> = new
                            .iter()
                            .filter(|(_, w)| shows_dest(w, &dest) == Some(true))
                            .collect();
                        if fits.len() == 1 {
                            found = Some((fits[0].1.clone(), true, false));
                            break;
                        }
                        several = new.clone();
                    }
                }
                if let Some(f) = &folder
                    && !miss
                {
                    let name = files::file_name(f);
                    // Only a window that was there before this call: one that is new
                    // is found above (and is the agent's own).
                    if let Some(w) = el.windows().into_iter().find(|w| {
                        w.str_attr("AXTitle").as_deref() == Some(name.as_str())
                            && (w.window_id().is_some_and(|id| before_ids.contains(&id))
                                || before_els.iter().any(|b| b.same(w)))
                    }) && Instant::now() + Duration::from_secs(3) > deadline
                        && several.is_empty()
                    {
                        // Finder showed the folder in a window that was already
                        // open: never take over the one the user is looking at.
                        let users = coexist::front_app() == Some(pid)
                            && el
                                .element_attr("AXFocusedWindow")
                                .is_some_and(|k| k.same(&w));
                        if users {
                            withdrawn(self);
                            if let Some(g) = guard {
                                let _ = g.join();
                            }
                            return Err(EngineError::NotActionable(format!(
                                "Finder showed {name} in the window the user is using instead of a new one. Nothing else was done; work there only if the user asks you to."
                            )));
                        }
                        // It was open before this call: it is used, but it is not a
                        // window this session created.
                        found = Some((w, false, false));
                        break;
                    }
                }
                if Instant::now() > deadline {
                    break;
                }
                sleep(Duration::from_millis(15));
            }
            end_guard(guard);
            // The user's window goes back on top, with their keyboard focus.
            if user.window.is_some() {
                coexist::restore(pid, &user);
                if front == Some(pid)
                    && let Some(w) = &user.window
                {
                    let _ = w.perform("AXRaise");
                    if !coexist::restore(pid, &user) {
                        notes.push(format!(
                            "AnyCU couldn't confirm that the user's {} window has the keyboard again.",
                            app.name
                        ));
                    }
                }
            }
            if found.is_none() && !several.is_empty() {
                let list: Vec<String> = several
                    .iter()
                    .map(|(id, w)| {
                        format!(
                            "\"{}\" (window id {id})",
                            preview(&w.str_attr("AXTitle").unwrap_or_default())
                        )
                    })
                    .collect();
                return Err(EngineError::WindowChoice(format!(
                    "{} new {} windows appeared at the same moment and AnyCU can't tell which one it opened: {}. Nothing else was done. Call get_app_state(\"{}\", window=<id>) for the one that is yours; calling open_window again picks it up once it shows what you asked for.",
                    several.len(),
                    app.name,
                    list.join(", "),
                    app.name
                )));
            }
            if found.is_none() {
                // The request stays recorded: a window that shows up late is taken by
                // the next open_window instead of a second one being opened.
                return Err(EngineError::NotActionable(format!(
                    "{} didn't show a new window within 4 s (it may be slow, or it opens folders or pages in tabs). Nothing else was changed. If a window still appears, your next open_window with the same arguments takes it instead of opening another.",
                    app.name
                )));
            }
        }
        let (win, created, reused) = found.expect("a window or an early return");
        // Tracked before anything is read from it.
        let wid = win.window_id().unwrap_or(0);
        let title = win.str_attr("AXTitle").unwrap_or_default();
        if created && wid != 0 {
            self.inner.owned.lock().unwrap().insert(
                (pid, wid),
                OwnedWindow {
                    ns: self.ns.clone(),
                    dest: dest.clone(),
                    browser: kind == WebKind::Chromium,
                    home: None,
                    spot: None,
                    win: win.clone(),
                    strip: None,
                    tabs: 1,
                    others_tab: false,
                },
            );
        }
        // Parked before its page loads, so the page draws from the start.
        self.keep_drawing(pid, wid, &win);
        if in_tab && let Some(o) = self.inner.owned.lock().unwrap().get_mut(&(pid, wid)) {
            // What the window shows from now on (asking for it again returns it).
            o.dest = dest.clone();
        }
        self.inner.opens.lock().unwrap().remove(&key);
        drop(opening);
        {
            // The workspace is bound to the window now, whatever reading it gives.
            let mut map = self.inner.ctx.lock().unwrap();
            let rebind = map.get(&key).is_none_or(|c| c.wid != wid);
            if rebind {
                let old = map.remove(&key);
                let mut c = Ctx::bare(
                    key.clone(),
                    app.clone(),
                    pid,
                    win.clone(),
                    wid,
                    title.clone(),
                );
                if let Some(o) = old {
                    c.refs = o.refs;
                    c.gone = o.gone;
                }
                map.insert(key.clone(), c);
            }
        }
        if reused {
            notes.push(if created {
                "An earlier open_window of yours had already opened this window (its result was lost); nothing new was opened.".to_string()
            } else {
                "You already have this window of your own, still showing what you asked for; nothing new was opened. Pass additional=true to open another one.".to_string()
            });
        }
        let read = |me: &Engine, shot: bool| -> std::result::Result<AppState, String> {
            if std::mem::take(&mut me.inner.dev_hooks.lock().unwrap().read_fail) {
                return Err("a test made this read fail".into());
            }
            match me.read_state(&q, Sel::Exact(win.clone()), shot) {
                Ok(s) => Ok(s),
                // A window still coming up can fail its first read.
                Err(EngineError::TargetClosed(m)) => Err(m),
                Err(_) => {
                    sleep(Duration::from_millis(300));
                    me.read_state(&q, Sel::Exact(win.clone()), shot)
                        .map_err(|e| e.to_string())
                }
            }
        };
        let done = |state: std::result::Result<AppState, String>, mut notes: Vec<String>| {
            // (A browser comes forward up to a second after it was asked for a window.)
            let browser = url.is_some() || kind == WebKind::Chromium;
            let at_least = Duration::from_millis(if browser { 900 } else { 0 });
            let place = match (&front_guard, own_full_screen) {
                (Some(g), _) => g.place(Duration::from_millis(2500), at_least),
                (None, Some((theirs, since))) => session::back_in_view(pid, theirs, since),
                (None, None) => Place::Kept,
            };
            let name = &app.name;
            match place {
                Place::Kept => {}
                Place::Back if own_full_screen.is_some() => notes.push(format!(
                    "The new window came forward, which took the user out of their full-screen {name} window for a moment; AnyCU brought them back to it."
                )),
                Place::Unsure if own_full_screen.is_some() => notes.push(format!(
                    "AnyCU couldn't confirm that the user is back in their full-screen {name} window: the new window came forward, or they moved on themselves."
                )),
                Place::FrontBack => notes.push(format!(
                    "{name} came to the front as its window opened; AnyCU gave the front back to the user's app."
                )),
                Place::Back => notes.push(format!(
                    "{name} came to the front as its window opened, which took the user out of the full-screen app or desktop they were in for a moment; AnyCU brought them back to their own window."
                )),
                Place::Unsure => notes.push(format!(
                    "AnyCU couldn't confirm that the user is back where they were: {name} came to the front as its window opened, or they moved on themselves."
                )),
            }
            Opened {
                app: app.clone(),
                pid,
                window_id: wid,
                title: title.clone(),
                created,
                reused,
                tab: in_tab,
                came_forward: place != Place::Kept || front_unknown,
                state,
                notes,
            }
        };
        let mut state = read(self, screenshot && (url.is_none() || reused));
        if reused {
            return Ok(done(state, notes));
        }
        if let (Some(f), true, Ok(st)) = (&folder, created, &state) {
            let wid_n = st.window.id;
            let _ = self.with_ctx(&q, |c| {
                c.folder_hint = Some((wid_n, f.clone()));
                Ok(())
            });
        }
        let Some(u) = url else {
            return Ok(done(state, notes));
        };
        if kind != WebKind::Chromium || state.is_err() {
            return Ok(done(state, notes));
        }
        // Until the page itself is there: before that the tab shows its blank or new-tab page,
        // which also "stops changing", and the agent's next action would go to that one.
        let arrive = |notes: &mut Vec<String>| {
            let end = Instant::now() + PAGE_WAIT;
            while shows_dest(&win, &dest).is_none() {
                if Instant::now() > end {
                    notes.push(NOT_THERE_YET.into());
                    return;
                }
                sleep(Duration::from_millis(50));
            }
        };
        if loaded_url {
            arrive(&mut notes);
            let _ = self.wait_for(&q, None, None, false, Duration::from_secs(8));
            return Ok(done(read(self, screenshot), notes));
        }
        let address_field = || {
            self.with_ctx(&q, |c| {
                Ok(c.snap
                    .nodes
                    .iter()
                    .find(|n| {
                        n.role == "AXTextField"
                            && n.label()
                                .is_some_and(|l| l.to_lowercase().contains("address"))
                    })
                    .map(|n| (n.index, n.element.clone())))
            })
            .ok()
            .flatten()
        };
        // Whether this browser shows a page's address without its scheme (most do, by default).
        let short = address_field()
            .and_then(|(_, bar)| bar.str_attr("AXValue"))
            .is_some_and(|a| !a.is_empty() && !a.contains("://"));
        if in_tab {
            // The window's own New Tab button, pressed through Accessibility: it acts
            // on this window only (the menu command would act on the user's), and
            // keeps the page the agent had open in its tab.
            let button = self
                .with_ctx(&q, |c| {
                    Ok(c.snap
                        .nodes
                        .iter()
                        .find(|n| {
                            n.role == "AXButton"
                                && n.label().is_some_and(|l| l.eq_ignore_ascii_case("new tab"))
                        })
                        .map(|n| n.index))
                })
                .ok()
                .flatten();
            let pressed = button.is_some_and(|b| {
                self.click(
                    &q,
                    Target::Element(b),
                    MouseButton::Left,
                    1,
                    0,
                    Duration::ZERO,
                    None,
                    &Approved::default(),
                )
                .is_ok()
            });
            if pressed {
                state = read(self, false);
                if state.is_err() {
                    return Ok(done(state, notes));
                }
            } else {
                notes.push(
                    "AnyCU found no New Tab button in your window, so the address was loaded in its current tab.".into(),
                );
            }
        }
        // Load the address in the window: its address field, then Return.
        let Some((field, bar)) = address_field() else {
            notes.push(format!(
                "The new window is open, but AnyCU found no address field to load {u} in; load it yourself."
            ));
            return Ok(done(state, notes));
        };
        // The window exists either way: a failure to load the address is reported with
        // it, not as "no window" (which would invite opening another).
        let load = || {
            self.set_value(&q, field, u, None, &Approved::default())
                .and_then(|_| self.press_key(&q, "Return", Duration::ZERO, &Approved::default()))
        };
        let mut loaded = load();
        // The new-tab page can take the keyboard just as Return goes out, which then goes into that page.
        // The bar tells: an address the browser has taken loses its scheme there. (Where it keeps it nothing is
        // sent twice: a link that works only once must not be opened twice.)
        let not_taken = || {
            shows_dest(&win, &dest).is_none()
                && bar.str_attr("AXValue").as_deref() == Some(u)
                && bar.bool_attr("AXFocused") != Some(true)
        };
        if loaded.is_ok() && in_tab && short && u.contains("://") {
            let sent = Instant::now();
            while not_taken() && sent.elapsed() < Duration::from_millis(600) {
                sleep(Duration::from_millis(30));
            }
            if not_taken() {
                loaded = load();
                trace("address not taken, sent again", sent);
            }
        }
        if let Err(e) = loaded {
            notes.push(format!(
                "The new window is open, but loading {u} in it failed: {e} Load it in this window; don't open another."
            ));
            return Ok(done(read(self, screenshot), notes));
        }
        arrive(&mut notes);
        let _ = self.wait_for(&q, None, None, false, Duration::from_secs(8));
        Ok(done(read(self, screenshot), notes))
    }

    /// Every piece of text in the bound window's page (its web area, else the whole
    /// window), in reading order: what a scrolling page holds right now, including
    /// lines that are not on screen. Static text only, so never a field's value.
    ///
    /// Not in Finder: a file's name is a field there, so a folder of 800 files gave dates,
    /// sizes and kinds for 90 s and not one name (two runs of a real model, 2026-12-26).
    pub fn page_text(&self, query: &str) -> Result<Vec<String>> {
        self.with_ctx(query, |c| {
            if files::is_finder(&c.app.bundle_id) {
                return Err(EngineError::NotActionable(
                    "collect reads pages that load as they scroll; in a Finder window it returns no file names. Nothing was done. Use find instead: one call searches the whole folder, items that aren't on screen included, and says how many match (text=\".pdf\"; in list view, role=\"row\" with within=the list's element_index counts every item).".into(),
                ));
            }
            let started = Instant::now();
            let mut out = Vec::new();
            let mut stack = vec![(c.window.clone(), 0u32)];
            let mut seen = 0;
            while let Some((el, depth)) = stack.pop() {
                seen += 1;
                if seen > 8000 || started.elapsed() > Duration::from_secs(2) {
                    break;
                }
                let role = el.str_attr("AXRole");
                if role.as_deref() == Some("AXWebArea") && withheld(c, &el).is_err() {
                    continue;
                }
                if role.as_deref() == Some("AXStaticText") {
                    if let Some(v) = el.str_attr("AXValue").map(|v| v.trim().to_string())
                        && !v.is_empty()
                    {
                        out.push(v);
                    }
                    continue;
                }
                if depth < 60 {
                    // Pushed in reverse: the stack then gives them back in order.
                    for k in el.elements_attr("AXChildren").into_iter().rev() {
                        stack.push((k, depth + 1));
                    }
                }
            }
            Ok(out)
        })
    }
}

/// How long `open_window` waits for the page to take the place of the tab's blank one. A
/// download never does.
const PAGE_WAIT: Duration = Duration::from_secs(4);
const NOT_THERE_YET: &str = "The page isn't there yet (it is still loading, it is a download, or it can't be read): what the window shows now is not it. Wait for something you expect on it with wait_for before you act in this tab.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WebKind {
    None,
    Electron,
    Chromium,
}

/// `open` arguments that make the running Chromium browser `pid` open `url` in
/// a new window: a second launch with the same profile folder hands its
/// command line to the running instance. `None` (use the menu instead) when
/// the address isn't a plain web or file address, or the running instance's
/// profile folder can't be told for sure (a wrong one would start another
/// browser on some other profile).
pub(super) fn chromium_new_window(
    pid: i32,
    app_path: Option<&str>,
    url: &str,
) -> Option<Vec<String>> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower == "about:blank")
        || url.chars().any(|c| c.is_control() || c == ' ')
    {
        return None;
    }
    let app_path = app_path?;
    let out = std::process::Command::new("/bin/ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let cmdline = String::from_utf8(out.stdout).ok()?;
    let cmdline = cmdline.trim();
    if cmdline.is_empty() {
        return None;
    }
    // The value of `--name=…`, up to the next ` --` (paths may hold spaces).
    let arg = |name: &str| -> Option<String> {
        let key = format!(" --{name}=");
        let at = cmdline.find(&key)? + key.len();
        let rest = &cmdline[at..];
        let end = rest.find(" --").unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    };
    let mut v: Vec<String> = vec![
        "-n".into(),
        "-g".into(),
        "-a".into(),
        app_path.into(),
        "--args".into(),
    ];
    if let Some(d) = arg("user-data-dir") {
        if d.is_empty() || !std::path::Path::new(&d).is_dir() {
            return None;
        }
        v.push(format!("--user-data-dir={d}"));
    }
    if let Some(p) = arg("profile-directory") {
        v.push(format!("--profile-directory={p}"));
    }
    v.push("--new-window".into());
    v.push(url.into());
    Some(v)
}

/// Electron apps and Chromium browsers need a nudge to expose web content.
pub(super) fn web_kind(app_path: Option<&str>) -> WebKind {
    let Some(p) = app_path else {
        return WebKind::None;
    };
    let fw = std::path::Path::new(p).join("Contents/Frameworks");
    if fw.join("Electron Framework.framework").exists() {
        return WebKind::Electron;
    }
    let Ok(rd) = std::fs::read_dir(&fw) else {
        return WebKind::None;
    };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if (n.contains("chrome")
            || n.contains("chromium")
            || n.contains("brave")
            || n.contains("edge")
            || n.contains("vivaldi")
            || n.contains("opera")
            || n.contains("arc"))
            && n.ends_with(".framework")
        {
            return WebKind::Chromium;
        }
    }
    WebKind::None
}
