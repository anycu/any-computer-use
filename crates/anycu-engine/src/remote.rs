//! Content another process draws inside an app's window. The main case is
//! macOS's Open and Save panels: since macOS 26 every app's NSSavePanel and
//! NSOpenPanel (Chrome's "Save As" included) is drawn by
//! `com.apple.appkit.xpc.openAndSavePanelService`. Their elements are in the
//! app's accessibility tree, but the window server delivers real input to the
//! panel's process. Mouse and key events posted to the app's pid therefore
//! never reach the panel. It is driven through Accessibility instead: press,
//! focus, select, open, insert text, and default/cancel buttons for Return
//! and Escape. Anything else fails with an error rather than silently doing
//! nothing.

use anycu_ax::{CGPoint, Element, Node, Snapshot, Value};
use anycu_input::KeyCombo;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Whether `el` is drawn by another process, so input posted to the app's pid
/// can't reach it. Either the element reports another pid, or the app's own
/// hit test at its centre finds only the sheet around it (the panel's content
/// isn't part of the app's view hierarchy). Of something in a sheet that is scrolled out of
/// view (a column of an Open panel in column view) that test says nothing: then what is
/// around it, up to the sheet, is asked.
pub(crate) fn is_remote(app_pid: i32, el: &Element) -> bool {
    if el.pid().is_some_and(|p| p != app_pid) {
        return true;
    }
    let role = el.str_attr("AXRole").unwrap_or_default();
    if matches!(role.as_str(), "AXSheet" | "AXWindow" | "AXApplication") {
        return false;
    }
    let app = Element::application(app_pid);
    let found = |e: &Element| {
        let Some(hit) = center(e).and_then(|c| app.element_at(c.x, c.y)) else {
            return Found::Elsewhere;
        };
        if hit.str_attr("AXRole").as_deref() == Some("AXSheet") {
            Found::Sheet
        } else if hit.same(e) || crate::pointer::is_ancestor(e, &hit, 25) {
            Found::Itself
        } else {
            Found::Elsewhere
        }
    };
    match found(el) {
        Found::Sheet => true,
        Found::Itself => false,
        Found::Elsewhere => judge_remote(up_to_sheet(el).iter().map(found)),
    }
}

/// What the app's own hit test finds at the centre of an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// Only the sheet: what is there is drawn by another process.
    Sheet,
    /// The element, or something in it: it is the app's own.
    Itself,
    /// Something else, or nothing: the element is scrolled away or covered.
    Elsewhere,
}

/// Whether an element in a sheet is remote, from what was found at each element around it, from
/// the inside out: the first one that shows decides, and with none that shows it isn't known to be.
fn judge_remote(found: impl IntoIterator<Item = Found>) -> bool {
    found.into_iter().find(|f| *f != Found::Elsewhere) == Some(Found::Sheet)
}

/// The elements around `el`, innermost first, up to the sheet it is in; none when it is in no sheet.
fn up_to_sheet(el: &Element) -> Vec<Element> {
    let mut out = Vec::new();
    let mut cur = el.clone();
    for _ in 0..12 {
        let Some(parent) = cur.element_attr("AXParent") else {
            break;
        };
        match parent.str_attr("AXRole").as_deref() {
            Some("AXSheet") => return out,
            Some("AXWindow" | "AXApplication" | "AXWebArea") | None => break,
            _ => {}
        }
        out.push(parent.clone());
        cur = parent;
    }
    Vec::new()
}

/// Whether a window shows remote content: checks a few of its controls.
pub(crate) fn window_is_remote(app_pid: i32, snap: &Snapshot) -> bool {
    snap.nodes
        .iter()
        .skip(1)
        .filter(|n| {
            n.frame.is_some()
                && matches!(
                    n.role.as_str(),
                    "AXButton" | "AXTextField" | "AXPopUpButton" | "AXCheckBox" | "AXOutline"
                )
        })
        .take(3)
        .any(|n| is_remote(app_pid, &n.element))
}

/// Whether a sheet attached to the window in `snap` shows remote content (an Open or Save
/// panel on a document or browser window): checks a few controls inside the sheet.
pub(crate) fn sheet_is_remote(app_pid: i32, snap: &Snapshot) -> bool {
    let Some(sheet) = snap.nodes.iter().position(|n| n.role == "AXSheet") else {
        return false;
    };
    let depth = snap.nodes[sheet].depth;
    snap.nodes
        .iter()
        .skip(sheet + 1)
        .take_while(|n| n.depth > depth)
        .filter(|n| {
            n.frame.is_some()
                && matches!(
                    n.role.as_str(),
                    "AXButton" | "AXTextField" | "AXPopUpButton" | "AXCheckBox" | "AXOutline"
                )
        })
        .take(3)
        .any(|n| is_remote(app_pid, &n.element))
}

/// What a click at `p` would hit in `snap`: the smallest element whose frame
/// contains `p` (the window itself excluded) and that isn't scrolled out of
/// view (rows outside their scroll area keep frames under other controls).
pub(crate) fn node_at_point(snap: &Snapshot, p: CGPoint) -> Option<&Node> {
    let mut hits: Vec<&Node> = snap
        .nodes
        .iter()
        .skip(1)
        .filter(|n| !matches!(n.role.as_str(), "AXSheet" | "AXWindow"))
        .filter(|n| n.frame.is_some_and(|f| contains(f, p)))
        .collect();
    let area = |n: &Node| n.frame.map(|f| f.size.width * f.size.height).unwrap_or(0.0);
    // Smallest area first; among equals the later (deeper) one.
    hits.sort_by(|a, b| {
        area(a)
            .partial_cmp(&area(b))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.index.cmp(&a.index))
    });
    hits.into_iter().find(|n| shown_at(&n.element, p))
}

/// False when an enclosing scroll area doesn't contain `p` (scrolled away).
fn shown_at(el: &Element, p: CGPoint) -> bool {
    let mut cur = el.clone();
    for _ in 0..10 {
        let Some(parent) = cur.element_attr("AXParent") else {
            return true;
        };
        match parent.str_attr("AXRole").as_deref() {
            Some("AXSheet" | "AXWindow" | "AXApplication") | None => return true,
            Some("AXScrollArea") if frame(&parent).is_some_and(|f| !contains(f, p)) => {
                return false;
            }
            _ => {}
        }
        cur = parent;
    }
    true
}

fn contains(f: anycu_ax::CGRect, p: CGPoint) -> bool {
    p.x >= f.origin.x
        && p.y >= f.origin.y
        && p.x < f.origin.x + f.size.width
        && p.y < f.origin.y + f.size.height
}

fn frame(el: &Element) -> Option<anycu_ax::CGRect> {
    let p = match el.attr("AXPosition").ok().flatten()? {
        Value::Point(p) => p,
        _ => return None,
    };
    let s = match el.attr("AXSize").ok().flatten()? {
        Value::Size(s) => s,
        _ => return None,
    };
    Some(anycu_ax::CGRect { origin: p, size: s })
}

/// Clicks through Accessibility. Returns the verb for the result message.
pub(crate) fn click(el: &Element, right: bool, count: u8) -> Result<&'static str, String> {
    let chain = self_and_ancestors(el, 6);
    if right {
        if let Some(e) = chain.iter().find(|e| has_action(e, "AXShowMenu")) {
            return e
                .perform("AXShowMenu")
                .map(|_| "Opened the menu of")
                .map_err(|e| e.to_string());
        }
        return Err(no_route("right-click"));
    }
    let role = el.str_attr("AXRole").unwrap_or_default();
    if count >= 2 {
        // Double-click opens (a folder in the file list, a sidebar place).
        let mut cands = chain.clone();
        if role == "AXRow" {
            cands.extend(el.elements_attr("AXChildren"));
        }
        if let Some(e) = cands.iter().find(|e| has_action(e, "AXOpen")) {
            return match e.perform("AXOpen") {
                Ok(()) => Ok("Opened"),
                // Opening a file closes the panel while the call returns, and
                // the call then reports an error although it worked.
                // An attribute error from an action is the panel closing under
                // the call; the outcome check reports what really changed.
                Err(anycu_ax::AxError::AttributeUnsupported) => Ok("Opened"),
                Err(err) => {
                    sleep(Duration::from_millis(300));
                    if el.str_attr("AXRole").is_none() || el.attr("AXRole").is_err() {
                        Ok("Opened")
                    } else {
                        Err(err.to_string())
                    }
                }
            };
        }
        return Err(no_route("double-click"));
    }
    if has_action(el, "AXPress") {
        return el
            .perform("AXPress")
            .map(|_| "Pressed")
            .map_err(|e| e.to_string());
    }
    let around: Vec<String> = chain[1..]
        .iter()
        .filter_map(|e| e.str_attr("AXRole"))
        .collect();
    if takes_text(&role, &around) {
        return el
            .set_bool("AXFocused", true)
            .map(|_| "Focused")
            .map_err(|e| e.to_string());
    }
    if let Some(row) = chain
        .iter()
        .find(|e| e.str_attr("AXRole").as_deref() == Some("AXRow"))
    {
        return row
            .set_bool("AXSelected", true)
            .map(|_| "Selected (double-click opens it)")
            .map_err(|e| e.to_string());
    }
    if let Some(e) = chain.iter().skip(1).find(|e| has_action(e, "AXPress")) {
        return e
            .perform("AXPress")
            .map(|_| "Pressed")
            .map_err(|e| e.to_string());
    }
    // Icon-view items: select the item in its collection (the panel's
    // selection is the collection's, not the item's own flag).
    // Lists from the outermost in: an icon view selects through its collection
    // list, with the item's group (cell) as the selected child (measured in the
    // Open panel: not the image, not the section list).
    let mut lists: Vec<usize> = (1..chain.len())
        .filter(|&i| {
            matches!(
                chain[i].str_attr("AXRole").as_deref(),
                Some("AXList" | "AXGrid" | "AXOutline" | "AXTable")
            )
        })
        .collect();
    lists.sort_by_key(|&i| {
        let collection = chain[i].str_attr("AXSubrole").as_deref() == Some("AXCollectionList");
        (!collection, std::cmp::Reverse(i))
    });
    for li in lists {
        let l = &chain[li];
        let attr = if matches!(
            l.str_attr("AXRole").as_deref(),
            Some("AXOutline" | "AXTable")
        ) {
            "AXSelectedRows"
        } else {
            "AXSelectedChildren"
        };
        // Candidates below the list: groups/cells first, then the rest.
        let mut cands: Vec<&Element> = chain[..li].iter().collect();
        cands.sort_by_key(|c| {
            let r = c.str_attr("AXRole").unwrap_or_default();
            !matches!(r.as_str(), "AXGroup" | "AXCell" | "AXRow")
        });
        for item in cands {
            if l.set_elements(attr, std::slice::from_ref(item)).is_ok() {
                sleep(Duration::from_millis(80));
                if l.elements_attr(attr).iter().any(|x| x.same(item)) {
                    return Ok("Selected (double-click opens it)");
                }
            }
        }
    }
    if let Some(e) = chain
        .iter()
        .find(|e| e.attr("AXSelected").ok().flatten().is_some())
        && e.set_bool("AXSelected", true).is_ok()
        && e.bool_attr("AXSelected") == Some(true)
    {
        return Ok("Selected (double-click opens it)");
    }
    Err(no_route("click"))
}

/// Whether a click on an element of this role puts the caret in it. A text field in a list is the
/// name of a file there (an Open panel's column view, what a new Mac shows): a click selects the file.
fn takes_text(role: &str, around: &[String]) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
    ) && !around.iter().any(|r| r == "AXList" || r == "AXBrowser")
}

/// Inserts text at the field's caret, replacing its selection, as typing does.
pub(crate) fn insert_text(field: &Element, text: &str) -> Result<(), String> {
    let before = field.str_attr("AXValue");
    field
        .set_string("AXSelectedText", text)
        .map_err(|e| format!("The field doesn't take inserted text ({e})."))?;
    if text.is_empty() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        if field.str_attr("AXValue") != before {
            return Ok(());
        }
        sleep(Duration::from_millis(20));
    }
    Err("The text didn't appear in the field.".into())
}

/// The button a key presses in the panel: its default button for Return/Enter, its Cancel
/// button for Escape. `None`: Escape closes the open menu instead. Other keys can't reach the panel.
pub(crate) fn button(
    windows: &[Element],
    snap: &Snapshot,
    combo: KeyCombo,
) -> Result<Option<Element>, String> {
    let menu = snap.nodes.iter().find(|n| n.role == "AXMenu");
    let (attr, ident) = match (combo.key, combo.flags) {
        (36 | 76, 0) => ("AXDefaultButton", "OKButton"),
        (53, 0) => {
            if menu.is_some() {
                return Ok(None);
            }
            ("AXCancelButton", "CancelButton")
        }
        _ => return Err(no_route("key")),
    };
    if menu.is_some() {
        return Err("A menu is open in this panel: click one of its items by element_index, or press Escape to close it.".into());
    }
    let button = windows
        .iter()
        .find_map(|w| w.element_attr(attr))
        .or_else(|| {
            snap.nodes
                .iter()
                .find(|n| n.identifier.as_deref() == Some(ident))
                .map(|n| n.element.clone())
        })
        .ok_or_else(|| {
            "AnyCU can't tell which button that key presses in this panel. Nothing was done. Click a button by element_index."
                .to_string()
        })?;
    let title = button.str_attr("AXTitle").unwrap_or_default();
    if button
        .attr("AXEnabled")
        .ok()
        .flatten()
        .and_then(|v| v.as_bool())
        == Some(false)
    {
        return Err(format!(
            "The panel's \"{title}\" button is disabled (fill in what it needs first)."
        ));
    }
    Ok(Some(button))
}

/// Closes the menu that is open in the panel.
pub(crate) fn close_menu(snap: &Snapshot) -> Result<(), String> {
    match snap.nodes.iter().find(|n| n.role == "AXMenu") {
        Some(m) => m.element.perform("AXCancel").map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// Scrolls the list (or scroll area) around `el` through Accessibility.
pub(crate) fn scroll(el: &Element, direction: &str, pages: f64) -> Result<String, String> {
    const LISTS: [&str; 5] = ["AXOutline", "AXTable", "AXList", "AXBrowser", "AXGrid"];
    let chain = self_and_ancestors(el, 6);
    let role = |e: &Element| e.str_attr("AXRole").unwrap_or_default();
    let list = chain
        .iter()
        .find(|e| LISTS.contains(&role(e).as_str()))
        .cloned()
        .or_else(|| {
            chain
                .iter()
                .find(|e| role(e) == "AXScrollArea")
                .and_then(|a| {
                    a.elements_attr("AXChildren")
                        .into_iter()
                        .find(|k| LISTS.contains(&role(k).as_str()))
                })
        });
    let vertical = matches!(direction, "up" | "down");
    if let Some(list) = list.filter(|_| vertical) {
        let rows = list.elements_attr("AXRows");
        let visible = list.elements_attr("AXVisibleRows");
        let pos = |v: &Element| rows.iter().position(|r| r.same(v));
        if let (Some(first), Some(last)) =
            (visible.first().and_then(pos), visible.last().and_then(pos))
        {
            let step = ((visible.len() as f64 * pages * 0.8) as usize).max(1);
            let target = if direction == "down" {
                (last + step).min(rows.len().saturating_sub(1))
            } else {
                first.saturating_sub(step)
            };
            let moved = rows[target].perform("AXScrollToVisible").is_ok() || {
                // Rows that can't scroll themselves into view: move the scroll
                // bar so the list starts `step` rows further on.
                let top = if direction == "down" {
                    first + step
                } else {
                    first.saturating_sub(step)
                };
                let span = rows.len().saturating_sub(visible.len()).max(1) as f64;
                list.element_attr("AXParent")
                    .and_then(|a| a.element_attr("AXVerticalScrollBar"))
                    .is_some_and(|bar| {
                        bar.set_number("AXValue", (top as f64 / span).clamp(0.0, 1.0))
                            .is_ok()
                    })
            };
            if moved {
                sleep(Duration::from_millis(60));
                let now = list.elements_attr("AXVisibleRows");
                let (a, b) = (now.first().and_then(pos), now.last().and_then(pos));
                return Ok(match (a, b) {
                    (Some(a), Some(b)) => format!(
                        "Scrolled {direction}: rows {}–{} of {} are visible",
                        a + 1,
                        b + 1,
                        rows.len()
                    ),
                    _ => format!("Scrolled {direction}"),
                });
            }
        }
    }
    let area = chain
        .iter()
        .find(|e| role(e) == "AXScrollArea")
        .ok_or_else(|| no_route("scroll"))?;
    let bar = area
        .element_attr(if vertical {
            "AXVerticalScrollBar"
        } else {
            "AXHorizontalScrollBar"
        })
        .ok_or_else(|| no_route("scroll"))?;
    let now = match bar.attr("AXValue").ok().flatten() {
        Some(Value::Float(f)) => f,
        Some(Value::Int(i)) => i as f64,
        _ => return Err(no_route("scroll")),
    };
    let delta = 0.25
        * pages
        * if matches!(direction, "down" | "right") {
            1.0
        } else {
            -1.0
        };
    bar.set_number("AXValue", (now + delta).clamp(0.0, 1.0))
        .map_err(|e| e.to_string())?;
    Ok(format!("Scrolled {direction}"))
}

/// The explanation agents get when an input can't reach a panel.
pub(crate) fn no_route(what: &str) -> String {
    format!(
        "This {what} can't reach that part of the window: it is a macOS system panel (like Open or Save) drawn by another process, which doesn't take background mouse or key events. Use element_index from get_app_state: click presses buttons, focuses fields and selects rows (double-click opens a folder or place); type_text and set_value fill fields; Return and Escape press its default and Cancel buttons; cmd+A, cmd+C and cmd+X work in its fields."
    )
}

fn has_action(el: &Element, action: &str) -> bool {
    el.action_names().iter().any(|a| a == action)
}

fn self_and_ancestors(el: &Element, n: usize) -> Vec<Element> {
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

fn center(el: &Element) -> Option<CGPoint> {
    frame(el).map(|f| CGPoint {
        x: f.origin.x + f.size.width / 2.0,
        y: f.origin.y + f.size.height / 2.0,
    })
}

#[cfg(test)]
mod tests {
    use super::Found::{Elsewhere, Itself, Sheet};
    use super::{judge_remote, takes_text};

    #[test]
    fn a_column_scrolled_out_of_an_open_panel_is_still_the_panels() {
        // (The focused column of a column view: its scroll area is out of view too, the browser shows.)
        assert!(judge_remote([Elsewhere, Elsewhere, Sheet]));
        // A list scrolled away in a sheet the app draws itself: the scroll area around it answers,
        // and what is around that (a blank spot of the sheet) no longer counts.
        assert!(!judge_remote([Elsewhere, Itself, Sheet]));
        // Nothing around it shows, or it is in no sheet: not known to be remote.
        assert!(!judge_remote([Elsewhere, Elsewhere]));
        assert!(!judge_remote([]));
    }

    #[test]
    fn a_files_name_in_a_panels_list_is_selected_not_typed_into() {
        let around = |roles: &[&str]| roles.iter().map(|r| r.to_string()).collect::<Vec<_>>();
        let column = around(&["AXGroup", "AXList", "AXScrollArea", "AXBrowser"]);
        assert!(!takes_text("AXTextField", &column));
        assert!(takes_text("AXTextField", &around(&["AXSplitGroup"])));
        assert!(takes_text("AXTextField", &[]));
        assert!(!takes_text("AXImage", &column));
    }
}
