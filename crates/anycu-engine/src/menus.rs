//! Menu bar commands and the menus, pop-overs and sheets an action opens: what is listed, what may be
//! pressed (never the Apple menu, Services, Hide or Quit), and what a command would do.

use super::*;

impl Engine {
    /// The app-level menus the agent opened that are still open.
    pub(super) fn agent_menus(&self, key: &str, pid: i32) -> Vec<Element> {
        let mut all = self.inner.agent_menus.lock().unwrap();
        let open = open_menus(pid);
        let mine: Vec<Element> = all
            .get(key)
            .map(|v| {
                v.iter()
                    .filter(|m| open.iter().any(|o| o.same(m)))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if mine.is_empty() {
            all.remove(key);
        } else {
            all.insert(key.to_string(), mine.clone());
        }
        mine
    }

    /// After an action: menus open now that weren't before it are the agent's.
    pub(super) fn note_agent_menus(&self, c: &mut Ctx, before: &Probe) -> Vec<Element> {
        let begun = std::mem::take(&mut c.menus_at_begin);
        let new: Vec<Element> = open_menus(c.pid)
            .into_iter()
            .filter(|m| !before.menus.iter().chain(begun.iter()).any(|b| b.same(m)))
            .collect();
        // An open menu takes the user's keys (see `pause_for_menu`): close the agent's menu the
        // moment they type, or click in the same app.
        if !new.is_empty() {
            self.watch_menus(new.clone(), c.pid, c.user_front == Some(c.pid));
        }
        let mut mine = self.agent_menus(&c.key, c.pid);
        mine.extend(new.iter().cloned());
        if !mine.is_empty() {
            self.inner
                .agent_menus
                .lock()
                .unwrap()
                .insert(c.key.clone(), mine);
        }
        new
    }

    /// `pause_for_menu` for a click that opens a menu, as far as what was last read tells. It comes
    /// before the target is resolved and checked: the wait can take seconds, and what was checked and
    /// approved must still hold when the input goes out.
    pub(super) fn before_menu(&self, c: &Ctx, button: MouseButton, target: Target) -> Result<()> {
        if coexist::keyboard_idle() >= coexist::PAUSE {
            return Ok(());
        }
        let menu = button == MouseButton::Right
            || match target {
                Target::Element(i) => c
                    .snap
                    .get(i)
                    .or_else(|| c.extra.get(&i))
                    .is_some_and(opens_menu),
                Target::Point { x, y } => hit_in_window(c, to_screen(c, x, y))
                    .is_ok_and(|hit| hit.as_ref().is_some_and(opens_menu)),
            };
        if menu {
            pause_for_menu(coexist::PAUSE_WAIT)
        } else {
            Ok(())
        }
    }

    /// The same for choosing an option. (On a page none opens while the user types: `choose_option`.)
    pub(super) fn before_choice(&self, c: &Ctx, index: u32) -> Result<()> {
        if c.web && (c.snap.get(index)).is_some_and(|n| anycu_ax::in_web(&n.element)) {
            return Ok(());
        }
        self.before_menu(c, MouseButton::Left, Target::Element(index))
    }

    /// Closes `menus`, which the agent opened, as soon as the user presses a key (or a mouse
    /// button, `in_front`: in the app they have in front), or after a minute.
    fn watch_menus(&self, menus: Vec<Element>, pid: i32, in_front: bool) {
        let engine = self.clone();
        let _ = std::thread::Builder::new()
            .name("anycu-menu-guard".into())
            .spawn(move || {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(60) {
                    if !any_open(pid, &menus) {
                        return;
                    }
                    // (They had paused before it opened: a key more recent than that pause came after it.)
                    if coexist::keyboard_idle() < started.elapsed().max(coexist::PAUSE)
                        || in_front && coexist::user_switched_within(started.elapsed())
                    {
                        break;
                    }
                    sleep(Duration::from_millis(10));
                }
                engine.close_menus(pid, &menus);
            });
    }

    /// Closes menus the agent opened. Chrome's ignore AXCancel: they get Escape. (Never Return: in a
    /// web form that would also submit it.)
    pub(super) fn close_menus(&self, pid: i32, menus: &[Element]) {
        let open = |ms| {
            let until = Instant::now() + Duration::from_millis(ms);
            while any_open(pid, menus) {
                if Instant::now() >= until {
                    return true;
                }
                sleep(Duration::from_millis(10));
            }
            false
        };
        for m in menus.iter().filter(|m| is_open_menu(m)) {
            let _ = m.perform("AXCancel");
        }
        let in_front = coexist::front_app() == Some(pid);
        if open(80)
            && self.inner.route.uncertain(pid, in_front).is_none()
            && let Ok(esc) = KeyCombo::parse("escape")
        {
            let _ = input::press_key(pid, esc);
            open(400);
        }
    }

    /// The menu or sheet an action opened, with its rows read directly from it (complete
    /// even when the window's tree is cut off before them, as with a web page that
    /// appends its menus at the end of a long document).
    ///
    /// Only with evidence that it is this action's: an app-level menu that wasn't open
    /// before, a menu that now holds the keyboard focus, one the target itself links to
    /// or contains, the single open menu after the target reported "expanded", or a
    /// sheet now attached to the bound window. Never a look-alike elsewhere.
    pub(super) fn opened_surface(
        &self,
        c: &mut Ctx,
        before: &Probe,
        after: &Probe,
        target: Option<&Node>,
        new_menus: &[Element],
    ) -> Option<Surface> {
        let is_menu = |e: &Element| e.str_attr("AXRole").as_deref() == Some("AXMenu");
        let expanded = target.is_some_and(|_| {
            after.target.as_ref().and_then(|t| t.2) == Some(true)
                && before.target.as_ref().and_then(|t| t.2) != Some(true)
        });
        let app = Element::application(c.pid);
        let focus = app
            .element_attr("AXFocusedUIElement")
            .filter(|f| coexist::in_window(f, &c.window));
        let focus_menu = (after.focus != before.focus || expanded)
            .then(|| {
                focus
                    .as_ref()
                    .and_then(|f| self_and_ancestors(f, 6).into_iter().find(|e| is_menu(e)))
            })
            .flatten();
        let linked = || {
            let t = target?;
            if !expanded {
                return None;
            }
            t.element
                .elements_attr("AXLinkedUIElements")
                .into_iter()
                .chain(t.element.elements_attr("AXChildren"))
                .find(|e| is_menu(e) && frame_of(e).is_some_and(|f| f.size.height > 2.0))
        };
        let only_open = || {
            if !expanded {
                return None;
            }
            let open: Vec<Element> = find_role(&c.window, "AXMenu", 4000)
                .into_iter()
                .filter(|m| frame_of(m).is_some_and(|f| f.size.width > 2.0 && f.size.height > 2.0))
                .collect();
            (open.len() == 1).then(|| open[0].clone())
        };
        let menu = new_menus
            .first()
            .cloned()
            .or(focus_menu)
            .or_else(linked)
            .or_else(only_open);
        if let Some(m) = menu {
            // The menu of a page's <select> isn't among the app's own: `note_agent_menus` didn't see it.
            if new_menus.is_empty() && input::menu_on_screen(c.pid) {
                self.watch_menus(vec![m.clone()], c.pid, coexist::front_app() == Some(c.pid));
            }
            let name = m
                .str_attr("AXTitle")
                .or_else(|| m.str_attr("AXDescription"))
                .filter(|t| !t.trim().is_empty());
            let owner = target
                .filter(|t| t.role != "AXMenuItem")
                .map(|t| (t.index, format!("[{}] {}", t.index, node_label(t))));
            let rows = self.surface_rows(c, &m, 80);
            if rows.is_empty() {
                return None;
            }
            let label = match (&name, &owner) {
                (Some(n), _) => format!("Menu \"{}\"", preview(n)),
                (None, Some((_, o))) => format!("The menu of {o}"),
                (None, None) => "A menu".to_string(),
            };
            let items = rows
                .iter()
                .filter(|(_, l)| strip_ref(l).starts_with("MenuItem"))
                .count();
            let mut text = format!(
                "{label} is open ({}); click one by its element_index:\n",
                counted(items, "item")
            );
            let mut refs = Vec::new();
            let menu_name = name.unwrap_or_default();
            for (id, line) in &rows {
                text.push_str(line);
                text.push('\n');
                refs.push(*id);
                c.menu_of.insert(*id, (menu_name.clone(), owner.clone()));
            }
            if c.menu_of.len() > 4000 {
                c.menu_of.clear();
            }
            return Some(Surface {
                kind: "menu",
                text,
                refs,
            });
        }
        // A sheet that slid onto the bound window during this action.
        let sheet_now = after.key_window.is_some() && after.key_window != before.key_window;
        if sheet_now
            && let Some(sheet) = c
                .window
                .elements_attr("AXChildren")
                .into_iter()
                .find(|k| k.str_attr("AXRole").as_deref() == Some("AXSheet"))
            && !before.sheets.iter().any(|b| b.same(&sheet))
        {
            let rows = self.surface_rows(c, &sheet, 120);
            if rows.is_empty() {
                return None;
            }
            let mut text = "A sheet opened on your window; its controls:\n".to_string();
            let mut refs = Vec::new();
            for (id, line) in &rows {
                text.push_str(line);
                text.push('\n');
                refs.push(*id);
            }
            return Some(Surface {
                kind: "sheet",
                text,
                refs,
            });
        }
        None
    }

    /// The rows under `root` as `(ref, indented line)`: refs the window's own tree
    /// already gave are kept, the others are new and work with every tool (`extra`).
    pub(super) fn surface_rows(
        &self,
        c: &mut Ctx,
        root: &Element,
        max: usize,
    ) -> Vec<(u32, String)> {
        let mini = Snapshot::capture(
            root,
            Limits {
                max_nodes: max,
                ..self.limits(&c.app.bundle_id)
            },
        );
        let mut known: HashMap<usize, Vec<(Element, u32)>> = HashMap::new();
        for n in &c.snap.nodes {
            known
                .entry(n.element.hash())
                .or_default()
                .push((n.element.clone(), n.index));
        }
        let have = |e: &Element| {
            known
                .get(&e.hash())
                .and_then(|v| v.iter().find(|(k, _)| k.same(e)))
                .map(|(_, id)| *id)
        };
        // (position in mini, ref if the window's tree has it)
        let placed: Vec<Option<u32>> = mini.nodes.iter().map(|n| have(&n.element)).collect();
        let loose: Vec<Node> = mini
            .nodes
            .iter()
            .zip(&placed)
            .filter(|(_, p)| p.is_none())
            .map(|(n, _)| n.clone())
            .collect();
        let depths: Vec<u16> = mini.nodes.iter().map(|n| n.depth).collect();
        let mut extra = Snapshot::from_nodes(loose);
        c.refs.assign(&mut extra);
        let mut loose_it = extra.nodes.into_iter();
        let mut out = Vec::with_capacity(mini.nodes.len());
        for ((n, p), depth) in mini.nodes.iter().zip(&placed).zip(depths) {
            let (id, line) = match p {
                Some(id) => {
                    let mut m = n.clone();
                    m.index = *id;
                    (*id, anycu_ax::line(&m))
                }
                None => {
                    let Some(m) = loose_it.next() else { continue };
                    let id = m.index;
                    let line = anycu_ax::line(&m);
                    c.extra.insert(id, m);
                    (id, line)
                }
            };
            out.push((id, format!("{}{line}", " ".repeat(depth as usize))));
        }
        out
    }

    /// Describes the menu item at `path` (e.g. ["Edit", "Transformations", "Make Upper
    /// Case"]) without pressing it. For policy checks, like `target_info`.
    pub fn menu_info(&self, query: &str, path: &[String]) -> Result<TargetInfo> {
        self.with_ctx(query, |c| {
            let el = menu_item_by_path(c.pid, path)?;
            let node = anycu_ax::read_node(&el).ok_or_else(|| {
                EngineError::NotActionable("That menu item can't be read.".into())
            })?;
            let mut info = describe(c, None, &node);
            info.paste = info.paste || is_paste_item(&node);
            if files::is_finder(&c.app.bundle_id) {
                info.effect = self.menu_effect_of(c, &node);
            }
            Ok(info)
        })
    }

    /// Presses the menu item at `path` for the agent's window (made the app's main and
    /// key window first, as for key shortcuts), with the same checks as clicking it.
    pub fn click_menu(&self, query: &str, path: &[String], approved: &Approved) -> Result<Outcome> {
        self.with_ctx(query, |c| {
            let el = menu_item_by_path(c.pid, path)?;
            let node = anycu_ax::read_node(&el).ok_or_else(|| {
                EngineError::NotActionable("That menu item can't be read.".into())
            })?;
            let effect = files::is_finder(&c.app.bundle_id)
                .then(|| self.menu_effect_of(c, &node))
                .flatten();
            check_same_effect(&approved.effect, &effect)?;
            self.paste_still_agents(c, approved, is_paste_item(&node))?;
            let before = self.probe_page(c, None);
            self.begin(c, None)?;
            let guard = self.inner.input.lock().unwrap();
            self.ensure_key(c)?;
            self.guard_focus(c, None)?;
            self.keys_go_to_agent(c, None)?;
            let copy = is_copy_item(&node).then(|| self.clip_begin());
            self.wake_menus(c, &node.element);
            let slow = perform_noting(&node.element, "AXPress")?;
            drop(guard);
            let mut extra: Vec<String> = slow.into_iter().collect();
            extra.extend(effect.as_ref().map(verify_effect).unwrap_or_default());
            extra.extend(effect.as_ref().and_then(|e| auto_selection_note(c, e)));
            if let Some(cand) = copy {
                extra.extend(self.clip_end(cand));
            }
            let did = format!("Chose the menu command {}", path.join(" › "));
            self.finish(c, did, &before, None, Wait::Nav, extra)
        })
    }

    /// The items of the menu at `path` (one line each: title, shortcut, disabled,
    /// submenu), or the menu bar's menus when `path` is empty.
    pub fn menu_list(&self, query: &str, path: &[String]) -> Result<String> {
        self.with_ctx(query, |c| {
            let bar = Element::application(c.pid)
                .element_attr("AXMenuBar")
                .ok_or_else(|| {
                    EngineError::NotActionable(format!("{} has no menu bar.", c.app.name))
                })?;
            let items = if path.is_empty() {
                menu_children(&bar)
            } else {
                let el = menu_element_by_path(c.pid, path)?;
                let sub = el
                    .elements_attr("AXChildren")
                    .into_iter()
                    .find(|k| k.str_attr("AXRole").as_deref() == Some("AXMenu"))
                    .ok_or_else(|| {
                        EngineError::NotActionable(format!(
                            "{} is a command, not a menu.",
                            path.join(" › ")
                        ))
                    })?;
                menu_children(&sub)
            };
            let mut out = if path.is_empty() {
                format!("{}'s menus:\n", c.app.name)
            } else {
                format!("{}:\n", path.join(" › "))
            };
            let in_app_menu = path.len() == 1
                && Element::application(c.pid)
                    .element_attr("AXMenuBar")
                    .map(|b| menu_children(&b))
                    .and_then(|l| l.first().and_then(|m| m.str_attr("AXTitle")))
                    .is_some_and(|t| menu_name(&t) == menu_name(&path[0]));
            for it in items {
                let title = it.str_attr("AXTitle").unwrap_or_default();
                if title.is_empty() || menu_off_limits(&title, in_app_menu) {
                    continue; // separators, and commands agents don't get
                }
                let mut line = format!("- {title}");
                if let Some(k) = it
                    .str_attr("AXMenuItemCmdChar")
                    .filter(|k| !k.trim().is_empty())
                {
                    line.push_str(&format!(" (⌘{k})"));
                }
                if it.bool_attr("AXEnabled") == Some(false) {
                    line.push_str(" [disabled]");
                }
                if it
                    .elements_attr("AXChildren")
                    .iter()
                    .any(|k| k.str_attr("AXRole").as_deref() == Some("AXMenu"))
                {
                    line.push_str(" ›");
                }
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str("Choose a command with click(menu=\"Menu > Item\").");
            Ok(out)
        })
    }

    /// What a Finder menu item would do to files right now.
    pub(super) fn menu_effect_of(&self, c: &Ctx, n: &Node) -> Option<Effect> {
        let sel = files::selection(&c.snap).unwrap_or_default();
        let folder = window_folder(c);
        let mut e = files::menu_item_effect(
            &n.element,
            n.title.as_deref().unwrap_or_default(),
            &sel,
            folder.as_deref(),
        )?;
        if e.from_clipboard && self.clipboard_is_agents() {
            e.from_clipboard = false;
        }
        Some(e)
    }
}

/// Children of a menu or the menu bar. The menu bar's first item, the Apple menu (System
/// Settings, Log Out, Restart, Force Quit…), is never offered: it acts outside the app.
pub(super) fn menu_children(menu: &Element) -> Vec<Element> {
    let kids = menu.elements_attr("AXChildren");
    if menu.str_attr("AXRole").as_deref() == Some("AXMenuBar") {
        return kids.into_iter().skip(1).collect();
    }
    kids
}

/// Menu commands agents never get: the Services submenu (it runs other apps and scripts,
/// which reaches blocked apps), and quitting or hiding the app the user may be using.
pub(super) fn menu_off_limits(title: &str, in_app_menu: bool) -> bool {
    let t = menu_name(title);
    t == "services"
        || (in_app_menu && (t.starts_with("quit") || t.starts_with("hide") || t == "show all"))
}

/// A menu title with its quoted item names taken out (“…”, "…", ‘…’), spaces closed up.
pub(super) fn without_quoted(s: &str) -> String {
    let mut out = String::new();
    let mut close: Option<char> = None;
    for ch in s.chars() {
        match close {
            Some(c) if ch == c => close = None,
            Some(_) => {}
            None => match ch {
                '“' => close = Some('”'),
                '‘' => close = Some('’'),
                '"' => close = Some('"'),
                _ => out.push(ch),
            },
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A menu title as people write it: trailing "…" or "..." dropped, case ignored.
pub(super) fn menu_name(s: &str) -> String {
    s.trim()
        .trim_end_matches('…')
        .trim_end_matches("...")
        .trim()
        .to_lowercase()
}

/// The menu item at `path` (menu bar title, then item titles), matched by exact name
/// (case and a trailing "…" ignored). An unknown or ambiguous name refuses, listing what
/// is there; nothing is guessed.
pub(super) fn menu_item_by_path(pid: i32, path: &[String]) -> Result<Element> {
    let el = menu_element_by_path(pid, path)?;
    if path.len() == 1 {
        return Err(EngineError::NotActionable(format!(
            "\"{}\" is a menu: name a command in it, like \"{} > …\" (find with menu=\"{}\" lists it).",
            path[0], path[0], path[0]
        )));
    }
    Ok(el)
}

/// The menu bar item or menu item at `path` (see `menu_item_by_path`).
pub(super) fn menu_element_by_path(pid: i32, path: &[String]) -> Result<Element> {
    if path.is_empty() {
        return Err(EngineError::NotActionable(
            "Give a menu path like \"Edit > Copy\".".into(),
        ));
    }
    let bar = Element::application(pid)
        .element_attr("AXMenuBar")
        .ok_or_else(|| EngineError::NotActionable("This app has no menu bar.".into()))?;
    let mut level = menu_children(&bar);
    // The app menu (named after the app) holds Services, Hide and Quit.
    let app_menu = level
        .first()
        .and_then(|m| m.str_attr("AXTitle"))
        .map(|t| menu_name(&t));
    let mut found: Option<Element> = None;
    for (depth, want) in path.iter().enumerate() {
        let w = menu_name(want);
        let in_app_menu = depth == 1 && app_menu.as_deref() == Some(menu_name(&path[0]).as_str());
        // In the app menu only About and Settings (decided by position and ⌘, not by title,
        // which is localized): Services, Hide and Quit act outside the agent's window.
        let allowed_in_app_menu = |e: &Element| {
            level.first().is_some_and(|f| f.same(e))
                || (e.str_attr("AXMenuItemCmdChar").as_deref() == Some(",")
                    && matches!(
                        e.attr("AXMenuItemCmdModifiers").ok().flatten(),
                        Some(Value::Int(0)) | None
                    ))
        };
        if menu_off_limits(want, in_app_menu) || (depth == 0 && w == "apple") {
            return Err(EngineError::NotActionable(format!(
                "AnyCU doesn't run \"{want}\" for agents (it acts outside this app or closes it). Nothing was done."
            )));
        }
        let matches: Vec<Element> = level
            .iter()
            .filter(|e| menu_name(&e.str_attr("AXTitle").unwrap_or_default()) == w)
            .cloned()
            .collect();
        // No exact title: a title that differs only by a quoted item name ("Copy “Velvet
        // Sky.flac”" for "Copy"; "Copy “X” as Pathname" stays "Copy as Pathname"). Still one
        // match or nothing.
        let matches = if matches.is_empty() {
            level
                .iter()
                .filter(|e| {
                    menu_name(&without_quoted(&e.str_attr("AXTitle").unwrap_or_default())) == w
                })
                .cloned()
                .collect()
        } else {
            matches
        };
        let here = if depth == 0 {
            "the menu bar".to_string()
        } else {
            path[..depth].join(" › ")
        };
        let names = || {
            level
                .iter()
                .filter_map(|e| e.str_attr("AXTitle"))
                .filter(|t| !t.trim().is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let el = match matches.len() {
            1 if in_app_menu && !allowed_in_app_menu(&matches[0]) => {
                return Err(EngineError::NotActionable(format!(
                    "AnyCU doesn't run \"{want}\" for agents: in the app menu only About and Settings. Nothing was done."
                )));
            }
            1 => matches[0].clone(),
            0 => {
                return Err(EngineError::NotActionable(format!(
                    "No \"{want}\" in {here}. Nothing was done. It has: {}.",
                    names()
                )));
            }
            _ => {
                return Err(EngineError::NotActionable(format!(
                    "\"{want}\" is in {here} more than once. Nothing was done."
                )));
            }
        };
        if depth + 1 < path.len() {
            let sub = el
                .elements_attr("AXChildren")
                .into_iter()
                .find(|k| k.str_attr("AXRole").as_deref() == Some("AXMenu"))
                .ok_or_else(|| {
                    EngineError::NotActionable(format!(
                        "{} is a command, not a menu. Nothing was done.",
                        path[..=depth].join(" › ")
                    ))
                })?;
            level = menu_children(&sub);
        }
        found = Some(el);
    }
    Ok(found.expect("path is not empty"))
}

/// Key combinations agents never send: quit, hide, force quit, lock the screen, log out.
pub(super) fn forbidden_combo(combo: KeyCombo) -> bool {
    use anycu_sys::{
        kCGEventFlagMaskAlternate as OPT, kCGEventFlagMaskCommand as CMD,
        kCGEventFlagMaskControl as CTRL, kCGEventFlagMaskShift as SHIFT,
    };
    let m = combo.flags & (CMD | OPT | CTRL | SHIFT);
    // Both the US character and the one the current layout types (AZERTY: "a" is "q").
    let chars = [input::key_char(combo.key), input::layout_char(combo.key)];
    let is = |c: char| chars.contains(&Some(c));
    (m & CMD != 0 && (is('q') || is('h')))
        || (m == CMD | OPT && combo.key == 53) // ⌥⌘Esc: Force Quit
        || (m == CMD | CTRL && is('q')) // lock screen
}

/// Whether `combo` is a key equivalent of the app menu (other than Settings, ⌘,): Services
/// shortcuts, Hide, Quit… Those act outside the agent's window.
pub(super) fn app_menu_key(pid: i32, combo: KeyCombo) -> bool {
    let chars: Vec<char> = [input::key_char(combo.key), input::layout_char(combo.key)]
        .into_iter()
        .flatten()
        .collect();
    if chars.is_empty() {
        return false;
    }
    let Some(app_menu) = Element::application(pid)
        .element_attr("AXMenuBar")
        .and_then(|b| b.elements_attr("AXChildren").into_iter().nth(1))
    else {
        return false;
    };
    // A key equivalent fires only with exactly its modifiers (⇧⌘S is not ⌘S): compare them,
    // and count an item whose modifiers can't be read as a match (fail closed). Shift can be
    // implied by an uppercase key equivalent without the Shift bit, so a combo with Shift also
    // matches an item recorded without it.
    let want = ax_menu_mods(combo);
    let mut stack = vec![(app_menu, 0u8)];
    while let Some((el, depth)) = stack.pop() {
        if let Some(c) = el.str_attr("AXMenuItemCmdChar")
            && c.chars().count() == 1
            && chars.iter().any(|ch| c.to_lowercase().starts_with(*ch))
            && c != ","
            && match el.attr("AXMenuItemCmdModifiers") {
                Ok(Some(Value::Int(m))) => same_menu_mods(m, want),
                _ => true,
            }
        {
            return true;
        }
        if depth < 4 {
            stack.extend(
                el.elements_attr("AXChildren")
                    .into_iter()
                    .map(|k| (k, depth + 1)),
            );
        }
    }
    false
}

/// Whether a menu item recorded with modifiers `item` may fire for a combo with `want`
/// (both as `ax_menu_mods`). Only the four known bits count; Shift may be implied by an
/// uppercase key equivalent, so a combo with Shift also matches an item recorded without it.
pub(super) fn same_menu_mods(item: i64, want: i64) -> bool {
    let item = item & 0xF;
    item == want || (want & 1 != 0 && item == want & !1)
}

/// A key combination's modifiers as Accessibility reports a menu item's
/// (`AXMenuItemCmdModifiers`: 1 shift, 2 option, 4 control, 8 = no command).
pub(super) fn ax_menu_mods(combo: KeyCombo) -> i64 {
    use anycu_sys::{
        kCGEventFlagMaskAlternate, kCGEventFlagMaskCommand, kCGEventFlagMaskControl,
        kCGEventFlagMaskShift,
    };
    let mut want = 0i64;
    if combo.flags & kCGEventFlagMaskShift != 0 {
        want |= 1;
    }
    if combo.flags & kCGEventFlagMaskAlternate != 0 {
        want |= 2;
    }
    if combo.flags & kCGEventFlagMaskControl != 0 {
        want |= 4;
    }
    if combo.flags & kCGEventFlagMaskCommand == 0 {
        want |= 8;
    }
    want
}

/// Finds the menu item an app binds to a key equivalent (e.g. cmd+v → Edit ▸
/// Paste). Pressing it through AX works while the app is in the background,
/// where AppKit ignores key equivalents sent as key events.
pub(super) fn menu_item_for(pid: i32, combo: KeyCombo) -> Option<Element> {
    let ch = input::key_char(combo.key)?;
    let want = ax_menu_mods(combo);
    let bar = Element::application(pid).element_attr("AXMenuBar")?;
    let names: Vec<_> = [
        "AXMenuItemCmdChar",
        "AXMenuItemCmdModifiers",
        "AXEnabled",
        "AXChildren",
    ]
    .iter()
    .map(|a| anycu_ax::cfstr(a))
    .collect();
    // Breadth-first over menu bar → menus → items → submenus (bounded).
    // Not the Apple menu, and not the app menu (Services, Hide, Quit act outside the
    // agent's window); its Settings item (⌘,) is the one exception, checked by `app_menu_key`.
    let mut queue: std::collections::VecDeque<(Element, u8)> = bar
        .elements_attr("AXChildren")
        .into_iter()
        .skip(2)
        .map(|e| (e, 0))
        .collect();
    let mut visited = 0;
    let mut fallback = None;
    while let Some((el, depth)) = queue.pop_front() {
        visited += 1;
        if visited > 1500 {
            break;
        }
        let Ok(v) = el.attrs(&names) else { continue };
        if let Some(Value::Str(c)) = &v[0]
            && c.chars().count() == 1
            && c.to_lowercase().starts_with(ch)
        {
            let mods = match &v[1] {
                Some(Value::Int(m)) => *m,
                _ => 0,
            };
            // A background app's menus are validated lazily, so AXEnabled can be
            // stale: prefer an enabled item, but fall back to a disabled one.
            let enabled = v[2].as_ref().and_then(Value::as_bool).unwrap_or(true);
            if mods == want {
                if enabled {
                    return Some(el);
                }
                fallback.get_or_insert(el.clone());
            }
        }
        if depth < 4
            && let Some(Value::Array(kids)) = &v[3]
        {
            for k in kids {
                // Never a Services shortcut: it runs other apps and scripts.
                if let Value::Element(e) = k
                    && !e
                        .str_attr("AXTitle")
                        .is_some_and(|t| menu_name(&t) == "services")
                {
                    queue.push_back((e.clone(), depth + 1));
                }
            }
        }
    }
    fallback
}

/// What an `AXPress` on a menu item did, for a caller that would otherwise send the item's
/// key equivalent.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum MenuPress {
    /// The app confirmed it.
    Done,
    /// It may have run (the app didn't confirm in time, or failed without saying why): the
    /// key must not be sent as well, which would run the command twice.
    Unconfirmed,
    /// It can't have run (no such action, element gone, Accessibility off): the key may be
    /// sent instead.
    NotDone,
}

/// Classifies an `AXPress` result (fails closed: an error that doesn't prove the press
/// didn't happen counts as unconfirmed).
pub(super) fn menu_press(r: std::result::Result<(), anycu_ax::AxError>) -> MenuPress {
    use anycu_ax::AxError as E;
    match r {
        Ok(()) => MenuPress::Done,
        Err(
            E::ActionUnsupported
            | E::InvalidElement
            | E::IllegalArgument
            | E::ApiDisabled
            | E::NotImplemented,
        ) => MenuPress::NotDone,
        Err(_) => MenuPress::Unconfirmed,
    }
}

/// Before the agent opens a menu. An open menu takes every key the user types (and Return presses
/// what their letters highlighted), also while they are in another app: macOS gives the keyboard to
/// the menu of a background app too. Seen on a recording made with real key presses: five letters of
/// a word never reached the person's note. So it opens only once they have paused; `wait` is how long
/// that is waited for.
pub(super) fn pause_for_menu(wait: Duration) -> Result<()> {
    match coexist::wait_for_pause(wait, None) {
        Some(_) => Ok(()),
        None => Err(EngineError::NotActionable(
            "The user is typing, and an open menu would take their keys. Nothing was done. Try again in a moment.".into(),
        )),
    }
}

/// A control whose press opens a menu.
fn opens_menu(n: &Node) -> bool {
    matches!(n.role.as_str(), "AXPopUpButton" | "AXMenuButton")
}

/// Whether one of `menus` is open. A page's menu stays in the tree when it has closed: its window tells.
fn any_open(pid: i32, menus: &[Element]) -> bool {
    menus
        .iter()
        .any(|m| is_open_menu(m) && (input::menu_on_screen(pid) || !anycu_ax::in_web(m)))
}

/// The app-level menus open now.
pub(super) fn open_menus(pid: i32) -> Vec<Element> {
    Element::application(pid)
        .elements_attr("AXChildren")
        .into_iter()
        .filter(is_open_menu)
        .collect()
}

#[cfg(test)]
mod menu_rule_tests {
    #[test]
    fn forbidden_key_combos() {
        use super::{KeyCombo, forbidden_combo as f};
        let k = |s: &str| KeyCombo::parse(s).unwrap();
        for bad in [
            "cmd+q",
            "cmd+h",
            "cmd+alt+h",
            "q+cmd",
            "cmd+alt+escape",
            "ctrl+cmd+q",
            "cmd+shift+q",
        ] {
            assert!(f(k(bad)), "{bad}");
        }
        // On a US layout these are fine (with another layout, the layout's own character is
        // checked too: see input::layout_char).
        for ok in ["cmd+c", "cmd+v", "q", "h", "escape", "cmd+w"] {
            assert!(
                !f(k(ok))
                    || super::input::layout_char(k(ok).key) != super::input::key_char(k(ok).key),
                "{ok}"
            );
        }
    }

    #[test]
    fn off_limits_menu_commands() {
        use super::menu_off_limits as off;
        assert!(off("Services", true) && off("Services", false));
        assert!(
            off("Quit TextEdit", true) && off("Hide TextEdit", true) && off("Hide Others", true)
        );
        assert!(!off("Quit TextEdit", false), "only in the app menu");
        assert!(
            !off("Make Upper Case", false)
                && !off("Settings…", true)
                && !off("About TextEdit", true)
        );
    }
}

#[cfg(test)]
mod menu_mods_tests {
    use super::same_menu_mods;

    #[test]
    fn modifiers_must_match_but_shift_may_be_implied() {
        // AX bits: 1 shift, 2 option, 4 control, 8 = no command. ⌘S = 0, ⇧⌘S = 1.
        assert!(same_menu_mods(0, 0)); // ⌘S item, ⌘S sent
        assert!(!same_menu_mods(1, 0)); // ⇧⌘S item, ⌘S sent: AppKit won't fire it
        assert!(same_menu_mods(1, 1)); // ⇧⌘S item, ⇧⌘S sent
        assert!(same_menu_mods(0, 1)); // "S" item without the Shift bit (shift implied by case), ⇧⌘S sent
        assert!(!same_menu_mods(2, 0)); // ⌥⌘S item, ⌘S sent
        assert!(same_menu_mods(0x10 | 1, 1)); // unknown high bits ignored
        assert!(!same_menu_mods(4, 1)); // ⌃⌘S item, ⇧⌘S sent
    }
}

#[cfg(test)]
mod menu_title_tests {
    use super::{menu_name, without_quoted};

    #[test]
    fn quoted_item_names_are_ignored_only_as_a_fallback_shape() {
        assert_eq!(menu_name(&without_quoted("Copy “Velvet Sky.flac”")), "copy");
        assert_eq!(
            menu_name(&without_quoted("Copy “Velvet Sky.flac” as Pathname")),
            "copy as pathname"
        );
        assert_eq!(menu_name(&without_quoted("Paste Item")), "paste item");
        assert_eq!(
            menu_name(&without_quoted("Move “a” to Trash")),
            "move to trash"
        );
    }
}
