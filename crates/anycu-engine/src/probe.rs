//! Probing what an action changed: `Probe`, `describe_change`, waiting for effects and `finish`.

use super::*;

impl Engine {
    /// One check for `wait_for`: whether an element matching text/role is
    /// there (or gone). `None` text and role: whether the window has stopped
    /// changing since the last check.
    pub fn wait_check(
        &self,
        query: &str,
        text: Option<&str>,
        role: Option<&str>,
        gone: bool,
        last_rows: &mut Option<Vec<(String, String)>>,
    ) -> Result<Option<Outcome>> {
        self.with_ctx(query, |c| {
            // `with_ctx` already stopped a wait whose window closed (or moved a closed
            // sheet's workspace back to its window): what is read here is the bound window.
            self.refresh(c);
            if text.is_none() && role.is_none() {
                let rows = c.snap.rows();
                let busy = c.snap.nodes.iter().any(|n| {
                    n.role == "AXWebArea" && n.element.bool_attr("AXElementBusy") == Some(true)
                });
                let settled = last_rows.as_ref() == Some(&rows) && !busy;
                *last_rows = Some(rows);
                return Ok(settled.then(|| Outcome {
                    text: "The window has stopped changing.".into(),
                    status: Status::Verified,
                    surface: None,
                    window: Some((c.pid, c.wid)),
                    focus_on_target: None,
                    input_ms: 0,
                    effect_ms: None,
                    after: Some(View {
                        wid: c.wid,
                        rows: c.snap.rows(),
                        tree: c.snap.render(),
                    }),
                    copied: false,
                    interfered: 0,
                }));
            }
            let roles = role.map(role_names);
            let needle = text.map(norm).filter(|t| !t.is_empty());
            let matches = |n: &Node| {
                roles.as_ref().is_none_or(|rs| {
                    rs.iter().any(|r| {
                        n.role.eq_ignore_ascii_case(r)
                            || n.subrole
                                .as_deref()
                                .is_some_and(|s| s.eq_ignore_ascii_case(r))
                    })
                }) && needle
                    .as_ref()
                    .is_none_or(|t| haystack(n).contains(t.as_str()))
            };
            let mut hits: Vec<String> = c
                .snap
                .nodes
                .iter()
                .filter(|n| matches(n))
                .take(5)
                .map(anycu_ax::line)
                .collect();
            // "Not in the tree" is "not there" only when the tree is all of the window.
            // Cut off at its size limit, the rest is read too; a read that stopped early
            // (a slow app) proves nothing either way.
            let mut complete = !c.snap.slow;
            if hits.is_empty() && c.snap.truncated && !c.snap.slow {
                let mut deep = Snapshot::capture(
                    &c.window,
                    Limits {
                        max_nodes: 6_000,
                        ..self.limits(&c.app.bundle_id)
                    },
                );
                annotate(&c.app.bundle_id, &c.window, &mut deep);
                c.refs.assign(&mut deep);
                complete = !deep.slow && !deep.truncated;
                let found: Vec<Node> = deep
                    .nodes
                    .iter()
                    .filter(|n| matches(n))
                    .take(5)
                    .cloned()
                    .collect();
                for n in &found {
                    if c.snap.get(n.index).is_none() {
                        c.extra.insert(n.index, n.clone());
                    }
                }
                hits = found.iter().map(anycu_ax::line).collect();
            }
            let met = if gone {
                // Never "gone" from a partial read.
                hits.is_empty() && complete && c.no_page().is_none()
            } else {
                !hits.is_empty()
            };
            Ok(met.then(|| Outcome {
                text: if gone {
                    "It is gone now.".into()
                } else {
                    format!("Found: {}", hits.join("; "))
                },
                status: Status::Verified,
                surface: None,
                window: Some((c.pid, c.wid)),
                focus_on_target: None,
                input_ms: 0,
                effect_ms: None,
                after: Some(View {
                    wid: c.wid,
                    rows: c.snap.rows(),
                    tree: c.snap.render(),
                }),
                copied: false,
                interfered: 0,
            }))
        })
    }

    /// Waits until an element with `text`/`role` appears (or, with `gone`,
    /// disappears), or until the window stops changing when neither is given.
    /// Checks every ~150 ms; the app lock is not held between checks.
    pub fn wait_for(
        &self,
        query: &str,
        text: Option<&str>,
        role: Option<&str>,
        gone: bool,
        timeout: Duration,
    ) -> Result<Outcome> {
        self.keep_bound_drawing(query);
        let started = Instant::now();
        let mut last = None;
        loop {
            if let Some(mut o) = self.wait_check(query, text, role, gone, &mut last)? {
                o.text = format!(
                    "{} (after {:.1} s)",
                    o.text,
                    started.elapsed().as_secs_f64()
                );
                return Ok(o);
            }
            if started.elapsed() > timeout {
                let what = match (text, role) {
                    (Some(t), Some(r)) => format!("a {r} with \"{t}\""),
                    (Some(t), None) => format!("\"{t}\""),
                    (None, Some(r)) => format!("a {r}"),
                    (None, None) => {
                        return Err(EngineError::NotActionable(format!(
                            "The window was still changing after {:.1} s.",
                            timeout.as_secs_f64()
                        )));
                    }
                };
                return Err(EngineError::NotActionable(format!(
                    "Waited {:.1} s: {what} is {}. Call get_app_state to see what is there.",
                    timeout.as_secs_f64(),
                    if gone { "still there" } else { "not there yet" }
                )));
            }
            sleep(Duration::from_millis(150));
        }
    }

    /// Cheap reads that tell whether an action did something: title, window
    /// count, focus, the selection of the target's list, the target's state,
    /// and a web page's address and loading state.
    /// The state before an action (`settle` compares later probes with it).
    pub(super) fn probe(&self, c: &Ctx, target: Option<&Node>) -> Probe {
        let t0 = Instant::now();
        let mut p = self.probe_inner(c, target);
        // Which windows the app has now, to name one that an action opens or closes.
        p.window_ids = real_windows(c.pid);
        trace("probe", t0);
        p
    }

    /// `probe` for an action that waits with `Wait::Nav`: also what the page shows (`watch_page`).
    pub(super) fn probe_page(&self, c: &Ctx, target: Option<&Node>) -> Probe {
        let mut p = self.probe(c, target);
        p.content = watch_page(c);
        p
    }

    fn probe_inner(&self, c: &Ctx, target: Option<&Node>) -> Probe {
        let app = Element::application(c.pid);
        // Focus inside the agent's window only (the user may be in another).
        let focus_el = app
            .element_attr("AXFocusedUIElement")
            .filter(|f| coexist::in_window(f, &c.window))
            .or_else(|| c.agent_focus.clone())
            .filter(|f| not_held(c, f).is_ok());
        let focus = focus_el.as_ref().map(|f| (f.hash(), f.str_attr("AXValue")));
        let text_sel = focus_el
            .as_ref()
            .filter(|f| is_text_input(f))
            .and_then(text_range);
        let list = target
            .and_then(|t| {
                if is_list_role(&t.role) {
                    Some(t.element.clone())
                } else {
                    collection_of(&t.element)
                }
            })
            .or_else(|| {
                focus_el.as_ref().and_then(|f| {
                    let role = f.str_attr("AXRole").unwrap_or_default();
                    if is_list_role(&role) {
                        Some(f.clone())
                    } else {
                        None
                    }
                })
            })
            .or_else(|| {
                files::is_finder(&c.app.bundle_id)
                    .then(|| files::file_list(&c.snap).map(|l| l.element.clone()))
                    .flatten()
            });
        let sel = list.as_ref().map(|l| {
            let s = l.elements_attr(selection_attr(l));
            let h = s.iter().fold(0u64, |a, e| {
                a.wrapping_mul(31).wrapping_add(e.hash() as u64)
            });
            (s.len(), h)
        });
        let target_state = target.map(|t| {
            (
                t.element.str_attr("AXValue"),
                t.element.bool_attr("AXSelected"),
                t.element.bool_attr("AXExpanded"),
            )
        });
        let page = if c.web {
            c.snap
                .nodes
                .iter()
                .find(|n| n.role == "AXWebArea")
                .map(|w| {
                    (
                        w.element.url_attr("AXURL"),
                        w.element.bool_attr("AXElementBusy").unwrap_or(false),
                    )
                })
        } else {
            None
        };
        Probe {
            title: c.window.str_attr("AXTitle"),
            windows: app.count("AXWindows").unwrap_or(0),
            focus,
            sel,
            target: target_state,
            page,
            list,
            menus: open_menus(c.pid),
            text_sel,
            key_window: app.element_attr("AXFocusedWindow").map(|w| w.hash()),
            window_ids: Vec::new(),
            content: PageWatch::default(),
            sheets: if c.web {
                // A browser's page isn't a list of sheets; its window's children are few.
                Vec::new()
            } else {
                c.window
                    .elements_attr("AXChildren")
                    .into_iter()
                    .filter(|k| k.str_attr("AXRole").as_deref() == Some("AXSheet"))
                    .collect()
            },
        }
    }

    /// Waits for the action's effect: returns as soon as something changed
    /// and held still for a moment, or when the wait for this kind of action
    /// is over. Page loads are waited for (up to a few seconds). A page that changed only
    /// what it shows (`watch_page`) ends the wait too, once that held still for longer
    /// (`CONTENT_STILL`): a page often says "Searching…" before it goes somewhere.
    fn settle(
        &self,
        c: &Ctx,
        before: &Probe,
        target: Option<&Node>,
        wait: Wait,
    ) -> (Probe, Option<Instant>) {
        let max = match wait {
            Wait::Sync => Duration::from_millis(150),
            Wait::Async => Duration::from_millis(500),
            Wait::Nav => Duration::from_millis(1200),
        };
        let started = Instant::now();
        let rows = &before.content.rows;
        let mut content = before.content.seen.clone();
        let mut watching = wait == Wait::Nav && !rows.is_empty();
        // When the page's content first and last changed.
        let mut shown: Option<(Instant, Instant)> = None;
        loop {
            let p = self.probe_inner(c, target);
            if p.differs(before) {
                let first = shown.map_or_else(Instant::now, |s| s.0);
                // Changed: wait until it holds still (and a page has loaded).
                let mut last = p;
                loop {
                    sleep(Duration::from_millis(30));
                    let q = self.probe_inner(c, target);
                    let busy = q.page.as_ref().is_some_and(|x| x.1);
                    let limit = if busy {
                        Duration::from_secs(5)
                    } else {
                        max + Duration::from_millis(400)
                    };
                    if (!q.differs(&last) && !busy) || started.elapsed() > limit {
                        return (q, Some(first));
                    }
                    last = q;
                }
            }
            if watching {
                let now = read_within(rows, WATCH_AGAIN, shows_now, Instant::now);
                if now.len() < rows.len() {
                    // Too slow to repeat: this wait goes on as if there were no watch.
                    watching = false;
                    shown = None;
                } else if rows_changed(&now, &content) {
                    content = now;
                    let t = Instant::now();
                    shown = Some((shown.map_or(t, |s| s.0), t));
                }
            }
            if started.elapsed() > max || shown.is_some_and(|s| s.1.elapsed() >= CONTENT_STILL) {
                return (p, shown.map(|s| s.0));
            }
            sleep(Duration::from_millis(20));
        }
    }

    /// Ends an action: waits for its effect, reads the window again (same
    /// refs for unchanged elements), and states what changed. If nothing did,
    /// says so instead of claiming success.
    pub(super) fn finish(
        &self,
        c: &mut Ctx,
        did: String,
        before: &Probe,
        target: Option<&Node>,
        wait: Wait,
        extra: Vec<String>,
    ) -> Result<Outcome> {
        // The user's keyboard focus goes back first, before any waiting.
        let action_start = c.action_start.take().unwrap_or_else(Instant::now);
        let shared = self.give_back(c).or_else(|| c.shared_note.take());
        // Keys the agent sends next go wherever the page's focus is now,
        // unless this action only set a value through Accessibility.
        if !c.ax_routed {
            c.agent_unfocused = false;
        }
        // The user pressed keys while the agent held their focus: nothing is
        // reported as verified (their keys may be in the agent's field).
        let interfered = c.interfered;
        let mut did = did;
        let mut extra = extra;
        if interfered > 0 {
            if let Some(i) = did.find(" Verified") {
                did.truncate(i);
                while did.ends_with('.') {
                    did.pop();
                }
            }
            extra.retain(|e| !e.contains("Verified"));
            extra.push(interference_warning(c));
        }
        // The empty-folder hint holds only until the agent acts in that window
        // (it may have navigated to another empty folder of the same name):
        // after that, an unknown folder means the policy asks. An action that opens
        // a folder says which.
        let opened = c.opening.take().map(|f| (c.wid, f));
        if opened.is_some() || c.folder_hint.as_ref().is_some_and(|(w, _)| *w == c.wid) {
            c.folder_hint = opened;
        }
        let t0 = Instant::now();
        let call_start = c.call_start.unwrap_or(action_start);
        let input_ms = call_start.elapsed().as_millis() as u64;
        let (mut after, mut first_effect) = self.settle(c, before, target, wait);
        // A command that opens a dialog ("Save…", ⌘S on a new document): the sheet or
        // window is waited for here (up to 2 s), so the agent gets it with this result
        // instead of a "nothing changed" that it would answer by pressing again.
        if opens_dialog(&did) && same_windows(before, &after) {
            let until = action_start + Duration::from_millis(2000);
            while Instant::now() < until {
                sleep(Duration::from_millis(40));
                let p = self.probe_inner(c, target);
                // A sheet or window of the app, or (in a page, whose dialogs are part
                // of the page) the keyboard focus moving once more, into the dialog.
                if !same_windows(before, &p) || (c.web && p.focus != after.focus) {
                    first_effect.get_or_insert_with(Instant::now);
                    // It is sliding open: read once its frame holds still.
                    settle(&c.window);
                    after = self.probe_inner(c, target);
                    break;
                }
            }
        }
        trace("settle", t0);
        let new_menus = self.note_agent_menus(c, before);
        c.user_front = None;
        // (It goes on for a moment after this action.)
        let guard = c.front_guard.take();
        let stole = || guard.as_ref().is_some_and(FrontGuard::stole);
        if guard.is_some() && wait == Wait::Nav && target.is_some_and(|t| t.role == "AXLink") {
            // Browsers bring themselves forward a moment after opening a tab.
            let until = Instant::now() + Duration::from_millis(1300);
            while !stole() && Instant::now() < until {
                sleep(Duration::from_millis(25));
            }
        }
        let t1 = Instant::now();
        let mut facts = describe_change(c, before, &after, target);
        trace("describe", t1);
        // The control's own state was read back and changed: that is this action's result.
        let target_changed = after.target != before.target && after.target.is_some();
        let unconfirmed = extra.iter().any(|e| e.contains("didn't confirm"));
        let read_back = did.contains("Verified") || extra.iter().any(|e| e.contains("Verified"));
        facts.extend(extra.into_iter().filter(|e| !e.is_empty()));
        if stole() {
            facts.push(format!(
                "{} came to the front on its own; AnyCU gave the front back to the user's app.",
                c.app.name
            ));
        }
        facts.extend(shared);
        let window = Some((c.pid, c.wid));
        if element_gone(&c.window) || window_frame(&c.window).is_none() {
            facts.push("The window closed.".into());
            return Ok(Outcome {
                text: format!("{did}. {}", facts.join(" ")),
                status: if unconfirmed {
                    Status::Unconfirmed
                } else {
                    Status::Changed
                },
                surface: None,
                window,
                focus_on_target: None,
                input_ms,
                effect_ms: first_effect.map(|t| t.duration_since(call_start).as_millis() as u64),
                after: None,
                copied: self.inner.just_copied.swap(false, Ordering::Relaxed),
                interfered,
            });
        }
        // Windows that came or went, by their ids: an app's window count also moves
        // with tooltips and other passing windows, which are nobody's business.
        if after.windows != before.windows || after.key_window != before.key_window {
            let now = real_windows(c.pid);
            let app_el = Element::application(c.pid);
            let new: Vec<String> = now
                .iter()
                .filter(|(id, _)| *id != c.wid && !before.window_ids.iter().any(|(b, _)| b == id))
                .map(|(id, title)| {
                    let kind = app_el
                        .windows()
                        .into_iter()
                        .find(|w| w.window_id() == Some(*id))
                        .map(|w| match w.str_attr("AXSubrole").as_deref() {
                            Some("AXDialog" | "AXSystemDialog") => "a dialog",
                            Some("AXStandardWindow") | None => "a window",
                            _ => "a pop-up",
                        })
                        .unwrap_or("a window");
                    format!("{kind} \"{}\" (window id {id})", preview(title))
                })
                .take(3)
                .collect();
            if !new.is_empty() {
                facts.push(format!(
                    "New: {}. Your actions stay in your window; get_app_state with window=<id> goes to it.",
                    new.join(", ")
                ));
            }
            let closed: Vec<String> = before
                .window_ids
                .iter()
                .filter(|(id, _)| *id != c.wid && !now.iter().any(|(n, _)| n == id))
                .map(|(id, title)| format!("\"{}\" (window id {id})", preview(title)))
                .take(3)
                .collect();
            if !closed.is_empty() {
                facts.push(format!("Closed: the window {}.", closed.join(", ")));
            }
        }
        let t2 = Instant::now();
        let changed = self.refresh(c);
        trace("refresh", t2);
        let surface = self.opened_surface(c, before, &after, target, &new_menus);
        // A menu item whose menu went away with the choice.
        if let Some(t) = target.filter(|t| t.role == "AXMenuItem")
            && surface.is_none()
            && (element_gone(&t.element)
                || frame_of(&t.element).is_none_or(|f| f.size.height < 1.0))
        {
            let reopen = c
                .menu_of
                .get(&t.index)
                .and_then(|(_, o)| o.as_ref())
                .map(|(_, o)| format!(" (click {o} to open it again)"))
                .unwrap_or_default();
            facts.push(format!("The menu closed{reopen}."));
        }
        // Nothing changed because the text field that was clicked already had the
        // keyboard focus: what the click was for is true, and said so.
        let focus_kept = facts.is_empty()
            && !changed
            && target.is_some_and(|t| {
                is_text_input(&t.element)
                    && keeps_focus(
                        focus_is_on(c.pid, t),
                        c.web,
                        after.focus.as_ref().map(|f| f.0),
                        t.element.hash(),
                    )
            });
        if focus_kept && let Some(t) = target {
            facts.push(format!(
                "[{}] has the keyboard focus (it already had it; nothing else changed).",
                t.index
            ));
        }
        let status = if unconfirmed {
            Status::Unconfirmed
        } else if interfered == 0
            && (read_back || target_changed || surface.is_some() || focus_kept)
        {
            Status::Verified
        } else if !facts.is_empty() || changed {
            Status::Changed
        } else {
            Status::NoChange
        };
        if facts.is_empty() && !changed {
            facts.push(format!(
                "No change was detected in your window (window id {}); don't assume it worked: check with get_app_state (or wait_for).",
                c.wid
            ));
        }
        Ok(Outcome {
            text: format!("{did}. {}", facts.join(" ")).trim_end().to_string(),
            status,
            surface,
            window,
            focus_on_target: target.filter(|t| is_text_input(&t.element)).map(|t| {
                focus_is_on(c.pid, t) || c.agent_focus.as_ref().is_some_and(|a| a.same(&t.element))
            }),
            input_ms,
            effect_ms: first_effect.map(|t| t.duration_since(call_start).as_millis() as u64),
            after: Some(View {
                wid: c.wid,
                rows: c.snap.rows(),
                tree: c.snap.render(),
            }),
            copied: self.inner.just_copied.swap(false, Ordering::Relaxed),
            interfered,
        })
    }
}

/// Whether the field `target` still has the focus the agent's keys go by: the app says so (`on`),
/// or the agent's window has it as its own (`focus`, `Probe::focus`) while the app's keyboard focus
/// is back in another of its windows (`give_back`), where the app names only that one. Not for a
/// page: its focus can leave a field without the window saying so.
fn keeps_focus(on: bool, web: bool, focus: Option<usize>, target: usize) -> bool {
    on || (!web && focus == Some(target))
}

#[test]
fn a_clicked_field_keeps_the_agents_focus_behind_another_window_of_the_app() {
    assert!(keeps_focus(true, true, None, 7));
    // The app names a field of its key window, or none; the agent's own is the one it clicked.
    assert!(keeps_focus(false, false, Some(7), 7));
    assert!(!keeps_focus(false, false, Some(8), 7));
    assert!(!keeps_focus(false, false, None, 7));
    assert!(!keeps_focus(false, true, Some(7), 7));
}

/// Whether what an action did is a command that opens a dialog: a pressed button or
/// menu command whose name ends with an ellipsis (the convention for "asks more").
pub(super) fn opens_dialog(did: &str) -> bool {
    let pressed = did.starts_with("Pressed") || did.starts_with("Clicked");
    pressed
        && ["…\"", "...\"", "…)", "...)"]
            .iter()
            .any(|end| did.contains(end))
}

/// How long a page's content must hold still before an action's wait ends on it.
const CONTENT_STILL: Duration = Duration::from_millis(250);

/// How long the read of a page's rows before an action may take, and each repeat of it during
/// the wait (about 0.08 ms a row in Chrome). Each read is an Accessibility call, so a browser
/// that hangs costs at most one messaging timeout more than this, once before and once after.
const WATCH_BUDGET: Duration = Duration::from_millis(25);
const WATCH_AGAIN: Duration = Duration::from_millis(50);

/// What a page's row shows: a text's words, or how many children anything else has. A text the
/// page replaced reads nothing.
type Shown = (Option<String>, Option<usize>);

/// Rows of the page in the window, and what they showed before the action.
#[derive(Debug, Clone, Default)]
struct PageWatch {
    rows: Vec<(Element, bool)>,
    seen: Vec<Shown>,
}

/// Of the rows last read that are in view, at most 150, evenly spread, and only as many as
/// could be read in `WATCH_BUDGET`. Empty outside web content.
fn watch_page(c: &Ctx) -> PageWatch {
    let t0 = Instant::now();
    let nodes = &c.snap.nodes;
    let Some(page) = nodes
        .iter()
        .position(|n| n.role == "AXWebArea")
        .filter(|_| c.web)
    else {
        return PageWatch::default();
    };
    let win = window_frame(&c.window);
    let shown: Vec<&Node> = nodes[page + 1..]
        .iter()
        .take_while(|n| n.depth > nodes[page].depth)
        .filter(|n| windows::shows(n, win))
        .collect();
    let mut rows: Vec<(Element, bool)> = shown
        .iter()
        .step_by(shown.len().div_ceil(150).max(1))
        .map(|n| (n.element.clone(), n.role == "AXStaticText"))
        .collect();
    let seen = read_within(&rows, WATCH_BUDGET, shows_now, Instant::now);
    rows.truncate(seen.len());
    trace("page watch, first read", t0);
    PageWatch { rows, seen }
}

fn shows_now((el, text): &(Element, bool)) -> Shown {
    if *text {
        (el.str_attr("AXValue"), None)
    } else {
        (None, el.count("AXChildren"))
    }
}

/// `read` of each row, until `budget` is used up: then of the first rows only.
fn read_within<R, T>(
    rows: &[R],
    budget: Duration,
    read: impl Fn(&R) -> T,
    now: impl Fn() -> Instant,
) -> Vec<T> {
    let t0 = now();
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        if now() - t0 >= budget {
            break;
        }
        out.push(read(r));
    }
    out
}

/// Whether a row that both reads have shows something else. A read that got fewer rows is no change.
fn rows_changed(a: &[Shown], b: &[Shown]) -> bool {
    a.iter().zip(b).any(|(x, y)| x != y)
}

#[test]
fn a_shorter_read_is_no_change() {
    let text = |t: &str| (Some(t.to_string()), None);
    let a = [text("one"), (None, Some(3)), text("two")];
    assert!(!rows_changed(&a, &a));
    assert!(!rows_changed(&a, &a[..1]));
    assert!(!rows_changed(&a[..2], &a));
    assert!(!rows_changed(&a, &[]));
    assert!(rows_changed(&a, &[text("one"), (None, Some(4))]));
    assert!(rows_changed(&a, &[(None, None)]));
    // A row that takes longer than the budget is the last one read (in time the test counts).
    let clock = std::cell::Cell::new(Instant::now());
    let slow = |n: &u64| clock.set(clock.get() + Duration::from_millis(*n));
    let budget = Duration::from_millis(20);
    let read = read_within(&[0, 30, 0, 0], budget, slow, || clock.get());
    assert_eq!(read.len(), 2);
}

/// No window, sheet or dialog came or went between two probes.
fn same_windows(a: &Probe, b: &Probe) -> bool {
    a.windows == b.windows && a.key_window == b.key_window && a.sheets.len() == b.sheets.len()
}

/// A web field's value a moment after it read `now` (60 ms): what the page's
/// input handler left there.
pub(super) fn settled_value(f: &Element, now: Option<String>) -> Option<String> {
    sleep(Duration::from_millis(60));
    let again = f.str_attr("AXValue");
    if again.is_some() { again } else { now }
}

/// An error that came after some of the action's input went out (`sent`):
/// it never says nothing was done, and says what went out so the agent
/// checks before trying again (a retry would repeat it).
pub(super) fn partly_sent(e: EngineError, sent: &[String]) -> EngineError {
    let strip = |m: String| {
        m.replace(" Nothing was done.", "")
            .replace("Nothing was done. ", "")
            .replace("Nothing was done.", "")
            .replace(" Nothing was typed.", "")
            .replace("Nothing was typed.", "")
            .replace(" Try again in a moment.", "")
    };
    let note = format!(
        "{PARTLY_SENT} before it stopped: {}. Check the window with get_app_state before trying again, so nothing is done twice.",
        sent.join(", ")
    );
    let m = |m: String| format!("{} {note}", strip(m).trim_end());
    match e {
        EngineError::Stale(x) => EngineError::Stale(m(x)),
        EngineError::NotActionable(x) => EngineError::NotActionable(m(x)),
        EngineError::Unsupported(x) => EngineError::Unsupported(m(x)),
        EngineError::Ax(x) => EngineError::Ax(m(x)),
        EngineError::Input(x) => EngineError::Input(m(x)),
        other => EngineError::NotActionable(m(other.to_string())),
    }
}

/// `e` with `note` added to its message.
pub(super) fn with_note(e: EngineError, note: &str) -> EngineError {
    match e {
        EngineError::Stale(m) => EngineError::Stale(format!("{m} {note}")),
        EngineError::NotActionable(m) => EngineError::NotActionable(format!("{m} {note}")),
        EngineError::Unsupported(m) => EngineError::Unsupported(format!("{m} {note}")),
        EngineError::Ax(m) => EngineError::Ax(format!("{m} {note}")),
        EngineError::Input(m) => EngineError::Input(format!("{m} {note}")),
        other => EngineError::NotActionable(format!("{other} {note}")),
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Probe {
    title: Option<String>,
    windows: usize,
    pub(super) focus: Option<(usize, Option<String>)>,
    sel: Option<(usize, u64)>,
    pub(super) target: Option<(Option<String>, Option<bool>, Option<bool>)>,
    page: Option<(Option<String>, bool)>,
    list: Option<Element>,
    /// App-level menus open before the action (not the agent's doing).
    pub(super) menus: Vec<Element>,
    /// The selected text range of the focused text element (location, length): a
    /// Select All or a caret move changes nothing else that can be seen.
    text_sel: Option<(usize, usize)>,
    /// The app's key window (a sheet becomes it when it opens), as a hash.
    pub(super) key_window: Option<usize>,
    /// The app's windows that have an id, with their titles (the before-probe only).
    window_ids: Vec<(u32, String)>,
    /// Sheets attached to the bound window.
    pub(super) sheets: Vec<Element>,
    /// See `watch_page` (`probe_page` only).
    content: PageWatch,
}

impl Probe {
    fn differs(&self, o: &Probe) -> bool {
        self.title != o.title
            || self.windows != o.windows
            || self.focus != o.focus
            || self.sel != o.sel
            || self.target != o.target
            || self.page != o.page
            || self.key_window != o.key_window
            || self.text_sel != o.text_sel
    }
}

/// What changed between two probes, in plain sentences.
fn describe_change(c: &Ctx, b: &Probe, a: &Probe, target: Option<&Node>) -> Vec<String> {
    let mut f = Vec::new();
    if a.title != b.title
        && let Some(t) = &a.title
    {
        f.push(format!("Window title is now \"{}\".", preview(t)));
    }
    if a.sel != b.sel
        && let (Some((n, _)), Some(list)) = (a.sel, &a.list)
    {
        if n == 0 {
            f.push("Selection is now empty.".into());
        } else {
            let rows = list.elements_attr(selection_attr(list));
            let names: Vec<String> = rows.iter().take(8).filter_map(shown_name).collect();
            let more = if n > 8 {
                format!(" and {} more", n - 8)
            } else {
                String::new()
            };
            f.push(format!(
                "Selection is now {}: {}{more}.",
                counted(n, "item"),
                names.join(", ")
            ));
        }
    }
    if a.focus != b.focus
        && let Some(fe) = Element::application(c.pid)
            .element_attr("AXFocusedUIElement")
            .filter(|f| coexist::in_window(f, &c.window))
            .or_else(|| c.agent_focus.clone())
            .filter(|f| not_held(c, f).is_ok())
        && let Some(n) = anycu_ax::read_node(&fe)
    {
        let r = c
            .snap
            .nodes
            .iter()
            .find(|s| s.element.same(&fe))
            .map(|s| format!("[{}] ", s.index))
            .unwrap_or_default();
        let mut l = short_line(&n);
        if let Some(v) = &n.value
            && !n.secure
            && is_text_role(&n.role)
        {
            l.push_str(&format!(
                " reading \"{}\"",
                preview_tail(&anycu_ax::clean(v, MAX_TEXT))
            ));
        }
        f.push(format!("Focus: {r}{l}."));
    }
    // A text selection or caret that moved, when nothing else says so (Select All).
    if a.text_sel != b.text_sel
        && a.focus == b.focus
        && let Some((loc, len)) = a.text_sel
    {
        f.push(if len == 0 {
            format!("The caret is now at character {loc}.")
        } else {
            format!(
                "{} of text selected now (from character {loc}).",
                counted(len, "character")
            )
        });
    }
    if a.target != b.target
        && let (Some(t), Some((v, sel, exp))) = (target, &a.target)
    {
        let mut parts = Vec::new();
        if let Some(v) = v
            && !t.secure
            && Some(v) != b.target.as_ref().and_then(|x| x.0.as_ref())
        {
            parts.push(format!("value \"{}\"", preview_tail(v)));
        }
        // Only what the element says now: one that is gone (a menu item whose menu
        // closed) reads nothing, which is not "not selected" or "collapsed".
        if *sel != b.target.as_ref().and_then(|x| x.1)
            && let Some(sel) = sel
        {
            parts.push(if *sel {
                "selected".into()
            } else {
                "not selected".into()
            });
        }
        if *exp != b.target.as_ref().and_then(|x| x.2)
            && let Some(exp) = exp
        {
            parts.push(if *exp {
                "expanded".into()
            } else {
                "collapsed".into()
            });
        }
        if !parts.is_empty() {
            f.push(format!("[{}] is now {}.", t.index, parts.join(", ")));
        }
    }
    if a.page != b.page
        && let Some((url, busy)) = &a.page
    {
        let was = b.page.as_ref().and_then(|p| p.0.clone());
        if url != &was
            && let Some(u) = url
        {
            f.push(format!("Page is now {}.", preview_url(u)));
        }
        if *busy {
            f.push("The page is still loading (use wait_for).".into());
        }
    }
    f
}

/// Performs an Accessibility action. An app that is busy showing what the action opened
/// (a menu, a sheet) often doesn't confirm within the 1 s timeout although the action took
/// place: then this returns a note instead of an error, and the caller reports what actually
/// changed. Never retried (a press that landed would happen twice).
pub(super) fn perform_noting(el: &Element, action: &str) -> Result<Option<String>> {
    match el.perform(action) {
        Ok(()) => Ok(None),
        Err(anycu_ax::AxError::CannotComplete) => Ok(Some(format!(
            "The app didn't confirm {action} within 1 s (it may be showing a menu or still working); it was not retried. What changed is reported here: check it before going on."
        ))),
        Err(e) => Err(EngineError::Ax(e.to_string())),
    }
}
