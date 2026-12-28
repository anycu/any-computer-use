//! Finder listings the engine reads (folder rows, matching rows) and the notes on a file effect.

use super::*;

/// What `rows_matching` found in a long list beyond its visible rows.
pub(super) struct OffScreen {
    /// Matching rows that aren't on screen, each with the name it matched by (empty when the
    /// search had no text).
    pub rows: Vec<(Element, String)>,
    /// How many more such rows the list has: `None` when the search stopped before the list's
    /// end (at the limit, where each name has to be read from its row, or after 4 s), so nobody
    /// knows.
    pub rest: Option<usize>,
    /// Names of matching items the list gives no element for.
    pub names: Vec<String>,
    /// The list gives no element for some rows, and nothing else told their names.
    pub held: bool,
}

/// The folder's `entries` that contain `needle` and aren't among the paths `shown`. `None` when
/// something shown is no entry of the folder: the window then shows something else by now.
fn names_not_shown(
    folder: &str,
    entries: &[String],
    needle: &str,
    shown: &HashSet<String>,
) -> Option<Vec<String>> {
    let (on, off): (Vec<&String>, Vec<&String>) = entries
        .iter()
        .partition(|e| shown.contains(&format!("{folder}/{e}")));
    (on.len() == shown.len()).then(|| {
        off.into_iter()
            .filter(|e| norm(e).contains(needle))
            .cloned()
            .collect()
    })
}

/// How many items at the start and at the end of a Finder list stand for no file. Its gallery view
/// has a blank one at each end, and on some Macs its icon view too (GitHub's, macOS 26.7.3 and
/// 27.0.1: 802 items for 800 files); a list view there counted one row too many.
pub(super) fn blank_ends(list: &Element) -> (usize, usize) {
    // A collection hands out only what it shows, blanks included; of a table two rows are enough.
    let (first, last) = if list.str_attr("AXRole").as_deref() == Some("AXList") {
        let items = list.elements_attr("AXChildren");
        (items.first().cloned(), items.last().cloned())
    } else {
        let last = list.count("AXRows").and_then(|n| n.checked_sub(1));
        (
            list.element_in("AXRows", 0),
            last.and_then(|i| list.element_in("AXRows", i)),
        )
    };
    let blank = |e: &Option<Element>| e.as_ref().is_some_and(is_blank) as usize;
    match (&first, &last) {
        (Some(a), Some(b)) if a.same(b) => (blank(&first), 0),
        _ => (blank(&first), blank(&last)),
    }
}

/// Whether an item of a Finder list was read and is no file. (An icon view's item is a group around
/// the file's own element; one with nothing in it is blank.)
fn is_blank(item: &Element) -> bool {
    anycu_ax::read_node(item).is_some_and(|n| {
        !n.url.is_some_and(|u| u.starts_with('/'))
            && (n.role == "AXRow" || item.count("AXChildren") == Some(0))
    })
}

/// A list's window of rows without its blank ends. Which file is the last on screen isn't known when a
/// blank end is handed out there.
pub(super) fn without_blanks(w: RowWindow, (lead, tail): (usize, usize)) -> RowWindow {
    let total = w.total.saturating_sub(lead + tail);
    RowWindow {
        total,
        first: w.first.map(|a| a.saturating_sub(lead).max(1)),
        last: w
            .last
            .map(|b| b.saturating_sub(lead))
            .filter(|b| (1..=total).contains(b)),
    }
}

/// The folder's `entries`, one for each of a list's `rows` rows, blank ends as empty names. `None`
/// when the folder doesn't line up with the list.
fn line_up(
    entries: Vec<String>,
    rows: usize,
    blanks: impl FnOnce() -> (usize, usize),
) -> Option<Vec<String>> {
    // (The ends are read only where they can explain the difference.)
    let (lead, tail) = match rows.checked_sub(entries.len())? {
        0 => (0, 0),
        1 | 2 => blanks(),
        _ => return None,
    };
    if entries.len() + lead + tail != rows {
        return None;
    }
    let blank = |n| std::iter::repeat_n(String::new(), n);
    Some(blank(lead).chain(entries).chain(blank(tail)).collect())
}

impl Engine {
    /// The folder a Finder window shows and the paths of the items listed
    /// (for callers that limit agents to some folders).
    pub fn finder_scope(&self, query: &str) -> Option<(Option<String>, Vec<String>)> {
        self.with_ctx(query, |c| {
            if !files::is_finder(&c.app.bundle_id) {
                return Ok(None);
            }
            let folder = window_folder(c);
            // The path bar names the folder's parents; it doesn't show their contents.
            let parent = |u: &str| {
                folder
                    .as_deref()
                    .is_some_and(|f| f.starts_with(&format!("{}/", u.trim_end_matches('/'))))
            };
            let urls = c
                .snap
                .nodes
                .iter()
                .filter(|n| {
                    !(files::in_path_bar(&c.snap, n) && n.url.as_deref().is_some_and(parent))
                })
                .filter_map(|n| n.url.clone())
                .filter(|u| u.starts_with('/'))
                .collect();
            Ok(Some((folder, urls)))
        })
        .ok()
        .flatten()
    }

    /// The name of every row of a list, for picking rows by name. In a
    /// Finder window the folder's listing gives them without reading 800
    /// rows (Finder lists a folder's visible entries in name order); every
    /// row the names point at is then read to confirm it. When the listing
    /// doesn't line up (another sort order, hidden items), all rows are read.
    pub(super) fn row_labels(
        &self,
        c: &Ctx,
        list: &Element,
        rows: &[Element],
        names: &[String],
    ) -> Vec<String> {
        if let Some((folder, entries)) = self.finder_listing(c, list, rows.len()) {
            let mut ok = true;
            for name in names {
                // Confirmed by the row's own file, not just its name.
                if let Ok(i) = match_name(&entries, name)
                    && files::item_path(&rows[i]).as_deref()
                        != Some(format!("{folder}/{}", entries[i]).as_str())
                {
                    ok = false;
                    break;
                }
            }
            if ok {
                return entries;
            }
        }
        rows.iter()
            .map(|r| row_name(r).unwrap_or_default())
            .collect()
    }

    /// A Finder file list's entries in display order, from the folder on
    /// disk, when that matches the number of rows (else `None`): one for each
    /// row, empty for a row that is no file.
    fn finder_listing(
        &self,
        c: &Ctx,
        list: &Element,
        rows: usize,
    ) -> Option<(String, Vec<String>)> {
        if !files::is_finder(&c.app.bundle_id) {
            return None;
        }
        let main = files::file_list(&c.snap)?;
        if !main.element.same(list) {
            return None;
        }
        self.folder_entries(c, list, rows)
    }

    /// The folder the window shows and its visible entries in name order, when they line up
    /// with the `count` items of `list` (`line_up`).
    fn folder_entries(
        &self,
        c: &Ctx,
        list: &Element,
        count: usize,
    ) -> Option<(String, Vec<String>)> {
        let folder = window_folder(c)?;
        let mut entries: Vec<String> = std::fs::read_dir(&folder)
            .ok()?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && n != "Icon\r")
            .collect();
        entries.sort_by(|a, b| natural_cmp(a, b));
        Some((folder, line_up(entries, count, || blank_ends(list))?))
    }

    /// What a long list holds beyond its visible rows whose name contains `needle` (for
    /// `find`), at most `limit` rows of it. `shown` are the file paths the snapshot has under
    /// this list; with `rows_only` a list whose items are no `AXRow`s is left out.
    pub(super) fn rows_matching(
        &self,
        c: &Ctx,
        list: &Element,
        needle: &str,
        limit: usize,
        shown: &HashSet<String>,
        rows_only: bool,
    ) -> OffScreen {
        let mut out = OffScreen {
            rows: Vec::new(),
            rest: Some(0),
            names: Vec::new(),
            held: false,
        };
        let rows = all_rows(list);
        if rows_only
            && rows
                .first()
                .and_then(|r| r.str_attr("AXRole"))
                .is_some_and(|r| r != "AXRow")
        {
            return out;
        }
        // The attributes the snapshot reads (`tree::visible_rows`).
        let (all, vis) = match list.str_attr("AXRole").as_deref() {
            Some("AXList" | "AXGrid") => ("AXChildren", "AXVisibleChildren"),
            _ => ("AXRows", "AXVisibleRows"),
        };
        // Finder's icon and gallery views count every item and give elements only for those on screen.
        if let Some(total) = list.count(all).filter(|n| rows.len() < *n) {
            match self.unlisted_names(c, list, total, needle, shown) {
                Some(names) => out.names = names,
                None => out.held = true,
            }
            return out;
        }
        if let Some((folder, entries)) = self.finder_listing(c, list, rows.len()) {
            let (mut confirmed, mut rest) = (true, 0);
            for (row, e) in rows.iter().zip(&entries) {
                let path = format!("{folder}/{e}");
                if e.is_empty() || !norm(e).contains(needle) || shown.contains(&path) {
                    continue;
                }
                // Past the limit the folder's own names are counted; no row is read for them.
                if out.rows.len() >= limit {
                    rest += 1;
                    continue;
                }
                if files::item_path(row).as_deref() == Some(path.as_str()) {
                    out.rows.push((row.clone(), e.clone()));
                } else {
                    confirmed = false;
                    break;
                }
            }
            if confirmed {
                out.rest = Some(rest);
                return out;
            }
            out.rows.clear();
        }
        let visible = list.elements_attr(vis);
        let started = Instant::now();
        for r in &rows {
            // Rows are left, and what they hold was not read.
            if out.rows.len() >= limit || started.elapsed() > Duration::from_secs(4) {
                out.rest = None;
                return out;
            }
            if visible.iter().any(|v| v.same(r)) {
                continue;
            }
            // Without a text every row matches, also one without a readable name.
            if needle.is_empty() {
                out.rows.push((r.clone(), String::new()));
            } else if let Some(n) = row_name(r).filter(|n| norm(n).contains(needle)) {
                out.rows.push((r.clone(), n));
            }
        }
        out
    }

    /// The matching files a Finder list counts (`total` in all) but gives no element for, from
    /// the folder on disk. `None` when the list isn't the window's file list (or a section of
    /// it), or the folder doesn't line up with it.
    fn unlisted_names(
        &self,
        c: &Ctx,
        list: &Element,
        total: usize,
        needle: &str,
        shown: &HashSet<String>,
    ) -> Option<Vec<String>> {
        if !files::is_finder(&c.app.bundle_id) {
            return None;
        }
        let main = &files::file_list(&c.snap)?.element;
        if !main.same(list) && !list.element_attr("AXParent").is_some_and(|p| p.same(main)) {
            return None;
        }
        let (folder, mut entries) = self.folder_entries(c, list, total)?;
        entries.retain(|e| !e.is_empty());
        names_not_shown(&folder, &entries, needle, shown)
    }

    // ---- outcome checks ----
}

/// After items left the folder, Finder selects the next item by itself: say
/// so, so nobody takes it for the agent's choice (and acts on it next).
pub(super) fn auto_selection_note(c: &Ctx, e: &Effect) -> Option<String> {
    if !matches!(
        e.kind,
        EffectKind::Trash | EffectKind::DeleteNow | EffectKind::Move
    ) {
        return None;
    }
    let now = files::selection(&c.snap)?;
    if now.is_empty() || now.iter().any(|p| e.items.contains(p)) {
        return None;
    }
    // The moved items, selected where they arrived: not a new selection.
    if let Some(d) = e.dest.as_deref()
        && now.iter().all(|p| {
            std::path::Path::new(p)
                .parent()
                .is_some_and(|q| q == std::path::Path::new(d))
        })
    {
        return None;
    }
    Some(format!(
        "Finder then selected {} by itself; nothing was done to {}.",
        files::names(&now, 4),
        if now.len() == 1 { "it" } else { "them" }
    ))
}

/// After a file operation: check on disk that it happened.
pub(super) fn verify_effect(e: &Effect) -> Vec<String> {
    let timeout = match e.kind {
        EffectKind::Move | EffectKind::Copy => Duration::from_secs(10),
        EffectKind::Trash | EffectKind::DeleteNow => Duration::from_secs(5),
        _ => return vec![],
    };
    let s = files::wait_verified(e, timeout);
    if s.is_empty() { vec![] } else { vec![s] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_with_blank_ends_still_lines_up_with_its_folder() {
        let files = || ["a", "b", "c"].map(String::from).to_vec();
        let up = |rows, ends| line_up(files(), rows, || ends);
        assert_eq!(up(3, (0, 0)), Some(files()));
        assert_eq!(up(5, (1, 1)).unwrap(), ["", "a", "b", "c", ""]);
        assert_eq!(up(4, (1, 0)).unwrap(), ["", "a", "b", "c"]);
        assert_eq!(up(4, (0, 1)).unwrap(), ["a", "b", "c", ""]);
        // Something more than blanks is there, or a file is missing: another folder, or a change.
        assert_eq!(up(4, (0, 0)), None);
        assert_eq!(up(5, (1, 0)), None);
        assert_eq!(up(6, (1, 1)), None);
        assert_eq!(up(2, (0, 0)), None);
    }

    #[test]
    fn blank_ends_are_not_counted_as_rows() {
        let w = |total, first, last| RowWindow { total, first, last };
        // An icon view hands out both blanks beside the files on screen.
        assert_eq!(
            without_blanks(w(802, Some(1), Some(802)), (1, 1)),
            w(800, Some(1), None)
        );
        assert_eq!(
            without_blanks(w(801, Some(50), Some(71)), (1, 0)),
            w(800, Some(49), Some(70))
        );
        assert_eq!(
            without_blanks(w(801, Some(1), Some(19)), (0, 1)),
            w(800, Some(1), Some(19))
        );
        let whole = w(800, Some(1), Some(19));
        assert_eq!(without_blanks(whole, (0, 0)), whole);
    }

    #[test]
    fn files_without_an_element_are_named_from_the_folder() {
        let entries = ["a.flac", "B.opus", "c.opus"].map(String::from);
        let shown = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        let on = shown(&["/x/a.flac", "/x/B.opus"]);
        let names =
            |needle: &str, on: &HashSet<String>| names_not_shown("/x", &entries, needle, on);
        assert_eq!(names(".opus", &on), Some(vec!["c.opus".to_string()]));
        assert_eq!(names("", &on), Some(vec!["c.opus".to_string()]));
        assert_eq!(names("zzz", &on), Some(vec![]));
        assert_eq!(
            names("b.", &HashSet::new()),
            Some(vec!["B.opus".to_string()])
        );
        // The window has gone to another folder.
        let elsewhere = shown(&["/y/a.flac"]);
        assert_eq!(names(".opus", &elsewhere), None);
    }
}
