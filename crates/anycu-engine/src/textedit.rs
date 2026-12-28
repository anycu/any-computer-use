//! Inserting and selecting text: `paste`, `select_text` and the checks that read the text back.

use super::*;
use crate::typing::not_a_password;

impl Engine {
    /// Right before a paste menu item is pressed: if the check allowed it
    /// because the clipboard held the agent's own copy, it must still. Nor may it go into a
    /// terminal now if that wasn't checked.
    pub(super) fn paste_still_agents(
        &self,
        c: &Ctx,
        approved: &Approved,
        is_paste: bool,
    ) -> Result<()> {
        if is_paste {
            same_terminal(
                &c.app.bundle_id,
                approved.terminal.as_ref(),
                keys_target(c).as_ref(),
            )?;
        }
        if is_paste && approved.agent_clipboard && !self.clipboard_is_agents() {
            return Err(EngineError::NotActionable(
                "The clipboard no longer holds your copy (it changed since this was checked), so nothing was pasted.".into(),
            ));
        }
        Ok(())
    }

    /// Pastes text through the clipboard, then restores the user's clipboard
    /// (all types). Good for long text; `format` Markdown or HTML pastes formatted
    /// text (HTML on the clipboard, with a plain-text fallback).
    pub fn paste(
        &self,
        query: &str,
        text: &str,
        index: Option<u32>,
        expect: Option<&str>,
        format: PasteFormat,
        approved: &Approved,
    ) -> Result<Outcome> {
        let (html, plain) = match format {
            PasteFormat::Text => (None, text.to_string()),
            PasteFormat::Markdown => (Some(markdown::to_html(text)), markdown::to_plain(text)),
            PasteFormat::Html => (Some(text.to_string()), markdown::html_to_plain(text)),
        };
        // What the field shows once pasted (empty: nothing to verify against).
        let shown = shown_text(&plain);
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
            self.begin(c, target.as_ref())?;
            if let Some(done) = self.remote_insert(c, target.as_ref(), &plain, "Pasted")? {
                return self.finish(c, done, &before, target.as_ref(), Wait::Sync, vec![]);
            }
            if let Some(n) = &target {
                not_a_password(&n.element)?;
                let ax_focused = !c.web && n.element.set_bool("AXFocused", true).is_ok();
                if !ax_focused || !focus_is_on(c.pid, n) {
                    let p = self.visible_point(c, n)?;
                    self.pixel(c, |pid, wid, origin| {
                        skylight::click(pid, wid, p, origin, MouseButton::Left, 1)
                    })?;
                    let deadline = Instant::now() + Duration::from_millis(300);
                    while !focus_is_on(c.pid, n) && Instant::now() < deadline {
                        sleep(Duration::from_millis(20));
                    }
                }
                if !focus_is_on(c.pid, n) {
                    return Err(EngineError::NotActionable(format!(
                        "Couldn't put keyboard focus in [{}] {}, so nothing was pasted.",
                        n.index,
                        node_label(n)
                    )));
                }
            }
            let guard = self.inner.input.lock().unwrap();
            let target_el = target.as_ref().map(|n| n.element.clone());
            self.ensure_key(c)?;
            if target.is_none() {
                self.refocus_agent_field(c)?;
            }
            self.guard_focus(c, None)?;
            self.keys_go_to_agent(c, target_el.as_ref())?;
            if target.is_none() {
                same_keys_target(c, approved)?;
            } else {
                // (A named container can hand its focus to a terminal in it.)
                let el = Element::application(c.pid).element_attr("AXFocusedUIElement");
                same_terminal(&c.app.bundle_id, approved.terminal.as_ref(), el.as_ref())?;
            }
            self.keys_clear(c, None, target_el.as_ref())?;
            self.reselect(c)?;
            // (A terminal empties its field, so text set there could go in and be pasted again.)
            let in_terminal = approved.terminal.as_ref().is_some_and(|t| t.allowed.is_some())
                || terminal_at(keys_target(c)).known == Some(true);
            // 1. Insert through Accessibility when the focused field supports it.
            let app_el = Element::application(c.pid);
            if let Some(f) = app_el
                .element_attr("AXFocusedUIElement")
                .filter(is_text_input)
                .filter(|_| html.is_none() && !in_terminal)
            {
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
                    if before_v.is_some()
                        && let Some(v) = now.filter(|v| Some(v) != before_v.as_ref())
                    {
                        drop(guard);
                        let did = format!("Pasted \"{}\"", preview(text));
                        let extra: Vec<String> = typed_check(
                            before_v.as_deref(),
                            want.as_deref(),
                            text.split(['\n', '\r', '\u{2028}', '\u{2029}']).next_back().unwrap_or(""),
                            Some(&v),
                            false,
                        )
                        .into_iter()
                        .collect();
                        return self.finish(c, did, &before, target.as_ref(), Wait::Sync, extra);
                    }
                }
            }
            // 2. The clipboard, then the app's own Paste menu item (AppKit ignores
            //    key equivalents sent to a background app), else a key event.
            let field = Element::application(c.pid)
                .element_attr("AXFocusedUIElement")
                .filter(is_text_input);
            let field_before = field.as_ref().and_then(|f| f.str_attr("AXValue"));
            let field_sel = field.as_ref().and_then(text_range);
            // Checked before the agent's text goes on the clipboard: if focus has
            // to be given back meanwhile, the user never has it while their
            // clipboard holds the agent's text.
            self.keys_clear(
                c,
                Some(KeyCombo::parse("cmd+v").expect("valid combo")),
                target_el.as_ref(),
            )?;
            let guarded = self.inner.clip.lock().unwrap().as_ref().map(|g| g.count)
                == Some(pasteboard::change_count());
            let saved = pasteboard::save();
            let set = match &html {
                Some(h) => pasteboard::set_html(h, &plain),
                None => pasteboard::set_text(text),
            };
            if !set {
                pasteboard::restore(saved);
                return Err(EngineError::Input(
                    "could not write to the clipboard".into(),
                ));
            }
            let combo = KeyCombo::parse("cmd+v").expect("valid combo");
            c.sent.push("the paste".into());
            // A Paste menu item the app didn't confirm in time (it was busy) most likely
            // ran: never follow it with cmd+V, which would paste twice.
            let mut unconfirmed = false;
            let mut primed_err = None;
            let paste_item = menu_item_for(c.pid, combo);
            if let Some(item) = &paste_item {
                self.wake_menus(c, item);
            }
            if self.reselect(c).is_err() {
                pasteboard::restore(saved);
                return Err(EngineError::NotActionable(
                    "The selection you made was lost before the paste, and it couldn't be put back. Nothing was pasted. Select again, then paste.".into(),
                ));
            }
            let r = match paste_item.map(|item| menu_press(item.perform("AXPress"))) {
                Some(MenuPress::Done) => Ok(()),
                Some(MenuPress::Unconfirmed) => {
                    unconfirmed = true;
                    Ok(())
                }
                Some(MenuPress::NotDone) | None => match self.prime_keys(c) {
                    Ok(()) => input::press_key(c.pid, combo),
                    Err(e) => {
                        // The user's clipboard goes back first (below); then this refusal.
                        primed_err = Some(e);
                        Ok(())
                    }
                },
            };
            // Restore only once the app has read the clipboard (the field shows
            // the text), or after a second at most (three when the app is busy).
            let wait = Duration::from_millis(if unconfirmed { 3000 } else { 1000 });
            let deadline = Instant::now() + wait;
            let (mut seen, mut changed) = (false, false);
            // Verified only when the field reads exactly what pasting gives.
            let exact = expected_after(field_before.as_deref(), field_sel, &shown);
            let mut last = None;
            if let Some(f) = &field {
                // Once the text shows, a moment more for the exact value (the
                // clipboard is put back only after this).
                let mut shown_at: Option<Instant> = None;
                loop {
                    last = f.str_attr("AXValue");
                    let has = last != field_before
                        && (shown.is_empty()
                            || last.as_deref().is_some_and(|v| v.contains(shown.as_str())));
                    if has {
                        let at = *shown_at.get_or_insert_with(Instant::now);
                        if exact.is_none() || last == exact || at.elapsed() >= Duration::from_millis(150) {
                            break;
                        }
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    sleep(Duration::from_millis(20));
                }
                changed = last != field_before;
                seen = changed
                    && !shown.is_empty()
                    && last.as_deref().is_some_and(|v| v.contains(shown.as_str()));
            } else {
                sleep(if unconfirmed { wait / 2 } else { Duration::from_millis(250) });
            }
            // The user's clipboard first, then their focus: they never have focus
            // while the agent's text is on their clipboard.
            pasteboard::restore(saved);
            self.release_focus_after(c, Duration::from_millis(10));
            if guarded && let Some(g) = self.inner.clip.lock().unwrap().as_mut() {
                // It still holds the agent's earlier copy (the user's clipboard is
                // still kept aside).
                g.count = pasteboard::change_count();
            }
            drop(guard);
            r.map_err(|e| EngineError::Input(e.to_string()))?;
            if let Some(e) = primed_err {
                c.sent.retain(|s| s != "the paste");
                return Err(e);
            }
            let mut extra = if seen && last.is_some() && last == exact {
                vec![format!(
                    "Verified: the field now reads \"{}\".",
                    preview_tail(last.as_deref().unwrap_or_default())
                )]
            } else if seen {
                vec![format!(
                    "The field shows the pasted text, but reads \"{}\", not exactly what pasting should give{}. Check it before going on.",
                    preview_tail(last.as_deref().unwrap_or_default()),
                    if exact.is_none() { " (its caret couldn't be read)" } else { "" }
                )]
            } else if changed && shown.is_empty() {
                vec!["The field changed; the pasted content has no text to compare, so it wasn't verified.".to_string()]
            } else if in_terminal {
                vec![TERMINAL_UNREAD.to_string()]
            } else if field.is_some() {
                vec!["Warning: the field didn't show the pasted text; check before going on.".to_string()]
            } else {
                vec![]
            };
            if unconfirmed && !seen {
                extra.push(format!(
                    "Warning: {} didn't confirm its Paste command in time (it may be busy), so no cmd+V was sent; it may still paste late. Check the field before pasting again.",
                    c.app.name
                ));
            }
            let what = if html.is_some() { "Pasted formatted text" } else { "Pasted" };
            self.finish(c, format!("{what} \"{}\"", preview(&plain)), &before, target.as_ref(), Wait::Async, extra)
        })
    }

    /// Selects text in a text element: the one occurrence of `text` that sits
    /// right after `prefix` and right before `suffix` (either may be empty), or
    /// everything when all three are empty. `kind` can leave the caret before or
    /// after it instead. Several matching occurrences refuse; one is never picked.
    pub fn select_text(
        &self,
        query: &str,
        index: u32,
        text: &str,
        prefix: &str,
        suffix: &str,
        kind: SelectionType,
    ) -> Result<Outcome> {
        self.with_ctx(query, |c| {
            let n = self.resolve(c, index)?;
            not_a_password(&n.element)?;
            let value = match n.element.attr("AXValue").ok().flatten() {
                Some(Value::Str(s)) => s,
                _ => {
                    return Err(EngineError::NotActionable(format!(
                        "[{index}] has no text to select."
                    )));
                }
            };
            let whole = text.is_empty() && prefix.is_empty() && suffix.is_empty();
            let bare = prefix.is_empty() && suffix.is_empty();
            let mut notes = Vec::new();
            let (loc, len) = if whole {
                (0, value.encode_utf16().count())
            } else {
                locate(&value, text, prefix, suffix).or_else(|n| match value.find(text) {
                    // Without prefix or suffix the first match is taken, as before; the
                    // result says so.
                    Some(byte) if bare && n > 1 => {
                        notes.push(format!(
                            "(\"{}\" appears {n} times; the first was used. Pass prefix or suffix to pick another.)",
                            preview(text)
                        ));
                        Ok((value[..byte].encode_utf16().count(), text.encode_utf16().count()))
                    }
                    _ => Err(n),
                }).map_err(|n| {
                    let alone = || match locate(&value, text, "", "") {
                        Err(n) => n,
                        Ok(_) => 1,
                    };
                    EngineError::NotActionable(match n {
                        0 if prefix.is_empty() && suffix.is_empty() => {
                            format!("\"{}\" is not in [{index}]. Nothing was selected.", preview(text))
                        }
                        0 => format!(
                            "\"{}\" is not in [{index}] with that prefix and suffix (the text alone appears {}). Nothing was selected.",
                            preview(text),
                            counted(alone(), "time")
                        ),
                        n => format!(
                            "\"{}\" appears {n} times in [{index}] with what you gave. Nothing was selected. Pass prefix or suffix (the text right before or after the one you want) so that only one matches.",
                            preview(text)
                        ),
                    })
                })?
            };
            let (loc, len) = match kind {
                SelectionType::Text => (loc, len),
                SelectionType::CursorBefore => (loc, 0),
                SelectionType::CursorAfter => (loc + len, 0),
            };
            let caret = kind != SelectionType::Text;
            let before = self.probe(c, Some(&n));
            self.begin(c, Some(&n))?;
            n.element
                .set_range("AXSelectedTextRange", loc, len)
                .map_err(|e| EngineError::Ax(e.to_string()))?;
            let want = if text.is_empty() {
                value.as_str()
            } else {
                text
            };
            // The range is the truth (a web editor's AXSelectedText often reads empty
            // while the selection is there). A web editor that doesn't have the
            // keyboard focus ignores the request: it gets the focus with a real click,
            // then the range again.
            // An empty field selected whole has no range worth checking; a caret does.
            let taken =
                |el: &Element| (len == 0 && !caret) || text_range(el) == Some((loc, len));
            if !taken(&n.element) && c.web {
                let p = self.visible_point(c, &n)?;
                self.pixel(c, |pid, wid, origin| {
                    skylight::click(pid, wid, p, origin, MouseButton::Left, 1)
                })?;
                let deadline = Instant::now() + Duration::from_millis(400);
                while !focus_is_on(c.pid, &n) && Instant::now() < deadline {
                    sleep(Duration::from_millis(20));
                }
                let _ = n.element.set_range("AXSelectedTextRange", loc, len);
                let deadline = Instant::now() + Duration::from_millis(300);
                while !taken(&n.element) && Instant::now() < deadline {
                    sleep(Duration::from_millis(20));
                }
                notes.push("(The field was clicked first to give it the keyboard focus.)".to_string());
            }
            if !taken(&n.element) {
                return Err(EngineError::NotActionable(format!(
                    "[{index}] didn't take the selection: nothing is selected (its caret is at {}). Don't press Delete or paste as if it were. Click the field first, or select with the keyboard (cmd+a, shift+arrows).",
                    text_range(&n.element)
                        .map(|(l, n)| format!("character {l}, {n} selected"))
                        .unwrap_or_else(|| "an unknown place".into())
                )));
            }
            let did = match kind {
                SelectionType::Text => {
                    notes.push("Verified: that range is selected.".to_string());
                    format!("Selected \"{}\" in [{index}]", preview(want))
                }
                _ => {
                    notes.push("Verified: the caret is there, with nothing selected.".to_string());
                    let side = if kind == SelectionType::CursorBefore { "before" } else { "after" };
                    format!("Put the caret {side} \"{}\" in [{index}] (character {loc})", preview(want))
                }
            };
            let out = self.finish(c, did, &before, Some(&n), Wait::Sync, notes)?;
            if len > 0 || caret {
                c.pending_sel = Some((n.element.clone(), loc, len));
            }
            Ok(out)
        })
    }
}

/// Where `text` sits in `value` right after `prefix` and right before `suffix`
/// (either may be empty), as a UTF-16 location and length, the units of
/// `AXSelectedTextRange`. `Err(n)`: n occurrences match (0: none), so none is
/// picked. Overlapping occurrences count separately.
pub(super) fn locate(
    value: &str,
    text: &str,
    prefix: &str,
    suffix: &str,
) -> std::result::Result<(usize, usize), usize> {
    let whole = format!("{prefix}{text}{suffix}");
    let starts: Vec<usize> = value
        .char_indices()
        .map(|(i, _)| i)
        .chain([value.len()])
        .filter(|&i| value[i..].starts_with(&whole))
        .collect();
    match starts[..] {
        [b] => {
            let at = b + prefix.len();
            Ok((
                value[..at].encode_utf16().count(),
                text.encode_utf16().count(),
            ))
        }
        _ => Err(starts.len()),
    }
}

/// A text element's selection or caret (UTF-16 location and length).
pub(super) fn text_range(el: &Element) -> Option<(usize, usize)> {
    match el.attr("AXSelectedTextRange").ok().flatten() {
        Some(Value::Range { location, length }) if location >= 0 && length >= 0 => {
            Some((location as usize, length as usize))
        }
        _ => None,
    }
}

/// What a field must read after `text` is typed into it: `before` with the
/// selection `sel` replaced by `text`. Without a known selection only an
/// empty field can be predicted. `None`: it can't be told.
pub(super) fn expected_after(
    before: Option<&str>,
    sel: Option<(usize, usize)>,
    text: &str,
) -> Option<String> {
    let before = before.unwrap_or("");
    match sel {
        Some(r) => coexist::splice_utf16(before, Some(r), text),
        None => before.is_empty().then(|| text.to_string()),
    }
}

/// Whether `now` shows the last line typed (`last`) once more than `before`
/// did (a field that already held it elsewhere doesn't count). An empty last
/// line always counts.
pub(super) fn shows_last_line(before: Option<&str>, last: &str, now: &str) -> bool {
    if last.is_empty() {
        return true;
    }
    let had = before.map(|b| b.matches(last).count()).unwrap_or(0);
    now.matches(last).count() > had
}

/// What a typing action says about the text field it typed into, from what
/// the field read before (`before`), what typing must give (`expected`, `None`
/// when it can't be told: the caret was unknown in a field with text, a Tab,
/// a line break in a one-line field), the last line typed, and what the field
/// reads now. "Verified" only when it reads exactly `expected`; when that can't
/// be told, it says what the field reads without claiming more. Pure.
pub(super) fn typed_check(
    before: Option<&str>,
    expected: Option<&str>,
    last: &str,
    now: Option<&str>,
    text_empty: bool,
) -> Option<String> {
    const UNCHANGED: &str =
        "Warning: the field's text didn't change; the keys may not have arrived.";
    Some(match now {
        Some(s) if Some(s) == before => {
            if text_empty {
                return None;
            }
            UNCHANGED.into()
        }
        Some(s) if Some(s) == expected => {
            format!("Verified: the field now reads \"{}\".", preview_tail(s))
        }
        Some(s) if expected.is_none() => {
            if shows_last_line(before, last, s) {
                format!(
                    "The field now reads \"{}\". AnyCU couldn't tell where its caret was, so it can't confirm that exactly your text went in; check it if that matters.",
                    preview_tail(s)
                )
            } else {
                format!(
                    "The field changed but doesn't show the text as typed: it reads \"{}\".",
                    preview_tail(s)
                )
            }
        }
        Some(s) => format!(
            "The field reads \"{}\", not what typing your text should give (\"{}\"). Check it before going on.",
            preview_tail(s),
            preview_tail(expected.unwrap_or_default())
        ),
        None if before.is_some() => UNCHANGED.into(),
        None => return None,
    })
}

/// What a web field read after its value was set through Accessibility.
pub(super) enum AxText {
    /// Exactly what typing the text would give.
    Exact(String),
    /// Something else: the page changed it (a mask, a length limit).
    Adjusted(String),
    /// It couldn't be read back.
    Unread,
}

/// What decides whether text may go into a web field through Accessibility.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct AxInsertCheck {
    /// In the agent's window.
    pub(super) in_window: bool,
    /// The field the user has keyboard focus in.
    pub(super) is_user_field: bool,
    /// `anycu_ax::is_secure`: `None` (it can't be told) refuses too.
    pub(super) secure: Option<bool>,
    /// A plain web text control (`anycu_ax::is_native_text_control`).
    pub(super) native: bool,
    pub(super) text_area: bool,
    pub(super) has_tab: bool,
    pub(super) has_break: bool,
    /// The app moved keyboard focus on an earlier Accessibility set.
    pub(super) moves_focus: bool,
}

/// Why text can't go into a web field through Accessibility (completes
/// "[N] …"), or `None` when it can. Pure.
pub(super) fn ax_insert_refusal(c: &AxInsertCheck) -> Option<&'static str> {
    Some(if !c.in_window {
        "isn't in your window."
    } else if c.is_user_field {
        "is the field the user is working in."
    } else if c.secure == Some(true) {
        "is a password field. AnyCU never types into password fields; ask the user to enter it."
    } else if c.secure.is_none() {
        "couldn't be read, so AnyCU can't tell whether it is a password field. Look again with get_app_state."
    } else if c.moves_focus {
        "can't take text through Accessibility in this app (it moved keyboard focus when that was tried before), and the user is using it, so AnyCU won't borrow the keyboard there. Try again when they're not using it."
    } else if !c.native {
        "isn't a plain text field that can be filled through Accessibility (a rich editor, read-only or disabled), and the user is using this app, so AnyCU won't borrow the keyboard there. Try again when they're not using it."
    } else if c.has_tab {
        "can't take a Tab without the keyboard (Tab moves focus), and the user is using this app. Type each field's text separately, by element_index."
    } else if c.has_break && !c.text_area {
        "is a one-line field: a line break would press Return, which needs the keyboard the user is using. Type the text without line breaks."
    } else {
        return None;
    })
}

/// What a field shows of pasted plain text, to verify the paste: its first line that has
/// letters or digits once a list marker ("•", "1.", "1)") is left out (editors keep markers
/// out of the text, and a list item may hold a paragraph on its own line: "• \nitem").
/// Empty when no line has any: nothing to verify against.
pub(super) fn shown_text(plain: &str) -> String {
    plain
        .lines()
        .map(|l| strip_list_marker(l.trim()).trim())
        .find(|l| l.chars().any(char::is_alphanumeric))
        .unwrap_or("")
        .to_string()
}

/// `line` without a leading "•" or "1." / "1)" (1 to 3 digits) followed by whitespace or the
/// line's end.
fn strip_list_marker(line: &str) -> &str {
    if let Some(rest) = line.strip_prefix('•') {
        return rest;
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..4).contains(&digits)
        && let Some(rest) = line[digits..].strip_prefix(['.', ')'])
        && rest.chars().next().is_none_or(char::is_whitespace)
    {
        return rest;
    }
    line
}

/// The clipboard's change count once it has changed from `from` and held
/// still a moment (a second change right after counts too).
pub(super) fn settled_change_count(from: isize) -> isize {
    let mut now = pasteboard::change_count();
    if now == from {
        return now;
    }
    let until = Instant::now() + Duration::from_millis(80);
    while Instant::now() < until {
        sleep(Duration::from_millis(20));
        now = pasteboard::change_count();
    }
    now
}

/// The clipboard changed more than once during an agent's copy.
pub(super) const MIXED_COPY: &str = "The clipboard changed more than once while copying (the user may have copied something at the same moment), so it isn't treated as your copy and can't be pasted by key. Copy again.";
