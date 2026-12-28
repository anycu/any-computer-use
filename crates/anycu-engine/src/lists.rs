//! Lists and search: select, pop-up options, find, and the row helpers they share.

use super::*;

impl Engine {
    /// Selects exactly the given items in a list, table or outline (by their
    /// names or refs), or chooses one option in a pop-up menu, radio group or
    /// tab group. Names must match exactly (case-insensitively if that is
    /// unique, or without the extension if that is unique); a missing or
    /// ambiguous name changes nothing. The resulting selection is read back.
    pub fn select(
        &self,
        query: &str,
        index: u32,
        names: &[String],
        refs: &[u32],
        mode: SelectMode,
        approved: &Approved,
    ) -> Result<Outcome> {
        self.with_ctx(query, |c| {
            self.before_choice(c, index)?;
            let n = self.resolve(c, index)?;
            let before = self.probe(c, Some(&n));
            self.begin(c, Some(&n))?;
            // Pop-up menus and groups: choose one option by name.
            if matches!(
                n.role.as_str(),
                "AXPopUpButton" | "AXComboBox" | "AXMenuButton" | "AXRadioGroup" | "AXTabGroup"
            ) {
                let [name] = names else {
                    return Err(EngineError::NotActionable(format!(
                        "[{}] {} takes one option: pass items with exactly one name.",
                        n.index,
                        node_label(&n)
                    )));
                };
                let did = self.choose_option(c, &n, name, approved)?;
                return self.finish(c, did, &before, Some(&n), Wait::Sync, vec![]);
            }
            let list = if is_list_role(&n.role) {
                n.element.clone()
            } else {
                collection_of(&n.element).ok_or_else(|| {
                    EngineError::NotActionable(format!(
                        "[{}] {} is not a list, table, outline, pop-up menu or group. Pass the element_index of the list (or one of its rows).",
                        n.index,
                        node_label(&n)
                    ))
                })?
            };
            let attr = selection_attr(&list);
            let rows = all_rows(&list);
            let mut want: Vec<Element> = Vec::new();
            for r in refs {
                let rn = self.resolve(c, *r)?;
                let row = row_of(&rn.element).unwrap_or(rn.element.clone());
                if !rows.iter().any(|x| x.same(&row)) {
                    return Err(EngineError::NotActionable(format!(
                        "[{r}] {} is not a row of that list. Nothing was changed.",
                        node_label(&rn)
                    )));
                }
                want.push(row);
            }
            if !names.is_empty() {
                let labels = self.row_labels(c, &list, &rows, names);
                let mut missing = Vec::new();
                for name in names {
                    match match_name(&labels, name) {
                        Ok(i) => want.push(rows[i].clone()),
                        Err(why) => missing.push(why),
                    }
                }
                if !missing.is_empty() {
                    return Err(EngineError::NotActionable(format!(
                        "{} Nothing was changed.",
                        missing.join(" ")
                    )));
                }
            }
            if want.is_empty() && mode != SelectMode::Replace {
                return Err(EngineError::NotActionable(
                    "Pass items (names) or element_indices to select.".into(),
                ));
            }
            let current = list.elements_attr(attr);
            let mut target: Vec<Element> = match mode {
                SelectMode::Replace => want.clone(),
                SelectMode::Add => {
                    let mut t = current.clone();
                    for w in &want {
                        if !t.iter().any(|x| x.same(w)) {
                            t.push(w.clone());
                        }
                    }
                    t
                }
                SelectMode::Remove => current
                    .iter()
                    .filter(|x| !want.iter().any(|w| w.same(x)))
                    .cloned()
                    .collect(),
            };
            dedup(&mut target);
            let ok = list.set_elements(attr, &target).is_ok() && {
                sleep(Duration::from_millis(30));
                same_set(&list.elements_attr(attr), &target)
            };
            if !ok {
                // Some lists take the selection row by row.
                for r in &rows {
                    let on = target.iter().any(|t| t.same(r));
                    let is = r.bool_attr("AXSelected") == Some(true);
                    if on != is {
                        let _ = r.set_bool("AXSelected", on);
                    }
                }
                sleep(Duration::from_millis(30));
            }
            let now = list.elements_attr(attr);
            if !same_set(&now, &target) {
                let names: Vec<String> = now.iter().take(8).filter_map(shown_name).collect();
                return Err(EngineError::NotActionable(format!(
                    "The list didn't take that selection: it now has {} selected ({}). Check with get_app_state.",
                    now.len(),
                    names.join(", ")
                )));
            }
            // Keys typed next (⌘C, Return) go to the list.
            let _ = list.set_bool("AXFocused", true);
            let names_now: Vec<String> = now.iter().take(12).filter_map(shown_name).collect();
            let more = if now.len() > 12 {
                format!(" and {} more", now.len() - 12)
            } else {
                String::new()
            };
            let did = format!(
                "Selected exactly {} of {}: {}{more}. Verified: the list's selection is exactly that",
                counted(now.len(), "item"),
                rows.len(),
                names_now.join(", ")
            );
            self.finish(c, did, &before, None, Wait::Sync, vec![])
        })
    }

    /// A web `<select>`: with it focused, typing an option's text selects it,
    /// without opening its menu.
    pub(super) fn select_by_typing(&self, c: &mut Ctx, n: &Node, name: &str) -> Result<String> {
        // A web <select>: with it focused, typing an option's text selects it.
        if name.chars().any(|ch| ch.is_control()) {
            return Err(EngineError::NotActionable(
                "An option name can't contain line breaks, tabs or other control characters."
                    .into(),
            ));
        }
        {
            let _guard = self.inner.input.lock().unwrap();
            // Focus moves only once the pause is confirmed (Chrome may make the
            // window of a focused element key).
            self.ensure_key(c)?;
            let _ = n.element.set_bool("AXFocused", true);
            self.keys_go_to_agent(c, Some(&n.element))?;
            // The keys select an option only in the focused <select>.
            let until = Instant::now() + Duration::from_millis(300);
            while !focus_is_on(c.pid, n) && Instant::now() < until {
                sleep(Duration::from_millis(20));
            }
            if !focus_is_on(c.pid, n) {
                return Err(EngineError::NotActionable(format!(
                    "Couldn't put keyboard focus on [{}] {}, so no option was chosen.",
                    n.index,
                    node_label(n)
                )));
            }
            self.keys_route(c)?;
            self.keys_clear(c, None, Some(&n.element))?;
            c.sent.push(format!(
                "the option name \"{name}\" typed into [{}]",
                n.index
            ));
            input::type_keys(c.pid, name).map_err(|e| EngineError::Input(e.to_string()))?;
        }
        let deadline = Instant::now() + Duration::from_millis(600);
        let mut now = value_text(&n.element).unwrap_or_default();
        while !now.eq_ignore_ascii_case(name.trim()) && Instant::now() < deadline {
            sleep(Duration::from_millis(10));
            now = value_text(&n.element).unwrap_or_default();
        }
        // The keys are handled (the option shows, or the wait is over): the
        // user gets their focus back right away, not when the action ends.
        self.release_focus_after(c, Duration::from_millis(10));
        if now.eq_ignore_ascii_case(name.trim()) {
            return Ok(format!(
                "Chose \"{now}\" in [{}] {}. Verified: it now shows that option",
                n.index,
                node_label(n)
            ));
        }
        Err(EngineError::NotActionable(format!(
            "[{}] {} didn't take \"{name}\" (it shows \"{now}\"). Check the option's exact text.",
            n.index,
            node_label(n)
        )))
    }

    /// Chooses an option by name in a pop-up menu, combo box, radio group or
    /// tab group, and checks the result.
    ///
    /// An option that pastes (known by its ⌘V key equivalent, which the policy
    /// can't see before the menu opens) is chosen only while the clipboard
    /// holds this run's own copy: the user's clipboard stays private.
    pub(super) fn choose_option(
        &self,
        c: &mut Ctx,
        n: &Node,
        name: &str,
        approved: &Approved,
    ) -> Result<String> {
        if matches!(n.role.as_str(), "AXRadioGroup" | "AXTabGroup") {
            let kids: Vec<Element> = n.element.elements_attr("AXChildren");
            let labels: Vec<String> = kids
                .iter()
                .map(|k| {
                    anycu_ax::read_node(k)
                        .and_then(|x| x.label().map(str::to_string))
                        .unwrap_or_default()
                })
                .collect();
            let i = match_name(&labels, name).map_err(EngineError::NotActionable)?;
            if coexist::is_tab(&kids[i]) && self.users_tab_strip(c, &kids[i]) {
                return Err(EngineError::NotActionable(format!(
                    "That would switch the tab the user is looking at in {}. Nothing was done. Use open_window to get a window of your own and work in its tabs.",
                    c.app.name
                )));
            }
            kids[i]
                .perform("AXPress")
                .map_err(|e| EngineError::Ax(e.to_string()))?;
            return Ok(format!(
                "Chose \"{}\" in [{}] {}",
                labels[i],
                n.index,
                node_label(n)
            ));
        }
        // An open menu would take the user's keys (see `pause_for_menu`). While they are in this app, or
        // typing in another, a web <select> is chosen by typing into it instead, with no menu open.
        let users_app = c.user_front == Some(c.pid);
        if (users_app || coexist::keyboard_idle() < coexist::TYPING)
            && c.web
            && anycu_ax::in_web(&n.element)
        {
            return self.select_by_typing(c, n, name).map_err(|e| match e {
                EngineError::NotActionable(m) => EngineError::NotActionable(format!(
                    "{m} (The user is at the keyboard, so AnyCU chooses by typing into the pop-up rather than opening its menu, which would take their keys.)"
                )),
                other => other,
            });
        }
        // (That wait came before the target was checked: `before_choice`.)
        pause_for_menu(Duration::ZERO)?;
        // Pop-up: open its menu, press the item, check the value.
        let pid = c.pid;
        // Menus already there before (a leftover) are not this pop-up's.
        let old_menus = open_menus(pid);
        // The menu is the pop-up's child (AppKit) or the app's (a browser).
        let menus = || -> Vec<Element> {
            let own = n.element.elements_attr("AXChildren").into_iter();
            let new = open_menus(pid)
                .into_iter()
                .filter(|m| !old_menus.iter().any(|o| o.same(m)));
            own.filter(is_open_menu).chain(new).collect()
        };
        let close = || {
            // (It may only be opening: its window comes a moment after its element.)
            let until = Instant::now() + Duration::from_millis(300);
            while !input::menu_on_screen(pid) && Instant::now() < until {
                sleep(Duration::from_millis(10));
            }
            self.close_menus(pid, &menus());
        };
        n.element
            .perform("AXPress")
            .map_err(|e| EngineError::Ax(e.to_string()))?;
        let opened = Instant::now();
        // The user typed while the menu was open, or clicked in this app (it went to the menu):
        // close it and stop.
        let interrupted = || {
            let theirs = coexist::keyboard_idle() < opened.elapsed()
                || users_app && coexist::user_switched_within(opened.elapsed());
            if !theirs {
                return Ok(());
            }
            close();
            Err(EngineError::NotActionable(
                "The user started typing while the menu was open, so AnyCU closed it and chose nothing. Try again in a moment.".into(),
            ))
        };
        let deadline = Instant::now() + Duration::from_millis(1000);
        let mut items: Vec<Element> = Vec::new();
        while Instant::now() < deadline {
            interrupted()?;
            items = menus()
                .iter()
                .flat_map(|m| m.elements_attr("AXChildren"))
                .collect();
            // A menu still holding only the chosen item is the old one: wait
            // (briefly) for the real list.
            if items.len() > 1
                || (!items.is_empty() && Instant::now() + Duration::from_millis(600) > deadline)
            {
                break;
            }
            sleep(Duration::from_millis(40));
        }
        if items.is_empty() {
            let _ = n.element.perform("AXCancel");
            if c.web {
                // A web <select> that shows no readable menu: choose by typing.
                return self.select_by_typing(c, n, name);
            }
            return Err(EngineError::NotActionable(format!(
                "[{}] {} didn't open a menu AnyCU can read. Try set_value with the option's text.",
                n.index,
                node_label(n)
            )));
        }
        let labels: Vec<String> = items
            .iter()
            .map(|k| {
                anycu_ax::read_node(k)
                    .and_then(|x| x.label().map(str::to_string))
                    .unwrap_or_default()
            })
            .collect();
        let i = match match_name(&labels, name) {
            Ok(i) => i,
            Err(why) => {
                let shown: Vec<String> = labels
                    .iter()
                    .filter(|l| !l.is_empty())
                    .take(12)
                    .map(|l| anycu_ax::cut(l, MAX_TEXT))
                    .collect();
                let why = format!("{why} Its options: {}.", shown.join(", "));
                close();
                return Err(EngineError::NotActionable(why));
            }
        };
        interrupted()?;
        if is_paste_el(&items[i], &labels[i])
            && !(approved.agent_clipboard && self.clipboard_is_agents())
        {
            close();
            return Err(EngineError::NotActionable(
                "That option pastes the user's clipboard, which stays private. Nothing was done. Insert your own text with the paste tool, or ask the user.".into(),
            ));
        }
        if is_paste_el(&items[i], &labels[i])
            && let Err(e) = same_terminal(
                &c.app.bundle_id,
                approved.paste_terminal.as_ref(),
                keys_target(c).as_ref(),
            )
        {
            close();
            return Err(EngineError::NotActionable(e.to_string()));
        }
        items[i]
            .perform("AXPress")
            .map_err(|e| EngineError::Ax(e.to_string()))?;
        sleep(Duration::from_millis(60));
        // The menu must be closed afterwards (an open menu takes the next click).
        let deadline = Instant::now() + Duration::from_millis(400);
        while n.element.bool_attr("AXExpanded") == Some(true) && Instant::now() < deadline {
            sleep(Duration::from_millis(30));
        }
        // Still open (Chrome's menus ignore AXCancel): cancel it, then Escape to the app.
        // Never Return: in a web form that would also submit it.
        let still_open = || n.element.bool_attr("AXExpanded") == Some(true) || !menus().is_empty();
        if still_open() {
            if let Some(menu) = items[i].element_attr("AXParent") {
                let _ = menu.perform("AXCancel");
            }
            let _ = n.element.perform("AXCancel");
            sleep(Duration::from_millis(80));
        }
        if still_open()
            && self.keys_route(c).is_ok()
            && let Ok(esc) = KeyCombo::parse("escape")
        {
            let _ = input::press_key(c.pid, esc);
            let deadline = Instant::now() + Duration::from_millis(400);
            while still_open() && Instant::now() < deadline {
                sleep(Duration::from_millis(30));
            }
        }
        let open_note = if still_open() {
            ". Warning: its menu is still open; close it with press_key Escape (never Return, which would also submit a web form) before anything else"
        } else {
            ""
        };
        let now = value_text(&n.element)
            .or_else(|| n.element.str_attr("AXTitle"))
            .unwrap_or_default();
        let check = if now.eq_ignore_ascii_case(&labels[i]) {
            format!("Verified: it now shows that option{open_note}")
        } else {
            format!("It now shows \"{}\"{open_note}", preview(&now))
        };
        Ok(format!(
            "Chose \"{}\" in [{}] {}. {check}",
            labels[i],
            n.index,
            node_label(n)
        ))
    }

    /// Searches the whole window (or one element's subtree) for elements by
    /// text and/or role, including rows a long list doesn't show and parts
    /// past the tree budget. Matches get refs that work with every tool.
    pub fn find(
        &self,
        query: &str,
        text: Option<&str>,
        role: Option<&str>,
        within: Option<u32>,
        limit: usize,
    ) -> Result<String> {
        self.keep_bound_drawing(query);
        self.with_ctx(query, |c| {
            // The window may have gone to a page that was never woken (`unseen`).
            if c.unseen() && within.is_none() {
                self.refresh(c);
            }
            let root = match within {
                Some(i) => self.resolve(c, i)?.element,
                None => c.window.clone(),
            };
            let started = Instant::now();
            let mut snap = Snapshot::capture(
                &root,
                Limits {
                    max_nodes: 6_000,
                    ..self.limits(&c.app.bundle_id)
                },
            );
            annotate(&c.app.bundle_id, &c.window, &mut snap);
            c.refs.assign(&mut snap);
            c.found_pages(windows::top_pages(&snap), within.is_some());
            let roles = role.map(role_names);
            let needle = text.map(norm).filter(|t| !t.is_empty());
            let role_ok = |n: &Node| {
                roles.as_ref().is_none_or(|rs| {
                    rs.iter().any(|r| {
                        n.role.eq_ignore_ascii_case(r)
                            || n.subrole.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(r))
                    })
                })
            };
            let matches = |n: &Node| {
                role_ok(n)
                    && needle
                        .as_ref()
                        .is_none_or(|t| haystack(n).contains(t.as_str()))
            };
            // Long lists list only their visible rows: search the rest by name. `unlisted` are
            // rows that match and were only counted, `names` matches without an element. `partial` says
            // a list wasn't searched to its end, `held` that a list gives no elements for rows it
            // doesn't show, `cut` that the read of the window itself stopped early.
            let mut more: Vec<Node> = Vec::new();
            let mut names: Vec<String> = Vec::new();
            let cut = snap.slow || snap.truncated;
            let (mut unlisted, mut partial) = (0, false);
            let (mut searched, mut held) = (false, false);
            let rows_wanted = roles.as_ref().is_none_or(|rs| rs.iter().any(|r| r == "AXRow"));
            if rows_wanted {
                // Without a text every row matches: a search by role alone counts a long list's rows too.
                let t = needle.as_deref().unwrap_or("");
                for l in snap.nodes.iter().filter(|n| n.rows.is_some()) {
                    searched = true;
                    let shown: HashSet<String> = snap
                        .nodes
                        .iter()
                        .filter(|n| files::ancestors(&snap, n).any(|a| a.pos == l.pos))
                        .filter_map(|n| n.url.as_deref())
                        .filter(|u| u.starts_with('/'))
                        .map(|u| u.trim_end_matches('/').to_string())
                        .collect();
                    let limit = limit.clamp(1, 200);
                    let found =
                        self.rows_matching(c, &l.element, t, limit, &shown, roles.is_some());
                    match found.rest {
                        Some(n) => unlisted += n,
                        None => partial = true,
                    }
                    held |= found.held;
                    names.extend(found.names);
                    for (row, name) in found.rows {
                        match anycu_ax::read_node(&row) {
                            Some(n) if matches(&n) => more.push(n),
                            Some(n) if !role_ok(&n) => {}
                            // Its own node doesn't carry the name (Finder's column view).
                            _ if !name.is_empty() => names.push(name),
                            _ => {}
                        }
                    }
                }
            }
            let mut extra = Snapshot::from_nodes(more);
            c.refs.assign(&mut extra);
            let hits: Vec<&Node> = snap
                .nodes
                .iter()
                .filter(|n| matches(n))
                .chain(extra.nodes.iter().filter(|n| matches(n)))
                .collect();
            let limit = limit.clamp(1, 200);
            // Every match, also the ones this reply doesn't list: an agent that counts reads this number.
            let with_element = hits.len() + unlisted;
            let total = with_element + names.len();
            let how = format!(
                "{}{}{}",
                if !searched {
                    ""
                } else if held {
                    "; a list here gives no elements for the rows it doesn't show, so those were not searched: scroll to reach them"
                } else if partial {
                    "; rows that aren't on screen searched by name, but not to the end: narrow the search"
                } else {
                    "; rows that aren't on screen searched by name"
                },
                // Finder's gallery view, and an icon view whose folder doesn't line up with the list.
                if held && files::is_finder(&c.app.bundle_id) {
                    ", or switch this window to list view (its view pop-up, \"as List\"), where every row can be found"
                } else {
                    ""
                },
                // With no match at all this is the only sign that the answer may be short.
                if cut {
                    "; the window wasn't read whole (too large, too deep or too slow), so there may be more: search a part of it with within=element_index"
                } else {
                    ""
                }
            );
            let win = group_frame(&c.window);
            let mut out = format!(
                "{}{} in {}'s window (window id {}) for{}{} ({} ms{how}).\n",
                if (partial || held || cut) && total > 0 { "At least " } else { "" },
                counted(total, "match"),
                c.app.name,
                c.wid,
                text.map(|t| format!(" text \"{t}\"")).unwrap_or_default(),
                role.map(|r| format!(" role {r}")).unwrap_or_default(),
                started.elapsed().as_millis()
            );
            for h in hits.iter().take(limit) {
                let mut l = anycu_ax::line(h);
                if let Some(p) = container_label(&snap, h) {
                    l.push_str(&format!(" · in {p}"));
                }
                let in_snap = snap.nodes.iter().any(|x| x.index == h.index);
                let on_screen = in_snap
                    && h.center()
                        .is_some_and(|p| win.is_some_and(|w| contains(w, p)) && shown_in(&snap, h, p));
                if !on_screen {
                    l.push_str(" · off-screen");
                }
                out.push_str(&l);
                out.push('\n');
                if c.snap.get(h.index).is_none() {
                    c.extra.insert(h.index, (*h).clone());
                }
            }
            if !names.is_empty() {
                // (On one line, whatever a file is called.)
                let shown: Vec<String> = names
                    .iter()
                    .take(limit)
                    .map(|n| anycu_ax::clean(n, ROW_NAME))
                    .collect();
                let left = names.len() - shown.len();
                out.push_str(&format!(
                    "Not on screen, so without an element_index here: {}{}. Scroll one into view to use it{}\n",
                    shown.join(", "),
                    if left > 0 { format!(" and {left} more") } else { String::new() },
                    if files::is_finder(&c.app.bundle_id) {
                        ", or switch this window to list view (its view pop-up, \"as List\"), where every row can be found. Finder then opens new windows in list view too: choose the old view again when you are done."
                    } else {
                        "."
                    }
                ));
            }
            if with_element > limit {
                out.push_str(&format!(
                    "… {}{} more; narrow the search (more text, a role, or within=element_index).\n",
                    if partial || cut { "at least " } else { "" },
                    with_element - hits.len().min(limit)
                ));
            }
            if hits.is_empty()
                && within.is_none()
                && let Some(why) = windows::no_page(c.browser_window(), &snap)
            {
                out.push_str(why);
                out.push('\n');
            }
            if !hits.is_empty() {
                out.push_str("These element_index values work with every tool. For rows, select takes them (or names) directly; click scrolls an off-screen element into view first.\n");
            }
            if c.extra.len() > 5_000 {
                c.extra.clear();
            }
            Ok(out)
        })
    }
}

/// Asks the app to scroll an element into view: through the element, one
/// of its cells, or a container; for a list row, by moving the list's scroll
/// bar to it.
pub(super) fn scroll_into_view(el: &Element, by_bar: bool) {
    let has = |e: &Element| e.action_names().iter().any(|a| a == "AXScrollToVisible");
    let mut cands = vec![el.clone()];
    cands.extend(el.elements_attr("AXChildren").into_iter().take(4));
    cands.extend(self_and_ancestors(el, 3).into_iter().skip(1));
    if !by_bar
        && let Some(e) = cands.iter().find(|e| has(e))
        && e.perform("AXScrollToVisible").is_ok()
    {
        return;
    }
    // A row: move the list's vertical scroll bar so the row is in the middle.
    let Some(list) = collection_of(el) else {
        return;
    };
    let rows = all_rows(&list);
    let Some(i) = rows.iter().position(|r| r.same(el)) else {
        return;
    };
    let visible = list.elements_attr("AXVisibleRows").len().max(1);
    let span = rows.len().saturating_sub(visible).max(1) as f64;
    let top = i.saturating_sub(visible / 2) as f64;
    if let Some(bar) = list
        .element_attr("AXParent")
        .and_then(|a| a.element_attr("AXVerticalScrollBar"))
    {
        let _ = bar.set_number("AXValue", (top / span).clamp(0.0, 1.0));
    }
}

/// The list, table or outline an element belongs to.
pub(super) fn collection_of(el: &Element) -> Option<Element> {
    let mut cur = el.clone();
    for _ in 0..6 {
        let p = cur.element_attr("AXParent")?;
        let role = p.str_attr("AXRole").unwrap_or_default();
        if is_list_role(&role) {
            return Some(p);
        }
        if matches!(role.as_str(), "AXWindow" | "AXSheet" | "AXApplication") {
            return None;
        }
        cur = p;
    }
    None
}

/// The row an element is (or sits in).
pub(super) fn row_of(el: &Element) -> Option<Element> {
    let mut cur = el.clone();
    for _ in 0..5 {
        let role = cur.str_attr("AXRole").unwrap_or_default();
        if role == "AXRow" {
            return Some(cur);
        }
        if is_list_role(&role) || matches!(role.as_str(), "AXWindow" | "AXSheet") {
            return None;
        }
        cur = cur.element_attr("AXParent")?;
    }
    None
}

/// The list an element is in, or is (for scroll reports).
pub(super) fn list_at(el: &Element) -> Option<Element> {
    let role = el.str_attr("AXRole").unwrap_or_default();
    if matches!(role.as_str(), "AXOutline" | "AXTable") {
        return Some(el.clone());
    }
    if role == "AXScrollArea" {
        return el.elements_attr("AXChildren").into_iter().find(|k| {
            matches!(
                k.str_attr("AXRole").as_deref(),
                Some("AXOutline" | "AXTable")
            )
        });
    }
    collection_of(el)
}

/// 1-based first/last visible row and the row count.
pub(super) fn visible_range(list: &Element) -> (Option<usize>, Option<usize>, usize) {
    let vis = list.elements_attr("AXVisibleRows");
    let at = |e: &Element| match e.attr("AXIndex").ok().flatten() {
        Some(Value::Int(i)) => Some(i as usize + 1),
        _ => None,
    };
    (
        vis.first().and_then(at),
        vis.last().and_then(at),
        list.count("AXRows").unwrap_or(0),
    )
}

pub(super) fn selection_attr(list: &Element) -> &'static str {
    match list.str_attr("AXRole").as_deref() {
        Some("AXList") | Some("AXGrid") => "AXSelectedChildren",
        _ => "AXSelectedRows",
    }
}

pub(super) fn all_rows(list: &Element) -> Vec<Element> {
    match list.str_attr("AXRole").as_deref() {
        Some("AXList") | Some("AXGrid") => list.elements_attr("AXChildren"),
        _ => list.elements_attr("AXRows"),
    }
}

/// A row's name: the first text inside it (a Finder item's file name).
pub(super) fn row_name(row: &Element) -> Option<String> {
    let names: Vec<_> = [
        "AXRole",
        "AXTitle",
        "AXValue",
        "AXDescription",
        "AXChildren",
        "AXSubrole",
    ]
    .iter()
    .map(|a| anycu_ax::cfstr(a))
    .collect();
    let mut stack = vec![(row.clone(), 0)];
    let mut budget = 10;
    while let Some((el, d)) = stack.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let Ok(v) = el.attrs(&names) else { continue };
        let role = v[0]
            .as_ref()
            .and_then(|x| x.as_str().map(str::to_string))
            .unwrap_or_default();
        if d > 0
            && role != "AXImage"
            && !matches!(role.as_str(), "AXButton" | "AXDisclosureTriangle")
        {
            let subrole = v[5].as_ref().and_then(Value::as_str);
            if role == "AXSecureTextField"
                || subrole == Some("AXSecureTextField")
                || (role == "AXTextField" && anycu_ax::was_secure(&el))
            {
                continue;
            }
            for i in [1, 2, 3] {
                if let Some(t) = v[i].as_ref().and_then(Value::display_text)
                    && !t.trim().is_empty()
                {
                    return Some(anycu_ax::clean(&t, anycu_ax::FULL_TEXT));
                }
            }
        }
        if d < 3
            && let Some(Value::Array(kids)) = &v[4]
        {
            for k in kids.iter().rev() {
                if let Value::Element(e) = k {
                    stack.push((e.clone(), d + 1));
                }
            }
        }
    }
    None
}

/// A reply shows this much of a row's name.
const ROW_NAME: usize = 200;

/// `row_name` as a reply shows it.
pub(super) fn shown_name(row: &Element) -> Option<String> {
    row_name(row).map(|n| anycu_ax::cut(&n, ROW_NAME))
}

/// Index of the one label matching `name`: exactly, else case-insensitively,
/// else a file name given without the row's extra details ("1.png" for
/// "1.png, 1,080 × 1,350"), else without the file extension — each only if unique.
pub(super) fn match_name(labels: &[String], name: &str) -> std::result::Result<usize, String> {
    let want = anycu_ax::clean(name, anycu_ax::FULL_TEXT);
    let shown = |l: &String| anycu_ax::cut(l, ROW_NAME);
    let exact: Vec<usize> = (0..labels.len())
        .filter(|&i| labels[i] == want || shown_as(&labels[i], &want))
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }
    if exact.len() > 1 {
        return Err(format!(
            "\"{name}\" matches {} items with exactly that name; pick them by element_index.",
            exact.len()
        ));
    }
    let lower = want.to_lowercase();
    let ci: Vec<usize> = (0..labels.len())
        .filter(|&i| labels[i].to_lowercase() == lower)
        .collect();
    if ci.len() == 1 {
        return Ok(ci[0]);
    }
    let stem = |s: &str| match s.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() && b.len() <= 5 && !b.contains(' ') => a.to_lowercase(),
        _ => s.to_lowercase(),
    };
    if stem(&want) != lower {
        let prefix = format!("{lower}, ");
        let det: Vec<usize> = (0..labels.len())
            .filter(|&i| {
                // The rest must read as details ("1,080 × 1,350"), not as another file's
                // name ("1.png, copy.png").
                let l = labels[i].to_lowercase();
                l.strip_prefix(&prefix)
                    .is_some_and(|rest| stem(rest) == rest)
            })
            .collect();
        if det.len() == 1 {
            return Ok(det[0]);
        }
        if det.len() > 1 {
            let opts: Vec<String> = det.iter().take(5).map(|&i| shown(&labels[i])).collect();
            return Err(format!(
                "\"{name}\" matches {} items; give the full name (it could be {}).",
                det.len(),
                opts.join(" or ")
            ));
        }
    }
    // Without the extension it is never a match (it could be another file
    // with the same name once the intended one has moved): name candidates.
    let st: Vec<usize> = (0..labels.len())
        .filter(|&i| stem(&labels[i]) == lower)
        .collect();
    if !st.is_empty() {
        let opts: Vec<String> = st.iter().take(5).map(|&i| shown(&labels[i])).collect();
        return Err(format!(
            "No item is called exactly \"{name}\"; give the full name (it could be {}).",
            opts.join(" or ")
        ));
    }
    let near: Vec<String> = labels
        .iter()
        .filter(|l| l.to_lowercase().contains(&lower))
        .take(3)
        .map(shown)
        .collect();
    Err(if near.is_empty() {
        format!("No item is called \"{name}\".")
    } else {
        format!(
            "No item is called exactly \"{name}\" (similar: {}).",
            near.join(", ")
        )
    })
}

/// Finder-like name order: case-insensitive, numbers by value ("Track 9" <
/// "Track 10").
pub(super) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(d) = x.peek().copied().filter(char::is_ascii_digit) {
                    na.push(d);
                    x.next();
                }
                let mut nb = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(d);
                    y.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then(ta.cmp(tb));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(p), Some(q)) => {
                let o = p.to_lowercase().cmp(q.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

pub(super) fn same_set(a: &[Element], b: &[Element]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| y.same(x)))
}

pub(super) fn dedup(v: &mut Vec<Element>) {
    let mut out: Vec<Element> = Vec::with_capacity(v.len());
    for e in v.drain(..) {
        if !out.iter().any(|o| o.same(&e)) {
            out.push(e);
        }
    }
    *v = out;
}
