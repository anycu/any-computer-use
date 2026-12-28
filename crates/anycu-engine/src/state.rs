//! Reading an app's state: `get_app_state`, its snapshot, screenshot and surfaces.

use super::*;

impl Engine {
    /// Reads an app: picks its window, snapshots the AX tree, and (optionally)
    /// captures a screenshot. Launches the app in the background if needed.
    pub fn get_app_state(
        &self,
        query: &str,
        window: Option<&str>,
        screenshot: bool,
    ) -> Result<AppState> {
        let sel = match window.map(str::trim).filter(|w| !w.is_empty()) {
            Some(w) => Sel::Want(w),
            None => Sel::Bound,
        };
        if window.is_none() {
            self.keep_bound_drawing(query);
        }
        self.read_state(query, sel, screenshot)
    }

    pub(super) fn read_state(&self, query: &str, sel: Sel, screenshot: bool) -> Result<AppState> {
        let started = Instant::now();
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
        let el = Element::application(pid);
        refused(el.attr("AXRole"), &app, opened)?;
        let first = self.inner.web_enabled.lock().unwrap().insert(pid);
        let kind = web_kind(app.path.as_deref());
        if first
            && kind != WebKind::None
            && let Some(k) = el.keep_tree_alive()
        {
            self.inner.keep_alive.lock().unwrap().insert(pid, k);
        }
        if first && kind != WebKind::None && el.enable_web_accessibility(kind == WebKind::Chromium)
        {
            // Chromium/Electron build their web tree on first request.
            sleep(Duration::from_millis(250));
        }
        let key = self.key(&app);
        // The window this workspace is bound to. A plain refresh reads it again, whatever
        // the app's focused window is now (that one is usually the user's).
        let bound = {
            let map = self.inner.ctx.lock().unwrap();
            map.get(&key)
                .filter(|c| c.wid != 0 && c.pid == pid)
                .map(|c| (c.window.clone(), c.wid, c.title.clone(), c.parent.clone()))
        };
        let mut rebound = None;
        // A just-launched app (or a document still opening) may need a moment for its window.
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut windowless = false;
        let win = loop {
            let picked = match &sel {
                Sel::Exact(w) if element_gone(w) => {
                    return Err(EngineError::TargetClosed(format!(
                        "The window just opened in {} has already closed. Nothing else was done.",
                        app.name
                    )));
                }
                Sel::Exact(w) => Some(w.clone()),
                Sel::Want(want) => choose_window(&el, want)?,
                Sel::Bound => match &bound {
                    Some((w, _, _, _)) if !element_gone(w) => Some(w.clone()),
                    Some((_, wid, title, parent)) => {
                        // It closed. A sheet goes back to the window it was on; anything
                        // else is said plainly before another window is shown.
                        match parent.as_ref().filter(|p| !element_gone(p)) {
                            Some(p) => Some(p.clone()),
                            None => {
                                rebound = Some(format!(
                                    "The window you were working in (\"{}\", window id {wid}) has closed. This is the window {} has in front now; element_index values from the closed window no longer apply.",
                                    preview(title),
                                    app.name
                                ));
                                default_window(&el)
                            }
                        }
                    }
                    None => default_window(&el),
                },
            };
            if let Some(w) = picked {
                break w;
            }
            if Instant::now() > deadline {
                // Running with no window (e.g. every document closed): offer the
                // menu bar instead, so the agent can open one (File › New, cmd+n).
                match (
                    matches!(sel, Sel::Bound).then_some(()),
                    el.element_attr("AXMenuBar"),
                ) {
                    (Some(()), Some(bar)) => {
                        windowless = true;
                        break bar;
                    }
                    _ => return Err(EngineError::NoWindow(app.name.clone())),
                }
            }
            sleep(Duration::from_millis(150));
        };
        let wid = if windowless {
            0
        } else {
            win.window_id().unwrap_or(0)
        };
        let sheet = win.str_attr("AXRole").as_deref() == Some("AXSheet");
        let title = match win.str_attr("AXTitle").filter(|t| !t.is_empty()) {
            Some(t) => t,
            None if sheet => format!(
                "sheet on {}",
                win.element_attr("AXParent")
                    .and_then(|p| p.str_attr("AXTitle"))
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "its window".into())
            ),
            None => String::new(),
        };
        // A sheet belongs to the window it is attached to: the workspace goes back there
        // when the sheet closes.
        let parent = sheet
            .then(|| win.element_attr("AXParent"))
            .flatten()
            .filter(|p| p.str_attr("AXRole").as_deref() == Some("AXWindow"));
        // A window that just appeared or changed size (a sheet sliding open) is
        // read once it stops moving, so the tree, the screenshot and the
        // agent's coordinates all describe the same layout.
        let (known, mut refs, mut gone, agent_focus, agent_unfocused, folder_hint, pages) = {
            let mut map = self.inner.ctx.lock().unwrap();
            match map.remove(&key) {
                Some(c) => (
                    Some((c.wid, c.group, c.panel_field.clone())),
                    c.refs,
                    c.gone,
                    c.agent_focus.filter(|_| c.wid == wid),
                    c.agent_unfocused && c.wid == wid,
                    c.folder_hint,
                    if c.wid == wid {
                        unseen::top_pages(&c.snap)
                    } else {
                        vec![]
                    },
                ),
                None => (None, Refs::new(), HashMap::new(), None, false, None, vec![]),
            }
        };
        let panel_field = known
            .as_ref()
            .filter(|k| k.0 == wid)
            .and_then(|k| k.2.clone());
        let mut frame = group_frame(&win).unwrap_or_default();
        if !windowless && known.as_ref().map(|k| (k.0, k.1)) != Some((wid, frame)) {
            frame = settle(&win).unwrap_or(frame);
        }
        // Until this read is done, also while it waits for a page below.
        let awake =
            unseen::is_unseen(kind != WebKind::None, wid).then(|| unseen::Awake::start(wid, pages));
        // The screenshot is taken while the tree is read. A sheet is drawn with its window.
        let drawn: Vec<u32> = [Some(wid), parent.as_ref().and_then(Element::window_id)]
            .into_iter()
            .flatten()
            .collect();
        let opts = *self.inner.capture.lock().unwrap();
        let shooter = (screenshot && wid != 0 && awake.is_none()).then(|| {
            let bounds = group_frame(&win).filter(|_| !windowless);
            let bare = no_fields(anycu_ax::secure_places(pid, &drawn, &[]));
            let take = std::thread::spawn(move || anycu_capture::take(wid, bounds, opts));
            (take, bare)
        });
        let t_snap = Instant::now();
        let menus = self.agent_menus(&key, pid);
        let read = || {
            let capture = || capture(pid, &win, self.limits(&app.bundle_id), &menus);
            match &awake {
                Some(a) => a.read(capture),
                None => capture(),
            }
        };
        let mut snap = read();
        trace("get_app_state snapshot", t_snap);
        let mut moved = false;
        // The tree was read again after waiting (a first web tree, a page loading): the
        // screenshot taken alongside the first read shows what was there before.
        let mut waited = false;
        if !windowless && group_frame(&win).is_some_and(|f| f != frame) {
            frame = settle(&win).unwrap_or(frame);
            snap = read();
            moved = true;
        }
        let mut notes: Vec<String> = rebound.into_iter().collect();
        if first && !sheet && (snap.nodes.len() <= 1 || kind != WebKind::None) {
            // Chromium and Electron build their web tree only once asked (and an
            // Electron window shows just its frame until then): wait for it.
            let deadline = Instant::now() + Duration::from_millis(2000);
            while Instant::now() < deadline
                && !snap.nodes.iter().any(|n| n.role == "AXWebArea")
                && (snap.nodes.len() <= 1 || kind != WebKind::None)
            {
                sleep(Duration::from_millis(150));
                snap = read();
                waited = true;
            }
        }
        // A page still loading: wait for it (up to 3 s) instead of making the agent poll.
        let busy = |snap: &Snapshot| {
            snap.nodes.iter().any(|n| {
                n.role == "AXWebArea" && n.element.bool_attr("AXElementBusy") == Some(true)
            })
        };
        if !snap.slow && busy(&snap) {
            let t = Instant::now();
            // The busy flag is read live from the page elements.
            while t.elapsed() < Duration::from_secs(3) && busy(&snap) {
                sleep(Duration::from_millis(150));
            }
            snap = read();
            waited = true;
            if busy(&snap) {
                notes.push(format!(
                    "The page is still loading after {:.1} s; call wait_for to wait for what you need.",
                    t.elapsed().as_secs_f32()
                ));
            } else {
                notes.push(format!(
                    "Waited {:.1} s for the page to finish loading.",
                    t.elapsed().as_secs_f32()
                ));
            }
        }
        annotate(&app.bundle_id, &win, &mut snap);
        refs.assign(&mut snap);
        if windowless {
            notes.push(format!(
                "{} has no open window, so this is its menu bar. Press a menu item (for example File › New) or use press_key (for example cmd+n), then call get_app_state again.",
                app.name
            ));
        }
        let remote = !windowless && remote::window_is_remote(pid, &snap);
        if remote {
            notes.push("This is a macOS system panel (like Open or Save), drawn by another process: background mouse and key events don't reach it, so AnyCU works it through Accessibility. Use element_index: click presses buttons, focuses fields and selects rows (double-click opens a folder or place), type_text and set_value fill fields, Return and Escape press its default and Cancel buttons.".into());
        } else if !windowless && remote::sheet_is_remote(pid, &snap) {
            notes.push("The sheet on this window is a macOS system panel (like Open or Save), drawn by another process: background mouse and key events don't reach it, so AnyCU works it through Accessibility. Use element_index inside it: click presses buttons, focuses fields and selects rows (double-click opens a folder or place), type_text and set_value fill fields, Return and Escape press its default and Cancel buttons.".into());
        }
        if snap.slow {
            notes.push(format!(
                "{} is answering slowly, so reading stopped after {:.1} s and this view may be incomplete. Wait a moment (wait_for) and call get_app_state again; if it stays slow, the app may be busy or hung.",
                app.name,
                anycu_ax::SNAPSHOT_MAX_TIME.as_secs_f32()
            ));
        } else if snap.truncated {
            notes.push("The tree was truncated (too many elements). Use find to search all of it, or the screenshot for the rest.".into());
        }
        let browser = kind == WebKind::Chromium && !windowless && !remote && parent.is_none();
        notes.extend(windows::no_page(browser, &snap).map(String::from));
        if awake.is_some() {
            notes.push(format!(
                "This window isn't showing right now (the user is in a full-screen app or on another desktop, or the window is minimized or its app hidden). {} draws nothing there, so there is no screenshot. The rows are current.",
                app.name
            ));
            if snap.nodes.iter().any(|n| is_frame(&snap, n)) {
                notes.push("Frames inside the page are listed as they were when the window last showed, and nothing can be done in them until it shows again.".into());
            }
        }
        if let Some((state, _)) = unseen::put_away(&win, pid, &app.name) {
            notes.push(format!(
                "{state}: no click, scroll or key reaches it until it is back on the screen.{}",
                if awake.is_none() {
                    " The screenshot may be unavailable."
                } else {
                    ""
                }
            ));
        }
        // Password fields and frames the caller withholds are covered in every picture (`steady`),
        // each in the one that shows it.
        let (in_popups, in_window) = by_window(&snap, |n| n.secure);
        let rule = self.frame_rule(&app.bundle_id);
        let (popup_frames, frames) = by_window(&snap, |n| is_frame(&snap, n));
        // (`None`: there may be frames nobody knows of, so no picture.)
        let frames = if rule.is_some() && snap.truncated && shooter.is_some() {
            anycu_ax::inner_frames(&win).map(|more| [frames, more].concat())
        } else {
            Some(frames)
        };
        let held = |frames: &[Element]| match &rule {
            Some(rule) => anycu_ax::held_places(frames, rule),
            None => Some(vec![]),
        };
        let covers = |ids: &[u32], fields: &[Element], frames: &[Element]| {
            let mut all = anycu_ax::secure_places(pid, ids, fields)?;
            all.extend(held(frames)?);
            Some(all)
        };
        let mut shot = None;
        if let Some((take, bare)) = shooter {
            anycu_ax::settle_left(&win, &snap);
            let places = || covers(&drawn, &in_window, frames.as_deref()?);
            let first = take
                .join()
                .unwrap_or_else(|_| Err(anycu_capture::CaptureError::Failed("no answer".into())));
            let taken = match first {
                Err(e) => Err(e.to_string()),
                // Nothing to cover before or after: the picture is as good as it is.
                Ok(p) if bare && !moved && !waited && no_fields(places()) => Ok((p, vec![])),
                // Taken again: also when the window moved while it was captured, or the tree was
                // read again after a wait, so it shows what the tree describes.
                Ok(_) => steady(places, || {
                    anycu_capture::take(wid, group_frame(&win), opts).map_err(|e| e.to_string())
                }),
            };
            match taken.and_then(|(p, fields)| p.encode(&fields).map_err(|e| e.to_string())) {
                Ok(s) => shot = Some(s),
                Err(e) => notes.push(format!("No screenshot: {e}.")),
            }
        }
        // An open menu or pop-over is a window of its own above the app's window.
        let mut popups = Vec::new();
        if shot.is_some()
            && (!menus.is_empty()
                || snap
                    .nodes
                    .iter()
                    .any(|n| matches!(n.role.as_str(), "AXMenu" | "AXPopover")))
        {
            // Only pop-up windows showing the agent's own menus and pop-overs (frames
            // that match): the app's other windows (the user's) may show their own, also
            // over the agent's window. No frame known: no pop-up images.
            let frames: Vec<CGRect> = snap
                .nodes
                .iter()
                .filter(|n| matches!(n.role.as_str(), "AXMenu" | "AXPopover"))
                .filter_map(|n| n.frame)
                .chain(menus.iter().filter_map(frame_of))
                .collect();
            for p in anycu_capture::popup_windows(pid, &frames)
                .into_iter()
                .filter(|p| *p != wid)
                .take(2)
            {
                let taken = steady(
                    || covers(&[p], &in_popups, &popup_frames),
                    || anycu_capture::take(p, None, opts).map_err(|e| e.to_string()),
                );
                match taken.and_then(|(p, fields)| p.encode(&fields).map_err(|e| e.to_string())) {
                    Ok(s) => popups.push(s),
                    Err(e) => notes.push(format!("No image of an open menu or pop-over: {e}.")),
                }
            }
            if !popups.is_empty() {
                notes.push(format!(
                    "{} open menu or pop-over image{} follow{} the window's screenshot (their own windows, on top of it).",
                    popups.len(),
                    if popups.len() > 1 { "s" } else { "" },
                    if popups.len() > 1 { "" } else { "s" }
                ));
            }
        }
        trace("get_app_state with screenshot", started);
        let mut context = Vec::new();
        // The menu bar's menus (their commands: find with menu; run one: click with menu).
        if !windowless && let Some(bar) = Element::application(pid).element_attr("AXMenuBar") {
            let names: Vec<String> = menu_children(&bar)
                .iter()
                .filter_map(|m| m.str_attr("AXTitle"))
                .filter(|t| !t.trim().is_empty())
                .collect();
            if !names.is_empty() {
                context.push(format!(
                    "Menus: {} (find with menu=\"Edit\" lists one; click with menu=\"Edit > Copy\" runs a command)",
                    names.join(", ")
                ));
            }
        }
        if files::is_finder(&app.bundle_id) && !windowless {
            let t = Instant::now();
            context.extend(finder_context(&snap, &title));
            trace("finder context", t);
        }
        let snap_id = self.inner.seq.fetch_add(1, Ordering::Relaxed);
        let tree = snap.render();
        let rows = snap.rows();
        gone.retain(|id, _| snap.get(*id).is_none());
        let state = AppState {
            app: app.clone(),
            window: WindowInfo {
                id: wid,
                title,
                // What the screenshot covers (the window plus any attached sheet).
                frame: shot.as_ref().map(|s| s.frame).unwrap_or(frame).into(),
            },
            snapshot: snap_id,
            tree,
            rows,
            screenshot: shot.clone(),
            popups,
            context,
            notes,
            elapsed: started.elapsed(),
        };
        let title_now = state.window.title.clone();
        // shortcut: a touch during this read is forgotten too; fine while the read is
        // short, tighten if an app's read takes seconds.
        self.inner.touched.lock().unwrap().remove(&wid);
        self.watch_touch();
        self.inner.ctx.lock().unwrap().insert(
            key.clone(),
            Ctx {
                parent,
                snap,
                snap_id,
                refs,
                gone,
                shot: shot.map(|s| (s.frame, s.scale)),
                group: frame,
                panel_field,
                web: kind != WebKind::None && !remote,
                woken: awake.is_some().then(Instant::now),
                remote,
                agent_focus,
                agent_unfocused,
                chromium: kind == WebKind::Chromium && !remote,
                folder_hint,
                ..Ctx::bare(key, app, pid, win, wid, title_now)
            },
        );
        Ok(state)
    }
}

/// Takes a picture with the places to cover in it (password fields, frames the caller withholds),
/// read before and after: where they are in the picture is known only if they didn't move meanwhile. Tries twice; `Err`
/// says why there is no picture. For every picture an agent gets.
pub fn steady<P>(
    mut places: impl FnMut() -> Option<Vec<CGRect>>,
    mut take: impl FnMut() -> std::result::Result<P, String>,
) -> std::result::Result<(P, Vec<CGRect>), String> {
    for _ in 0..2 {
        let Some(before) = places() else { continue };
        let picture = take()?;
        if places().as_ref() == Some(&before) {
            return Ok((picture, before));
        }
    }
    Err("AnyCU couldn't tell where everything it covers is (password fields, frames that are not read), so it was not sent".into())
}

fn no_fields(places: Option<Vec<CGRect>>) -> bool {
    places.is_some_and(|p| p.is_empty())
}

/// Whether `n` is a frame inside a page, read or withheld.
pub(super) fn is_frame(snap: &Snapshot, n: &Node) -> bool {
    // (A withheld one is an "AXFrame" in a read.)
    n.role == "AXFrame"
        || n.role == "AXWebArea"
            && std::iter::successors(snap.parent_of(n), |n| snap.parent_of(n))
                .any(|p| p.role == "AXWebArea")
}

/// The elements of a read that `pick` accepts: those in its open menus and pop-overs, which are
/// windows of their own, and the others.
fn by_window(snap: &Snapshot, pick: impl Fn(&Node) -> bool) -> (Vec<Element>, Vec<Element>) {
    let popup = |n: &Node| matches!(n.role.as_str(), "AXMenu" | "AXPopover");
    let (inside, others): (Vec<&Node>, Vec<&Node>) =
        snap.nodes.iter().filter(|n| pick(n)).partition(|n| {
            std::iter::successors(Some(*n), |n| snap.nodes.get(n.parent? as usize)).any(popup)
        });
    let els = |l: Vec<&Node>| l.into_iter().map(|n| n.element.clone()).collect();
    (els(inside), els(others))
}

/// An app-level menu that is actually open (shown on screen with items):
/// apps keep closed menus around as elements too.
pub(super) fn is_open_menu(k: &Element) -> bool {
    k.str_attr("AXRole").as_deref() == Some("AXMenu")
        && frame_of(k).is_some_and(|f| f.size.width > 2.0 && f.size.height > 2.0)
        && k.count("AXChildren").unwrap_or(0) > 0
}

/// Reads a window, plus any menu the app has open (a context menu, a web
/// page's pop-up options): those belong to the app, not the window, but they
/// are what the agent must see and click next.
pub(super) fn capture(
    pid: i32,
    win: &Element,
    limits: Limits,
    agent_menus: &[Element],
) -> Snapshot {
    let mut snap = Snapshot::capture(win, limits.clone());
    for m in open_menus(pid)
        .into_iter()
        .filter(|m| agent_menus.iter().any(|a| a.same(m)))
        .take(3)
    {
        snap.append_under_root(Snapshot::capture(
            &m,
            Limits {
                max_nodes: 300,
                ..limits.clone()
            },
        ));
    }
    snap
}

/// App-specific identity: a Finder file list is the list *of a folder*, so
/// its ref doesn't survive the window going to another folder.
pub(super) fn annotate(bundle: &str, win: &Element, snap: &mut Snapshot) {
    if !files::is_finder(bundle) {
        return;
    }
    let title = win.str_attr("AXTitle").unwrap_or_default();
    let folder = files::folder(snap, &title);
    let known = folder.is_some();
    if let Some(list) = files::file_list(snap).map(|l| l.pos as usize)
        && let Some(n) = snap.nodes.get_mut(list)
    {
        n.url = Some(folder.unwrap_or_else(|| format!("(unknown folder: {title})")));
        // Its long list, or a section of it, counts files only.
        for n in &mut snap.nodes[list..] {
            if known && (n.pos as usize == list || n.parent == Some(list as u32)) {
                n.rows = n.rows.map(|w| without_blanks(w, blank_ends(&n.element)));
            }
        }
    }
}

/// Context lines for a Finder window: folder, drive, view, selection.
fn finder_context(snap: &Snapshot, title: &str) -> Vec<String> {
    let mut out = Vec::new();
    let folder = files::folder(snap, title);
    let list = files::file_list(snap);
    let count = list.and_then(|l| {
        let files = |el: &Element, attr| {
            let (lead, tail) = blank_ends(el);
            el.count(attr).map(|n| n.saturating_sub(lead + tail))
        };
        l.rows
            .map(|w| w.total)
            .or_else(|| files(&l.element, "AXRows"))
            .or_else(|| {
                // An icon view's children are its sections; the items are theirs.
                let mut sections = l.element.elements_attr("AXChildren");
                sections.retain(|s| s.str_attr("AXSubrole").as_deref() == Some("AXSectionList"));
                match sections[..] {
                    [] => l.element.count("AXChildren"),
                    _ => sections.iter().map(|s| files(s, "AXChildren")).sum(),
                }
            })
    });
    if let Some(f) = &folder {
        out.push(format!(
            "Folder: {f} (on {}){}{}",
            files::volume_name(std::path::Path::new(f)),
            files::view_mode(snap)
                .map(|v| format!(" · {v}"))
                .unwrap_or_default(),
            count
                .map(|n| format!(" · {}", counted(n, "item")))
                .unwrap_or_default()
        ));
    }
    if let Some(sel) = files::selection(snap) {
        if sel.is_empty() {
            out.push("Selected: nothing".into());
        } else {
            out.push(format!(
                "Selected: {}: {}",
                counted(sel.len(), "item"),
                files::names(&sel, 12)
            ));
        }
    }
    out
}

#[test]
fn a_frame_in_a_page_is_found_and_the_page_itself_is_none() {
    let mut nodes = vec![];
    // (role, parent)
    for (i, (role, parent)) in [
        ("AXWindow", None),
        ("AXWebArea", Some(0)),
        ("AXGroup", Some(1)),
        ("AXWebArea", Some(2)),
        ("AXFrame", Some(1)),
        ("AXPopover", Some(0)),
        ("AXWebArea", Some(5)),
        ("AXFrame", Some(6)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut n = crate::test_node(role, None);
        (n.pos, n.index, n.parent) = (i as u32, i as u32, parent);
        nodes.push(n);
    }
    let mut snap = Snapshot::from_nodes(vec![]);
    snap.nodes = nodes;
    let found: Vec<u32> = snap
        .nodes
        .iter()
        .filter(|n| is_frame(&snap, n))
        .map(|n| n.pos)
        .collect();
    assert_eq!(found, [3, 4, 7]);
    let pages: Vec<u32> = windows::top_nodes(&snap).map(|n| n.pos).collect();
    assert_eq!(pages, [1, 6]);
    // The pop-over's is covered in the pop-over's own picture.
    let (popup, window) = by_window(&snap, |n| is_frame(&snap, n));
    assert_eq!((popup.len(), window.len()), (1, 2));
}

#[test]
fn a_picture_goes_out_only_with_the_places_of_its_password_fields() {
    let at = |x: f64| CGRect {
        origin: CGPoint { x, y: 0.0 },
        ..Default::default()
    };
    // What `places` answers one after the other; what comes out, and how many pictures it took.
    let run = |answers: Vec<Option<Vec<CGRect>>>| {
        let (mut answers, mut taken) = (answers.into_iter(), 0);
        let r = steady(
            || answers.next().unwrap(),
            || {
                taken += 1;
                Ok(taken)
            },
        );
        (r.ok(), taken)
    };
    let (none, one, moved) = (Some(vec![]), Some(vec![at(1.0)]), Some(vec![at(2.0)]));
    assert_eq!(run(vec![none.clone(), none]), (Some((1, vec![])), 1));
    assert_eq!(
        run(vec![one.clone(), one.clone()]),
        (Some((1, vec![at(1.0)])), 1)
    );
    // The field moved while the picture was taken: once more, then not at all.
    assert_eq!(
        run(vec![
            one.clone(),
            moved.clone(),
            moved.clone(),
            moved.clone()
        ]),
        (Some((2, vec![at(2.0)])), 2)
    );
    assert_eq!(
        run(vec![one.clone(), moved.clone(), one.clone(), moved]),
        (None, 2)
    );
    // Places that can't be read: no picture.
    assert_eq!(run(vec![None, None]), (None, 0));
    assert_eq!(run(vec![one.clone(), None, one, None]), (None, 2));
    assert_eq!(
        steady(|| Some(vec![]), || Err::<(), _>("no".into())),
        Err("no".into())
    );
}
