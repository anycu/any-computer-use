//! Running an action: the session around a call (`with_ctx`, `begin`, focus give-back) and resolving refs to live elements.

use super::*;

impl Engine {
    pub(super) fn with_ctx<T>(
        &self,
        query: &str,
        f: impl FnOnce(&mut Ctx) -> Result<T>,
    ) -> Result<T> {
        let app = apps::find(query)?;
        let mut map = self.inner.ctx.lock().unwrap();
        let key = self.key(&app);
        if !map.contains_key(&key) {
            // This session worked in another process of this app that is gone now: the
            // app was quit or restarted, and its window with it.
            let prefix = format!("{}\u{1f}", self.ns);
            let old: Vec<String> = map
                .iter()
                .filter(|(k, c)| {
                    k.starts_with(&prefix)
                        && c.app.bundle_id.eq_ignore_ascii_case(&app.bundle_id)
                        && keyroute::process_start(c.pid) != c.started
                })
                .map(|(k, _)| k.clone())
                .collect();
            if !old.is_empty() {
                for k in &old {
                    map.remove(k);
                }
                return Err(EngineError::TargetClosed(format!(
                    "{} was quit or restarted since you last looked, so the window you were working in is gone. Nothing was done. Call get_app_state(\"{}\") to see it as it is now.",
                    app.name, app.name
                )));
            }
        }
        let ctx = map
            .get_mut(&key)
            .ok_or_else(|| EngineError::NeedState(app.name.clone()))?;
        if (app.pid.is_some() && app.pid != Some(ctx.pid))
            || keyroute::process_start(ctx.pid) != ctx.started
        {
            map.remove(&key);
            return Err(EngineError::TargetClosed(format!(
                "{} was quit or restarted since you last looked, so the window you were working in is gone. Nothing was done. Call get_app_state(\"{}\") to see it as it is now.",
                app.name, app.name
            )));
        }
        ctx.frames = self.frame_rule(&app.bundle_id);
        let role = ctx.window.attr("AXRole");
        let gone = matches!(role, Err(anycu_ax::AxError::InvalidElement));
        refused(role, &app, false)?;
        // The bound window closed: a sheet's workspace goes back to the window it was
        // on; anything else stops here, with what the app has now. Never another window
        // picked for the agent.
        if ctx.wid != 0 && gone {
            match ctx.parent.take().filter(|p| !element_gone(p)) {
                Some(p) => {
                    ctx.wid = p.window_id().unwrap_or(0);
                    ctx.title = p.str_attr("AXTitle").unwrap_or_default();
                    ctx.window = p;
                    ctx.remote = false;
                    ctx.panel_field = None;
                    ctx.shot = None;
                    ctx.stay_awake();
                    self.refresh(ctx);
                }
                None => {
                    let msg = closed_message(ctx);
                    return Err(EngineError::TargetClosed(msg));
                }
            }
        }
        // A new action: nothing borrowed, nothing counted yet.
        ctx.call_start = Some(Instant::now());
        ctx.borrowed = false;
        ctx.k0 = None;
        ctx.k_post = None;
        ctx.interfered = 0;
        ctx.borrow_deadline = None;
        ctx.ax_routed = false;
        ctx.keys_to = None;
        ctx.sent.clear();
        ctx.opening = None;
        ctx.acted = false;
        ctx.stay_awake();
        let r = f(ctx);
        if ctx.awake.take().is_some() {
            ctx.woken = Some(Instant::now());
        }
        if ctx.acted {
            self.see_tabs(ctx.pid, ctx.wid, true);
        }
        // Whatever happened (an error after input, say), the user's keyboard
        // focus goes back to them.
        self.give_back(ctx);
        // A failed action's guard ends here (`finish` ends the others').
        ctx.front_guard = None;
        // A call that failed leaves the address in the bar unopened: the next Return is
        // held to it too, or a plain retry would open what this one refused.
        let bar = ctx.bar_now.take();
        if r.is_err() && ctx.pending_bar.is_none() {
            ctx.pending_bar = bar;
        }
        // An error after some input went out says what went out (never
        // "Nothing was done"). Keys the user pressed while the agent held focus
        // are reported even when the action failed (they may be in the
        // agent's window).
        let r = match r {
            Err(e) if !ctx.sent.is_empty() => Err(partly_sent(e, &ctx.sent)),
            r => r,
        };
        match r {
            Err(e) if ctx.interfered > 0 => Err(with_note(e, &interference_warning(ctx))),
            r => r,
        }
    }

    /// Before an action's input: in the app the user has in front, wait until
    /// they pause (or refuse, per settings, in the very window they're
    /// using), refuse to switch the tab they're looking at, and remember their
    /// keyboard focus so `give_back` can restore it.
    pub(super) fn begin(&self, c: &mut Ctx, target: Option<&Node>) -> Result<()> {
        self.begin_with(c, target, true, false)
    }

    /// `begin`, but with `wait_for_user` false the wait for the user's pause is
    /// skipped (an Accessibility-only route that never touches keyboard focus).
    /// The other checks and the reading of the user's focus always run. `spares_entry`: the
    /// input leaves an entry in another window alone (a scroll), so one doesn't refuse it.
    pub(super) fn begin_with(
        &self,
        c: &mut Ctx,
        target: Option<&Node>,
        wait_for_user: bool,
        spares_entry: bool,
    ) -> Result<()> {
        if c.user_focus.is_some() {
            return Ok(());
        }
        self.keep_drawing(c.pid, c.wid, &c.window);
        if !std::mem::replace(&mut c.acted, true) {
            self.see_tabs(c.pid, c.wid, false);
        }
        // A selection made by the call before this one belongs to this action only.
        c.sel_now = c.pending_sel.take();
        c.bar_now = c.pending_bar.take();
        // A new action: no copy made yet. (Actions hold the context lock while
        // they run, so this flag can't mix up two runs' actions.)
        self.inner.just_copied.store(false, Ordering::Relaxed);
        c.action_start = Some(Instant::now());
        c.shared_note = None;
        c.menus_at_begin = open_menus(c.pid);
        let front = coexist::front_app();
        let focus = coexist::read_focus(c.pid);
        let app_front = front == Some(c.pid);
        let users_window = app_front
            && focus.window.as_ref().is_some_and(|w| {
                coexist::in_window(w, &c.window) || coexist::in_window(&c.window, w)
            });
        if users_window && self.inner.refuse_user_window.load(Ordering::Relaxed) {
            return Err(EngineError::NotActionable(format!(
                "The user is working in this {} window right now, and AnyCU is set not to act in the window they're using. Nothing was done. Use open_window to get a window of your own.",
                c.app.name
            )));
        }
        // A tab, or a control on one (its close button), in the window the
        // user is looking at.
        let on_tab = |e: &Element| {
            if coexist::is_tab(e) {
                return true;
            }
            let mut cur = e.clone();
            for _ in 0..2 {
                match cur.element_attr("AXParent") {
                    Some(p) if coexist::is_tab(&p) => return true,
                    Some(p) => cur = p,
                    None => break,
                }
            }
            false
        };
        if app_front
            && let Some(t) = target
            && on_tab(&t.element)
            && focus
                .window
                .as_ref()
                .is_some_and(|w| coexist::in_window(&t.element, w))
        {
            return Err(EngineError::NotActionable(format!(
                "That would switch the tab the user is looking at in {}. Nothing was done. Use open_window to get a window of your own and work in its tabs.",
                c.app.name
            )));
        }
        if app_front
            && wait_for_user
            && coexist::wait_for_pause(coexist::PAUSE_WAIT, focus.element.as_ref()).is_none()
        {
            return Err(EngineError::NotActionable(format!(
                "The user is typing in {} right now; AnyCU waits for a pause before it acts next to them. Nothing was done. Try again in a moment.",
                c.app.name
            )));
        }
        // What the user has now, after their pause (their caret moved while they typed).
        let focus = if app_front && wait_for_user {
            coexist::read_focus(c.pid)
        } else {
            focus
        };
        // Judged on this last read: the user may have begun one while they were waited for.
        if !spares_entry
            && focus
                .element
                .as_ref()
                .is_some_and(|f| coexist::entry_elsewhere(&c.app.bundle_id, f, Some(&c.window)))
        {
            return Err(EngineError::NotActionable(format!(
                "{} is in the middle of an entry in another of its windows, and anything done in yours would end it or go into it. Nothing was done. Try again when that entry is finished; reading and scrolling still work.",
                c.app.name
            )));
        }
        c.user_front = front;
        if let Some(user) = front.filter(|u| *u != c.pid) {
            c.front_guard
                .get_or_insert_with(|| FrontGuard::start(c.pid, user));
        }
        c.user_focus = Some(focus);
        c.borrowed_at = Some(Instant::now());
        Ok(())
    }

    /// Right after the agent's input: gives the app's keyboard focus back to
    /// what it was (the user's key window, main window, field and caret).
    /// Returns a note when it shared an app the user had in front.
    pub(super) fn give_back(&self, c: &mut Ctx) -> Option<String> {
        // Keys the user pressed while the agent held their focus: counted up to
        // the moment it is given back.
        if c.borrowed {
            tally(c);
            c.borrowed = false;
            c.k0 = None;
            c.k_post = None;
        }
        let f = c.user_focus.take()?;
        let since = c.borrowed_at.take();
        let app = Element::application(c.pid);
        let now_focus = app.element_attr("AXFocusedUIElement");
        // Remember where the agent's keys went, but never the user's own field
        // (in a window they share, that is theirs, not the agent's). After an
        // Accessibility-only insert focus never moved: the field it filled is
        // already remembered.
        match &now_focus {
            _ if c.ax_routed => {}
            Some(fe)
                if coexist::in_window(fe, &c.window)
                    && !f.element.as_ref().is_some_and(|u| u.same(fe)) =>
            {
                c.agent_focus = Some(fe.clone());
            }
            // The user's own field in a window the agent shares with them: not the
            // agent's. (Focus that stayed in another window of the app says nothing
            // about the agent's field: an Accessibility insert never moves it.)
            Some(fe)
                if coexist::in_window(fe, &c.window)
                    && f.element.as_ref().is_some_and(|u| u.same(fe)) =>
            {
                c.agent_focus = None;
            }
            _ => {}
        }
        let front = c.user_front == Some(c.pid);
        let same_window = f
            .window
            .as_ref()
            .is_some_and(|w| coexist::in_window(w, &c.window) || coexist::in_window(&c.window, w));
        let key_now = app.element_attr("AXFocusedWindow");
        let main_now = app.element_attr("AXMainWindow");
        let moved_window = match (&f.window, &key_now) {
            (Some(a), Some(b)) => !a.same(b),
            (Some(_), None) => true,
            _ => false,
        } || match (&f.main, &main_now) {
            (Some(a), Some(b)) => !a.same(b),
            _ => false,
        };
        let mut gave = false;
        if !same_window && moved_window {
            coexist::restore(c.pid, &f);
            gave = true;
        } else if same_window && front {
            // The user and the agent share this window: put the user's field
            // and caret back if the agent moved focus away from them.
            let moved_field = match (&f.element, &now_focus) {
                (Some(a), Some(b)) => !a.same(b),
                _ => false,
            };
            if moved_field {
                coexist::restore(c.pid, &f);
                gave = true;
            }
        }
        (front && gave).then(|| {
            format!(
                "Shared {} with the user: borrowed keyboard focus for {} ms and gave it back to their window.",
                c.app.name,
                since.map(|t| t.elapsed().as_millis()).unwrap_or(0)
            )
        })
    }

    /// Gives the user's focus back as soon as the agent's input is sent (a
    /// moment for the app to take the events), not after the effect is waited
    /// for: keys the user types meanwhile go to their own window.
    pub(super) fn release_focus(&self, c: &mut Ctx) {
        self.release_focus_after(c, Duration::from_millis(30));
    }

    /// `release_focus` after `wait`: keys go to whichever window is key when
    /// the app handles them, so posted keys need a moment to be handled first.
    pub(super) fn release_focus_after(&self, c: &mut Ctx, wait: Duration) {
        if c.user_focus.is_some() {
            sleep(wait);
            if let Some(n) = self.give_back(c) {
                c.shared_note = Some(n);
            }
        }
    }

    /// Whether `tab` sits in the window the user is looking at (the app in
    /// front, its key window holding the tab).
    pub(super) fn users_tab_strip(&self, c: &Ctx, tab: &Element) -> bool {
        if c.user_focus.is_some() {
            // During an action: the window the user had when it began.
            return c.user_front == Some(c.pid)
                && c.user_focus
                    .as_ref()
                    .and_then(|f| f.window.as_ref())
                    .is_some_and(|w| coexist::in_window(tab, w));
        }
        coexist::front_app() == Some(c.pid)
            && Element::application(c.pid)
                .element_attr("AXFocusedWindow")
                .is_some_and(|w| coexist::in_window(tab, &w))
    }

    /// Whether the user has this app in front with its key window being the
    /// agent's window (they share it).
    pub(super) fn sharing_window(&self, c: &Ctx) -> bool {
        c.user_front == Some(c.pid)
            && c.user_focus
                .as_ref()
                .and_then(|f| f.window.as_ref())
                .is_some_and(|w| {
                    coexist::in_window(w, &c.window) || coexist::in_window(&c.window, w)
                })
    }

    /// Keys are about to be posted to the app: they go to its focused element,
    /// which must be in the agent's window.
    ///
    /// `target` is the element the agent named, if any. In a window the agent
    /// shares with the user, keys without a named target must not go to the
    /// user's own field (where the user was typing when the action began).
    pub(super) fn keys_go_to_agent(&self, c: &Ctx, target: Option<&Element>) -> Result<()> {
        if c.wid == 0 || c.remote {
            return Ok(());
        }
        let app = Element::application(c.pid);
        let users_field = |f: &Element| {
            self.sharing_window(c)
                && c.user_focus
                    .as_ref()
                    .and_then(|u| u.element.as_ref())
                    .is_some_and(|u| u.same(f))
                && !target.is_some_and(|t| t.same(f))
        };
        // Keys go to the focused element, or (with none) to the key window: one
        // of them must be positively in the agent's window.
        // (Asked after each Return or Tab the agent sends too: it may have moved focus into a frame.)
        let open = || match app.element_attr("AXFocusedUIElement") {
            Some(f) => not_held(c, &f),
            None => Ok(()),
        };
        let landed = |app: &Element| match app.element_attr("AXFocusedUIElement") {
            Some(f) => coexist::in_window(&f, &c.window) && !users_field(&f),
            None => app.element_attr("AXFocusedWindow").is_some_and(|w| {
                coexist::in_window(&w, &c.window) || coexist::in_window(&c.window, &w)
            }),
        };
        if landed(&app) {
            return open();
        }
        // The window was just made key: the app may need a moment, or to be
        // told which window is main and what has focus in it (focus is given
        // back to the user's window right after the input).
        if c.window.bool_attr("AXMain") == Some(false) {
            let _ = c.window.set_bool("AXMain", true);
        }
        if let Some(af) = c
            .agent_focus
            .as_ref()
            .filter(|a| coexist::in_window(a, &c.window))
        {
            let _ = af.set_bool("AXFocused", true);
        }
        let deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < deadline {
            sleep(Duration::from_millis(20));
            if landed(&app) {
                return open();
            }
        }
        // A background app whose key window is another of its windows: Accessibility
        // alone doesn't move its keyboard focus between windows. A real mouse event on
        // the agent's window does (the primer click, off the window's content); the
        // app's own key and main window are put back after the action (`give_back`).
        // Never in the app the user has in front: their key window stays theirs.
        if c.user_front != Some(c.pid) && skylight::prime(c.pid, c.wid).is_ok() {
            if let Some(af) = c
                .agent_focus
                .as_ref()
                .filter(|a| coexist::in_window(a, &c.window))
            {
                let _ = af.set_bool("AXFocused", true);
            }
            let deadline = Instant::now() + Duration::from_millis(400);
            while Instant::now() < deadline {
                sleep(Duration::from_millis(20));
                if landed(&app) {
                    return open();
                }
            }
        }
        if app
            .element_attr("AXFocusedUIElement")
            .is_some_and(|f| users_field(&f))
        {
            return Err(EngineError::NotActionable(format!(
                "Keyboard focus in {} is on the field the user was typing in, so keys would land in their text. Nothing was done. Pass the element_index of your own field.",
                c.app.name
            )));
        }
        let what = app
            .element_attr("AXFocusedUIElement")
            .or_else(|| app.element_attr("AXFocusedWindow"))
            .and_then(|f| anycu_ax::read_node(&f))
            .map(|n| short_line(&n))
            .unwrap_or_else(|| "another element".into());
        Err(EngineError::NotActionable(format!(
            "Keyboard focus in {} is in another window ({what}), likely the user's, so keys and menu shortcuts would act there. Nothing was done. Use your window's own controls instead: for commands like Copy or Paste, open the window's Action menu or right-click the items (perform_secondary_action ShowMenu) and click the command; for text, pass the field's element_index.",
            c.app.name
        )))
    }

    /// Re-reads the window: new refs for new elements, the same refs for
    /// unchanged ones. Returns whether anything the agent can see changed.
    pub(super) fn refresh(&self, c: &mut Ctx) -> bool {
        let menus = self.agent_menus(&c.key, c.pid);
        let read = || capture(c.pid, &c.window, self.limits(&c.app.bundle_id), &menus);
        let mut snap = match &c.awake {
            Some(a) => a.read(read),
            None => read(),
        };
        annotate(&c.app.bundle_id, &c.window, &mut snap);
        c.refs.assign(&mut snap);
        let changed = snap.rows() != c.snap.rows();
        let mut left = Vec::new();
        for n in &c.snap.nodes {
            if snap.get(n.index).is_none() {
                let l = line_in_sentence(n);
                // Outside a list row, and no item of a closed menu: a control the app may
                // only have re-created somewhere else.
                if n.labelled()
                    && n.context.is_none()
                    && !strip_ref(&l).starts_with("MenuItem")
                    && !c.menu_of.contains_key(&n.index)
                {
                    left.push(n.clone());
                }
                c.gone.insert(n.index, l);
            }
        }
        // Kept, so `resolve` can find what a control showed again. Only when a few went
        // away: a page or folder that changed as a whole re-created nothing.
        if left.len() <= 40 {
            c.extra.extend(left.into_iter().map(|n| (n.index, n)));
        }
        if c.extra.len() > 5_000 {
            c.extra.clear();
        }
        for n in &snap.nodes {
            c.gone.remove(&n.index);
            c.extra.remove(&n.index);
        }
        if c.gone.len() > 20_000 {
            c.gone.clear();
        }
        c.snap = snap;
        c.found.clear();
        c.snap_id = self.inner.seq.fetch_add(1, Ordering::Relaxed);
        changed
    }

    /// The element the agent means by `id`, checked against what it is now.
    /// The element is re-read: if it still shows the same thing (same
    /// identity), it is used. If it changed (a recycled list row now showing
    /// another file) or went away, the window is read again and the element
    /// that shows what the agent saw is used, if there is exactly one.
    /// Otherwise the action is refused with what is there now.
    pub(super) fn resolve(&self, c: &mut Ctx, id: u32) -> Result<Node> {
        let t0 = Instant::now();
        if let Some(n) = c.snap.get(id).or_else(|| c.extra.get(&id)) {
            not_held(c, &n.element)?;
        }
        let r = self.resolve_inner(c, id);
        // (What shows the same now can be in a frame. One the rule withholds is in no read.)
        if c.unseen()
            && let Ok(n) = &r
        {
            not_held(c, &n.element)?;
        }
        trace("resolve", t0);
        r
    }

    fn resolve_inner(&self, c: &mut Ctx, id: u32) -> Result<Node> {
        let seen = match c
            .snap
            .get(id)
            .cloned()
            .or_else(|| c.extra.get(&id).cloned())
        {
            Some(n) => n,
            None => {
                return Err(match c.gone.get(&id) {
                    Some(l)
                        if strip_ref(l).starts_with("MenuItem") || c.menu_of.contains_key(&id) =>
                    {
                        let (menu, owner) = c.menu_of.get(&id).cloned().unwrap_or_default();
                        let named = if menu.is_empty() {
                            "its menu".to_string()
                        } else {
                            format!("the menu \"{}\"", preview(&menu))
                        };
                        let reopen = match owner {
                            Some((_, o)) => format!("Open it again with click on {o}: the menu's items come back with that call."),
                            None => "Open the menu again (click the control that opens it): its items come back with that call.".to_string(),
                        };
                        EngineError::Stale(format!(
                            "[{id}] ({}) was in {named}, which is closed now. Nothing was done. {reopen}",
                            strip_ref(l)
                        ))
                    }
                    Some(l) => EngineError::Stale(format!(
                        "{} is no longer in {}'s window (it was removed, or scrolled out of a long list). Nothing was done. Use find or get_app_state for a current element_index.",
                        strip_ref(l),
                        c.app.name
                    )),
                    None => EngineError::BadIndex(id),
                });
            }
        };
        let key = seen.key();
        let now = anycu_ax::read_node(&seen.element);
        // The element shows the same thing, and (inside a row) so does its row:
        // a recycled "Delete" button in a row now showing another item is not it.
        let same_row =
            || seen.context.is_none() || anycu_ax::row_context(&seen.element) == seen.context;
        if let Some(n) = &now
            && n.key() == key
            && same_row()
        {
            let mut n = n.clone();
            n.context = seen.context;
            n.index = seen.index;
            n.pos = seen.pos;
            n.depth = seen.depth;
            n.parent = seen.parent;
            n.rows = seen.rows;
            return Ok(n);
        }
        // Changed or gone: is what the agent saw somewhere else now? Exactly
        // one element (same thing, same row) must show it; never a guess.
        let full = seen.full_key();
        let was = short_line(&seen);
        // An element with no label of its own (a bare group or cell) can't be
        // recognised elsewhere: refuse instead of picking a look-alike.
        if !seen.labelled() {
            self.refresh(c);
            return Err(EngineError::Stale(format!(
                "[{id}] ({was}) changed, and it has no label AnyCU could find it by again. Nothing was done. Call get_app_state (or find) for a current element_index."
            )));
        }
        self.refresh(c);
        let mut hits: Vec<Node> = c
            .snap
            .nodes
            .iter()
            .filter(|n| n.full_key() == full)
            .cloned()
            .collect();
        let mut context: HashMap<u32, String> = hits
            .iter()
            .filter_map(|h| Some((h.index, container_label(&c.snap, h)?)))
            .collect();
        if hits.is_empty() && (c.snap.truncated || c.extra.contains_key(&id)) {
            // Past the tree's size limit (a page that re-rendered a menu it appends at
            // its end): look through the whole window, as `find` does.
            let mut deep = Snapshot::capture(
                &c.window,
                Limits {
                    max_nodes: 6_000,
                    ..self.limits(&c.app.bundle_id)
                },
            );
            annotate(&c.app.bundle_id, &c.window, &mut deep);
            c.refs.assign(&mut deep);
            hits = deep
                .nodes
                .iter()
                .filter(|n| n.full_key() == full)
                .cloned()
                .collect();
            context = hits
                .iter()
                .filter_map(|h| Some((h.index, container_label(&deep, h)?)))
                .collect();
            for h in &hits {
                if c.snap.get(h.index).is_none() {
                    c.extra.insert(h.index, h.clone());
                }
            }
        }
        match hits.len() {
            // Exactly one element shows what the agent saw: the app re-created it.
            1 => {
                if let Some(owner) = c.menu_of.get(&id).cloned() {
                    c.menu_of.insert(hits[0].index, owner);
                }
                return Ok(hits.remove(0));
            }
            0 => {}
            k => {
                // Several look like it: the agent decides, with what tells them apart.
                let list: Vec<String> = hits
                    .iter()
                    .take(6)
                    .map(|h| {
                        let mut l = anycu_ax::line(h);
                        if let Some(p) = context.get(&h.index) {
                            l.push_str(&format!(" · in {p}"));
                        }
                        l
                    })
                    .collect();
                return Err(EngineError::Stale(format!(
                    "[{id}] ({was}) changed, and {k} elements now look like it, so AnyCU won't guess which you meant. Nothing was done. They are:\n{}\nUse the element_index of the one you mean.",
                    list.join("\n")
                )));
            }
        }
        // A row of a menu that has closed: say so, and how to get the menu back.
        if seen.role == "AXMenuItem" || c.menu_of.contains_key(&id) {
            let (menu, owner) = c.menu_of.get(&id).cloned().unwrap_or_default();
            let named = if menu.is_empty() {
                "its menu".to_string()
            } else {
                format!("the menu \"{}\"", preview(&menu))
            };
            let reopen = match owner {
                Some((_, o)) => format!(
                    "Open it again with click on {o}: the menu's items come back with that call."
                ),
                None => "Open the menu again (click the control that opens it): its items come back with that call.".to_string(),
            };
            return Err(EngineError::Stale(format!(
                "[{id}] ({was}) was in {named}, which is closed now. Nothing was done. {reopen}"
            )));
        }
        Err(EngineError::Stale(match now {
            Some(n) => format!(
                "[{id}] was {was}, but that element now shows {} (the window changed under it). Nothing was done. Call get_app_state (or find) for a current element_index.",
                short_line(&n)
            ),
            None => format!(
                "[{id}] ({was}) is no longer in the window. Nothing was done. Call get_app_state (or find) for a current element_index."
            ),
        }))
    }
}

/// The app's key window and main window.
pub(super) fn key_and_main(pid: i32) -> (Option<Element>, Option<Element>) {
    let app = Element::application(pid);
    (
        app.element_attr("AXFocusedWindow"),
        app.element_attr("AXMainWindow"),
    )
}

/// Watches the front from an action's start until a moment after its end, however it ends: when the
/// agent's app takes it from the user's app (a browser opening a tab, a control that opens a bubble), it
/// goes back at once. Until then what the user types goes into the agent's window.
///
/// An app that comes forward can also make macOS leave the full-screen app or desktop the user is in, and
/// giving the front back doesn't return them there. Their own window is then asked to be the main one again
/// (`AXMain`, the one thing ever done to it). That is asked for, not guaranteed: `place` says what was seen.
pub(super) struct FrontGuard {
    /// The agent's app.
    agent: i32,
    born: Instant,
    /// The user's windows that were on the screen at the start, front to back.
    windows: Vec<u32>,
    ended: Arc<AtomicBool>,
    /// The watcher has stopped: nothing more will be seen.
    over: Arc<AtomicBool>,
    /// A `Place`; never `Kept` again once the front was taken.
    place: Arc<AtomicU8>,
}

impl FrontGuard {
    /// An app may still come forward this long after the action (a browser that opened a tab).
    const LATE: Duration = Duration::from_millis(1500);
    /// The user brought an app forward themselves if they clicked or used the app switcher this
    /// shortly before.
    const SWITCH: Duration = Duration::from_secs(1);
    /// How long the guard lives on after it asked for the user's window, to see the answer.
    const ANSWER: Duration = Duration::from_millis(900);

    /// `pid` is the agent's app, `user` the one in front now.
    pub(super) fn start(pid: i32, mut user: i32) -> FrontGuard {
        // From the window server: no call to the user's app.
        let windows = input::windows_on_screen(user);
        let guard = FrontGuard {
            agent: pid,
            born: Instant::now(),
            windows: windows.clone(),
            ended: Arc::default(),
            over: Arc::default(),
            place: Arc::new(AtomicU8::new(Place::Kept as u8)),
        };
        let (ended, place, over) = (guard.ended.clone(), guard.place.clone(), guard.over.clone());
        let watch = move || {
            let mut windows = windows;
            let (mut until, mut switcher, mut tries) = (None, None::<Instant>, 0);
            // When the agent's app was last seen in front, while the user's windows are still looked at.
            let mut stolen = None::<Instant>;
            // How long after that their windows were first seen gone, while they are gone.
            let mut left = None::<Duration>;
            let (mut was_away, mut asks, mut asked) = (false, 0, None::<Instant>);
            let born = Instant::now();
            while until.is_none_or(|t| Instant::now() < t) {
                sleep(Duration::from_millis(20));
                if until.is_none() && ended.load(Ordering::Relaxed) {
                    until = Some(Instant::now() + Self::LATE);
                }
                if coexist::in_app_switcher() {
                    switcher = Some(Instant::now());
                }
                let switched = || {
                    coexist::user_switched_within(Self::SWITCH)
                        || switcher.is_some_and(|t| t.elapsed() < Self::SWITCH)
                };
                // One cheap reading while nothing happens.
                if apps::active_pid() == Some(user) {
                    if tries > 0 {
                        trace("front guard: the user's app is active again", born);
                    }
                    tries = 0;
                    let Some(since) = stolen.map(|t| t.elapsed()) else {
                        continue;
                    };
                    let shown: Vec<_> = windows.iter().map(|w| input::on_screen(*w)).collect();
                    let away = judge_away(&shown);
                    if away != Away::Left {
                        left = None;
                    }
                    if left.is_none() && since > LEFT_WITHIN {
                        // What leaves the screen from now on, the user moved.
                        stolen = None;
                        if away == Away::Left {
                            continue;
                        }
                    }
                    was_away |= away == Away::Left;
                    place.store(judge_place(away, was_away, since) as u8, Ordering::Relaxed);
                    if away != Away::Left {
                        continue;
                    }
                    let first = *left.get_or_insert(since);
                    let switched = switched();
                    if switched {
                        // They are at work where they are now: never pulled away from there later.
                        windows.clear();
                        stolen = None;
                    }
                    if ask_back(away, first, asks, asked.map(|t| t.elapsed()), switched) {
                        ask_for_window(user, &windows, Self::SWITCH);
                        asks += 1;
                        let now = Instant::now();
                        asked = Some(now);
                        until = until.map(|t| t.max(now + Self::ANSWER));
                    }
                    continue;
                }
                match judge_front(coexist::front_app(), pid, user, switched()) {
                    Front::Fine => {}
                    Front::Moved(app) => {
                        user = app;
                        windows.clear();
                        (stolen, left, was_away) = (None, None, false);
                    }
                    Front::Users => return,
                    Front::Stolen => {
                        place.store(Place::Unsure as u8, Ordering::Relaxed);
                        stolen = Some(Instant::now());
                        // (macOS often ignores an activation asked by an app that isn't in front.)
                        if tries > 1 {
                            let _ = Element::application(user).set_bool("AXFrontmost", true);
                        }
                        apps::restore_front(user);
                        tries += 1;
                        trace("front guard: taken, asked for it back", born);
                        sleep(Duration::from_millis(40));
                    }
                }
            }
        };
        let _ = std::thread::Builder::new()
            .name("anycu-front-guard".into())
            .spawn(move || {
                watch();
                over.store(true, Ordering::Relaxed);
            });
        guard
    }

    /// The agent's app came to the front since the start (and the front was given back).
    pub(super) fn stole(&self) -> bool {
        self.now() != Place::Kept
    }

    /// Where the user is after what the agent's app did, waited for up to `wait` while it isn't known.
    /// The watcher judges late when macOS changes the desktop: the window in front is the user's until
    /// that is over, and which app is active reaches this process late (measured: a browser active after
    /// 0.3 s, the user's window off the screen after 0.7 s, taken for stolen after 0.9 to 1.1 s). So
    /// "nothing was taken" counts only once the guard is `at_least` this old, and never while the
    /// window server shows otherwise: the user's windows off the screen, or a window of the agent's
    /// app in front.
    pub(super) fn place(&self, wait: Duration, at_least: Duration) -> Place {
        let start = Instant::now();
        let taken = || {
            let shown: Vec<_> = self.windows.iter().map(|w| input::on_screen(*w)).collect();
            judge_away(&shown) == Away::Left
                || apps::active_pid() == Some(self.agent)
                || input::front_window_owner(None) == Some(self.agent)
        };
        let open = || match self.now() {
            Place::Unsure => true,
            Place::Kept => self.born.elapsed() < at_least || taken(),
            _ => false,
        };
        while open() && start.elapsed() < wait && !self.over.load(Ordering::Relaxed) {
            sleep(Duration::from_millis(20));
        }
        if open() { Place::Unsure } else { self.now() }
    }

    fn now(&self) -> Place {
        let now = self.place.load(Ordering::Relaxed);
        [Place::Kept, Place::FrontBack, Place::Back]
            .into_iter()
            .find(|p| *p as u8 == now)
            .unwrap_or(Place::Unsure)
    }
}

impl Drop for FrontGuard {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Relaxed);
    }
}

/// What a `FrontGuard` saw of the user's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// The agent's app never took the front.
    Kept,
    /// It did; the user's app has the front again, and their windows weren't seen leaving the screen.
    FrontBack,
    /// Their windows left the screen (macOS changed the desktop), and one is on it again.
    Back,
    /// It took the front, and nothing better is known (yet).
    Unsure,
}

/// Whether the user's windows, on the screen before the agent's app came forward, still are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Away {
    Here,
    Left,
    Unknown,
}

/// `shown`: what the window server says of each (`input::on_screen`).
fn judge_away(shown: &[Option<bool>]) -> Away {
    if shown.contains(&Some(true)) {
        Away::Here
    } else if shown.contains(&Some(false)) {
        Away::Left
    } else {
        Away::Unknown
    }
}

/// macOS changes the desktop a moment after an app came forward: until then "still here" says nothing.
const STAYED: Duration = Duration::from_millis(700);
/// Windows that leave the screen later than this after the steal left for another reason.
const LEFT_WITHIN: Duration = Duration::from_secs(2);

/// What is known while the user's app is in front again. `was_away`: their windows were seen gone.
fn judge_place(away: Away, was_away: bool, since_steal: Duration) -> Place {
    match away {
        Away::Here if was_away => Place::Back,
        Away::Here | Away::Unknown if !was_away && since_steal >= STAYED => Place::FrontBack,
        _ => Place::Unsure,
    }
}

/// Whether to ask for the user's window now. `since_steal`: from the steal until their windows were first
/// seen gone; `since_ask`: since the last ask.
fn ask_back(
    away: Away,
    since_steal: Duration,
    asks: u32,
    since_ask: Option<Duration>,
    switched: bool,
) -> bool {
    away == Away::Left
        && !switched
        && since_steal <= LEFT_WITHIN
        && asks < 3
        // (An ask took about 540 ms to work when it was measured: the next one waits longer than that.)
        && since_ask.is_none_or(|t| t >= Duration::from_millis(800))
}

/// Makes the frontmost of the user's `windows` that is found their app's main window, which brings macOS
/// back to its desktop. Not a minimized one, and not when the user acted while it was looked for.
fn ask_for_window(user: i32, windows: &[u32], switch: Duration) {
    let all: Vec<_> = Element::application(user)
        .windows()
        .into_iter()
        .map(|w| (w.window_id(), w))
        .collect();
    let found = windows
        .iter()
        .find_map(|id| all.iter().find(|(w, _)| *w == Some(*id)));
    if let Some((_, w)) = found
        && w.bool_attr("AXMinimized") != Some(true)
        && !coexist::user_switched_within(switch)
    {
        let _ = w.set_bool("AXMain", true);
    }
}

/// The user was in a full-screen window of the agent's own app, `theirs`, when that app opened a window.
/// Nothing takes the front from them there, so no `FrontGuard` sees it: the new window is on a desktop,
/// and the app making it its key window takes macOS to that desktop (measured, Chrome 158: 0.2 s after
/// the window appeared, and they stayed there). Their window is asked for as the guard does it, and
/// what was seen is said. `since`: when the new window was asked for.
pub(super) fn back_in_view(pid: i32, theirs: u32, since: Instant) -> Place {
    /// The app may still make its new window the key one this long after it was asked for.
    const LATE: Duration = Duration::from_millis(1500);
    let deadline = Instant::now() + Duration::from_millis(2500);
    let (mut was_away, mut asks, mut asked) = (false, 0, None::<Instant>);
    loop {
        let away = judge_away(&[input::on_screen(theirs)]);
        match away {
            Away::Here if was_away => return Place::Back,
            Away::Here if since.elapsed() >= LATE => return Place::Kept,
            Away::Left => {
                was_away = true;
                let switched = coexist::user_switched_within(FrontGuard::SWITCH);
                let since_ask = asked.map(|t| t.elapsed());
                if ask_back(away, Duration::ZERO, asks, since_ask, switched) {
                    ask_for_window(pid, &[theirs], FrontGuard::SWITCH);
                    asks += 1;
                    asked = Some(Instant::now());
                }
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            return Place::Unsure;
        }
        sleep(Duration::from_millis(20));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Front {
    Fine,
    /// The user went on to another app: from now on that one is theirs.
    Moved(i32),
    /// The agent's app is in front because the user brought it there.
    Users,
    Stolen,
}

/// What the app in `front` means (`None`: the two readings disagree, so nothing is known).
fn judge_front(front: Option<i32>, agent: i32, user: i32, switched: bool) -> Front {
    match front {
        Some(p) if p == agent && switched => Front::Users,
        Some(p) if p == agent => Front::Stolen,
        Some(p) if p != user => Front::Moved(p),
        _ => Front::Fine,
    }
}

/// Where keys with no named target go, as `Engine::focused_info` predicts it
/// (see there).
pub(super) fn keys_target(c: &Ctx) -> Option<Element> {
    let focused = Element::application(c.pid).element_attr("AXFocusedUIElement");
    let agent = c
        .agent_focus
        .clone()
        .filter(|a| a.attr("AXRole").is_ok() && coexist::in_window(a, &c.window));
    if c.agent_unfocused && agent.is_some() {
        return agent;
    }
    if coexist::front_app() == Some(c.pid) {
        return agent.or(focused);
    }
    // In a background app keys go to its focused element, when that is in the agent's
    // window. When it is in another window of the app (the agent works in a window that
    // isn't the app's key one), they go to the agent's own field, which gets the focus
    // first (`keys_go_to_agent`).
    match focused {
        Some(f) if coexist::in_window(&f, &c.window) => Some(f),
        other => agent.or(other),
    }
}

/// Keys with no named target: the element they go to now (focus moved into
/// the agent's window, right before the keys) must be the one the policy
/// checked (`Approved::focus`); anything else refuses.
pub(super) fn same_keys_target(c: &Ctx, approved: &Approved) -> Result<()> {
    let el = Element::application(c.pid).element_attr("AXFocusedUIElement");
    same_checked_field(c, approved, el)
}

/// Text with no named target that goes into `el` (keys, or an Accessibility
/// insert into the agent's last field): `el` must be what the policy checked
/// (`Approved::focus`); anything else refuses.
pub(super) fn same_checked_field(c: &Ctx, approved: &Approved, el: Option<Element>) -> Result<()> {
    if let Some(e) = &el {
        not_held(c, e)?;
    }
    same_terminal(&c.app.bundle_id, approved.terminal.as_ref(), el.as_ref())?;
    let Some(checked) = &approved.focus else {
        return Ok(());
    };
    let node = el.as_ref().and_then(anycu_ax::read_node);
    let now = node.as_ref().map(|n| describe(c, None, n));
    let same = match (checked, &now) {
        (Some((role, label)), Some(d)) => &d.role == role && &d.label == label,
        (None, None) => true,
        // Nothing had focus when checked: keys may go on unless a text field
        // has focus now (Return there may be what the policy asks about).
        (None, Some(_)) => !el.as_ref().is_some_and(is_text_input),
        (Some(_), None) => false,
    };
    if same {
        return Ok(());
    }
    Err(EngineError::CheckChanged(format!(
        "The element your keys would go to changed since it was checked{}. Nothing was done. Look again (get_app_state), or pass the element_index of the field.",
        now.map(|d| format!(
            ": now {} \"{}\"",
            d.role.trim_start_matches("AX"),
            preview(&d.label)
        ))
        .unwrap_or_default()
    )))
}

/// For a pixel target: what is under it now must be what the policy checked
/// (`Approved::target`, `Approved::end`); anything else refuses.
pub(super) fn same_pixel_target(
    c: &Ctx,
    approved: &Option<(String, String)>,
    now: Option<&Node>,
    x: f64,
    y: f64,
) -> Result<()> {
    let Some((role, label)) = approved else {
        return Ok(());
    };
    let now = now.map(|h| describe(c, None, h));
    let same = now
        .as_ref()
        .is_some_and(|d| &d.role == role && &d.label == label)
        || (now.is_none() && role == "unknown");
    if same {
        return Ok(());
    }
    Err(EngineError::CheckChanged(format!(
        "What is at ({x:.0}, {y:.0}) changed since it was checked{}. Nothing was done. Look again (get_app_state).",
        now.map(|d| format!(
            ": now {} \"{}\"",
            d.role.trim_start_matches("AX"),
            preview(&d.label)
        ))
        .unwrap_or_default()
    )))
}

/// Counts keys the user pressed since focus was borrowed (or since the
/// agent's last post in this borrow) into `c.interfered`, and moves the mark
/// on. Returns how many there were.
pub(super) fn tally(c: &mut Ctx) -> u64 {
    let Some(base) = c.k_post.or(c.k0) else {
        return 0;
    };
    let now = coexist::key_count();
    let n = now.saturating_sub(base);
    c.interfered += n;
    if c.k_post.is_some() {
        c.k_post = Some(now);
    } else {
        c.k0 = Some(now);
    }
    n
}

/// What an action says when the user pressed keys while the agent's window
/// held focus. A count only, never what they typed.
pub(super) fn interference_warning(c: &Ctx) -> String {
    format!(
        "Warning: the user pressed {} in {} while your window had keyboard focus; some may have landed in your window. Check it with get_app_state.",
        counted(c.interfered, "key"),
        c.app.name
    )
}

/// Refuses when the element doesn't match the agent's `expect` text.
pub(super) fn check_expect(n: &Node, expect: Option<&str>) -> Result<()> {
    let Some(e) = expect.map(str::trim).filter(|e| !e.is_empty()) else {
        return Ok(());
    };
    if expect_matches(n, e) {
        return Ok(());
    }
    Err(EngineError::NotActionable(format!(
        "[{}] is {}, which doesn't match expect=\"{}\". Nothing was done. Call get_app_state (or find) to get the right element_index.",
        n.index,
        short_line(n),
        e
    )))
}

/// Whether a name of the element is `e`: equal (ignoring case and spacing),
/// equal without a file extension, or `e` followed by a non-letter
/// ("Send" matches "Send now", but "Track 1.flac" doesn't match
/// "Old Track 1.flac" and "Track 1" doesn't match "Track 10").
fn expect_matches(n: &Node, e: &str) -> bool {
    let want = norm(e);
    let file = n
        .url
        .as_deref()
        .and_then(|u| u.rsplit('/').next())
        .map(str::to_string);
    let names = [
        n.title.clone(),
        n.description.clone(),
        n.content.clone(),
        if n.secure { None } else { n.value.clone() },
        n.placeholder.clone(),
        n.identifier.clone(),
        file,
    ];
    names.into_iter().flatten().any(|name| {
        let name = norm(&name);
        let stem = name
            .rsplit_once('.')
            .filter(|(a, b)| !a.is_empty() && b.len() <= 5 && !b.contains(' '))
            .map(|(a, _)| a.to_string());
        name == want
            || shown_as(&name, &want)
            || stem.as_deref() == Some(want.as_str())
            || name
                .strip_prefix(&want)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|c| !c.is_alphanumeric())
    })
}

/// Everything that names an element, normalized for matching.
pub(super) fn haystack(n: &Node) -> String {
    // A file counts by its own name: with the whole path, every file of a folder called Invoices
    // matched "invoice".
    let url = n.url.as_deref().map(|u| {
        if u.starts_with('/') {
            files::file_name(u)
        } else {
            u.to_string()
        }
    });
    let mut parts: Vec<&str> = Vec::new();
    for s in [
        &n.title,
        &n.description,
        &n.content,
        &n.detail,
        &n.placeholder,
        &n.identifier,
        &url,
    ]
    .into_iter()
    .flatten()
    {
        parts.push(s);
    }
    if !n.secure
        && let Some(v) = &n.value
    {
        parts.push(v);
    }
    norm(&parts.join("\n"))
}

/// The field with keyboard focus in a system panel. The app often reports no
/// focused element while its panel is open, so the tree's focused field counts.
pub(super) fn panel_focus(c: &Ctx, snap: &Snapshot) -> Option<Element> {
    Element::application(c.pid)
        .element_attr("AXFocusedUIElement")
        .filter(|f| remote::is_remote(c.pid, f))
        .or_else(|| {
            snap.nodes
                .iter()
                .find(|n| n.focused && is_text_role(&n.role))
                .map(|n| n.element.clone())
        })
        .or_else(|| {
            c.panel_field
                .clone()
                .filter(|f| f.attr("AXRole").is_ok_and(|r| r.is_some()))
        })
}

/// Keyboard focus is on `n`, inside it, or on a text field that took its
/// place (a toolbar search button that turns into a field).
pub(super) fn focus_is_on(pid: i32, n: &Node) -> bool {
    let Some(f) = Element::application(pid).element_attr("AXFocusedUIElement") else {
        return false;
    };
    if f.same(&n.element) || is_ancestor(&n.element, &f, 12) {
        return true;
    }
    if n.element.bool_attr("AXFocused") == Some(true) && is_text_input(&n.element) {
        return true;
    }
    // A toolbar search button that turns into a field (the target itself is
    // not a text field).
    if !is_text_input(&n.element)
        && is_text_input(&f)
        && let (Some(a), Some(b)) = (frame_of(&f), n.frame)
    {
        return intersects(a, b);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{Away, Front, Place, ask_back, haystack, judge_away, judge_front, judge_place};
    use crate::test_node;
    use std::time::Duration;

    #[test]
    fn a_file_is_searched_by_its_name_not_its_folder() {
        let mut n = test_node("AXRow", Some("/tmp/Invoices/Voice memo 001.opus"));
        n.content = Some("Voice memo 001".into());
        assert!(haystack(&n).contains(".opus"));
        assert!(!haystack(&n).contains("invoices"));
        let folder = test_node("AXRow", Some("/tmp/Invoices/"));
        assert!(haystack(&folder).contains("invoices"));
        let link = test_node("AXLink", Some("https://example.com/invoices/1"));
        assert!(haystack(&link).contains("example.com/invoices/1"));
    }

    #[test]
    fn the_front_goes_back_unless_the_user_moved_it() {
        let (agent, user, other) = (1, 2, 3);
        assert_eq!(judge_front(Some(agent), agent, user, false), Front::Stolen);
        assert_eq!(judge_front(Some(agent), agent, user, true), Front::Users);
        assert_eq!(
            judge_front(Some(other), agent, user, false),
            Front::Moved(other)
        );
        assert_eq!(judge_front(Some(user), agent, user, true), Front::Fine);
        // The active app and the owner of the front window disagree: nothing is brought forward.
        assert_eq!(judge_front(None, agent, user, false), Front::Fine);
    }

    #[test]
    fn the_user_is_away_only_when_no_window_of_theirs_shows() {
        assert_eq!(judge_away(&[Some(false), Some(true)]), Away::Here);
        assert_eq!(judge_away(&[None, Some(false)]), Away::Left);
        assert_eq!(judge_away(&[None, None]), Away::Unknown);
        assert_eq!(judge_away(&[]), Away::Unknown);
    }

    #[test]
    fn where_the_user_is_is_said_only_once_it_is_known() {
        let (early, late) = (Duration::from_millis(699), Duration::from_millis(700));
        assert_eq!(judge_place(Away::Here, false, early), Place::Unsure);
        assert_eq!(judge_place(Away::Here, false, late), Place::FrontBack);
        assert_eq!(judge_place(Away::Unknown, false, late), Place::FrontBack);
        assert_eq!(judge_place(Away::Left, true, late), Place::Unsure);
        assert_eq!(judge_place(Away::Here, true, early), Place::Back);
        // Their window closed while it was away: nobody knows where they are.
        assert_eq!(judge_place(Away::Unknown, true, late), Place::Unsure);
    }

    #[test]
    fn the_users_window_is_asked_for_three_times_at_most() {
        let ms = Duration::from_millis;
        assert!(ask_back(Away::Left, ms(0), 0, None, false));
        assert!(ask_back(Away::Left, ms(2000), 2, Some(ms(800)), false));
        // Asked three times, or a moment ago.
        assert!(!ask_back(Away::Left, ms(0), 3, Some(ms(800)), false));
        assert!(!ask_back(Away::Left, ms(0), 1, Some(ms(799)), false));
        // The user acted, or their windows left too late for it to be the steal.
        assert!(!ask_back(Away::Left, ms(0), 0, None, true));
        assert!(!ask_back(Away::Left, ms(2001), 0, None, false));
        assert!(!ask_back(Away::Here, ms(0), 0, None, false));
        assert!(!ask_back(Away::Unknown, ms(0), 0, None, false));
    }
}
