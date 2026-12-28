//! Pointer actions: what a target is, click, scroll, drag and the checks that a point is visible and on top.

use super::*;

impl Engine {
    /// Describes what `target` points at, without acting. For policy checks.
    pub fn target_info(&self, query: &str, target: Target) -> Result<TargetInfo> {
        self.with_ctx(query, |c| {
            let (index, node) = match target {
                Target::Element(i) => {
                    let n = self.resolve(c, i)?;
                    (Some(n.index), n)
                }
                Target::Point { x, y } => {
                    let p = to_screen(c, x, y);
                    if let Some(n) = remote_at(c, p)? {
                        let index = (n.index != u32::MAX).then_some(n.index);
                        return Ok(describe(c, index, &n));
                    }
                    match hit_in_window(c, p)? {
                        Some(n) => (None, n),
                        None => {
                            return Ok(TargetInfo {
                                app: c.app.name.clone(),
                                bundle_id: c.app.bundle_id.clone(),
                                index: None,
                                role: "unknown".into(),
                                label: String::new(),
                                secure: false,
                                effect: None,
                                in_web: false,
                                paste: false,
                                document: None,
                            });
                        }
                    }
                }
            };
            let mut info = describe(c, index, &node);
            if files::is_finder(&c.app.bundle_id) && node.role == "AXMenuItem" {
                info.effect = self.menu_effect_of(c, &node);
                if let Some(e) = info.effect.as_mut()
                    && e.from_clipboard
                    && self.clipboard_is_agents()
                {
                    e.from_clipboard = false;
                }
            }
            Ok(info)
        })
    }

    /// What pressing `key` would do to files (Finder), for policy checks.
    pub fn key_effect(&self, query: &str, key: &str) -> Option<Effect> {
        let combo = KeyCombo::parse(key).ok()?;
        self.with_ctx(query, |c| {
            if !files::is_finder(&c.app.bundle_id) {
                return Ok(None);
            }
            let sel = files::selection(&c.snap).unwrap_or_default();
            let folder = window_folder(c);
            let mut e = files::key_effect(combo.flags, combo.key, &sel, folder.as_deref());
            if let Some(e) = e.as_mut()
                && e.from_clipboard
                && self.clipboard_is_agents()
            {
                e.from_clipboard = false;
            }
            Ok(e)
        })
        .ok()
        .flatten()
    }

    /// What dragging `from` onto `to` would do to files (Finder).
    pub fn drag_effect(&self, query: &str, from: Target, to: Target) -> Option<Effect> {
        self.with_ctx(query, |c| {
            if !files::is_finder(&c.app.bundle_id) {
                return Ok(None);
            }
            let start = match from {
                Target::Element(i) => Some(self.resolve(c, i)?),
                Target::Point { x, y } => {
                    let p = to_screen(c, x, y);
                    Element::application(c.pid)
                        .element_at(p.x, p.y)
                        .and_then(|e| row_of(&e))
                        .and_then(|r| anycu_ax::read_node(&r))
                }
            };
            let Some(start) = start else { return Ok(None) };
            let Some(row) = row_of(&start.element) else {
                return Ok(None);
            };
            let selected = row.bool_attr("AXSelected") == Some(true);
            let items = if selected {
                files::selection(&c.snap).unwrap_or_default()
            } else {
                files::item_path(&row).into_iter().collect()
            };
            if items.is_empty() {
                return Ok(None);
            }
            let end = match to {
                Target::Element(i) => Some(self.resolve(c, i)?.element),
                Target::Point { x, y } => {
                    let p = to_screen(c, x, y);
                    Element::application(c.pid).element_at(p.x, p.y)
                }
            };
            let dest = end.and_then(|e| drop_folder(c, &e));
            Ok(dest.map(|d| files::drop_effect(items, d)))
        })
        .ok()
        .flatten()
    }

    /// The element keys with no named target would go to (what the policy
    /// checks for `press_key`, and `type_text`/`paste` without an index): the
    /// app's focused element, except where the agent's keys go to the field
    /// it last used instead. That is the field it filled through
    /// Accessibility (the page's focus isn't there yet; keys put it there),
    /// and, in the app the user has in front, the agent's own field in its
    /// window (the app's focus is the user's). The engine checks again,
    /// right before the keys, that they go to what this returned
    /// (`Approved::focus`).
    pub fn focused_info(&self, query: &str) -> Result<Option<TargetInfo>> {
        self.with_ctx(query, |c| {
            let el = keys_target(c);
            if let Some(e) = el.as_ref().filter(|e| coexist::in_window(e, &c.window)) {
                not_held(c, e)?;
            }
            Ok(el
                .and_then(|e| anycu_ax::read_node(&e))
                .map(|n| describe(c, None, &n)))
        })
    }

    /// Click an element or pixel. Left single clicks on pressable elements use
    /// `AXPress`; list rows get a real click whose resulting selection is
    /// checked (and fixed through Accessibility if the app ignored it);
    /// everything else is a background SkyLight click at a point where the
    /// element is visible and on top. A non-zero `hold` keeps the button down
    /// that long, so it is always a pointer click (Accessibility can't hold).
    #[allow(clippy::too_many_arguments)]
    pub fn click(
        &self,
        query: &str,
        target: Target,
        button: MouseButton,
        count: u8,
        flags: u64,
        hold: Duration,
        expect: Option<&str>,
        approved: &Approved,
    ) -> Result<Outcome> {
        let held = !hold.is_zero();
        let no_hold = || {
            EngineError::NotActionable(
                "That control is in a system panel, which takes clicks only through Accessibility, and those can't be held. Nothing was done.".into(),
            )
        };
        self.with_ctx(query, |c| {
            self.before_menu(c, button, target)?;
            let (point, label, target_node) = match target {
                Target::Element(i) => {
                    let n = self.resolve(c, i)?;
                    check_expect(&n, expect)?;
                    let label = node_label(&n);
                    let before = self.probe_page(c, Some(&n));
                    // Space a repeated single click out before borrowing the
                    // user's focus, so the wait doesn't hold it.
                    if button == MouseButton::Left
                        && let Some(at) = n.center()
                    {
                        skylight::wait_click_spacing(c.pid, at, count);
                    }
                    self.begin(c, Some(&n))?;
                    if remote::is_remote(c.pid, &n.element) {
                        if held {
                            return Err(no_hold());
                        }
                        if flags != 0 {
                            return Err(EngineError::NotActionable(remote::no_route(
                                "modifier click",
                            )));
                        }
                        let done = remote::click(&n.element, button == MouseButton::Right, count)
                            .map_err(EngineError::NotActionable)?;
                        if is_text_role(&n.role) && !done.starts_with("Selected") {
                            c.panel_field = Some(n.element.clone());
                        }
                        let did = format!("{done} [{}] {label}", n.index);
                        return self.finish(c, did, &before, Some(&n), Wait::Sync, vec![]);
                    }
                    // A menu command is checked again right before it is pressed (what it would
                    // do, whose clipboard): a held click would go around that.
                    if held && (n.role == "AXMenuItem" || is_paste_item(&n)) {
                        return Err(EngineError::NotActionable(
                            "A menu command can't be held. Nothing was done; click it without duration.".into(),
                        ));
                    }
                    if button == MouseButton::Left && count == 2 && flags == 0 && files::is_finder(&c.app.bundle_id) {
                        let item = row_of(&n.element).unwrap_or_else(|| n.element.clone());
                        c.opening = files::item_path(&item).filter(|p| files::is_dir(p));
                    }
                    if n.role == "AXRow" && button == MouseButton::Left && !c.web && !held {
                        return self.click_row(c, n, count, flags, before);
                    }
                    // In web content a text field needs a real click to take keys, and
                    // a link needs one to navigate: Chromium treats AXPress on a link
                    // as focus plus a click without a user gesture, so new-tab links
                    // and pages that listen for mouse/pointer events don't follow it.
                    let web_real = c.web
                        && (is_text_role(&n.role) || matches!(n.role.as_str(), "AXLink" | "AXButton"))
                        && anycu_ax::in_web(&n.element);
                    let actions = n.element.action_names();
                    // Where a real click would take the user to the agent's desktop (`borrow_key` refuses
                    // it), a button or link is pressed through Accessibility, and the result says so.
                    let pressed_instead = web_real
                        && !is_text_role(&n.role)
                        && typing::would_move_user(c)
                        && unseen::takes_input(c).is_ok();
                    if button == MouseButton::Left
                        && count == 1
                        && flags == 0
                        && !held
                        && (!(web_real && n.frame.is_some()) || pressed_instead)
                        && actions.iter().any(|a| a == "AXPress")
                    {
                        // A Finder command: what it would do now must be what was checked.
                        let effect = (files::is_finder(&c.app.bundle_id) && n.role == "AXMenuItem")
                            .then(|| self.menu_effect_of(c, &n))
                            .flatten();
                        check_same_effect(&approved.effect, &effect)?;
                        self.paste_still_agents(c, approved, is_paste_item(&n))?;
                        let copy = is_copy_item(&n).then(|| self.clip_begin());
                        let slow = perform_noting(&n.element, "AXPress")?;
                        let wait = if c.web { Wait::Nav } else { Wait::Sync };
                        let did = format!("Pressed [{}] {label}", n.index);
                        let mut extra: Vec<String> = slow.into_iter().collect();
                        if pressed_instead {
                            extra.push(format!(
                                "Pressed through Accessibility, not with a pointer click: the user is in another {} window, and yours is on a desktop that isn't showing. A page that waits for a real mouse click doesn't react to this.",
                                c.app.name
                            ));
                        }
                        extra.extend(effect.as_ref().map(verify_effect).unwrap_or_default());
                        extra.extend(effect.as_ref().and_then(|e| auto_selection_note(c, e)));
                        if let Some(cand) = copy {
                            extra.extend(self.clip_end(cand));
                        }
                        return self.finish(c, did, &before, Some(&n), wait, extra);
                    }
                    if button == MouseButton::Right
                        && count == 1
                        && flags == 0
                        && !held
                        && actions.iter().any(|a| a == "AXShowMenu")
                    {
                        let slow = perform_noting(&n.element, "AXShowMenu")?;
                        let did = format!("Opened the menu of [{}] {label}", n.index);
                        return self.finish(c, did, &before, Some(&n), Wait::Sync, slow.into_iter().collect());
                    }
                    let p = self.visible_point(c, &n).map_err(|e| match e {
                        EngineError::NotActionable(m) | EngineError::Covered(m) if held => EngineError::NotActionable(
                            format!("A held click needs the element visible and on top. {m}"),
                        ),
                        e => e,
                    })?;
                    (p, format!("[{}] {label}", n.index), Some(n))
                }
                Target::Point { x, y } => {
                    self.check_untouched(c)?;
                    let p = to_screen(c, x, y);
                    if let Some(n) = remote_at(c, p)? {
                        if held {
                            return Err(no_hold());
                        }
                        same_pixel_target(c, &approved.target, Some(&n), x, y)?;
                        self.paste_still_agents(c, approved, is_paste_item(&n))?;
                        let before = self.probe(c, Some(&n));
                        self.begin(c, Some(&n))?;
                        let done = remote::click(&n.element, button == MouseButton::Right, count)
                            .map_err(EngineError::NotActionable)?;
                        if is_text_role(&n.role) && !done.starts_with("Selected") {
                            c.panel_field = Some(n.element.clone());
                        }
                        let at = if n.index == u32::MAX {
                            String::new()
                        } else {
                            format!("[{}] ", n.index)
                        };
                        let did = format!(
                            "{done} {at}{} at ({x:.0}, {y:.0}) (through Accessibility: this is a system panel)",
                            node_label(&n)
                        );
                        return self.finish(c, did, &before, Some(&n), Wait::Sync, vec![]);
                    }
                    // What is under the pixel in the agent's own window (the user's
                    // window may cover it), and it must be what was checked.
                    let hit = hit_in_window(c, p)?;
                    same_pixel_target(c, &approved.target, hit.as_ref(), x, y)?;
                    self.paste_still_agents(c, approved, hit.as_ref().is_some_and(is_paste_item))?;
                    let what = hit
                        .as_ref()
                        .map(|h| format!(" ({})", short_line(h)))
                        .unwrap_or_default();
                    (p, format!("({x:.0}, {y:.0}){what}"), hit)
                }
            };
            if c.remote {
                // Somewhere in a system panel with nothing pressable under it.
                return Err(EngineError::NotActionable(remote::no_route("click")));
            }
            let before = self.probe_page(c, target_node.as_ref());
            if button == MouseButton::Left {
                skylight::wait_click_spacing(c.pid, point, count);
            }
            self.begin(c, target_node.as_ref())?;
            self.pixel(c, |pid, wid, origin| {
                skylight::click_with(pid, wid, point, origin, button, count, flags, hold)
            })?;
            self.release_focus(c);
            let what = match (button, count) {
                (MouseButton::Right, _) => "Right-clicked",
                (_, 2) => "Double-clicked",
                (_, 3) => "Triple-clicked",
                _ => "Clicked",
            };
            let mods = flag_names(flags);
            let mut did = if mods.is_empty() {
                format!("{what} {label}")
            } else {
                format!("{mods}-{} {label}", what.to_lowercase())
            };
            if held {
                did.push_str(&format!(", holding the button down {:.1} s before releasing it", hold.as_secs_f64()));
            }
            let wait = if c.web { Wait::Nav } else { Wait::Async };
            self.finish(c, did, &before, target_node.as_ref(), wait, vec![])
        })
    }

    /// A click on a native list row: a real click (so the app reacts as it
    /// would to the user), then the selection is checked. A plain click must
    /// leave exactly that row selected and a ⌘-click must toggle it; when
    /// the app didn't (a background window, an already-selected row), the
    /// selection is set through Accessibility and that is reported.
    fn click_row(
        &self,
        c: &mut Ctx,
        n: Node,
        count: u8,
        flags: u64,
        before: Probe,
    ) -> Result<Outcome> {
        use anycu_sys::{kCGEventFlagMaskCommand as CMD, kCGEventFlagMaskShift as SHIFT};
        let list = collection_of(&n.element);
        let sel_attr = list
            .as_ref()
            .map(|l| selection_attr(l))
            .unwrap_or("AXSelectedRows");
        let was: Vec<Element> = list
            .as_ref()
            .map(|l| l.elements_attr(sel_attr))
            .unwrap_or_default();
        let p = self.visible_point(c, &n)?;
        self.pixel(c, |pid, wid, origin| {
            skylight::click_with(
                pid,
                wid,
                p,
                origin,
                MouseButton::Left,
                count,
                flags,
                Duration::ZERO,
            )
        })?;
        self.release_focus(c);
        let label = node_label(&n);
        let mut extra = Vec::new();
        if let Some(list) = &list
            && count == 1
            && (flags == 0 || flags == CMD)
            && flags & SHIFT == 0
        {
            let want: Vec<Element> = if flags == CMD {
                if was.iter().any(|e| e.same(&n.element)) {
                    was.iter()
                        .filter(|e| !e.same(&n.element))
                        .cloned()
                        .collect()
                } else {
                    let mut w = was.clone();
                    w.push(n.element.clone());
                    w
                }
            } else {
                vec![n.element.clone()]
            };
            let deadline = Instant::now() + Duration::from_millis(400);
            let mut now = list.elements_attr(sel_attr);
            while !same_set(&now, &want) && Instant::now() < deadline {
                sleep(Duration::from_millis(20));
                now = list.elements_attr(sel_attr);
            }
            if !same_set(&now, &want) {
                let fixed = list.set_elements(sel_attr, &want).is_ok() && {
                    sleep(Duration::from_millis(30));
                    same_set(&list.elements_attr(sel_attr), &want)
                };
                extra.push(if fixed {
                    "The click alone didn't give the expected selection, so AnyCU set it through Accessibility.".to_string()
                } else {
                    "Warning: the selection is not what this click should give; check it before going on.".to_string()
                });
            }
        }
        let what = match count {
            2 => "Double-clicked",
            3 => "Triple-clicked",
            _ => "Clicked",
        };
        let mods = flag_names(flags);
        let did = if mods.is_empty() {
            format!("{what} [{}] {label}", n.index)
        } else {
            format!("{mods}-{} [{}] {label}", what.to_lowercase(), n.index)
        };
        let wait = if count >= 2 { Wait::Nav } else { Wait::Async };
        self.finish(c, did, &before, Some(&n), wait, extra)
    }

    /// The point to send a pointer event to for `n`: its live centre, after
    /// scrolling it into view if needed, and only if it is on top there. (A control that shows
    /// only under the pointer stays covered: a `mouseMoved` posted to a background Chrome window
    /// never reaches its page.)
    pub(super) fn visible_point(&self, c: &mut Ctx, n: &Node) -> Result<CGPoint> {
        let t0 = Instant::now();
        let r = self.visible_point_inner(c, n);
        trace("visible_point", t0);
        r
    }

    fn visible_point_inner(&self, c: &mut Ctx, n: &Node) -> Result<CGPoint> {
        let no_pos = || {
            EngineError::NotActionable(format!(
                "[{}] {} has no position on screen; try another element.",
                n.index,
                node_label(n)
            ))
        };
        // (Before the element is scrolled into view: that would be done for nothing.)
        unseen::takes_input(c)?;
        let mut p = n.element_center().ok_or_else(no_pos)?;
        if !shown(c, &n.element, p) {
            // The element's own scroll action first; an app can accept it and do nothing
            // (Finder, for a row far down a long list), so the list's scroll bar is next.
            for by_bar in [false, true] {
                scroll_into_view(&n.element, by_bar);
                let deadline = Instant::now() + Duration::from_millis(600);
                loop {
                    sleep(Duration::from_millis(40));
                    p = n.element_center().ok_or_else(no_pos)?;
                    if shown(c, &n.element, p) || Instant::now() > deadline {
                        break;
                    }
                }
                if shown(c, &n.element, p) {
                    break;
                }
            }
            if !shown(c, &n.element, p) {
                return Err(EngineError::NotActionable(format!(
                    "[{}] {} is outside the visible part of the window and couldn't be scrolled into view. Nothing was done. Scroll to it first (scroll with the list's element_index), then call get_app_state.",
                    n.index,
                    node_label(n)
                )));
            }
            // No hit test reaches a window that isn't showing: `on_top` then looks the point up in
            // the latest read, which has to be of the page as it is scrolled now.
            if c.unseen() {
                self.refresh(c);
            }
        }
        on_top(c, n, p)?;
        Ok(p)
    }

    /// Runs a SkyLight pointer action with the window made key (no raise).
    pub(super) fn pixel(
        &self,
        c: &mut Ctx,
        f: impl FnOnce(i32, u32, CGPoint) -> std::result::Result<(), input::InputError>,
    ) -> Result<()> {
        if c.wid == 0 {
            return Err(EngineError::Unsupported(
                "This window cannot receive background clicks.".into(),
            ));
        }
        let origin = window_frame(&c.window)
            .map(|r| r.origin)
            .unwrap_or_default();
        let _guard = self.inner.input.lock().unwrap();
        self.borrow_key(c)?;
        self.clear_before_post(c, None)?;
        // Counted as sent even if posting fails part-way (a drag's first events).
        c.sent
            .push("a pointer event (click, drag or scroll)".into());
        f(c.pid, c.wid, origin).map_err(|e| EngineError::Input(e.to_string()))
    }

    /// Scrolls at an element, a pixel, or the window centre. `pages` is in
    /// window heights (or widths for left/right).
    pub fn scroll(
        &self,
        query: &str,
        target: Option<Target>,
        direction: &str,
        pages: f64,
    ) -> Result<Outcome> {
        self.scroll_from(query, target, None, direction, pages)
    }

    /// The screen point a scroll at `target` goes to (`None`: the window's centre). For
    /// scrolling the same place again after the element there has been replaced.
    pub fn scroll_point(&self, query: &str, target: Option<Target>) -> Result<Option<(f64, f64)>> {
        self.with_ctx(query, |c| {
            Ok(match target {
                Some(Target::Element(i)) => {
                    let n = self.resolve(c, i)?;
                    n.element_center()
                        .filter(|p| shown(c, &n.element, *p))
                        .map(|p| (p.x, p.y))
                }
                Some(Target::Point { x, y }) => {
                    let p = to_screen(c, x, y);
                    Some((p.x, p.y))
                }
                None => None,
            })
        })
    }

    /// `scroll`, with `at` (a screen point from `scroll_point`) used when no target is
    /// given.
    pub fn scroll_from(
        &self,
        query: &str,
        target: Option<Target>,
        at: Option<(f64, f64)>,
        direction: &str,
        pages: f64,
    ) -> Result<Outcome> {
        self.with_ctx(query, |c| {
            unseen::takes_input(c)?;
            if c.unseen() {
                return Err(EngineError::NotActionable(unseen::no_scroll(&c.app.name)));
            }
            let frame =
                window_frame(&c.window).ok_or_else(|| EngineError::NoWindow(c.app.name.clone()))?;
            let pages = if pages.is_finite() && pages > 0.0 {
                pages.min(20.0)
            } else {
                1.0
            };
            let mut node = None;
            let (at, panel) = match target {
                Some(Target::Element(i)) => {
                    let n = self.resolve(c, i)?;
                    let at = n
                        .element_center()
                        .filter(|p| shown(c, &n.element, *p))
                        .unwrap_or(center(frame));
                    let el = remote::is_remote(c.pid, &n.element).then(|| n.element.clone());
                    node = Some(n);
                    (at, el)
                }
                Some(Target::Point { x, y }) => {
                    self.check_untouched(c)?;
                    let p = to_screen(c, x, y);
                    hit_in_window(c, p)?;
                    (p, remote_at(c, p)?.map(|n| n.element))
                }
                None => {
                    let p = at.map(|(x, y)| CGPoint { x, y }).unwrap_or(center(frame));
                    // (No place was named: over a withheld frame it still scrolls.)
                    (p, remote_at(c, p).unwrap_or(None).map(|n| n.element))
                }
            };
            let before = self.probe(c, node.as_ref());
            self.begin_with(c, node.as_ref(), true, true)?;
            if let Some(el) = panel {
                let dir = direction.to_lowercase();
                let done = remote::scroll(&el, &dir, pages).map_err(EngineError::NotActionable)?;
                return self.finish(c, done, &before, None, Wait::Sync, vec![]);
            }
            if c.remote {
                return Err(EngineError::NotActionable(remote::no_route("scroll")));
            }
            let (dx, dy) = match direction.to_lowercase().as_str() {
                "down" => (0, (frame.size.height * 0.8 * pages) as i32),
                "up" => (0, -(frame.size.height * 0.8 * pages) as i32),
                "right" => ((frame.size.width * 0.8 * pages) as i32, 0),
                "left" => (-(frame.size.width * 0.8 * pages) as i32, 0),
                d => {
                    return Err(EngineError::Unsupported(format!(
                        "Unknown direction \"{d}\"; use up, down, left or right."
                    )));
                }
            };
            let list = node.as_ref().and_then(|n| list_at(&n.element));
            let rows_before = list.as_ref().map(visible_range);
            self.pixel(c, |pid, wid, origin| {
                skylight::scroll(pid, wid, at, origin, dx, dy)
            })?;
            self.release_focus(c);
            let mut extra = Vec::new();
            if let Some(l) = &list {
                let deadline = Instant::now() + Duration::from_millis(400);
                let mut now = visible_range(l);
                while Some(now) == rows_before && Instant::now() < deadline {
                    sleep(Duration::from_millis(20));
                    now = visible_range(l);
                }
                if let (Some(a), Some(b), total) = now {
                    extra.push(format!("Rows {a}–{b} of {total} are visible now."));
                }
            }
            // Scrolling doesn't move the page's focus.
            let unfocused = c.agent_unfocused;
            let r = self.finish(
                c,
                format!("Scrolled {direction} {}", counted(pages, "page")),
                &before,
                None,
                Wait::Async,
                extra,
            );
            c.agent_unfocused = unfocused;
            r
        })
    }

    /// Drags from one target to another with the left button.
    pub fn drag(
        &self,
        query: &str,
        from: Target,
        to: Target,
        flags: u64,
        approved: &Approved,
    ) -> Result<Outcome> {
        let effect = self.drag_effect(query, from, to);
        check_same_effect(&approved.effect, &effect)?;
        if self.drag_is_click(query, from, to)? {
            return Err(EngineError::NotActionable(DRAG_IS_CLICK.into()));
        }
        self.with_ctx(query, |c| {
            if matches!(from, Target::Point { .. }) || matches!(to, Target::Point { .. }) {
                self.check_untouched(c)?;
            }
            // Finder files can't be dragged in the background (a drag session
            // follows the real mouse), and where they'd land isn't always
            // knowable: refuse before sending anything.
            if files::is_finder(&c.app.bundle_id) {
                let start = match from {
                    Target::Element(i) => Some(self.resolve(c, i)?.element),
                    Target::Point { x, y } => {
                        let p = to_screen(c, x, y);
                        Element::application(c.pid).element_at(p.x, p.y)
                    }
                };
                if start
                    .as_ref()
                    .and_then(row_of)
                    .and_then(|r| files::item_path(&r))
                    .is_some()
                {
                    return Err(EngineError::NotActionable(
                        "Finder doesn't take background drags of files (a drag follows the real mouse), so nothing was done. To move files: select them, press cmd+c, open the destination folder or drive (click it in the sidebar), then press cmd+option+v (Move Item Here); to copy, cmd+v.".into(),
                    ));
                }
            }
            let mut first = None;
            let mut resolve = |c: &mut Ctx, t: Target| -> Result<CGPoint> {
                match t {
                    Target::Element(i) => {
                        let n = self.resolve(c, i)?;
                        let p = self.visible_point(c, &n)?;
                        if first.is_none() {
                            first = Some(n);
                        }
                        Ok(p)
                    }
                    Target::Point { x, y } => Ok(to_screen(c, x, y)),
                }
            };
            let (a, b) = (resolve(c, from)?, resolve(c, to)?);
            // A drag from or to a pixel: what is there must be what was checked.
            if let Target::Point { x, y } = from {
                let hit = hit_in_window(c, a)?;
                same_pixel_target(c, &approved.target, hit.as_ref(), x, y)?;
            }
            if let Target::Point { x, y } = to {
                let hit = hit_in_window(c, b)?;
                same_pixel_target(c, &approved.end, hit.as_ref(), x, y)?;
            }
            if c.remote || remote_at(c, a)?.is_some() || remote_at(c, b)?.is_some() {
                return Err(EngineError::NotActionable(remote::no_route("drag")));
            }
            let before = self.probe(c, first.as_ref());
            // A drag often changes only what is drawn (a crop, a slider, a canvas), which
            // no element shows: the window's picture before and after tells those apart.
            let picture = |wid: u32| {
                let small = CaptureOptions { max_edge: 600, quality: 0.5 };
                anycu_capture::capture_window(wid, small).ok().map(|s| s.jpeg)
            };
            // (Of a window that isn't showing the picture stays the same whatever the drag did.)
            let seen = (!c.unseen()).then(|| picture(c.wid)).flatten();
            let drawn = |c: &Ctx, mut out: Outcome| {
                if out.status == Status::NoChange && seen.is_some() {
                    std::thread::sleep(Duration::from_millis(300));
                    if picture(c.wid) != seen {
                        out.status = Status::Changed;
                        out.text = "Dragged. No element changed, but what the window shows did: look at it (get_app_state) to see whether that is what you wanted.".into();
                    } else {
                        out.text = "Dragged, but nothing changed: no element and nothing the window shows. The drag had no effect; don't repeat it the same way.".into();
                    }
                }
                out
            };
            self.begin(c, first.as_ref())?;
            // Looking at the other end may have scrolled it into view, which can move this one.
            if let (Target::Element(_), Some(n)) = (from, &first) {
                still_there(n, a)?;
                on_top(c, n, a)?;
            }
            self.pixel(c, |pid, wid, origin| {
                skylight::drag_with(pid, wid, a, b, origin, flags)
            })?;
            self.release_focus(c);
            if let Some(e) = &effect {
                let (s, ok) = files::wait_started(e, Duration::from_millis(1500));
                if !ok {
                    return Err(EngineError::NotActionable(format!(
                        "The drag didn't {} (Finder doesn't take background drags of files: a drag follows the real mouse). {s} To move files: select them, press cmd+c, open the destination folder or drive (click it in the sidebar), then press cmd+option+v (Move Item Here).",
                        e.describe()
                    )));
                }
                let extra = verify_effect(e);
                let out = self.finish(c, "Dragged".into(), &before, first.as_ref(), Wait::Async, extra)?;
                return Ok(drawn(c, out));
            }
            let out = self.finish(c, "Dragged".into(), &before, first.as_ref(), Wait::Async, vec![])?;
            Ok(drawn(c, out))
        })
    }

    /// The element an action on `target` touches, when there is one.
    pub(super) fn target_element(&self, c: &mut Ctx, target: Target) -> Result<Option<Element>> {
        Ok(match target {
            Target::Element(i) => Some(self.resolve(c, i)?.element),
            Target::Point { x, y } => {
                let p = to_screen(c, x, y);
                hit_in_window(c, p)?.map(|n| n.element)
            }
        })
    }

    /// Whether a drag starts and ends on the same button, link or menu item, which is a click:
    /// callers refuse it with `DRAG_IS_CLICK` before asking anybody about it.
    pub fn drag_is_click(&self, query: &str, from: Target, to: Target) -> Result<bool> {
        self.with_ctx(query, |c| {
            let mut control = |t: Target| -> Result<Option<Element>> {
                Ok(self.target_element(c, t)?.and_then(|e| {
                    pressing(
                        std::iter::successors(Some(e), |e| e.element_attr("AXParent")).take(40),
                        |e| e.str_attr("AXRole").unwrap_or_default(),
                    )
                }))
            };
            let (a, b) = (control(from)?, control(to)?);
            Ok(a.zip(b).is_some_and(|(a, b)| a.same(&b)))
        })
    }

    /// The element a drag stays inside, when both its ends lie in one that a click could be meant
    /// for: the page may take such a drag as a click on it. An element without a name goes by the
    /// name of the end inside it. `None` for ends with nothing in common below the page, and
    /// where a drag has its own meaning (a slider, a text field). What it means to press the
    /// element is the caller's to judge.
    pub fn drag_inside(&self, query: &str, from: Target, to: Target) -> Result<Option<TargetInfo>> {
        self.with_ctx(query, |c| {
            let mut above = |t: Target| -> Result<Vec<Element>> {
                Ok(self
                    .target_element(c, t)?
                    .and_then(|e| {
                        below_surface(
                            std::iter::successors(Some(e), |e| e.element_attr("AXParent")).take(40),
                            |e| e.str_attr("AXRole").unwrap_or_default(),
                        )
                    })
                    .unwrap_or_default())
            };
            let (a, b) = (above(from)?, above(to)?);
            let Some((i, j)) = common(&a, &b, Element::same) else {
                return Ok(None);
            };
            let told = |e: &Element| anycu_ax::read_node(e).map(|n| describe(c, None, &n));
            // Not readable now: named like the end the drag starts on, never let through unnamed.
            let Some(mut info) = told(&a[i]).or_else(|| told(&a[0])) else {
                return Err(EngineError::NotActionable(
                    "What the drag stays inside couldn't be read. Nothing was done. Look again with get_app_state.".into(),
                ));
            };
            if info.label.is_empty() && (i == 0 || j == 0) {
                let end = if i == 0 { &b[0] } else { &a[0] };
                info.label = told(end).map(|t| t.label).unwrap_or_default();
            }
            Ok(Some(info))
        })
    }

    /// Lists the accessibility actions an element supports.
    pub fn element_actions(&self, query: &str, index: u32) -> Result<Vec<String>> {
        self.with_ctx(query, |c| {
            Ok(self.resolve(c, index)?.element.action_names())
        })
    }

    /// Performs a named accessibility action (`AXShowMenu`, `AXIncrement`,
    /// `AXDecrement`, `AXConfirm`, `AXCancel`, `AXRaise`, `AXPick`…).
    pub fn perform_action(
        &self,
        query: &str,
        index: u32,
        action: &str,
        expect: Option<&str>,
        approved: &Approved,
    ) -> Result<Outcome> {
        self.with_ctx(query, |c| {
            let want = normalize_action(action);
            let button = match want.eq_ignore_ascii_case("AXShowMenu") {
                true => MouseButton::Right,
                false => MouseButton::Left,
            };
            self.before_menu(c, button, Target::Element(index))?;
            let n = self.resolve(c, index)?;
            check_expect(&n, expect)?;
            let available = n.element.action_names();
            let found = available
                .iter()
                .find(|a| a.eq_ignore_ascii_case(&want))
                .cloned()
                .ok_or_else(|| {
                    EngineError::NotActionable(format!(
                        "[{index}] does not support {want}. It supports: {}.",
                        if available.is_empty() {
                            "nothing".to_string()
                        } else {
                            available.join(", ")
                        }
                    ))
                })?;
            let before = self.probe(c, Some(&n));
            self.begin(c, Some(&n))?;
            let effect = (found == "AXPress"
                && files::is_finder(&c.app.bundle_id)
                && n.role == "AXMenuItem")
                .then(|| self.menu_effect_of(c, &n))
                .flatten();
            check_same_effect(&approved.effect, &effect)?;
            if found == "AXConfirm" {
                same_terminal(
                    &c.app.bundle_id,
                    approved.terminal.as_ref(),
                    Some(&n.element),
                )?;
            }
            self.paste_still_agents(c, approved, is_paste_item(&n))?;
            let copy = (found == "AXPress" && is_copy_item(&n)).then(|| self.clip_begin());
            let slow = perform_noting(&n.element, &found)?;
            let mut extra: Vec<String> = slow.into_iter().collect();
            extra.extend(effect.as_ref().map(verify_effect).unwrap_or_default());
            extra.extend(effect.as_ref().and_then(|e| auto_selection_note(c, e)));
            if let Some(cand) = copy {
                extra.extend(self.clip_end(cand));
            }
            let did = format!("Performed {found} on [{}] {}", n.index, node_label(&n));
            self.finish(c, did, &before, Some(&n), Wait::Sync, extra)
        })
    }

    /// Screen point an action on `target` would hit (for showing the agent's
    /// cursor). `None` when unknown.
    pub fn point_of(&self, query: &str, target: Target) -> Option<CGPoint> {
        self.with_ctx(query, |c| {
            Ok(match target {
                Target::Element(i) => c
                    .snap
                    .get(i)
                    .or_else(|| c.extra.get(&i))
                    .and_then(|n| n.element_center()),
                Target::Point { x, y } => Some(to_screen(c, x, y)),
            })
        })
        .ok()
        .flatten()
    }
}

/// Whether `n` still shows what it showed, as `resolve` compares: itself, and the row it sits in.
pub(super) fn unchanged(n: &Node) -> bool {
    anycu_ax::read_node(&n.element).is_some_and(|now| now.key() == n.key())
        && (n.context.is_none() || anycu_ax::row_context(&n.element) == n.context)
}

/// Refuses unless `n` is `unchanged`, with `p` still its centre.
fn still_there(n: &Node, p: CGPoint) -> Result<()> {
    let in_place = n
        .element_center()
        .is_some_and(|q| (q.x - p.x).abs() < 2.0 && (q.y - p.y).abs() < 2.0);
    if in_place && unchanged(n) {
        return Ok(());
    }
    Err(EngineError::Stale(format!(
        "[{}] {} changed or moved while the pointer was brought to it. Nothing was done. Call get_app_state for a current element_index.",
        n.index,
        node_label(n)
    )))
}

/// What the app says is at screen point `p`. Chromium answers for a page at once from the boxes
/// of its tree, which know nothing of what is drawn on top (or with the element it last found
/// there), and asks the page meanwhile: only a later answer is the page's own. So on a page the
/// answer counts once it held still.
/// shortcut: a page too busy to answer within `HIT_STILL` is judged by the boxes; Accessibility
/// has no sign that its answer came.
fn hit_at(pid: i32, p: CGPoint) -> Option<Element> {
    let app = Element::application(pid);
    let first = app.element_at(p.x, p.y)?;
    // (Can't tell counts as a page.)
    if anycu_ax::web_ancestry(&first) == Some(false)
        && first.str_attr("AXRole").as_deref() != Some("AXWebArea")
    {
        return Some(first);
    }
    let same = |a: &Option<Element>, b: &Option<Element>| match (a, b) {
        (Some(a), Some(b)) => a.same(b),
        (a, b) => a.is_none() && b.is_none(),
    };
    let ask = || app.element_at(p.x, p.y);
    held_still(Some(first), ask, same, HIT_STILL, Instant::now, sleep)
}

const HIT_STILL: Duration = Duration::from_millis(150);

/// The answer of `ask` once it was the same for `still`; after four times that, the latest. `first`
/// is asked about again at least once, however late it is by then.
fn held_still<T>(
    first: T,
    mut ask: impl FnMut() -> T,
    same: impl Fn(&T, &T) -> bool,
    still: Duration,
    now: impl Fn() -> Instant,
    wait: impl Fn(Duration),
) -> T {
    let (mut last, mut since) = (first, now());
    let end = since + still * 4;
    loop {
        wait(still / 8);
        let answer = ask();
        let t = now();
        if !same(&answer, &last) {
            (last, since) = (answer, t);
        }
        if t >= since + still || t >= end {
            return last;
        }
    }
}

#[test]
fn a_late_answer_replaces_the_first_guess() {
    // Time passes only when the test says so: nothing here sleeps.
    let still = Duration::from_millis(40);
    let start = Instant::now();
    let clock = std::cell::Cell::new(start);
    let wait = |d| clock.set(clock.get() + d);
    let mut asked = 0;
    let late = || {
        asked += 1;
        if asked < 3 { "guess" } else { "cover" }
    };
    let same = |a: &&str, b: &&str| a == b;
    let got = held_still("guess", late, same, still, || clock.get(), wait);
    assert_eq!(got, "cover");
    // It came at the third ask and then held for `still`, eight asks more.
    assert_eq!((asked, clock.get() - start), (11, still / 8 * 11));

    // One that never holds still ends after four times `still`, with the latest.
    clock.set(start);
    let mut n = 0;
    let restless = || {
        n += 1;
        n
    };
    let got = held_still(0, restless, |a, b| a == b, still, || clock.get(), wait);
    assert_eq!((got, clock.get() - start), (32, still * 4));

    // The time is over before anything was asked: the first answer is asked about all the same.
    let mut asked = 0;
    let ask = || {
        asked += 1;
        "cover"
    };
    let stalled = || clock.replace(clock.get() + still * 4);
    assert_eq!(
        held_still("guess", ask, same, still, stalled, wait),
        "cover"
    );
    assert_eq!(asked, 1);
}

/// Refuses unless `n` is what a click at `p` reaches, naming what is on top of it.
fn on_top(c: &Ctx, n: &Node, p: CGPoint) -> Result<()> {
    let Some(h) = hit_at(c.pid, p) else {
        return Err(EngineError::NotActionable(format!(
            "AnyCU couldn't check what is at [{}] {}'s position (the app didn't answer), so nothing was done. Try again, or use another element.",
            n.index,
            node_label(n)
        )));
    };
    let other = |h: &Element, why: &str| {
        let what = anycu_ax::read_node(h)
            .map(|x| {
                // A bare wrapper is named by the text it shows.
                let text = (!x.labelled())
                    .then(|| {
                        h.elements_attr("AXChildren").iter().take(8).find_map(|c| {
                            // Names it only, but with its text: unreadable counts too.
                            if anycu_ax::is_secure(c) != Some(false) {
                                return None;
                            }
                            c.str_attr("AXValue")
                                .or_else(|| c.str_attr("AXTitle"))
                                .filter(|t| !t.trim().is_empty())
                        })
                    })
                    .flatten();
                match text {
                    Some(t) => format!("{} \"{}\"", short_line(&x), preview(&t)),
                    None => short_line(&x),
                }
            })
            .unwrap_or_else(|| "another element".into());
        EngineError::Covered(format!(
            "{why} at [{}] {}'s position: {what}. Nothing was done. Click that element by its own element_index, or call get_app_state.",
            n.index,
            node_label(n)
        ))
    };
    if h.same(&n.element) {
        point_not_held(c, Some(&h), p)?;
        return Ok(());
    }
    // Another window (the user's) may cover this point: the click goes to
    // the agent's window by number, so judge what its own tree has there,
    // by the same rules (and refuse when nothing is known there).
    let h = if coexist::in_window(&h, &c.window) {
        h
    } else {
        match remote::node_at_point(&c.snap, p) {
            Some(x) => x.element.clone(),
            None => {
                return Err(EngineError::NotActionable(format!(
                    "Another window covers [{}] {} and AnyCU can't tell what is under that point in your window, so nothing was done.",
                    n.index,
                    node_label(n)
                )));
            }
        }
    };
    // (The middle of an element can lie in a frame inside it.)
    point_not_held(c, Some(&h), p)?;
    if h.same(&n.element) {
        return Ok(());
    }
    if is_ancestor(&n.element, &h, 25) {
        // Inside the target: fine if it's its text or image, not if it's
        // another control (a container's "Buy now" button).
        let mut cur = h.clone();
        for _ in 0..25 {
            if cur.same(&n.element) {
                return Ok(());
            }
            let role = cur.str_attr("AXRole").unwrap_or_default();
            if PRESSABLE.contains(&role.as_str()) || role == "AXTextField" || role == "AXTextArea" {
                return Err(other(&cur, "Another control sits inside it"));
            }
            match cur.element_attr("AXParent") {
                Some(p2) => cur = p2,
                None => break,
            }
        }
        return Ok(());
    }
    let role = h.str_attr("AXRole").unwrap_or_default();
    if is_ancestor(&h, &n.element, 2)
        && !matches!(
            role.as_str(),
            "AXWebArea" | "AXWindow" | "AXScrollArea" | "AXSheet" | "AXApplication"
        )
    {
        // Its immediate wrapper answered the hit test.
        return Ok(());
    }
    if anycu_ax::in_web(&n.element) && empty_wrapper_over(&h, n, p) {
        return Ok(());
    }
    Err(other(
        &h,
        "Something else is on top (a popup or overlay, or the layout moved)",
    ))
}

/// Whether `h`, which answered the hit test over web element `n`, is an empty cover: a bare
/// `AXGroup` that shows no text and holds no control, so the safety policy, which judged the
/// click by `n`'s role and label, has nothing else to judge. Only one local to `n` counts
/// (contains `p`, at most 4 times `n`'s area): a page-wide backdrop would dismiss a modal.
/// Anything unreadable is not an empty cover.
fn empty_wrapper_over(h: &Element, n: &Node, p: CGPoint) -> bool {
    if h.str_attr("AXRole").as_deref() != Some("AXGroup")
        || !anycu_ax::read_node(h).is_some_and(|x| !x.labelled())
    {
        return false;
    }
    let (Some(hf), Some(nf)) = (frame_of(h), frame_of(&n.element)) else {
        return false;
    };
    let inside = p.x >= hf.origin.x
        && p.x <= hf.origin.x + hf.size.width
        && p.y >= hf.origin.y
        && p.y <= hf.origin.y + hf.size.height;
    if !inside || hf.size.width * hf.size.height > 4.0 * nf.size.width * nf.size.height {
        return false;
    }
    // Descendants, 3 levels deep and 40 elements at most; either limit refuses, and so does
    // anything but a bare group or unlabelled text (allow-list: an unknown role is not empty).
    let mut stack: Vec<(Element, u8)> = h
        .elements_attr("AXChildren")
        .into_iter()
        .map(|c| (c, 1))
        .collect();
    let mut seen = 0;
    while let Some((e, depth)) = stack.pop() {
        seen += 1;
        let role = e.str_attr("AXRole").unwrap_or_default();
        let text = |a: &str| e.str_attr(a).is_some_and(|t| !t.trim().is_empty());
        let kids = e.elements_attr("AXChildren");
        if seen >= 40
            || !matches!(
                role.as_str(),
                "AXGroup" | "AXGenericElement" | "AXStaticText"
            )
            || text("AXValue")
            || text("AXTitle")
            || !anycu_ax::read_node(&e).is_some_and(|x| !x.labelled())
            || (depth >= 3 && !kids.is_empty())
        {
            return false;
        }
        stack.extend(kids.into_iter().map(|c| (c, depth + 1)));
    }
    true
}

/// Screenshot pixels (or window points) → screen points, following the window
/// if it moved since the screenshot.
pub(super) fn to_screen(c: &Ctx, x: f64, y: f64) -> CGPoint {
    let origin = group_frame(&c.window)
        .map(|r| r.origin)
        .or(c.shot.map(|s| s.0.origin))
        .unwrap_or_default();
    let scale = c.shot.map(|s| s.1).filter(|s| *s > 0.0).unwrap_or(1.0);
    CGPoint {
        x: origin.x + x / scale,
        y: origin.y + y / scale,
    }
}

/// Refuses an element nothing may be done with: it is, or is in, a frame the caller's rule withholds
/// (`withheld`), or any frame while the window isn't showing (`unseen`).
pub(super) fn not_held(c: &Ctx, el: &Element) -> Result<()> {
    withheld(c, el)?;
    if c.unseen() {
        held_by(&unseen::frame_refusal(&c.app.name), el)?;
    }
    Ok(())
}

/// Refuses an element that is, or is in, a frame the caller's rule withholds, also from reading.
pub(super) fn withheld(c: &Ctx, el: &Element) -> Result<()> {
    c.frames.as_ref().map_or(Ok(()), |rule| held_by(rule, el))
}

fn held_by(rule: &FrameRule, el: &Element) -> Result<()> {
    match anycu_ax::held(el, rule) {
        // (Of an element that is gone the action itself says so.)
        Ok(None) | Err(anycu_ax::AxError::InvalidElement) => Ok(()),
        Ok(Some(h)) => Err(EngineError::NotActionable(h.refusal)),
        Err(e) => Err(EngineError::NotActionable(format!(
            "AnyCU couldn't tell which page that is in ({e}), so it can't tell whether you may use it. Nothing was done. Try again in a moment."
        ))),
    }
}

/// `not_held` for the point `p`, where the hit test answered `hit`. A browser can answer with an
/// element of the page around a frame: then the frames of the latest read count by place.
pub(super) fn point_not_held(c: &Ctx, hit: Option<&Element>, p: CGPoint) -> Result<()> {
    if c.frames.is_none() && !c.unseen() {
        return Ok(());
    }
    if let Some(h) = hit {
        not_held(c, h)?;
    }
    // (And the ones it read: they may show another site since.)
    for f in c
        .snap
        .nodes
        .iter()
        .filter(|n| matches!(n.role.as_str(), "AXFrame" | "AXWebArea"))
    {
        if frame_of(&f.element).is_some_and(|r| contains(r, p))
            && hit.is_none_or(|h| is_ancestor(h, &f.element, 200))
        {
            not_held(c, &f.element)?;
        }
    }
    Ok(())
}

/// What is at screen point `p` in the agent's window. The app's hit test
/// answers for its topmost window, which may be the user's: then the point
/// is looked up in the agent's latest read of its own window. `Err` in a frame
/// the caller withholds.
pub(super) fn hit_in_window(c: &Ctx, p: CGPoint) -> Result<Option<Node>> {
    let hit = hit_at(c.pid, p);
    if let Some(h) = &hit
        && coexist::in_window(h, &c.window)
    {
        point_not_held(c, Some(h), p)?;
        return Ok(anycu_ax::read_node(h));
    }
    let hit = remote::node_at_point(&c.snap, p).cloned();
    point_not_held(c, hit.as_ref().map(|n| &n.element), p)?;
    Ok(hit)
}

pub(super) fn describe(c: &Ctx, index: Option<u32>, n: &Node) -> TargetInfo {
    let mut role = n.role.clone();
    let mut label = n
        .label()
        .map(|l| match &n.value {
            // What a field holds isn't its name: enough of it to tell which one is meant.
            Some(v) if v == l && anycu_ax::STATE_VALUE_ROLES.contains(&n.role.as_str()) => {
                anycu_ax::clean(l, MAX_TEXT)
            }
            _ => l.to_string(),
        })
        .or_else(|| n.element.str_attr("AXHelp"))
        .or_else(|| window_button_label(n.subrole.as_deref()).map(str::to_string))
        .unwrap_or_default();
    // Text or an image inside a button or link: what is pressed is the button.
    // Inside a native list row (a Finder file): what is clicked is the row.
    if matches!(
        role.as_str(),
        "AXStaticText" | "AXImage" | "AXGroup" | "AXUnknown" | "AXTextField" | "AXCell"
    ) {
        let mut cur = n.element.clone();
        for _ in 0..3 {
            let Some(p) = cur.element_attr("AXParent") else {
                break;
            };
            let Some(pn) = anycu_ax::read_node(&p) else {
                break;
            };
            if PRESSABLE.contains(&pn.role.as_str()) {
                role = pn.role.clone();
                if let Some(l) = pn.label() {
                    label = l.to_string();
                }
                break;
            }
            // A row's own text or cell (not an editable field in it) stands for
            // the row; web rows are left alone (anything in them may be a button).
            if pn.role == "AXRow" && n.role != "AXTextField" && !anycu_ax::in_web(&p) {
                role = pn.role.clone();
                if let Some(l) = pn.label() {
                    label = l.to_string();
                }
                break;
            }
            if matches!(
                pn.role.as_str(),
                "AXRow" | "AXWindow" | "AXWebArea" | "AXSheet"
            ) {
                break;
            }
            cur = p;
        }
    }
    let document = if role == "AXLayoutArea" {
        match c.window.attr("AXDocument") {
            Ok(None) => Some(String::new()),
            Ok(Some(anycu_ax::Value::Str(d) | anycu_ax::Value::Url(d))) => Some(d),
            _ => None,
        }
    } else {
        None
    };
    TargetInfo {
        app: c.app.name.clone(),
        bundle_id: c.app.bundle_id.clone(),
        index,
        role,
        label,
        secure: n.secure,
        effect: None,
        in_web: c.web && anycu_ax::in_web(&n.element),
        paste: is_paste_item(n),
        document,
    }
}

/// The title-bar buttons macOS draws without a label: named by their subrole, so clicking
/// them isn't treated as clicking something unknown.
fn window_button_label(subrole: Option<&str>) -> Option<&'static str> {
    Some(match subrole? {
        "AXCloseButton" => "Close window",
        "AXMinimizeButton" => "Minimize window",
        "AXZoomButton" => "Zoom window",
        "AXFullScreenButton" => "Full screen",
        _ => return None,
    })
}

/// The element under `p` when it is drawn by another process (a system panel),
/// found in the tree because the app's own hit test can't see it. `Err` in a frame the caller
/// withholds (Safari draws its pages in other processes too).
fn remote_at(c: &Ctx, p: CGPoint) -> Result<Option<Node>> {
    let hit = Element::application(c.pid).element_at(p.x, p.y);
    if let Some(h) = &hit
        && remote::is_remote(c.pid, h)
        && !matches!(
            h.str_attr("AXRole").as_deref(),
            Some("AXSheet" | "AXWindow")
        )
    {
        point_not_held(c, Some(h), p)?;
        let index = c
            .snap
            .nodes
            .iter()
            .find(|n| n.element.same(h))
            .map(|n| n.index);
        return Ok(anycu_ax::read_node(h).map(|mut n| {
            n.index = index.unwrap_or(u32::MAX);
            n
        }));
    }
    // The app's hit test finds only the sheet when the point is over a panel.
    let on_sheet = hit
        .as_ref()
        .and_then(|h| h.str_attr("AXRole"))
        .is_some_and(|r| r == "AXSheet");
    if !(c.remote || on_sheet) {
        return Ok(None);
    }
    Ok(remote::node_at_point(&c.snap, p)
        .filter(|n| remote::is_remote(c.pid, &n.element))
        .cloned())
}

/// `a` is among `b`'s ancestors (within `n` levels).
pub(super) fn is_ancestor(a: &Element, b: &Element, n: usize) -> bool {
    let mut cur = b.clone();
    for _ in 0..n {
        match cur.element_attr("AXParent") {
            Some(p) => {
                if p.same(a) {
                    return true;
                }
                cur = p;
            }
            None => return false,
        }
    }
    false
}

/// Whether point `p` of `el` is visible: inside the window and inside every
/// scroll area (and web page viewport) around it.
fn shown(c: &Ctx, el: &Element, p: CGPoint) -> bool {
    if let Some(w) = group_frame(&c.window)
        && !contains(w, p)
    {
        return false;
    }
    let own = frame_of(el);
    let mut cur = el.clone();
    for _ in 0..40 {
        let Some(parent) = cur.element_attr("AXParent") else {
            return true;
        };
        match parent.str_attr("AXRole").as_deref() {
            Some("AXWindow" | "AXSheet" | "AXApplication") | None => return true,
            Some(role @ ("AXScrollArea" | "AXWebArea"))
                if frame_of(&parent).is_some_and(|f| {
                    !contains(f, p) || (role == "AXWebArea" && clipped_away(own, f))
                }) =>
            {
                return false;
            }
            _ => {}
        }
        cur = parent;
    }
    true
}

/// Whether `el`, an element's frame, is what Chromium reports for one scrolled out of its `page`: a
/// strip at most 1 pt thick on the page's nearest edge (measured with Chrome 158: at the top edge
/// with height 1, at the bottom edge with height 0). Its middle lies on the page, where something
/// else is.
// shortcut: a real strip of 1 pt on a page's edge counts as scrolled away, so a click on it by
// element_index is refused as out of view; tell them apart if one ever matters.
fn clipped_away(el: Option<CGRect>, page: CGRect) -> bool {
    el.is_some_and(|f| {
        let (top, left) = (page.origin.y, page.origin.x);
        let (bottom, right) = (top + page.size.height, left + page.size.width);
        let flat =
            f.size.height <= 1.0 && (f.origin.y <= top || f.origin.y + f.size.height >= bottom);
        let thin =
            f.size.width <= 1.0 && (f.origin.x <= left || f.origin.x + f.size.width >= right);
        flat || thin
    })
}

#[test]
fn a_strip_on_the_pages_edge_is_scrolled_away() {
    let rect = |x, y, width, height| CGRect {
        origin: CGPoint { x, y },
        size: CGSize { width, height },
    };
    // Frames measured with Chrome 158.
    let page = rect(22.0, 142.0, 1100.0, 713.0);
    let clipped = |x, y, w, h| clipped_away(Some(rect(x, y, w, h)), page);
    assert!(clipped(112.0, 142.0, 186.0, 1.0)); // above the visible part
    assert!(clipped(136.0, 855.0, 172.0, 0.0)); // below it
    assert!(clipped(22.0, 300.0, 1.0, 40.0)); // left of it
    assert!(clipped(1122.0, 300.0, 0.0, 40.0)); // right of it
    assert!(!clipped(95.0, 332.0, 192.0, 26.0)); // in view
    assert!(!clipped(100.0, 400.0, 300.0, 1.0)); // a rule in the middle of the page
    assert!(!clipped_away(None, page));
}

/// `shown`, from a snapshot's frames (no extra reads), for `find` results.
pub(super) fn shown_in(snap: &Snapshot, n: &Node, p: CGPoint) -> bool {
    let mut cur = snap.parent_of(n);
    while let Some(a) = cur {
        if matches!(a.role.as_str(), "AXScrollArea" | "AXWebArea")
            && a.frame.is_some_and(|f| {
                !contains(f, p) || (a.role == "AXWebArea" && clipped_away(n.frame, f))
            })
        {
            return false;
        }
        cur = snap.parent_of(a);
    }
    true
}

/// A short "in …" for a find result: its list, group or panel.
pub(super) fn container_label(snap: &Snapshot, n: &Node) -> Option<String> {
    let mut cur = snap.parent_of(n);
    while let Some(a) = cur {
        if matches!(
            a.role.as_str(),
            "AXOutline"
                | "AXTable"
                | "AXList"
                | "AXBrowser"
                | "AXSheet"
                | "AXTabGroup"
                | "AXWebArea"
        ) || (a.role == "AXGroup" && a.label().is_some())
        {
            return Some(format!("[{}] {}", a.index, node_label(a)));
        }
        cur = snap.parent_of(a);
    }
    None
}

/// Folder a drop onto `el` would put files in (Finder): a folder row, a
/// sidebar place, or the window's own folder.
fn drop_folder(c: &Ctx, el: &Element) -> Option<String> {
    if let Some(row) = row_of(el) {
        if let Some(p) = files::item_path(&row) {
            return files::is_dir(&p).then_some(p);
        }
        // Sidebar rows have no URL: their name says the place.
        let label = anycu_ax::read_node(&row)?.content?;
        return files::sidebar_place(&label);
    }
    window_folder(c)
}

/// The folder the agent opens with ⌘↓ or ⌘O in Finder: the one item it has selected.
pub(super) fn folder_opened_by(c: &Ctx, combo: KeyCombo) -> Option<String> {
    const O: u16 = 31;
    const DOWN: u16 = 125;
    if !files::is_finder(&c.app.bundle_id)
        || combo.flags != anycu_sys::kCGEventFlagMaskCommand
        || !matches!(combo.key, O | DOWN)
    {
        return None;
    }
    let sel = files::selection(&c.snap)?;
    (sel.len() == 1 && files::is_dir(&sel[0])).then(|| sel[0].clone())
}

pub(super) fn window_folder(c: &Ctx) -> Option<String> {
    let title = c.window.str_attr("AXTitle").unwrap_or_default();
    files::folder(&c.snap, &title).or_else(|| {
        // An empty folder this window was opened on, or the agent just opened in it (still
        // showing it: same title).
        // Only while it still shows that (still empty) folder.
        c.folder_hint
            .as_ref()
            .filter(|(w, p)| {
                *w == c.wid
                    && files::file_name(p) == title
                    && std::fs::read_dir(p).is_ok_and(|mut d| {
                        d.all(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().starts_with('.')))
                    })
            })
            .map(|(_, p)| p.clone())
    })
}

/// A menu item that pastes (⌘V with any other modifiers, in every language,
/// or titled Paste…).
pub(super) fn is_paste_item(n: &Node) -> bool {
    n.role == "AXMenuItem" && is_paste_el(&n.element, n.label().unwrap_or_default())
}

/// `is_paste_item` for a bare element (a pop-up's option) and its label.
pub(super) fn is_paste_el(el: &Element, label: &str) -> bool {
    if el.str_attr("AXRole").as_deref() != Some("AXMenuItem") {
        return false;
    }
    let ch = el
        .str_attr("AXMenuItemCmdChar")
        .unwrap_or_default()
        .to_lowercase();
    let mods = match el.attr("AXMenuItemCmdModifiers").ok().flatten() {
        Some(Value::Int(m)) => m,
        _ => 0,
    };
    // AX modifier mask: 8 = no command key.
    if ch == "v" && mods & 8 == 0 {
        return true;
    }
    label.trim_start().to_lowercase().starts_with("paste")
}

/// A menu item that copies or cuts (⌘C/⌘X, or titled Copy…/Cut…).
pub(super) fn is_copy_item(n: &Node) -> bool {
    if n.role != "AXMenuItem" {
        return false;
    }
    let ch = n
        .element
        .str_attr("AXMenuItemCmdChar")
        .unwrap_or_default()
        .to_lowercase();
    let mods = match n.element.attr("AXMenuItemCmdModifiers").ok().flatten() {
        Some(Value::Int(m)) => m,
        _ => 0,
    };
    if (ch == "c" || ch == "x") && mods == 0 {
        return true;
    }
    let t = n.label().unwrap_or_default().to_lowercase();
    t == "copy" || t == "cut" || t.starts_with("copy ") || t.starts_with("cut ")
}

/// What a drag is refused with when `Engine::drag_is_click` says it is a click.
pub const DRAG_IS_CLICK: &str =
    "A drag that starts and ends on the same button is a click. Use click. Nothing was done.";

/// Roles where a drag inside means something of its own.
const TAKES_DRAGS: &[&str] = &[
    "AXSlider",
    "AXScrollBar",
    "AXSplitter",
    "AXTextField",
    "AXTextArea",
    "AXSearchField",
    "AXComboBox",
];

/// Roles that hold many things, so sharing one says nothing about a drag.
const HOLDS_MANY: &[&str] = &[
    "AXRow",
    "AXList",
    "AXOutline",
    "AXTable",
    "AXGrid",
    "AXBrowser",
    "AXWebArea",
    "AXWindow",
    "AXSheet",
    "AXApplication",
];

/// The elements of `up` (an element, then its ancestors) below the first that holds many things.
/// `None` inside one that takes drags of its own.
fn below_surface<T>(up: impl Iterator<Item = T>, role: impl Fn(&T) -> String) -> Option<Vec<T>> {
    let mut out = vec![];
    for e in up {
        let r = role(&e);
        if TAKES_DRAGS.contains(&r.as_str()) {
            return None;
        }
        if HOLDS_MANY.contains(&r.as_str()) {
            break;
        }
        out.push(e);
    }
    Some(out)
}

/// Where the nearest element that two lines of ancestors share is in each.
pub fn common<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> Option<(usize, usize)> {
    a.iter()
        .enumerate()
        .find_map(|(i, x)| Some((i, b.iter().position(|y| same(x, y))?)))
}

/// The control that a click on the first of `up` (an element, then its ancestors) presses.
/// Something that takes a drag of its own (a slider, a text field, a list) comes before it.
fn pressing<T>(up: impl Iterator<Item = T>, role: impl Fn(&T) -> String) -> Option<T> {
    for e in up {
        match role(&e).as_str() {
            "AXButton" | "AXLink" | "AXMenuItem" | "AXMenuButton" | "AXPopUpButton" => {
                return Some(e);
            }
            r if TAKES_DRAGS.contains(&r) || HOLDS_MANY.contains(&r) => return None,
            _ => {}
        }
    }
    None
}

#[test]
fn a_drag_on_one_button_is_a_click() {
    let up =
        |roles: &[&str]| pressing(roles.iter().enumerate(), |(_, r)| r.to_string()).map(|(i, _)| i);
    // The button itself, or text and images inside it.
    assert_eq!(up(&["AXButton", "AXGroup", "AXWebArea"]), Some(0));
    assert_eq!(
        up(&["AXStaticText", "AXGroup", "AXLink", "AXList"]),
        Some(2)
    );
    assert_eq!(up(&["AXImage", "AXPopUpButton"]), Some(1));
    // Sliders, canvases, lists and text keep their drags.
    for roles in [
        &["AXValueIndicator", "AXSlider", "AXButton"][..],
        &["AXImage", "AXGroup", "AXWebArea", "AXButton"],
        &["AXStaticText", "AXRow", "AXButton"],
        &["AXTextArea", "AXButton"],
        &[],
    ] {
        assert_eq!(up(roles), None, "{roles:?}");
    }
}

#[test]
fn a_drag_inside_one_element_names_it() {
    // (id, role), the element first; what both ends share, if anything.
    let shared = |a: &[(u8, &str)], b: &[(u8, &str)]| {
        let up = |l: &[(u8, &str)]| {
            below_surface(l.iter().map(|e| (e.0, e.1.to_string())), |e| e.1.clone())
                .unwrap_or_default()
        };
        let (a, b) = (up(a), up(b));
        common(&a, &b, |x, y| x.0 == y.0).map(|(i, _)| a[i].0)
    };
    let (page, group) = ((9, "AXWebArea"), (5, "AXGroup"));
    // One image; two parts of a group; a part and the group itself.
    assert_eq!(
        shared(&[(1, "AXImage"), page], &[(1, "AXImage"), page]),
        Some(1)
    );
    let (text, icon) = ((1, "AXStaticText"), (2, "AXImage"));
    assert_eq!(shared(&[text, group, page], &[icon, group, page]), Some(5));
    assert_eq!(shared(&[text, group, page], &[group, page]), Some(5));
    // Different controls share only the page, the window or a list.
    for top in ["AXWebArea", "AXWindow", "AXList", "AXRow"] {
        assert_eq!(shared(&[text, (9, top)], &[icon, (9, top)]), None, "{top}");
    }
    // Inside a slider or a text field, whatever they are in.
    for own in ["AXSlider", "AXTextArea", "AXScrollBar"] {
        let up = [(1, "AXValueIndicator"), (2, own), group, page];
        assert_eq!(shared(&up, &up), None, "{own}");
        assert_eq!(shared(&up, &[group, page]), None, "{own}");
    }
}

/// Roles that do something when clicked.
const PRESSABLE: &[&str] = &[
    "AXButton",
    "AXLink",
    "AXMenuItem",
    "AXMenuButton",
    "AXPopUpButton",
    "AXCheckBox",
    "AXRadioButton",
    "AXMenuBarItem",
];

pub(super) fn normalize_action(a: &str) -> String {
    let t: String = a
        .split([' ', '_', '-'])
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
                None => String::new(),
            }
        })
        .collect();
    if t.starts_with("AX") || t.starts_with("Ax") {
        format!("AX{}", &t[2..])
    } else {
        format!("AX{t}")
    }
}

pub(super) fn self_and_ancestors(el: &Element, n: usize) -> Vec<Element> {
    let mut out = vec![el.clone()];
    let mut cur = el.clone();
    for _ in 0..n {
        match cur.element_attr("AXParent") {
            Some(p)
                if !matches!(
                    p.str_attr("AXRole").as_deref(),
                    Some("AXSheet" | "AXWindow")
                ) =>
            {
                out.push(p.clone());
                cur = p;
            }
            _ => break,
        }
    }
    out
}

trait NodeExt {
    fn element_center(&self) -> Option<CGPoint>;
}

impl NodeExt for Node {
    /// Live centre (re-read, since the element may have moved).
    fn element_center(&self) -> Option<CGPoint> {
        match frame_of(&self.element) {
            Some(f) => Some(center(f)),
            None => self.center(),
        }
    }
}
