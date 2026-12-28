//! Keys and text: borrowing the keyboard next to the user, the tripwire for posted keys, set_value,
//! type_text and press_key.

use super::*;

/// The user is in this app while the agent's window is on a desktop that isn't showing. Making that
/// window the app's key window takes macOS there, and giving the focus back doesn't bring the user
/// back (measured, Chrome 158: one key for the agent's window, the user in a full-screen window).
pub(super) fn would_move_user(c: &Ctx) -> bool {
    c.user_front == Some(c.pid) && c.user_focus.is_some() && input::on_screen(c.wid) == Some(false)
}

impl Engine {
    /// The one place keyboard focus is borrowed: makes the agent's window key
    /// (without raising it or activating the app).
    ///
    /// In an app in the background that is all. In the app the user has in
    /// front, within one deadline per action (`PAUSE_WAIT`): focus already
    /// borrowed is given back first if the user is typing (focus is never held
    /// while waiting); then it waits for the user's pause, refuses while they
    /// are in a password field, notes their key count, and moves focus only if
    /// they are still paused. The user's typing past the deadline refuses with
    /// "Nothing was done".
    pub(super) fn borrow_key(&self, c: &mut Ctx) -> Result<()> {
        if c.wid == 0 {
            return Ok(());
        }
        // (Posted input comes through here before it goes out.)
        unseen::takes_input(c)?;
        if c.user_front != Some(c.pid) || c.user_focus.is_none() {
            let _ = skylight::focus_without_raise(c.pid, c.wid);
            return Ok(());
        }
        if would_move_user(c) {
            return Err(EngineError::NotActionable(format!(
                "The user is in another {} window, and yours is on a desktop that isn't showing (they may be in a full-screen window): a key or a pointer click for your window would take them to it. Nothing was done. Still possible there: reading, set_value, type_text into a field you name, and a click by element_index on a button or link of a page (it is pressed through Accessibility). For the rest, ask the user to bring your window to the desktop they are on, or open the page in another browser (open_window with app).",
                c.app.name
            )));
        }
        let deadline = *c
            .borrow_deadline
            .get_or_insert_with(|| Instant::now() + coexist::PAUSE_WAIT);
        loop {
            // Focus is never held while waiting: if the user isn't paused right
            // now (a key, a mouse button held), borrowed focus goes back first.
            let paused = coexist::keyboard_idle() >= coexist::PAUSE && !coexist::mouse_held();
            if c.borrowed && !paused {
                self.unborrow(c);
            }
            if !c.borrowed {
                let watch = c.user_focus.as_ref().and_then(|f| f.element.clone());
                let left = deadline.saturating_duration_since(Instant::now());
                if coexist::wait_for_pause(left, watch.as_ref()).is_none() {
                    return Err(EngineError::NotActionable(format!(
                        "The user is typing in {} right now; AnyCU waits for a pause before it acts next to them. Nothing was done. Try again in a moment.",
                        c.app.name
                    )));
                }
            }
            // Their caret moved while they typed: give back where it is now
            // (only while they hold focus: otherwise this reads the agent's).
            if !c.borrowed {
                let now = coexist::read_focus(c.pid);
                if let Some(f) = c.user_focus.as_mut()
                    && now
                        .window
                        .as_ref()
                        .zip(f.window.as_ref())
                        .is_some_and(|(a, b)| a.same(b))
                {
                    *f = now;
                }
            }
            match c.user_focus.as_ref().map(coexist::user_in_secure_field) {
                Some(Some(false)) | None => {}
                Some(Some(true)) => {
                    self.unborrow(c);
                    return Err(EngineError::NotActionable(format!(
                        "The user is in a password field in {}; AnyCU won't borrow the keyboard there. Nothing was done.",
                        c.app.name
                    )));
                }
                Some(None) => {
                    self.unborrow(c);
                    return Err(EngineError::NotActionable(format!(
                        "AnyCU can't tell whether the user is in a password field in {} (their keyboard focus couldn't be read), so it won't borrow the keyboard. Nothing was done. Try again in a moment.",
                        c.app.name
                    )));
                }
            }
            if c.borrowed {
                tally(c);
            }
            let k = coexist::key_count();
            if coexist::keyboard_idle() < coexist::PAUSE || coexist::mouse_held() {
                // They started again in between: give focus back (top of the
                // loop) and wait again, within the deadline.
                continue;
            }
            let _ = skylight::focus_without_raise(c.pid, c.wid);
            if !c.borrowed {
                c.borrowed_at = Some(Instant::now());
            }
            c.borrowed = true;
            c.k0 = Some(k);
            c.k_post = None;
            let hooks = self.inner.dev_hooks.lock().unwrap().clone();
            if let Some(m) = &hooks.mark {
                let _ = std::fs::write(m, b"");
            }
            if let Some(h) = hooks.hold {
                sleep(h);
            }
            return Ok(());
        }
    }

    /// Gives borrowed focus back to the user mid-action (their key window,
    /// main window, field and caret), counting keys they pressed meanwhile.
    pub(super) fn unborrow(&self, c: &mut Ctx) {
        if !c.borrowed {
            return;
        }
        tally(c);
        if let Some(f) = c.user_focus.clone() {
            coexist::restore(c.pid, &f);
        }
        c.borrowed = false;
        c.k0 = None;
        c.k_post = None;
    }

    /// Right before each post of keys in the user's front app: if they pressed
    /// a key since focus was borrowed (or since the agent's last post), focus is
    /// given back at once and borrowed again after their next pause (within the
    /// action's deadline), and the keys go to the agent's window only then.
    /// Keys they pressed are counted (`Outcome::interfered`). `key` and
    /// `target` are what the focus checks need after a new borrow.
    pub(super) fn keys_clear(
        &self,
        c: &mut Ctx,
        key: Option<KeyCombo>,
        target: Option<&Element>,
    ) -> Result<()> {
        self.clear_before_post(c, Some((key, target)))
    }

    /// `keys_clear`; `keys` None for a pointer event (no focus checks after a
    /// new borrow, and no primer click).
    pub(super) fn clear_before_post(
        &self,
        c: &mut Ctx,
        keys: Option<(Option<KeyCombo>, Option<&Element>)>,
    ) -> Result<()> {
        // Where the keys go: checked by the caller just before (focus checks,
        // the agent's window). A Tab or Return the agent sent may move it, so
        // callers note it again after those (`note_keys_to`).
        if keys.is_some() && c.borrowed && c.keys_to.is_none() {
            self.note_keys_to(c);
        }
        loop {
            if !c.borrowed {
                return Ok(());
            }
            if tally(c) == 0 {
                c.k_post = Some(coexist::key_count());
                return Ok(());
            }
            self.unborrow(c);
            match keys {
                Some((key, target)) => {
                    self.ensure_key(c)?;
                    // Giving focus back put the user's field in focus again
                    // (in a window they share): the keys go on only into the
                    // element they were going to.
                    self.refocus_keys_to(c)?;
                    self.guard_focus(c, key)?;
                    self.keys_go_to_agent(c, target)?;
                }
                None => self.borrow_key(c)?,
            }
        }
    }

    /// Notes the app's focused element as where the agent's keys go now.
    pub(super) fn note_keys_to(&self, c: &mut Ctx) {
        c.keys_to = Element::application(c.pid).element_attr("AXFocusedUIElement");
    }

    /// After focus was given back and borrowed again mid-action: puts keyboard
    /// focus back on `keys_to` (150 ms to land), or gives focus back and
    /// refuses, so no key goes to another element.
    pub(super) fn refocus_keys_to(&self, c: &mut Ctx) -> Result<()> {
        let Some(k) = c.keys_to.clone() else {
            return Ok(());
        };
        let on = |pid: i32| {
            Element::application(pid)
                .element_attr("AXFocusedUIElement")
                .is_some_and(|f| f.same(&k))
        };
        if !on(c.pid) {
            let _ = k.set_bool("AXFocused", true);
            let until = Instant::now() + Duration::from_millis(150);
            while !on(c.pid) && Instant::now() < until {
                sleep(Duration::from_millis(10));
            }
        }
        if on(c.pid) {
            return Ok(());
        }
        self.unborrow(c);
        Err(EngineError::NotActionable(format!(
            "The user typed in {} while your keys were going out, so AnyCU gave their focus back; afterwards keyboard focus didn't return to the element your keys were going to, so no more keys were sent.",
            c.app.name
        )))
    }

    /// Refuses keyboard input when the element that will receive it is a
    /// password field, or when focus can't be read. Called inside the input
    /// lock, after the window is made key, so it checks what actually receives
    /// the keys. Tab and Escape stay allowed (they move focus or cancel).
    pub(super) fn guard_focus(&self, c: &Ctx, key: Option<KeyCombo>) -> Result<()> {
        // No window: no field can have focus (shortcuts go to the menu bar).
        if c.wid == 0 {
            return Ok(());
        }
        if key.is_some_and(|k| k.flags == 0 && (k.key == 48 || k.key == 53)) {
            return Ok(());
        }
        let app = Element::application(c.pid);
        match app.attr("AXFocusedUIElement") {
            Ok(Some(Value::Element(el))) => not_a_password(&el),
            Ok(_) => Ok(()),
            Err(e) => Err(EngineError::NotActionable(format!(
                "AnyCU can't tell which field has keyboard focus in {} ({e}), so it won't type. Try again.",
                c.app.name
            ))),
        }
    }

    /// Makes the target window key for the app (without raising it or
    /// activating the app) before keyboard input. Sent every time: an app's own
    /// "focused window" can already be the target while the window server still
    /// routes nothing to it (Chromium and Electron then drop the keys).
    /// Chromium and Electron also need the off-screen primer click before they
    /// accept keys (an Accessibility focus or press doesn't count as input).
    ///
    /// Focus is borrowed through `borrow_key`, which checks the user's pause
    /// again right before (the action may have spent a while reading the app
    /// since `begin`, and the user may have started typing again meanwhile).
    /// After the first keys of a `type_text` into a text field (`piece`): `Ok(true)` once
    /// the field's value changed (within 300 ms), or, for a field without a value, once the
    /// agent's window shows the piece (`shown_instead`; `was`: read right before the piece
    /// went out). Otherwise the keys didn't reach the field, and may have reached another
    /// window: refuses, so nothing more is sent. (What went out is said by `partly_sent`.)
    pub(super) fn keys_arrived(
        &self,
        c: &Ctx,
        field: Option<&Element>,
        before: Option<&str>,
        was: &Before,
        piece: &str,
    ) -> Result<bool> {
        let Some(f) = field else { return Ok(true) };
        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            let now = f.str_attr("AXValue");
            if now.as_deref() != before
                || (now.is_none() && shown_instead(c, f, was, piece).is_some())
            {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                break;
            }
            sleep(Duration::from_millis(10));
        }
        Err(EngineError::NotActionable(if before.is_some() {
            "The first keys didn't show up in the field (it still reads the same), so AnyCU stopped and sent nothing more. The app may not take keyboard input in the background. Use set_value or paste for this field, or click it first.".into()
        } else {
            // (No set_value here: there is no value to read back, and Excel ignores it.)
            "The first keys didn't show up in your window (this field has no value to read), so AnyCU stopped and sent nothing more. The app may not take keyboard input in the background. Look at the window, then click the field and try again, or use paste.".to_string()
        }))
    }

    /// Posted keys reach a background app only while the window server's key routing
    /// for it is current (see `keyroute`). While that can't be known, no key goes out:
    /// a key sent anyway could land in the app the user is typing in.
    pub(super) fn keys_route(&self, c: &Ctx) -> Result<()> {
        if c.remote {
            return Ok(());
        }
        let in_front = coexist::front_app() == Some(c.pid);
        match self.inner.route.uncertain(c.pid, in_front) {
            None => Ok(()),
            Some(why) => Err(EngineError::NotActionable(format!(
                "AnyCU can't be sure keys would reach {app} in the background ({why}): a key sent now could land in the app the user is using instead. No key was sent. Nothing was done. Use the control itself instead (click the button or the menu command, set_value or paste for text), or ask the user to click once in {app}'s window: after that, keys work there again.",
                app = c.app.name
            ))),
        }
    }

    /// Before a menu command is pressed through Accessibility: an app launched in the
    /// background and never used leaves its Edit commands disabled, and a press on a
    /// disabled item does nothing (seen with TextEdit: Paste, Undo, Select All,
    /// Transformations all silently did nothing until the app had handled a real event).
    /// One mouse event on the window is enough: the primer click (off the window's
    /// content). The app enables its items about a second later, which is waited for.
    /// Once per app process, and only when the item looks disabled: an app that is in
    /// use pays nothing, and an item that is disabled for a reason is pressed as before.
    pub(super) fn wake_menus(&self, c: &Ctx, item: &Element) {
        if c.remote || c.wid == 0 || item.bool_attr("AXEnabled") != Some(false) {
            return;
        }
        if !self.inner.menus_woken.lock().unwrap().insert(c.pid) {
            return;
        }
        let t0 = Instant::now();
        if skylight::prime(c.pid, c.wid).is_ok() {
            let until = Instant::now() + Duration::from_millis(1500);
            while item.bool_attr("AXEnabled") == Some(false) && Instant::now() < until {
                sleep(Duration::from_millis(40));
            }
        }
        trace(
            if item.bool_attr("AXEnabled") == Some(false) {
                "wake_menus (still disabled)"
            } else {
                "wake_menus (enabled)"
            },
            t0,
        );
    }

    /// Right before keys or a paste go out: the selection the agent made with
    /// `select_text` in the call before must still be there (getting the keyboard to a
    /// background window can drop it). It is set again; if it doesn't hold, nothing is
    /// sent, so a Delete or a paste never lands on a caret instead of the selection.
    pub(super) fn reselect(&self, c: &Ctx) -> Result<()> {
        let Some((el, loc, len)) = &c.sel_now else {
            return Ok(());
        };
        if text_range(el) == Some((*loc, *len)) {
            return Ok(());
        }
        let _ = el.set_range("AXSelectedTextRange", *loc, *len);
        let deadline = Instant::now() + Duration::from_millis(250);
        while text_range(el) != Some((*loc, *len)) && Instant::now() < deadline {
            sleep(Duration::from_millis(15));
        }
        if text_range(el) == Some((*loc, *len)) {
            return Ok(());
        }
        Err(EngineError::NotActionable(
            "The selection you made was lost before this could act on it, and it couldn't be put back. Nothing was sent. Select again, then repeat this.".into(),
        ))
    }

    /// After text went into field `f`: one of a Chromium browser's own fields (the address
    /// bar) may complete it, so it is read back before a Return (`same_in_bar`).
    pub(super) fn note_bar(&self, c: &mut Ctx, f: &Element, want: Option<&str>) {
        if let Some(want) = want
            && c.chromium
            && is_text_input(f)
            && anycu_ax::web_ancestry(f) == Some(false)
        {
            c.pending_bar = Some((f.clone(), want.to_string()));
        }
    }

    /// Right before Return goes to the address bar the agent just filled: it must hold the
    /// agent's text. The browser completes an address inline (".../do" becomes
    /// ".../download.html", the added part selected) and Return would open the completed one,
    /// which nobody asked for or judged. A completion is deleted once, with the key a person
    /// would use (the browser then stops completing); anything else in the bar refuses.
    fn same_in_bar(&self, c: &mut Ctx) -> Result<()> {
        let Some((bar, want)) = c.bar_now.clone() else {
            return Ok(());
        };
        let focus = Element::application(c.pid).element_attr("AXFocusedUIElement");
        if !focus.is_some_and(|f| f.same(&bar)) {
            return Ok(());
        }
        let read = || bar.str_attr("AXValue").unwrap_or_default();
        // Keys are handled a moment after they are posted: the bar gets time to show them.
        let mut until = Instant::now() + Duration::from_millis(500);
        let mut deleted = false;
        let mut now = read();
        while !bar_holds(&now, &want) && Instant::now() < until {
            if !deleted && is_completed(&now, text_range(&bar), &want) {
                let delete = KeyCombo { key: 51, flags: 0 };
                self.keys_clear(c, Some(delete), Some(&bar))?;
                input::press_key(c.pid, delete).map_err(|e| EngineError::Input(e.to_string()))?;
                deleted = true;
                until = Instant::now() + Duration::from_millis(500);
            }
            sleep(Duration::from_millis(10));
            now = read();
        }
        if bar_holds(&now, &want) {
            return Ok(());
        }
        Err(EngineError::NotActionable(format!(
            "The address bar holds \"{}\", not the \"{}\" you put there (the browser completed or changed it), so Return was not sent. Nothing was opened. Set the whole address with set_value, then press Return.",
            preview(&now),
            preview(&want)
        )))
    }

    /// `keys_route`, then the primer click (see the free `prime_keys`).
    pub(super) fn prime_keys(&self, c: &Ctx) -> Result<()> {
        self.keys_route(c)?;
        prime_keys(c)
    }

    /// Test hook (dev builds only): mark every background app's key route uncertain
    /// (`Some(true)`), certain (`Some(false)`), or as observed (`None`).
    pub fn set_dev_key_route(&self, uncertain: Option<bool>) {
        self.inner.route.force(uncertain);
    }

    pub(super) fn ensure_key(&self, c: &mut Ctx) -> Result<()> {
        self.borrow_key(c)?;
        if c.wid != 0 && c.web {
            let _ = skylight::prime(c.pid, c.wid);
        }
        Ok(())
    }

    /// Typing or pasting into a system panel's field (see `remote`): the text is
    /// inserted through Accessibility. `None` when the target isn't in a panel.
    pub(super) fn remote_insert(
        &self,
        c: &mut Ctx,
        target: Option<&Node>,
        text: &str,
        verb: &str,
    ) -> Result<Option<String>> {
        let field = match target {
            Some(n) => Some(n.element.clone()),
            None => Element::application(c.pid)
                .element_attr("AXFocusedUIElement")
                .or_else(|| {
                    c.remote
                        .then(|| {
                            panel_focus(
                                c,
                                &Snapshot::capture(&c.window, self.limits(&c.app.bundle_id)),
                            )
                        })
                        .flatten()
                }),
        };
        let Some(field) = field.filter(|f| remote::is_remote(c.pid, f)) else {
            if c.remote && target.is_none() {
                return Err(EngineError::NotActionable(
                    "No field in this system panel has keyboard focus. Pass the field's element_index.".into(),
                ));
            }
            return Ok(None);
        };
        not_a_password(&field)?;
        // (Safari's pages are another process's too, and focus can move after the check.)
        not_held(c, &field)?;
        if has_line_break(text) {
            return Err(EngineError::NotActionable(
                "This system panel's fields take one line: type the text without line breaks, then press_key Return to press its default button.".into(),
            ));
        }
        if !is_text_input(&field) {
            return Err(EngineError::NotActionable(remote::no_route("typing")));
        }
        if target.is_some() {
            let _ = field.set_bool("AXFocused", true);
        }
        c.panel_field = Some(field.clone());
        remote::insert_text(&field, text).map_err(EngineError::NotActionable)?;
        let now = field.str_attr("AXValue").unwrap_or_default();
        Ok(Some(format!(
            "{verb} \"{}\" (the field now reads \"{}\")",
            preview(text),
            preview(&now)
        )))
    }

    /// Sets an element's value directly (text fields, sliders, checkboxes…).
    pub fn set_value(
        &self,
        query: &str,
        index: u32,
        value: &str,
        expect: Option<&str>,
        approved: &Approved,
    ) -> Result<Outcome> {
        self.with_ctx(query, |c| {
            self.before_choice(c, index)?;
            let n = self.resolve(c, index)?;
            check_expect(&n, expect)?;
            not_a_password(&n.element)?;
            same_terminal(&c.app.bundle_id, approved.terminal.as_ref(), Some(&n.element))?;
            let before = self.probe(c, Some(&n));
            // A web text field in the browser the user has in front: the value is
            // set through Accessibility only, and the page's focus isn't moved
            // (that could make the agent's window key while the user types).
            let browser_text = c.chromium
                && is_text_role(&n.role)
                && coexist::front_app() == Some(c.pid);
            let web = anycu_ax::web_ancestry(&n.element);
            if browser_text && web.is_none() {
                return Err(EngineError::NotActionable(format!(
                    "AnyCU can't tell whether [{}] is a field of the page (it couldn't read where it sits), and the user is using {}, so it won't set it. Nothing was changed. Try again in a moment.",
                    n.index, c.app.name
                )));
            }
            let ax_web = browser_text && web == Some(true);
            self.begin_with(c, Some(&n), !ax_web, false)?;
            if ax_web {
                // The same guards as typing there (`web_ax_insert`): not the
                // field the user is in, only in the agent's window, and not
                // in an app that moved focus on an earlier set.
                let check = AxInsertCheck {
                    in_window: coexist::in_window(&n.element, &c.window),
                    is_user_field: c
                        .user_focus
                        .as_ref()
                        .and_then(|u| u.element.as_ref())
                        .is_some_and(|u| u.same(&n.element)),
                    secure: Some(n.secure),
                    native: true,
                    text_area: true,
                    has_tab: false,
                    has_break: false,
                    moves_focus: self.inner.ax_moves_focus.lock().unwrap().contains(&c.pid),
                };
                if let Some(why) = ax_insert_refusal(&check) {
                    return Err(EngineError::NotActionable(format!(
                        "[{}] {why} Nothing was changed.",
                        n.index
                    )));
                }
            }
            if matches!(n.role.as_str(), "AXPopUpButton" | "AXMenuButton") {
                // A pop-up's value is its chosen option: choose it like a person would.
                let did = self.choose_option(c, &n, value, approved)?;
                return self.finish(c, did, &before, Some(&n), Wait::Sync, vec![]);
            }
            let old_value = value_text(&n.element);
            let windows = ax_web.then(|| key_and_main(c.pid));
            if is_text_role(&n.role) && !ax_web {
                // Keys pressed next (Return) should go to this field.
                let _ = n.element.set_bool("AXFocused", true);
            }
            if ax_web {
                c.ax_routed = true;
            }
            let r =
                n.element
                    .set_string("AXValue", value)
                    .or_else(|e| match value.parse::<f64>() {
                        Ok(num) => n.element.set_number("AXValue", num),
                        Err(_) => Err(e),
                    });
            r.map_err(|e| {
                EngineError::Ax(format!(
                    "could not set the value of [{}]: {e}. Nothing was changed; for a text field try type_text.",
                    n.index
                ))
            })?;
            // Read it back: report what the element shows now.
            let deadline = Instant::now() + Duration::from_millis(300);
            let mut now = value_text(&n.element);
            while now.as_deref() != Some(value) && Instant::now() < deadline {
                sleep(Duration::from_millis(15));
                now = value_text(&n.element);
            }
            if ax_web && now.as_deref() == Some(value) {
                // A page that rewrites the value (a mask, a length limit) does
                // it in its input handler: read it once more after that.
                now = settled_value(&n.element, now);
            }
            let mut extra = Vec::new();
            if let Some(w) = windows.and_then(|w| self.focus_moved(c, w)) {
                extra.push(w);
            }
            if ax_web {
                c.agent_focus = Some(n.element.clone());
                c.agent_unfocused = true;
            }
            let check = match &now {
                Some(v) if v == value => "Verified: it now shows that value.".to_string(),
                Some(v) if Some(v) == old_value.as_ref() => {
                    return Err(EngineError::NotActionable(format!(
                        "[{}] {} didn't take the value: it still shows \"{}\". Nothing changed. Try type_text (text fields) or select (pop-up menus).",
                        n.index,
                        node_label(&n),
                        preview(v)
                    )));
                }
                Some(v) => format!(
                    "Note: it now shows \"{}\" (the app adjusted the value).",
                    preview(v)
                ),
                None => "Note: AnyCU couldn't read the value back.".to_string(),
            };
            extra.insert(0, check);
            self.note_bar(c, &n.element, Some(value));
            if ax_web {
                extra.push(format!(
                    "(Set through Accessibility: the user is using {}, so the keyboard wasn't borrowed.)",
                    c.app.name
                ));
            }
            let did = format!(
                "Set [{}] {} to \"{}\"",
                n.index,
                node_label(&n),
                preview(value)
            );
            self.finish(c, did, &before, Some(&n), Wait::Sync, extra)
        })
    }

    /// After an Accessibility-only change in the user's front app: if the app
    /// moved its key or main window anyway, the user's focus is given back at
    /// once, the route is refused in that app from then on, and a warning is
    /// returned.
    pub(super) fn focus_moved(
        &self,
        c: &mut Ctx,
        was: (Option<Element>, Option<Element>),
    ) -> Option<String> {
        let now = key_and_main(c.pid);
        let differs = |a: &Option<Element>, b: &Option<Element>| match (a, b) {
            (Some(a), Some(b)) => !a.same(b),
            (Some(_), None) => true,
            _ => false,
        };
        if !differs(&was.0, &now.0) && !differs(&was.1, &now.1) {
            return None;
        }
        let back = c
            .user_focus
            .clone()
            .map(|f| coexist::restore(c.pid, &f))
            .unwrap_or(false);
        self.inner.ax_moves_focus.lock().unwrap().insert(c.pid);
        Some(format!(
            "Warning: {} moved keyboard focus when the value was set; it was {}. AnyCU won't set web text in {} this way again while the user is using it.",
            c.app.name,
            if back {
                "given back to the user's window"
            } else {
                "given back, but their window may not be key again"
            },
            c.app.name
        ))
    }

    /// After an Accessibility-only insert the page's focus isn't on the field
    /// the agent filled (`agent_unfocused`): keys sent next (Return) must go
    /// there. Called inside the borrow; puts the page's focus on that field and
    /// checks it landed (150 ms), or gives focus back and refuses.
    pub(super) fn refocus_agent_field(&self, c: &mut Ctx) -> Result<()> {
        if !c.agent_unfocused {
            return Ok(());
        }
        let Some(af) = c
            .agent_focus
            .clone()
            .filter(|a| coexist::in_window(a, &c.window))
        else {
            c.agent_unfocused = false;
            return Ok(());
        };
        let on = |pid: i32| {
            Element::application(pid)
                .element_attr("AXFocusedUIElement")
                .is_some_and(|f| f.same(&af))
        };
        if !on(c.pid) {
            let _ = af.set_bool("AXFocused", true);
            let until = Instant::now() + Duration::from_millis(150);
            while !on(c.pid) && Instant::now() < until {
                sleep(Duration::from_millis(10));
            }
            if !on(c.pid) {
                self.unborrow(c);
                return Err(EngineError::NotActionable(
                    "Couldn't put keyboard focus back on the field your text went into, so no key was sent. Nothing was done. Click the field first, or pass its element_index."
                        .into(),
                ));
            }
        }
        c.agent_unfocused = false;
        Ok(())
    }

    /// Puts text into a web text field of the browser the user has in front,
    /// through Accessibility only: the field's whole value is set to what typing
    /// the text would give (at the field's caret if the page's focus is on it,
    /// else at the end). Refuses (and types nothing) where that can't stand in
    /// for typing, and never falls back to keys.
    pub(super) fn web_ax_insert(
        &self,
        c: &mut Ctx,
        f: &Element,
        index: Option<u32>,
        text: &str,
    ) -> Result<(AxText, Option<String>)> {
        let what = index
            .map(|i| format!("[{i}]"))
            .unwrap_or_else(|| "The field".into());
        let facts = anycu_ax::TextControlFacts::read(f);
        let role = facts.role.clone().unwrap_or_default();
        let secure = anycu_ax::is_secure(f);
        let check = AxInsertCheck {
            in_window: coexist::in_window(f, &c.window),
            is_user_field: c
                .user_focus
                .as_ref()
                .and_then(|u| u.element.as_ref())
                .is_some_and(|u| u.same(f)),
            secure,
            native: facts.native(),
            text_area: role == "AXTextArea",
            has_tab: text.contains('\t'),
            has_break: has_line_break(text),
            moves_focus: self.inner.ax_moves_focus.lock().unwrap().contains(&c.pid),
        };
        if let Some(why) = ax_insert_refusal(&check) {
            return Err(EngineError::NotActionable(format!(
                "{what} {why} Nothing was typed."
            )));
        }
        let Some(before) = f.str_attr("AXValue") else {
            return Err(EngineError::NotActionable(format!(
                "{what}'s text can't be read, so AnyCU can't put text in it without the keyboard while the user is using {}. Nothing was typed.",
                c.app.name
            )));
        };
        let text = if check.text_area {
            coexist::normalize_breaks(text)
        } else {
            text.to_string()
        };
        // At the caret only if the page's focus is on this field; else at the end.
        let sel = (f.bool_attr("AXFocused") == Some(true))
            .then(|| text_range(f))
            .flatten();
        let expected =
            coexist::splice_utf16(&before, sel, &text).unwrap_or_else(|| format!("{before}{text}"));
        if expected == before {
            return Ok((AxText::Exact(before), None));
        }
        let windows = key_and_main(c.pid);
        // Only `AXValue`. Never `AXFocused` or `AXSelectedTextRange`, never a
        // click or a key: any of them can make the agent's window key (or move
        // the page's focus) while the user types, and their keys would then
        // land in the agent's field, which is the bug this route exists to avoid.
        let set = f.set_string("AXValue", &expected);
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut now = f.str_attr("AXValue");
        while now.as_deref() != Some(expected.as_str()) && Instant::now() < deadline {
            sleep(Duration::from_millis(15));
            now = f.str_attr("AXValue");
        }
        if now.as_deref() == Some(expected.as_str()) {
            // The page may rewrite it in its input handler (a mask, a limit).
            now = settled_value(f, now);
        }
        let warning = self.focus_moved(c, windows);
        let result = match now {
            Some(v) if v == expected => AxText::Exact(v),
            Some(v) if v == before => {
                let why = set.err().map(|e| format!(" ({e})")).unwrap_or_default();
                return Err(EngineError::NotActionable(format!(
                    "{what} didn't take text through Accessibility{why}, and the user is using {app}, so AnyCU won't borrow the keyboard there. Nothing was typed. Try again when they're not using {app}.{}",
                    warning.map(|w| format!(" {w}")).unwrap_or_default(),
                    app = c.app.name
                )));
            }
            Some(v) => AxText::Adjusted(v),
            None => AxText::Unread,
        };
        c.agent_focus = Some(f.clone());
        c.agent_unfocused = true;
        Ok((result, warning))
    }

    /// Types text into the focused element, or into `index` after focusing it.
    pub fn type_text(
        &self,
        query: &str,
        text: &str,
        index: Option<u32>,
        expect: Option<&str>,
        approved: &Approved,
    ) -> Result<Outcome> {
        self.with_ctx(query, |c| {
            let target = match index {
                Some(i) => {
                    let n = self.resolve(c, i)?;
                    check_expect(&n, expect)?;
                    same_terminal(&c.app.bundle_id, approved.terminal.as_ref(), Some(&n.element))?;
                    Some(n)
                }
                None => None,
            };
            let before = self.probe(c, target.as_ref());
            // The browser the user has in front: text for a web field goes in
            // through Accessibility only, so their keyboard is never borrowed
            // for it (see `web_ax_insert`).
            let field = match &target {
                Some(n) => Some(n.element.clone()),
                None => c
                    .agent_focus
                    .clone()
                    .filter(|f| f.attr("AXRole").is_ok() && coexist::in_window(f, &c.window)),
            };
            let browser_front = c.chromium && coexist::front_app() == Some(c.pid);
            // Until a rich-editor marker is known (`RICH_EDIT_ATTRS`), a web
            // text area can't be told from a rich editor: it takes keys, under
            // `borrow_key`, instead of a whole-value set.
            let area_by_keys = anycu_ax::RICH_EDIT_ATTRS.is_empty()
                && field
                    .as_ref()
                    .is_some_and(|f| f.str_attr("AXRole").as_deref() == Some("AXTextArea"));
            // Whether the field is web content; `None` when that can't be read.
            let web = field.as_ref().map(anycu_ax::web_ancestry);
            if browser_front && web == Some(None) {
                return Err(EngineError::NotActionable(format!(
                    "AnyCU can't tell whether {} is a field of the page (it couldn't read where it sits), and the user is using {}, so it won't borrow the keyboard there. Nothing was typed. Try again in a moment.",
                    index.map(|i| format!("[{i}]")).unwrap_or_else(|| "the field".into()),
                    c.app.name
                )));
            }
            let ax_web = browser_front && !area_by_keys && web == Some(Some(true));
            let unnamed = browser_front && field.is_none();
            self.begin_with(c, target.as_ref(), !(ax_web || unnamed), false)?;
            if let Some(done) = self.remote_insert(c, target.as_ref(), text, "Typed")? {
                return self.finish(c, done, &before, target.as_ref(), Wait::Sync, vec![]);
            }
            if unnamed {
                return Err(EngineError::NotActionable(format!(
                    "The user is using {}, so AnyCU types only into a field you name there. Nothing was typed. Pass the element_index of the field to type into.",
                    c.app.name
                )));
            }
            if ax_web {
                let f = field.clone().expect("ax_web has a field");
                if target.is_none() {
                    same_checked_field(c, approved, Some(f.clone()))?;
                }
                c.ax_routed = true;
                let (r, warning) = self.web_ax_insert(c, &f, index, text)?;
                let did = match &target {
                    Some(n) => format!("Typed \"{}\" into [{}] {}", preview(text), n.index, node_label(n)),
                    None => format!("Typed \"{}\"", preview(text)),
                };
                let mut extra = vec![match r {
                    AxText::Exact(v) => format!("Verified: the field now reads \"{}\".", preview_tail(&v)),
                    AxText::Adjusted(v) => format!("Note: the page changed it to \"{}\".", preview_tail(&v)),
                    AxText::Unread => "Note: AnyCU couldn't read the field back; check it with get_app_state.".into(),
                }];
                extra.extend(warning);
                extra.push(format!(
                    "(Set through Accessibility: the user is using {}, so the keyboard wasn't borrowed. The page got input/change events, not key presses.)",
                    c.app.name
                ));
                return self.finish(c, did, &before, target.as_ref(), Wait::Sync, extra);
            }
            let user_here = c.user_front == Some(c.pid);
            if target.is_none() && self.sharing_window(c) {
                // The user's own field may have focus in this shared window: type
                // only into the field the agent itself last focused.
                match c
                    .agent_focus
                    .clone()
                    .filter(|f| f.attr("AXRole").is_ok() && coexist::in_window(f, &c.window))
                {
                    Some(f) => {
                        let _ = f.set_bool("AXFocused", true);
                    }
                    None => {
                        return Err(EngineError::NotActionable(format!(
                            "The user is working in this {} window, so its focused field may be theirs. Nothing was typed. Pass the element_index of the field to type into.",
                            c.app.name
                        )));
                    }
                }
            }
            // A native text field: insert the text through Accessibility when the
            // field takes it, so no key is posted at all. Posted keys reach a
            // background app only while its window holds key focus; when that
            // doesn't take, the window server can hand them to the window that
            // really has the keyboard (the user's). Line breaks go in as text in a
            // text area (a one-line field: Return presses its default button,
            // which only keys do). Web fields don't take `AXSelectedText` unless
            // the page's focus is on them.
            let as_text = coexist::normalize_breaks(text);
            // Not in Chromium-based apps: their address bar and other native fields take
            // `AXSelectedText` at a caret of their own (text is added, not replaced), and
            // their keys are routed with an authentication the window server checks.
            if !text.contains('\t') && !text.is_empty() && !c.chromium {
                let field = match &target {
                    Some(n) => Some(n.element.clone()),
                    // No field named: the one the agent focused, else the app's focused
                    // element in the agent's window (where keys would have gone).
                    None => c
                        .agent_focus
                        .clone()
                        .filter(|f| coexist::in_window(f, &c.window))
                        .or_else(|| {
                            Element::application(c.pid)
                                .element_attr("AXFocusedUIElement")
                                .filter(|f| coexist::in_window(f, &c.window))
                        }),
                };
                if let Some(f) = field.filter(is_text_input)
                    && (!has_line_break(text) || f.str_attr("AXRole").as_deref() == Some("AXTextArea"))
                    && anycu_ax::web_ancestry(&f) == Some(false)
                {
                    not_a_password(&f)?;
                    if target.is_none() {
                        same_checked_field(c, approved, Some(f.clone()))?;
                    }
                    // (`before_v` and the caret are read after it: they say what the text replaces.)
                    if c.sel_now.as_ref().is_some_and(|(el, ..)| el.same(&f)) {
                        self.reselect(c)?;
                    }
                    let text = as_text.as_str();
                    let before_v = f.str_attr("AXValue");
                    let want = expected_after(before_v.as_deref(), text_range(&f), text);
                    if f.set_string("AXSelectedText", text).is_ok() {
                        let deadline = Instant::now() + Duration::from_millis(300);
                        let mut now = f.str_attr("AXValue");
                        while Instant::now() < deadline
                            && now != want
                            && (want.is_some() || now == before_v)
                        {
                            sleep(Duration::from_millis(15));
                            now = f.str_attr("AXValue");
                        }
                        // Changed at all: the text went in (it is never typed
                        // again); verified only if it reads exactly as expected.
                        if let Some(v) = now.filter(|v| Some(v) != before_v.as_ref()) {
                            c.agent_focus = Some(f.clone());
                            let did = format!("Typed \"{}\"", preview(text));
                            let mut extra: Vec<String> = typed_check(
                                before_v.as_deref(),
                                want.as_deref(),
                                text,
                                Some(&v),
                                false,
                            )
                            .into_iter()
                            .collect();
                            extra.push(if user_here {
                                "(Inserted through Accessibility: the user is using this app, so the keyboard wasn't borrowed.)".into()
                            } else {
                                "(Inserted through Accessibility: no keys were sent.)".into()
                            });
                            return self.finish(c, did, &before, target.as_ref(), Wait::Sync, extra);
                        }
                    }
                }
            }
            // From here on Tabs and line breaks are keys.
            if c.web && return_after_tab(text) {
                return Err(EngineError::NotActionable(
                    "A line break after a Tab would press whatever the Tab leads to. Nothing was typed. Type into each field by its element_index and press Return as its own step, or use paste for text with Tabs in it.".into(),
                ));
            }
            let mut covered_note: Option<String> = None;
            if let Some(n) = &target {
                not_a_password(&n.element)?;
                // Web content takes keys only after a real click; elsewhere AX focus is enough.
                let ax_focused = !c.web && n.element.set_bool("AXFocused", true).is_ok();
                if !ax_focused || !focus_is_on(c.pid, n) {
                    match self.visible_point(c, n) {
                        Ok(p) => {
                            self.pixel(c, |pid, wid, origin| {
                                skylight::click(pid, wid, p, origin, MouseButton::Left, 1)
                            })?;
                        }
                        // Something covers the field (a chip, a floating label, an
                        // overlay). Never a click through it: the field is asked to take
                        // focus through Accessibility instead, and typing goes on only
                        // if focus really lands in it (the keys are then checked as
                        // always: the first must show up in the field, and the result is
                        // read back).
                        Err(covered)
                            if may_focus_instead(&covered)
                                && c.web
                                && is_text_input(&n.element) =>
                        {
                            self.borrow_key(c)?;
                            let _ = n.element.set_bool("AXFocused", true);
                            let deadline = Instant::now() + Duration::from_millis(350);
                            while !focus_is_on(c.pid, n) && Instant::now() < deadline {
                                sleep(Duration::from_millis(20));
                            }
                            if !focus_is_on(c.pid, n) {
                                return Err(with_note(
                                    covered,
                                    "The field also didn't take keyboard focus through Accessibility, so nothing was typed. What you can do: click the covering element by its own element_index if that is how the page opens this field, or use set_value on the field.",
                                ));
                            }
                            covered_note = Some(
                                "(Another element covers this field, so it was focused through Accessibility; nothing was clicked through.)"
                                    .to_string(),
                            );
                        }
                        Err(e) => return Err(e),
                    }
                    let deadline = Instant::now() + Duration::from_millis(300);
                    while !focus_is_on(c.pid, n) && Instant::now() < deadline {
                        sleep(Duration::from_millis(20));
                    }
                }
                if !focus_is_on(c.pid, n) {
                    let now = Element::application(c.pid)
                        .element_attr("AXFocusedUIElement")
                        .filter(|f| not_held(c, f).is_ok())
                        .and_then(|f| anycu_ax::read_node(&f))
                        .map(|f| short_line(&f))
                        .unwrap_or_else(|| "nothing".into());
                    return Err(EngineError::NotActionable(format!(
                        "Couldn't put keyboard focus in [{}] {} (focus is on {now}), so nothing was typed. Try click on it first, or set_value.",
                        n.index,
                        node_label(n)
                    )));
                }
            }
            let target_el = target.as_ref().map(|n| n.element.clone());
            let _guard = self.inner.input.lock().unwrap();
            self.ensure_key(c)?;
            if target.is_none() {
                self.refocus_agent_field(c)?;
            }
            self.guard_focus(c, None)?;
            self.keys_go_to_agent(c, target_el.as_ref())?;
            // The page may have answered the focus: no click checked what the field shows now.
            if covered_note.is_some()
                && let Some(n) = target.as_ref().filter(|n| !pointer::unchanged(n))
            {
                return Err(EngineError::Stale(format!(
                    "[{}] {} changed when it took the keyboard focus. Nothing was typed. Call get_app_state for a current element_index.",
                    n.index,
                    node_label(n)
                )));
            }
            if target.is_none() {
                same_keys_target(c, approved)?;
            } else {
                // (A named container can hand its focus to a terminal in it.)
                let el = Element::application(c.pid).element_attr("AXFocusedUIElement");
                same_terminal(&c.app.bundle_id, approved.terminal.as_ref(), el.as_ref())?;
            }
            // Text fields take whole strings; anything else gets one key per character.
            let focused = Element::application(c.pid).element_attr("AXFocusedUIElement");
            if target.is_none()
                && let Some(f) = &focused
                && let Some(fnode) = anycu_ax::read_node(f)
                && is_list_role(&fnode.role)
            {
                return Err(EngineError::NotActionable(format!(
                    "Keyboard focus is on {} (a list): typing there jumps the selection to matching items instead of entering text. Nothing was typed. Pass the element_index of the text field to type into, or use select to choose items.",
                    short_line(&fnode)
                )));
            }
            let started_in = focused.clone();
            let focus = focused.filter(is_text_input);
            let text_focus = focus.is_some();
            // A terminal takes the keys and shows no value to read back: xterm.js empties its
            // field after each key, and a prompt for a password echoes nothing.
            let in_terminal = approved.terminal.as_ref().is_some_and(|t| t.allowed.is_some())
                || terminal_at(focus.clone()).known == Some(true);
            let before_value = focus.as_ref().and_then(|f| f.str_attr("AXValue"));
            // Excel ends an entry when the keyboard goes back to another of its windows.
            let one_entry = coexist::one_entry(&c.app.bundle_id);
            let goes_back_to = c
                .user_focus
                .as_ref()
                .and_then(|f| f.window.clone())
                .filter(|w| one_entry && !coexist::in_window(w, &c.window));
            let mut in_entry = one_entry && focus.as_ref().is_some_and(coexist::stands_alone);
            // What the field must read once every key is handled (None: it can't
            // be told: a Tab moves focus, a line break in a one-line field
            // presses Return, or the caret is unknown in a field with text).
            let expected = focus.as_ref().and_then(|f| {
                let typed = if text.contains('\t') {
                    None
                } else if has_line_break(text) {
                    (f.str_attr("AXRole").as_deref() == Some("AXTextArea"))
                        .then(|| coexist::normalize_breaks(text))
                } else {
                    Some(text.to_string())
                }?;
                expected_after(before_value.as_deref(), text_range(f), &typed)
            });

            // Line breaks press Return and tabs press Tab; either can move focus
            // (to a password field, say), so focus is checked again after each.
            // Right before each post, the user mustn't have typed since focus
            // was borrowed (`keys_clear`).
            // Tripwire: the first keys must show up in the field before anything
            // more goes out. Keys that didn't arrive may have gone to another
            // window (see the Accessibility route above), so nothing else is sent:
            // no line break, no further text, not the rest of the line.
            // Only for a background app: in the user's front app (focus borrowed) keys
            // go where the user's own would, and waiting would hold their focus longer.
            self.prime_keys(c)?;
            self.reselect(c)?;
            let mut arrived = !text_focus || c.borrowed || in_terminal;
            let mut was_shown = Before::read(c.pid, focus.as_ref());
            let caret = focus.as_ref().and_then(text_range);
            let mut first_line = None;
            // In a page, a Tab or Return can have led to a button, which the next Return or space
            // would press unchecked: Return only where the text began, a space only in a field.
            let pid = c.pid;
            let focused_now = || Element::application(pid).element_attr("AXFocusedUIElement");
            let mut left: Option<Element> = None;
            // (The focus is reported a moment after a Tab. In an editor it can stay.)
            let moved_from = |left: &Option<Element>| {
                let end = Instant::now() + Duration::from_millis(300);
                let mut now = focused_now();
                while let (Some(n), Some(l)) = (&now, left)
                    && n.same(l)
                    && Instant::now() < end
                {
                    sleep(Duration::from_millis(20));
                    now = focused_now();
                }
                now
            };
            let led_away = |space: bool, left: &Option<Element>| {
                let now = moved_from(left);
                let ok = match (&now, &started_in) {
                    (Some(n), _) if space => is_text_input(n),
                    (Some(n), Some(s)) => n.same(s),
                    _ => false,
                };
                (!ok).then(|| {
                    EngineError::NotActionable(
                        "The keyboard focus moved while the text was typed, so the rest of it was not sent: it could have pressed a button. Look again with get_app_state.".into(),
                    )
                })
            };
            // The line breaks and tabs the field shows: one more says a key went into it.
            let breaks = |f: &Option<Element>| {
                let v = f.as_ref().and_then(|f| f.str_attr("AXValue"));
                v.map_or(0, |v| v.matches(['\n', '\r', '\t', '\u{2028}', '\u{2029}']).count())
            };
            // Text approved for a field may not run on into a terminal that a Tab or Return led to,
            // nor text approved for a terminal into another place. `was`: the focus before that
            // key and its breaks; the wait is once for each.
            // shortcut: a focus reported later than 250 ms gets the next piece of text; the check
            // before the Return after it still stops it from being run.
            let still = |c: &Ctx, was: Option<(Option<Element>, usize)>| {
                let el = match was.filter(|_| approved.terminal.is_some()) {
                    Some((f, n)) => {
                        let end = Instant::now() + Duration::from_millis(250);
                        settled_focus(f.as_ref(), Element::same, &focused_now, || breaks(&f) > n, || {
                            sleep(Duration::from_millis(15));
                            Instant::now() < end
                        })
                    }
                    None => focused_now(),
                };
                same_terminal(&c.app.bundle_id, approved.terminal.as_ref(), el.as_ref()).map_err(|_| {
                    // (Not `CheckChanged`: keys have gone out, so the call isn't tried again.)
                    EngineError::NotActionable(
                        "The keyboard focus moved into or out of a terminal while typing, so the rest wasn't typed. Look at the window before going on.".into(),
                    )
                })
            };
            // Whether a Tab or Return has gone out.
            let mut moved = false;
            let mut was = None;
            for (sep, line) in split_keys(text) {
                if let Some(k) = sep {
                    let combo = KeyCombo { key: k, flags: 0 };
                    // An address typed with its line break: the same check as for Return.
                    if k == 36
                        && let (Some(f), Some(l)) = (&focus, first_line.take())
                    {
                        let want = expected_after(before_value.as_deref(), caret, l);
                        self.note_bar(c, f, want.as_deref());
                        c.bar_now = c.pending_bar.take().or(c.bar_now.take());
                        self.same_in_bar(c)?;
                    }
                    if c.web && moved && k == 36 && let Some(e) = led_away(false, &left) {
                        return Err(e);
                    }
                    if moved {
                        still(c, was.take())?;
                    }
                    moved = true;
                    if approved.terminal.is_some() {
                        let f = focused_now();
                        let n = breaks(&f);
                        was = Some((f, n));
                    }
                    self.keys_clear(c, Some(combo), target_el.as_ref())?;
                    left = (c.web && k == 48).then(|| moved_from(&left)).flatten();
                    c.sent.push(if k == 48 { "Tab".into() } else { "Return".into() });
                    input::press_key(c.pid, combo)
                        .map_err(|e| EngineError::Input(e.to_string()))?;
                    sleep(Duration::from_millis(30));
                    self.guard_focus(c, None)?;
                    self.keys_go_to_agent(c, target_el.as_ref())?;
                    // A Tab (or Return) may have moved focus on purpose: the
                    // next keys go where it is now.
                    if c.borrowed {
                        self.note_keys_to(c);
                    }
                }
                if sep.is_none() {
                    first_line = Some(line);
                }
                if !line.is_empty() {
                    if c.web && moved && line.contains(' ') && let Some(e) = led_away(true, &left) {
                        return Err(e);
                    }
                    if moved {
                        still(c, was.take())?;
                    }
                    self.keys_clear(c, None, target_el.as_ref())?;
                    let mut rest = line;
                    if !arrived {
                        let (piece, more) = first_piece(line);
                        // (Again: a Return the text begins with can have changed it.)
                        was_shown = Before::read(c.pid, focus.as_ref());
                        c.sent.push(format!("\"{}\"", preview(piece)));
                        input::type_text(c.pid, piece)
                            .map_err(|e| EngineError::Input(e.to_string()))?;
                        arrived = self.keys_arrived(
                            c,
                            focus.as_ref(),
                            before_value.as_deref(),
                            &was_shown,
                            piece,
                        )?;
                        rest = more;
                        if !rest.is_empty() {
                            // The first keys can move the focus (Excel opens an editor in the
                            // cell): the rest is checked like keys after a Tab.
                            self.guard_focus(c, None)?;
                            self.keys_go_to_agent(c, target_el.as_ref())?;
                            still(c, None)?;
                            self.keys_clear(c, None, target_el.as_ref())?;
                            c.sent.pop();
                        }
                    }
                    if !rest.is_empty() {
                        c.sent.push(format!("\"{}\"", preview(line)));
                        let r = if text_focus {
                            input::type_text(c.pid, rest)
                        } else {
                            input::type_keys(c.pid, rest)
                        };
                        r.map_err(|e| EngineError::Input(e.to_string()))?;
                    }
                }
            }
            drop(_guard);
            if focus.is_none() || in_terminal {
                // Keys with no text field: let the app handle them first.
                self.release_focus_after(c, Duration::from_millis(150));
            }
            // Key events are processed asynchronously: wait until the field shows
            // the change, so the result is current.
            let mut extra = Vec::new();
            if in_terminal {
                extra.push(TERMINAL_UNREAD.into());
            } else if let Some(f) = &focus {
                let deadline = Instant::now() + Duration::from_millis(800);
                let last = split_keys(text).last().map(|s| s.1.to_string()).unwrap_or_default();
                // Every key is handled once the field reads what was expected,
                // or (when that can't be told, or the page adjusted it) once it
                // changed and shows the last line.
                let handled = |v: &Option<String>| {
                    (expected.is_some() && *v == expected)
                        || (*v != before_value
                            && v.as_deref()
                                .is_some_and(|v| shows_last_line(before_value.as_deref(), &last, v)))
                };
                // (A field without a value: what the agent's window shows instead.)
                let instead = |c: &Ctx, v: &Option<String>| {
                    (v.is_none() && before_value.is_none())
                        .then(|| shown_instead(c, f, &was_shown, &last))
                        .flatten()
                };
                let mut v = f.str_attr("AXValue");
                let mut shown = instead(c, &v);
                while Instant::now() < deadline && !handled(&v) && shown.is_none() {
                    sleep(Duration::from_millis(5));
                    v = f.str_attr("AXValue");
                    shown = instead(c, &v);
                }
                // Only then does the user get their focus back, so no key of the
                // agent's can land in the user's window.
                self.release_focus_after(c, Duration::from_millis(10));
                self.note_bar(c, f, expected.as_deref());
                extra.extend(typed_check(
                    before_value.as_deref(),
                    expected.as_deref(),
                    &last,
                    v.as_deref(),
                    text.is_empty(),
                ));
                in_entry = !last.is_empty() && (in_entry || shown.is_some());
                if let Some(s) = shown {
                    extra.push(format!(
                        "Your window shows the text now: \"{}\" (the field itself has no value to read back).",
                        preview_tail(&s)
                    ));
                } else if v.is_none() && before_value.is_none() && !text.is_empty() {
                    extra.push("Note: this field has no value to read back, and the end of the text wasn't seen in your window; check it with get_app_state.".into());
                }
            } else {
                extra.push("(Sent as key presses: the focused element is not a text field.)".into());
            }
            extra.extend(covered_note);
            let did = match &target {
                Some(n) => format!("Typed \"{}\" into [{}] {}", preview(text), n.index, node_label(n)),
                None => format!("Typed \"{}\"", preview(text)),
            };
            let mut out = self.finish(c, did, &before, target.as_ref(), Wait::Async, extra)?;
            // (Focus in an alert, or still in the entry, says nothing of the kind.)
            if in_entry
                && let Some(w) = goes_back_to
                && focused_now().is_some_and(|f| coexist::in_window(&f, &w))
            {
                out.text.push_str(&format!(
                    " {} ended this entry when the keyboard went back to its other window: a cell's whole content goes in one call (typing again replaces it).",
                    c.app.name
                ));
            }
            Ok(out)
        })
    }

    /// The button of a system panel (Open, Save) that `key` would press, for the policy: it is
    /// pressed without a click. `None`: it presses none there, or it can't be told which
    /// (`press_key` then refuses). `press_key` checks it again (`Approved::button`).
    pub fn key_button(&self, query: &str, key: &str) -> Result<Option<TargetInfo>> {
        let Some(combo) = KeyCombo::parse(key)
            .ok()
            .filter(|k| k.flags == 0 && matches!(k.key, 36 | 76 | 53))
        else {
            return Ok(None);
        };
        self.with_ctx(query, |c| {
            let (focus, in_panel) = focus_in_panel(c);
            if !in_panel {
                return Ok(None);
            }
            let snap = Snapshot::capture(&c.window, self.limits(&c.app.bundle_id));
            let button = panel_button(c, focus.as_ref(), &snap, combo);
            Ok(button.ok().flatten().map(|(_, info)| info))
        })
    }

    /// Presses a key or combination (`Return`, `cmd+s`, `shift+Tab`…). A non-zero
    /// `hold` keeps it down that long; that is always a posted key (menu commands,
    /// Accessibility text shortcuts and system panels can't be held), never with cmd.
    pub fn press_key(
        &self,
        query: &str,
        key: &str,
        hold: Duration,
        approved: &Approved,
    ) -> Result<Outcome> {
        let combo = KeyCombo::parse(key).map_err(|e| EngineError::Input(e.to_string()))?;
        let held = !hold.is_zero();
        if held && combo.flags & anycu_sys::kCGEventFlagMaskCommand != 0 {
            return Err(EngineError::NotActionable(format!(
                "{key} can't be held: a held key can't include cmd (cmd shortcuts run menu commands). Nothing was done."
            )));
        }
        self.with_ctx(query, |c| {
            if forbidden_combo(combo) || app_menu_key(c.pid, combo) {
                return Err(EngineError::NotActionable(format!(
                    "AnyCU doesn't send {key} for agents (it would quit, hide or act outside your window). Nothing was done."
                )));
            }
            let before = self.probe_page(c, None);
            self.begin(c, None)?;
            // A held key would keep the user's keyboard focus borrowed for the whole hold, and
            // what they type meanwhile would land in the agent's window.
            if held && c.user_front == Some(c.pid) {
                return Err(EngineError::NotActionable(format!(
                    "{key} can't be held while the user is in {}: their own typing would go to your window during the hold. Nothing was sent. Press it without duration, or try when they are in another app.",
                    c.app.name
                )));
            }
            use anycu_sys::kCGEventFlagMaskCommand as CMD;
            if self.sharing_window(c) && coexist::switches_tabs(combo.flags, combo.key) {
                return Err(EngineError::NotActionable(format!(
                    "{key} would change the tab or window the user is looking at in {}. Nothing was done. Use open_window to get a window of your own.",
                    c.app.name
                )));
            }
            if c.user_front == Some(c.pid)
                && combo.flags & CMD != 0
                && input::key_char(combo.key) == Some('n')
            {
                return Err(EngineError::NotActionable(format!(
                    "The user is using {}: a new window would open on top of theirs. Nothing was done. Use open_window, which opens one behind their window.",
                    c.app.name
                )));
            }
            let effect = if files::is_finder(&c.app.bundle_id) {
                let sel = files::selection(&c.snap).unwrap_or_default();
                let mut e =
                    files::key_effect(combo.flags, combo.key, &sel, window_folder(c).as_deref());
                if let Some(e) = e.as_mut()
                    && e.from_clipboard
                    && self.clipboard_is_agents()
                {
                    e.from_clipboard = false;
                }
                e
            } else {
                None
            };
            check_same_effect(&approved.effect, &effect)?;
            c.opening = folder_opened_by(c, combo);
            // A paste is allowed only while the clipboard holds the agent's own
            // copy (checked again here, right before the keys go out).
            let ch_now = input::key_char(combo.key);
            if combo.flags & CMD != 0 && ch_now == Some('v') && !self.clipboard_is_agents() {
                return Err(EngineError::NotActionable(
                    "The clipboard doesn't hold your own copy any more (the user copied something since), so nothing was pasted. Copy again first.".into(),
                ));
            }
            // A copy in a text field, a panel's too, replaces the clipboard: keep the
            // user's, and put it back after the agent pastes.
            let text_copy = combo.flags == CMD && matches!(ch_now, Some('c' | 'x'));
            let guard = self.inner.input.lock().unwrap();
            let (focus, in_panel) = focus_in_panel(c);
            if in_panel {
                if held {
                    return Err(EngineError::NotActionable(
                        "The keyboard focus is in a system panel, which takes keys only through Accessibility, and those can't be held. Nothing was done.".into(),
                    ));
                }
                self.guard_focus(c, Some(combo))?;
                let snap = Snapshot::capture(&c.window, self.limits(&c.app.bundle_id));
                let field = panel_focus(c, &snap);
                for f in focus.iter().chain(&field) {
                    not_held(c, f)?;
                }
                if let Some(f) = &field
                    && !(combo.flags == 0 && matches!(combo.key, 48 | 53))
                {
                    not_a_password(f)?;
                }
                let candidate = text_copy.then(|| self.clip_begin());
                if combo.flags == anycu_sys::kCGEventFlagMaskCommand
                    && let Some(done) = field.as_ref().map_or(Ok(None), |f| text_shortcut_in(f, combo))?
                {
                    drop(guard);
                    let extra = candidate.map(|c| self.clip_text_end(c)).unwrap_or_default();
                    return self.finish(c, format!("Pressed {key} ({done})"), &before, None, Wait::Sync, extra);
                }
                let button = panel_button(c, focus.as_ref(), &snap, combo)?;
                // The policy judged this key as a click on a button: only on that one.
                let now = button.as_ref().map(|(_, i)| (i.role.as_str(), i.label.as_str()));
                check_same_button(&approved.button, now)?;
                let done = match &button {
                    Some((b, i)) => {
                        b.perform("AXPress").map_err(|e| EngineError::NotActionable(e.to_string()))?;
                        format!("pressed the panel's \"{}\" button", i.label)
                    }
                    None => {
                        remote::close_menu(&snap).map_err(EngineError::NotActionable)?;
                        "closed the menu".into()
                    }
                };
                drop(guard);
                return self.finish(c, format!("Pressed {key} ({done})"), &before, None, Wait::Sync, vec![]);
            }
            check_same_button(&approved.button, None)?;
            self.ensure_key(c)?;
            self.refocus_agent_field(c)?;
            self.guard_focus(c, Some(combo))?;
            self.keys_go_to_agent(c, None)?;
            // The policy checked where these keys go (a multi-line web text
            // box, a messaging app): it must still be that element now that
            // focus is where they go.
            same_keys_target(c, approved)?;
            self.keys_clear(c, Some(combo), None)?;
            let has_cmd = combo.flags & anycu_sys::kCGEventFlagMaskCommand != 0;
            // Text editing shortcuts work through Accessibility in a text field: a
            // background app's menus are often out of date (items look disabled).
            let candidate = text_copy.then(|| self.clip_begin());
            if text_copy {
                self.reselect(c)?;
            }
            if combo.flags == anycu_sys::kCGEventFlagMaskCommand
                && let Some(f) = shortcut_field(c)
                && let Some(done) = text_shortcut_in(&f, combo)?
            {
                // Everything in the field is what the next action works on: a click just before
                // can still drop the selection a moment later (`reselect`).
                let all = (ch_now == Some('a'))
                    .then(|| f.str_attr("AXValue").map_or(0, |v| v.encode_utf16().count()))
                    .filter(|len| *len > 0);
                drop(guard);
                let extra = candidate.map(|c| self.clip_text_end(c)).unwrap_or_default();
                let out = self.finish(c, format!("Pressed {key} ({done})"), &before, None, Wait::Sync, extra)?;
                c.pending_sel = all.map(|len| (f, 0, len));
                return Ok(out);
            }
            let verify = |c: &Ctx, e: &Option<Effect>| {
                let mut v = e.as_ref().map(verify_effect).unwrap_or_default();
                v.extend(e.as_ref().and_then(|e| auto_selection_note(c, e)));
                v
            };
            // ⌘C/⌘X outside a text field copies items (Finder files): keep the
            // user's clipboard, and put it back once the agent has pasted.
            let ch = input::key_char(combo.key);
            let copying = has_cmd && matches!(ch, Some('c' | 'x'));
            let pasting = has_cmd && ch == Some('v');
            if copying {
                let mut g = self.inner.clip.lock().unwrap();
                let still_agents = g.as_ref().is_some_and(|x| x.count == pasteboard::change_count());
                if !still_agents {
                    *g = Some(ClipGuard {
                        saved: pasteboard::save(),
                        count: pasteboard::change_count(),
                    });
                }
            }
            // `wait`: how long the copy may take to reach the clipboard (longer after a menu
            // press the app didn't confirm: it may still be busy).
            let copy_note = |me: &Engine, wait: Duration| -> Vec<String> {
                if !copying {
                    return vec![];
                }
                let deadline = Instant::now() + wait;
                let start = me.inner.clip.lock().unwrap().as_ref().map(|g| g.count);
                while Some(pasteboard::change_count()) == start && Instant::now() < deadline {
                    sleep(Duration::from_millis(15));
                }
                let now = match start {
                    Some(s) => settled_change_count(s),
                    None => pasteboard::change_count(),
                };
                if Some(now) == start {
                    // Nothing was copied: keep nothing.
                    me.inner.clip.lock().unwrap().take();
                    return vec!["Nothing was copied (the clipboard didn't change).".into()];
                }
                if start.is_some_and(|s| now != s + 1) {
                    // Not only the agent's copy: the guard no longer matches the
                    // clipboard, so pasting it isn't allowed.
                    return vec![MIXED_COPY.into()];
                }
                if let Some(g) = me.inner.clip.lock().unwrap().as_mut() {
                    g.count = now;
                }
                let files = pasteboard::file_paths();
                let what = if files.is_empty() {
                    "Copied".to_string()
                } else {
                    format!("Copied {} ({})", counted(files.len(), "item"), files::names(&files, 8))
                };
                me.inner.just_copied.store(true, Ordering::Relaxed);
                vec![format!(
                    "{what} to the clipboard. The user's own clipboard is kept and put back after you paste."
                )]
            };
            let after_paste = |me: &Engine| -> Vec<String> {
                if pasting && me.restore_clipboard() {
                    vec!["The user's clipboard was put back.".into()]
                } else {
                    vec![]
                }
            };
            let mut disabled = None;
            if has_cmd && let Some(item) = menu_item_for(c.pid, combo) {
                let title = item.str_attr("AXTitle").unwrap_or_default();
                // Menu commands act on the app's main window: make it ours first.
                if c.window.bool_attr("AXMain") == Some(false) {
                    let _ = c.window.set_bool("AXMain", true);
                }
                self.wake_menus(c, &item);
                let looks_disabled = item.bool_attr("AXEnabled") == Some(false);
                // A background app's menus are validated lazily, so "disabled" may be
                // stale: press anyway and check that something changed.
                let focus = Element::application(c.pid).element_attr("AXFocusedUIElement");
                let before_v = focus.as_ref().and_then(|f| f.str_attr("AXValue"));
                // Once the press may have run, the key is never sent as well: that would
                // do it twice (paste twice, Paste Item / Move Item Here twice). Only an error
                // that says the press can't have happened falls back to the key.
                let pressed = match menu_press(item.perform("AXPress")) {
                    MenuPress::Done => Some(false),
                    MenuPress::Unconfirmed => Some(true),
                    // Falls through to the key event below.
                    MenuPress::NotDone => None,
                };
                if pressed.is_none() && looks_disabled {
                    disabled = Some(title.clone());
                }
                if let Some(unconfirmed) = pressed {
                    let mut extra = Vec::new();
                    if looks_disabled && !unconfirmed {
                        sleep(Duration::from_millis(80));
                        let after = focus.as_ref().and_then(|f| f.str_attr("AXValue"));
                        if before_v.is_none() || after == before_v {
                            extra.push(format!(
                                "Note: {}'s \"{title}\" menu item looked disabled; it was pressed once (not retried with the key). What changed is reported here: check it before going on.",
                                c.app.name
                            ));
                        }
                    }
                    drop(guard);
                    self.release_focus(c);
                    extra.extend(verify(c, &effect));
                    let wait = Duration::from_millis(if unconfirmed { 3000 } else { 500 });
                    extra.extend(copy_note(self, wait));
                    if unconfirmed {
                        extra.push(format!(
                            "{} didn't confirm the \"{title}\" menu command within 1 s (it may still be working); it was not retried and the key was not sent. What changed is reported here: check it before going on.",
                            c.app.name
                        ));
                        if pasting {
                            // The app may still read the clipboard: putting the user's back
                            // now could paste theirs. It goes back when the task ends.
                            extra.push("The user's clipboard is put back when your task ends (the app may still be pasting).".into());
                        }
                    } else {
                        extra.extend(after_paste(self));
                    }
                    let win = c.window.str_attr("AXTitle").unwrap_or_default();
                    return self.finish(c, format!("Pressed {key} (menu: {title}) in window \"{win}\""), &before, None, Wait::Async, extra);
                }
            }
            // A caret move in a background app's native text field goes through
            // Accessibility: no key is posted.
            if !c.borrowed
                && !held
                && let Some(f) = focus.as_ref().filter(|f| coexist::in_window(f, &c.window))
                && let Some(done) = caret_key_in(f, combo)
            {
                drop(guard);
                return self.finish(c, format!("Pressed {key} ({done})"), &before, None, Wait::Sync, vec![]);
            }
            self.prime_keys(c)?;
            if combo.flags == 0 && matches!(combo.key, 36 | 76) {
                self.same_in_bar(c)?;
            }
            self.keys_clear(c, Some(combo), None)?;
            self.reselect(c)?;
            c.sent.push(key.to_string());
            input::press_key_for(c.pid, combo, hold).map_err(|e| EngineError::Input(e.to_string()))?;
            drop(guard);
            self.release_focus_after(c, Duration::from_millis(150));
            let mut extra = verify(c, &effect);
            if held {
                extra.push(format!("{key} was held down {:.1} s, then released.", hold.as_secs_f64()));
            }
            extra.extend(copy_note(self, Duration::from_millis(500)));
            extra.extend(after_paste(self));
            if let Some(t) = disabled {
                extra.push(format!(
                    "Note: {}'s \"{t}\" menu item is disabled, so the key may have had no effect.",
                    c.app.name
                ));
            }
            // Finder never cuts files: say how a move is done instead.
            if files::is_finder(&c.app.bundle_id)
                && has_cmd
                && input::key_char(combo.key) == Some('x')
                && files::selection(&c.snap).is_some_and(|s| !s.is_empty())
            {
                extra.push(
                    "Finder can't cut files. To move them: press cmd+c here (AnyCU keeps the user's clipboard), open the destination (open_window with its path, or click it in the sidebar), then press cmd+option+v there (Move Item Here).".into(),
                );
            }
            let wait = if c.web { Wait::Nav } else { Wait::Async };
            self.finish(c, format!("Pressed {key}"), &before, None, wait, extra)
        })
    }
}

/// What the first check sends of a line, and the rest: at most 20 UTF-16 units, one key event
/// (`input::type_text`), never half a character.
fn first_piece(line: &str) -> (&str, &str) {
    let mut units = 0;
    let end = line
        .char_indices()
        .find(|(_, ch)| {
            units += ch.len_utf16();
            units > 20
        })
        .map_or(line.len(), |(i, _)| i);
    line.split_at(end)
}

/// What showed right before keys went out, for a field without a value: its description, and the
/// app's focused element with its value (`None`: no text element, a password field or unreadable).
pub(super) struct Before {
    description: Option<String>,
    focused: Option<(Element, Option<String>)>,
}

impl Before {
    fn read(pid: i32, field: Option<&Element>) -> Before {
        Before {
            description: field.and_then(|f| f.str_attr("AXDescription")),
            focused: Element::application(pid)
                .element_attr("AXFocusedUIElement")
                .map(|e| {
                    let value = plain_value(&e);
                    (e, value)
                }),
        }
    }

    /// What `e`, which has the focus now, held before: nothing when it wasn't focused then, else
    /// its value. `None`: that value isn't known, so what it holds now proves nothing.
    fn held(&self, e: &Element) -> Option<&str> {
        match &self.focused {
            Some((was, value)) if was.same(e) => value.as_deref(),
            _ => Some(""),
        }
    }
}

/// The value of a text element that is no password field.
fn plain_value(e: &Element) -> Option<String> {
    (is_text_input(e) && anycu_ax::is_secure(e) == Some(false))
        .then(|| e.str_attr("AXValue"))
        .flatten()
}

/// Where the agent's window shows `typed` for field `f`, which has no value to read (Excel's
/// formula bar): in the field's description, or in the text element that has the focus now
/// (Excel opens an editor in the cell). Never one in another window, nor a password field.
fn shown_instead(c: &Ctx, f: &Element, was: &Before, typed: &str) -> Option<String> {
    let focused = Element::application(c.pid)
        .element_attr("AXFocusedUIElement")
        .filter(|e| !e.same(f) && coexist::in_window(e, &c.window));
    let focused = focused
        .as_ref()
        .and_then(|e| Some((was.held(e)?, plain_value(e)?)));
    holds_typed(
        was.description.as_deref(),
        f.str_attr("AXDescription"),
        focused,
        typed,
    )
}

/// The text that proves `typed` arrived: the field's description (`before`, `now`), else the
/// focused element's value (before, now), whichever holds it once more than before. Whole texts
/// only. Spaces at the ends of `typed` don't count, and spaces alone prove nothing.
fn holds_typed(
    before: Option<&str>,
    now: Option<String>,
    focused: Option<(&str, String)>,
    typed: &str,
) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    now.filter(|n| shows_last_line(before, typed, n)).or(focused
        .filter(|(was, now)| shows_last_line(Some(was), typed, now))
        .map(|(_, now)| now))
}

/// Whether an address bar reading `now` holds the address `want`: the same text, or that text
/// without what browsers leave out of the bar (`https://`, then `www.`, and the slash after a
/// bare host). Nothing may be added or differ, so never another host or path.
fn bar_holds(now: &str, want: &str) -> bool {
    let no_scheme = want.strip_prefix("https://");
    let no_www = no_scheme.and_then(|w| w.strip_prefix("www."));
    [Some(want), no_scheme, no_www]
        .into_iter()
        .flatten()
        .any(|w| {
            let host = w.strip_prefix("https://").unwrap_or(w);
            now == w
                || host
                    .strip_suffix('/')
                    .is_some_and(|h| !h.contains('/') && w.strip_suffix('/') == Some(now))
        })
}

/// Whether the bar reads `want` plus a completion: more text after it, all of it selected.
fn is_completed(now: &str, sel: Option<(usize, usize)>, want: &str) -> bool {
    let len = want.encode_utf16().count();
    now.strip_prefix(want)
        .is_some_and(|more| !more.is_empty() && sel == Some((len, more.encode_utf16().count())))
}

/// The text field ⌘A / ⌘C / ⌘X work in (`text_shortcut_in`).
fn shortcut_field(c: &Ctx) -> Option<Element> {
    // The field in the agent's own window: the app's focused element when it is there,
    // else the field the agent last worked in. Never a field of another window of the
    // app (its key window can be another one while the app is in the background).
    Element::application(c.pid)
        .element_attr("AXFocusedUIElement")
        .filter(|f| coexist::in_window(f, &c.window))
        .or_else(|| {
            c.agent_focus
                .clone()
                .filter(|a| coexist::in_window(a, &c.window))
        })
        .filter(is_text_input)
}

/// Right before keys are posted to a window: a primer click on it, off its content (a
/// mouse-down/up at a point outside the window, stamped with its window id). Posted keys
/// follow the window server's key routing for the app, which can go stale (seen on a
/// TextEdit that had been running across a screen lock: its keys were delivered to the
/// app the user had in front). A real mouse-down on the window repairs it; one off the
/// content changes nothing in the window. Throttled so two never make a double-click.
/// Fails closed: with no window to prime, or a primer that can't be posted, no key goes out.
pub(super) fn prime_keys(c: &Ctx) -> Result<()> {
    if c.remote {
        // System panels are driven through Accessibility (`remote`); no keys are posted there.
        return Ok(());
    }
    if c.wid == 0 {
        return Err(EngineError::NotActionable(format!(
            "{} has no window of yours to send keys to, so AnyCU didn't send any. Nothing was done. Use a menu command (click(menu=…)) or open a window first.",
            c.app.name
        )));
    }
    skylight::prime(c.pid, c.wid).map_err(|e| {
        EngineError::NotActionable(format!(
            "AnyCU couldn't prepare {}'s window for keys ({e}), so it didn't send any. Nothing was done.",
            c.app.name
        ))
    })
}

/// ⌘↑ / ⌘↓ in a native text field without keys: the caret goes to the start / end of
/// its text through Accessibility.
pub(super) fn caret_key_in(f: &Element, combo: KeyCombo) -> Option<&'static str> {
    use anycu_sys::kCGEventFlagMaskCommand as CMD;
    if combo.flags != CMD || !is_text_input(f) || anycu_ax::web_ancestry(f) != Some(false) {
        return None;
    }
    let len = f
        .str_attr("AXValue")
        .map(|v| v.encode_utf16().count())
        .unwrap_or(0);
    match combo.key {
        126 => f
            .set_range("AXSelectedTextRange", 0, 0)
            .ok()
            .map(|_| "moved the caret to the start of the text"),
        125 => f
            .set_range("AXSelectedTextRange", len, 0)
            .ok()
            .map(|_| "moved the caret to the end of the text"),
        _ => None,
    }
}

/// Refuses a password field, and a field that can't be read: it may be one.
pub(super) fn not_a_password(f: &Element) -> Result<()> {
    match anycu_ax::is_secure(f) {
        Some(false) => Ok(()),
        Some(true) => Err(EngineError::NotActionable(
            "That is a password field. AnyCU never types into password fields; ask the user to enter it.".into(),
        )),
        None => Err(EngineError::NotActionable(
            "The field couldn't be read (the app didn't answer), so AnyCU can't tell whether it is a password field. Nothing was typed. Look again with get_app_state, then try once more.".into(),
        )),
    }
}

/// ⌘A, ⌘C and ⌘X in text field `f` without keys; `None`: not one of those, or it didn't work.
pub(super) fn text_shortcut_in(f: &Element, combo: KeyCombo) -> Result<Option<&'static str>> {
    match input::key_char(combo.key) {
        Some(ch @ ('a' | 'c' | 'x')) if is_text_input(f) => {
            not_a_password(f)?;
            Ok(edit_text(f, ch))
        }
        _ => Ok(None),
    }
}

fn edit_text(f: &Element, ch: char) -> Option<&'static str> {
    match ch {
        'a' => {
            let len = f.str_attr("AXValue")?.encode_utf16().count();
            f.set_range("AXSelectedTextRange", 0, len).ok()?;
            // Read back: said only when the field really holds that selection (else
            // the caller goes on to the app's own Select All).
            let until = Instant::now() + Duration::from_millis(150);
            loop {
                if text_range(f) == Some((0, len)) {
                    return Some("selected all text in the focused field");
                }
                if Instant::now() >= until {
                    return None;
                }
                sleep(Duration::from_millis(15));
            }
        }
        _ => {
            let sel = f.str_attr("AXSelectedText").filter(|t| !t.is_empty())?;
            if !pasteboard::set_text(&sel) {
                return None;
            }
            if ch == 'x' {
                let before = f.str_attr("AXValue");
                if f.set_string("AXSelectedText", "").is_err() || f.str_attr("AXValue") == before {
                    return Some(
                        "copied the selection; cutting it didn't work, so it is still there",
                    );
                }
                return Some("cut the selection to the clipboard");
            }
            Some("copied the selection to the clipboard")
        }
    }
}

#[test]
fn an_address_bar_holds_only_the_address_given() {
    let want = "https://www.example.com/do";
    for now in [want, "www.example.com/do", "example.com/do"] {
        assert!(bar_holds(now, want), "{now}");
    }
    for now in [
        "",
        "https://www.example.com/download.html",
        "http://www.example.com/do",
        "https://example.com/do",
        "example.com",
        "example.com/do/",
        "example.com.evil.example/do",
        "https://www.example.com/dohttps://www.example.com/do",
    ] {
        assert!(!bar_holds(now, want), "{now}");
    }
    // The slash after a bare host may go, no other.
    assert!(bar_holds("example.com", "https://example.com/"));
    assert!(bar_holds("https://example.com", "https://example.com/"));
    assert!(!bar_holds("example.com/a", "https://example.com/a/"));
    // What was typed without them never gains them: that is another address.
    assert!(!bar_holds("www.example.com", "example.com"));
    assert!(!bar_holds("https://example.com", "http://example.com"));

    // "do" completed to "download.html": the added part is what is selected.
    assert!(is_completed(
        "a.example/download.html",
        Some((12, 11)),
        "a.example/do"
    ));
    assert!(!is_completed(
        "a.example/download.html",
        Some((23, 0)),
        "a.example/do"
    ));
    assert!(!is_completed("a.example/do", Some((12, 0)), "a.example/do"));
    assert!(!is_completed(
        "b.example/download.html",
        Some((12, 11)),
        "a.example/do"
    ));
}

/// The app's focused element, and whether keys go into a system panel (Open, Save).
fn focus_in_panel(c: &Ctx) -> (Option<Element>, bool) {
    let focus = Element::application(c.pid).element_attr("AXFocusedUIElement");
    let in_panel = match &focus {
        Some(f) => remote::is_remote(c.pid, f),
        None => c.remote || remote::sheet_is_remote(c.pid, &c.snap),
    };
    (focus, in_panel)
}

/// The button a key presses in a system panel, and what it is. `None`: Escape closes a menu
/// there. Refuses when the button can't be told, a nameless one included.
fn panel_button(
    c: &Ctx,
    focus: Option<&Element>,
    snap: &Snapshot,
    combo: KeyCombo,
) -> Result<Option<(Element, TargetInfo)>> {
    let mut windows: Vec<Element> = focus
        .and_then(|f| f.element_attr("AXWindow"))
        .into_iter()
        .collect();
    windows.push(c.window.clone());
    let Some(b) = remote::button(&windows, snap, combo).map_err(EngineError::NotActionable)? else {
        return Ok(None);
    };
    let info = anycu_ax::read_node(&b).map(|n| describe(c, None, &n));
    match info.filter(|i| !i.label.trim().is_empty()) {
        Some(i) => Ok(Some((b, i))),
        None => Err(EngineError::NotActionable(
            "The button that key presses in this panel has no name AnyCU can read. Nothing was done. Click a button by element_index.".into(),
        )),
    }
}

/// Whether typing may, after this refusal of a click on the field, ask the field to take the
/// focus through Accessibility: only when something covers it. Any other refusal (it changed or
/// moved, it can't be shown or checked, a withheld frame) is about the field itself.
fn may_focus_instead(e: &EngineError) -> bool {
    matches!(e, EngineError::Covered(_))
}

#[test]
fn only_a_covered_field_is_focused_without_a_click() {
    let m =
        || "Something else is on top at [3] TextField's position. Nothing was done.".to_string();
    assert!(may_focus_instead(&EngineError::Covered(m())));
    // By its kind, never by its words.
    for e in [
        EngineError::Stale(m()),
        EngineError::NotActionable(m()),
        EngineError::CheckChanged(m()),
        EngineError::TargetClosed(m()),
        EngineError::Unsupported(m()),
        EngineError::Input(m()),
        EngineError::Ax(m()),
        EngineError::BadIndex(3),
    ] {
        assert!(!may_focus_instead(&e), "{e:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_piece_is_one_key_event_and_never_half_a_character() {
        assert_eq!(first_piece("Ann"), ("Ann", ""));
        assert_eq!(first_piece(&"a".repeat(20)).1, "");
        assert_eq!(
            first_piece("North 1,240 · South 910 · East"),
            ("North 1,240 · South ", "910 · East")
        );
        // An emoji is two units: one that would end past 20 goes with the rest.
        let line = format!("{}🚢b", "a".repeat(19));
        assert_eq!(first_piece(&line), ("a".repeat(19).as_str(), "🚢b"));
        // A line break or Tab is a key of its own: never in a piece.
        for text in ["one\ntwo", "one\ttwo", "one\r\ntwo", "\u{2028}x"] {
            for (_, line) in split_keys(text) {
                let (a, b) = first_piece(line);
                assert!(!has_line_break(a) && !has_line_break(b) && !a.contains('\t'));
            }
        }
    }

    /// Excel, 2026-12-26: the formula bar has no value, its description holds the cell's text,
    /// and the editor in the cell takes the focus.
    #[test]
    fn text_counts_as_arrived_only_where_it_is_shown() {
        let seen = |before: &str, now: &str, focused: Option<(&str, &str)>, typed: &str| {
            holds_typed(
                Some(before),
                Some(now.into()),
                focused.map(|(was, now)| (was, now.into())),
                typed,
            )
        };
        let bar = "Formula Bar. D,12";
        let full = "Formula Bar. D,12 =SUM(B2:B5)";
        assert_eq!(seen(bar, full, None, "=SUM(B2:B5)").as_deref(), Some(full));
        assert!(seen(bar, bar, Some(("", "=SUM(B2:B5)")), "=SUM(B2:B5)").is_some());
        // Nothing changed, or something else did (another cell was selected).
        assert_eq!(seen(bar, bar, None, "=SUM(B2:B5)"), None);
        assert_eq!(seen(bar, "Formula Bar. E,3", None, "=SUM(B2:B5)"), None);
        assert_eq!(seen(bar, bar, Some(("", "North")), "=SUM(B2:B5)"), None);
        // It was there before: neither the description nor an editor that had the focus proves
        // anything; one whose value grew by the piece, or a new one that holds it, does.
        let had = "Formula Bar. A,1 Item";
        assert_eq!(seen(had, had, None, "Item"), None);
        assert_eq!(seen(had, had, Some(("Item", "Item")), "Item"), None);
        assert_eq!(seen(bar, bar, Some(("100", "100")), "0"), None);
        assert!(seen(bar, bar, Some(("100", "1000")), "0").is_some());
        assert!(seen(had, had, Some(("", "Item")), "Item").is_some());
        assert_eq!(seen(bar, "Formula Bar. D,13", None, "1"), None);
        // Only part of it arrived.
        assert_eq!(
            seen(bar, "Formula Bar. D,12 =SU", None, "=SUM(B2:B5)"),
            None
        );
        // An app may leave out the space at the end of the piece; spaces alone are no proof.
        assert!(seen(bar, "Formula Bar. D,12 South", None, "South ").is_some());
        assert_eq!(
            seen(bar, "Formula Bar. D,12   ", Some(("", "  ")), "  "),
            None
        );
        assert_eq!(holds_typed(None, None, None, "x"), None);
    }

    #[test]
    fn an_element_focused_before_is_judged_by_what_it_held() {
        let (editor, other) = (
            Element::application(2_000_000_004),
            Element::application(2_000_000_005),
        );
        let was = |value: Option<&str>| Before {
            description: None,
            focused: Some((editor.clone(), value.map(Into::into))),
        };
        assert_eq!(was(Some("100")).held(&editor), Some("100"));
        assert_eq!(was(None).held(&editor), None);
        // Newly focused: it held nothing of the agent's.
        assert_eq!(was(Some("100")).held(&other), Some(""));
        assert_eq!(was(None).held(&other), Some(""));
    }

    /// The refusal names once what went out, and only that.
    #[test]
    fn a_stopped_text_is_named_once() {
        let element = Element::application(2_000_000_004);
        let app = AppInfo {
            name: "Test".into(),
            bundle_id: "example.test".into(),
            pid: Some(2_000_000_004),
            path: None,
            running: false,
        };
        let c = Ctx::bare(
            "k".into(),
            app,
            2_000_000_004,
            element.clone(),
            1,
            String::new(),
        );
        let piece = first_piece("North 1,240 · South 910 · East 720").0;
        let e = Engine::default()
            .keys_arrived(&c, Some(&element), None, &Before::read(c.pid, None), piece)
            .unwrap_err();
        let said = partly_sent(e, &[format!("\"{}\"", preview(piece))]).to_string();
        assert_eq!(said.matches("North 1,240").count(), 1, "{said}");
        assert!(
            !said.contains("910") && said.contains("sent nothing more"),
            "{said}"
        );
        assert!(
            said.contains(PARTLY_SENT) && !said.contains("Nothing was"),
            "{said}"
        );
    }
}
