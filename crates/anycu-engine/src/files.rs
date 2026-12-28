//! Finder awareness: which folder a window shows, which files are selected,
//! which drive each one is on, and what a Finder command will do to them.
//!
//! This is description, not policy: `Effect` says what an action would do
//! (move 5 files to another drive, delete 2 files now), and the caller decides
//! whether to allow it. Everything comes from structured context: the item's
//! `AXURL`, the menu item's title in Finder's menus, the selection, the
//! clipboard's file list, and the volumes of source and destination.

use anycu_ax::{Element, Node, Snapshot};
use serde::Serialize;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const FINDER: &str = "com.apple.finder";

pub fn is_finder(bundle: &str) -> bool {
    bundle.eq_ignore_ascii_case(FINDER)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    /// Files leave their folder for another one.
    Move,
    /// Copies of files are made in another folder.
    Copy,
    /// Files go to the Trash (can be put back).
    Trash,
    /// Files are deleted right away (no Trash).
    DeleteNow,
    /// Everything in the Trash is deleted.
    EmptyTrash,
    /// Files are offered to another app, person or device (Share, AirDrop).
    Share,
}

/// What a Finder action would do to files.
#[derive(Debug, Clone, Serialize)]
pub struct Effect {
    pub kind: EffectKind,
    /// Full paths of the items affected (empty when unknown, e.g. Empty Trash).
    pub items: Vec<String>,
    /// Destination folder for moves and copies.
    pub dest: Option<String>,
    /// The destination is on another volume than (some of) the items.
    pub cross_volume: bool,
    /// Volume names, for people ("Macintosh HD", "US-Bench-Drive").
    pub src_volume: Option<String>,
    pub dest_volume: Option<String>,
    /// The items come from the clipboard (Finder's Paste Item / Move Item Here).
    pub from_clipboard: bool,
    /// Names already in the destination before the action (not counted as
    /// arrived when checking the result).
    pub already_there: Vec<String>,
}

impl Effect {
    fn new(kind: EffectKind, items: Vec<String>, dest: Option<String>) -> Effect {
        let src_volume = items.first().map(|p| volume_name(Path::new(p)));
        let dest_volume = dest.as_ref().map(|d| volume_name(Path::new(d)));
        let cross_volume = match &dest {
            Some(d) => items
                .iter()
                .any(|p| !same_volume(Path::new(p), Path::new(d))),
            None => false,
        };
        let already_there = dest
            .as_ref()
            .map(|d| {
                items
                    .iter()
                    .map(|p| file_name(p))
                    .filter(|n| Path::new(d).join(n).exists())
                    .collect()
            })
            .unwrap_or_default();
        Effect {
            kind,
            items,
            dest,
            cross_volume,
            src_volume,
            dest_volume,
            from_clipboard: false,
            already_there,
        }
    }

    /// Item names, for messages: "a.flac, b.flac and 3 more".
    pub fn names(&self, max: usize) -> String {
        names(&self.items, max)
    }

    /// One sentence on what this does.
    pub fn describe(&self) -> String {
        let n = self.items.len();
        let what = if n == 1 {
            format!("\"{}\"", file_name(&self.items[0]))
        } else {
            format!("{n} items ({})", self.names(8))
        };
        let dest = self
            .dest
            .as_deref()
            .map(|d| {
                let vol = self.dest_volume.clone().unwrap_or_default();
                let place = file_name(d);
                if self.cross_volume {
                    format!("\"{place}\" on {vol}, another drive")
                } else {
                    format!("\"{place}\"")
                }
            })
            .unwrap_or_default();
        match self.kind {
            EffectKind::Move => format!("move {what} to {dest}"),
            EffectKind::Copy => format!("copy {what} to {dest}"),
            EffectKind::Trash => format!("move {what} to the Trash"),
            EffectKind::DeleteNow => format!("delete {what} immediately (not to the Trash)"),
            EffectKind::EmptyTrash => "empty the Trash (deletes everything in it for good)".into(),
            EffectKind::Share => format!("share {what}"),
        }
    }
}

pub fn names(items: &[String], max: usize) -> String {
    let shown: Vec<String> = items.iter().take(max).map(|p| file_name(p)).collect();
    if items.len() > max {
        format!("{} and {} more", shown.join(", "), items.len() - max)
    } else {
        shown.join(", ")
    }
}

pub fn file_name(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}

/// Device of the nearest existing ancestor.
fn device(p: &Path) -> Option<u64> {
    let mut cur = Some(p);
    while let Some(c) = cur {
        if let Ok(m) = std::fs::metadata(c) {
            return Some(m.dev());
        }
        cur = c.parent();
    }
    None
}

pub fn same_volume(a: &Path, b: &Path) -> bool {
    match (device(a), device(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// A drive's name for people: the folder under /Volumes, else the startup disk.
pub fn volume_name(p: &Path) -> String {
    let mut comps = p.components();
    comps.next();
    match (comps.next(), comps.next()) {
        (Some(a), Some(b)) if a.as_os_str() == "Volumes" => b.as_os_str().to_string_lossy().into(),
        _ => "the startup disk".into(),
    }
}

/// The main file list of a Finder window (not the sidebar).
pub fn file_list(snap: &Snapshot) -> Option<&Node> {
    snap.nodes.iter().find(|n| {
        matches!(
            n.role.as_str(),
            "AXOutline" | "AXTable" | "AXList" | "AXBrowser"
        ) && n.description.as_deref() != Some("sidebar")
            && n.description
                .as_deref()
                .is_some_and(|d| d.ends_with("view"))
    })
}

/// The folder a Finder window shows: the parent of any listed item, else a
/// drive whose name is the window title.
pub fn folder(snap: &Snapshot, title: &str) -> Option<String> {
    let list = file_list(snap)?;
    // Column view lists several folders: which one is current isn't certain.
    if list.role == "AXBrowser" {
        return None;
    }
    let item = snap.nodes.iter().find(|n| {
        n.url.as_deref().is_some_and(|u| u.starts_with('/'))
            && ancestors(snap, n).any(|a| a.pos == list.pos)
    });
    if let Some(u) = item.and_then(|n| n.url.as_deref()) {
        let p = Path::new(u.trim_end_matches('/'));
        return p.parent().map(|d| d.to_string_lossy().into_owned());
    }
    // An empty folder: the path bar's deepest item, when it is named like the window.
    let deepest = snap
        .nodes
        .iter()
        .filter(|n| in_path_bar(snap, n))
        .filter_map(|n| n.url.as_deref())
        .filter(|u| u.starts_with('/'))
        .max_by_key(|u| u.trim_end_matches('/').len());
    if let Some(u) = deepest
        && !title.is_empty()
        && file_name(u.trim_end_matches('/')) == title
        && Path::new(u).is_dir()
    {
        return Some(u.trim_end_matches('/').to_string());
    }
    let vol = PathBuf::from("/Volumes").join(title);
    (!title.is_empty() && vol.is_dir()).then(|| vol.to_string_lossy().into_owned())
}

/// Whether `n` sits in the window's path bar (View > Show Path Bar): a list of the
/// folder's parents, shown by name.
pub fn in_path_bar(snap: &Snapshot, n: &Node) -> bool {
    ancestors(snap, n).any(|a| a.role == "AXList" && a.description.as_deref() == Some("path"))
}

pub(crate) fn ancestors<'a>(
    snap: &'a Snapshot,
    n: &'a Node,
) -> impl Iterator<Item = &'a Node> + 'a {
    let mut cur = snap.parent_of(n);
    std::iter::from_fn(move || {
        let c = cur?;
        cur = snap.parent_of(c);
        Some(c)
    })
}

/// Paths of the selected items in a Finder window's file list.
pub fn selection(snap: &Snapshot) -> Option<Vec<String>> {
    let list = file_list(snap)?;
    let attr = if list.role == "AXList" {
        "AXSelectedChildren"
    } else {
        "AXSelectedRows"
    };
    let rows = list.element.elements_attr(attr);
    Some(rows.iter().filter_map(item_path).collect())
}

/// The file an item row (or icon) stands for.
pub fn item_path(row: &Element) -> Option<String> {
    anycu_ax::read_node(row)
        .and_then(|n| n.url)
        .filter(|u| u.starts_with('/'))
        .map(|u| u.trim_end_matches('/').to_string())
}

/// A sidebar row's place: a drive, or a well-known folder.
pub fn sidebar_place(label: &str) -> Option<String> {
    let vol = PathBuf::from("/Volumes").join(label);
    if !label.is_empty() && vol.is_dir() {
        return Some(vol.to_string_lossy().into_owned());
    }
    let home = std::env::var("HOME").ok()?;
    match label {
        "Desktop" | "Documents" | "Downloads" | "Pictures" | "Music" | "Movies" => {
            Some(format!("{home}/{label}"))
        }
        "Applications" => Some("/Applications".into()),
        _ => None,
    }
}

/// What clicking a Finder menu item would do. `folder` is the window's folder.
pub fn menu_effect(title: &str, selection: &[String], folder: Option<&str>) -> Option<Effect> {
    let t = title.trim().trim_end_matches('…').trim_end_matches("...");
    let lower = t.to_lowercase();
    let sel = selection.to_vec();
    if lower == "move to trash" || lower == "move to bin" {
        return Some(Effect::new(EffectKind::Trash, sel, None));
    }
    if lower.starts_with("delete immediately") {
        return Some(Effect::new(EffectKind::DeleteNow, sel, None));
    }
    if lower.starts_with("empty trash") || lower.starts_with("empty bin") {
        return Some(Effect::new(EffectKind::EmptyTrash, vec![], None));
    }
    // "Move Item Here", "Move 3 Items Here", "Paste Item", "Paste 3 Items".
    let words: Vec<&str> = lower.split_whitespace().collect();
    let is_items = |w: &str| w == "item" || w == "items";
    let move_here = words.first() == Some(&"move")
        && words.last() == Some(&"here")
        && words.iter().any(|w| is_items(w));
    // "Paste Item", "Paste 3 Items", "Paste Item Exactly".
    let paste_items = words.first() == Some(&"paste") && words.iter().any(|w| is_items(w));
    if move_here || paste_items {
        let items = crate::pasteboard::file_paths();
        let kind = if move_here {
            EffectKind::Move
        } else {
            EffectKind::Copy
        };
        let mut e = Effect::new(kind, items, folder.map(str::to_string));
        e.from_clipboard = true;
        return Some(e);
    }
    if lower == "share" || lower.starts_with("share ") || lower == "airdrop" {
        return Some(Effect::new(EffectKind::Share, sel, None));
    }
    None
}

/// What a key combination does in Finder (normalized like "cmd+alt+delete").
pub fn key_effect(
    flags: u64,
    key: u16,
    selection: &[String],
    folder: Option<&str>,
) -> Option<Effect> {
    use anycu_sys::{
        kCGEventFlagMaskAlternate as ALT, kCGEventFlagMaskCommand as CMD,
        kCGEventFlagMaskShift as SHIFT,
    };
    const DELETE: u16 = 51;
    const FORWARD_DELETE: u16 = 117;
    const V: u16 = 9;
    let m = flags & (CMD | ALT | SHIFT | anycu_sys::kCGEventFlagMaskControl);
    let sel = selection.to_vec();
    if key == DELETE || key == FORWARD_DELETE {
        if m == CMD {
            return Some(Effect::new(EffectKind::Trash, sel, None));
        }
        if m == CMD | ALT {
            return Some(Effect::new(EffectKind::DeleteNow, sel, None));
        }
        if m == CMD | SHIFT || m == CMD | SHIFT | ALT {
            return Some(Effect::new(EffectKind::EmptyTrash, vec![], None));
        }
    }
    // ⌘V pastes (copies) the files on the clipboard; ⌥⌘V moves them. Any
    // other modifiers held with ⌘V still paste.
    if key == V && m & CMD != 0 {
        let kind = if m & ALT != 0 {
            EffectKind::Move
        } else {
            EffectKind::Copy
        };
        let mut e = Effect::new(
            kind,
            crate::pasteboard::file_paths(),
            folder.map(str::to_string),
        );
        e.from_clipboard = true;
        return Some(e);
    }
    None
}

/// What a Finder menu item does, from its key equivalent (works in every
/// language), else its English title.
pub fn menu_item_effect(
    item: &Element,
    title: &str,
    selection: &[String],
    folder: Option<&str>,
) -> Option<Effect> {
    use anycu_ax::Value;
    let ch = match item.attr("AXMenuItemCmdChar").ok().flatten() {
        Some(Value::Str(c)) => c,
        _ => String::new(),
    };
    let mods = match item.attr("AXMenuItemCmdModifiers").ok().flatten() {
        Some(Value::Int(m)) => m,
        _ => 0,
    };
    let key = match ch.chars().next() {
        // Finder shows ⌫ for Delete-key shortcuts.
        Some('\u{8}') | Some('\u{7f}') | Some('⌫') => Some(51u16),
        Some(c) => anycu_input::keycode(&c.to_lowercase().to_string()),
        None => None,
    };
    if let Some(k) = key {
        use anycu_sys::{
            kCGEventFlagMaskAlternate as ALT, kCGEventFlagMaskCommand as CMD,
            kCGEventFlagMaskControl as CTRL, kCGEventFlagMaskShift as SHIFT,
        };
        // AX modifier mask: 1 shift, 2 option, 4 control, 8 = no command.
        let mut f = 0;
        if mods & 1 != 0 {
            f |= SHIFT;
        }
        if mods & 2 != 0 {
            f |= ALT;
        }
        if mods & 4 != 0 {
            f |= CTRL;
        }
        if mods & 8 == 0 {
            f |= CMD;
        }
        if let Some(e) = key_effect(f, k, selection, folder) {
            return Some(e);
        }
    }
    menu_effect(title, selection, folder)
}

/// What dropping Finder items does: same drive moves them, another drive
/// copies them (Finder's own rule for a plain drag).
pub fn drop_effect(items: Vec<String>, dest: String) -> Effect {
    let mut e = Effect::new(EffectKind::Move, items, Some(dest));
    if e.cross_volume {
        e.kind = EffectKind::Copy;
    }
    e
}

/// Whether a path is a folder (a drop target).
pub fn is_dir(p: &str) -> bool {
    Path::new(p).is_dir()
}

/// Checks on disk that an effect happened. Returns a sentence on what is
/// true now, and whether it fully happened.
pub fn verify(e: &Effect) -> (String, bool) {
    let exists = |p: &str| Path::new(p).exists();
    if e.items.is_empty() && !matches!(e.kind, EffectKind::EmptyTrash | EffectKind::Share) {
        return (
            "AnyCU couldn't tell which items this affected, so it couldn't check the result on disk.".into(),
            false,
        );
    }
    match e.kind {
        EffectKind::Move | EffectKind::Copy => {
            let Some(dest) = &e.dest else {
                return (
                    "Could not check the result on disk (unknown destination).".into(),
                    false,
                );
            };
            let fresh: Vec<&String> = e
                .items
                .iter()
                .filter(|p| !e.already_there.contains(&file_name(p)))
                .collect();
            let arrived = fresh
                .iter()
                .filter(|p| exists(&format!("{}/{}", dest, file_name(p))))
                .count();
            let left: Vec<&String> = e.items.iter().filter(|p| exists(p)).collect();
            let n = e.items.len();
            let clash = n - fresh.len();
            let ok = clash == 0 && arrived == n && (e.kind == EffectKind::Copy || left.is_empty());
            let mut s = format!(
                "Checked on disk: {arrived} of {} now in {dest}",
                crate::counted(n, "item")
            );
            if e.kind == EffectKind::Move {
                s.push_str(&format!("; {} still in the original folder", left.len()));
            }
            if clash > 0 {
                s.push_str(&format!(
                    "; {clash} had the same name as an item already there (Finder may be asking whether to replace it)"
                ));
            }
            s.push('.');
            (s, ok)
        }
        EffectKind::Trash | EffectKind::DeleteNow => {
            let left = e.items.iter().filter(|p| exists(p)).count();
            (
                format!(
                    "Checked on disk: {} of {} gone from the folder.",
                    e.items.len() - left,
                    crate::counted(e.items.len(), "item")
                ),
                left == 0,
            )
        }
        EffectKind::EmptyTrash | EffectKind::Share => (String::new(), true),
    }
}

/// Polls `verify` until it holds or `timeout` passes (Finder copies in the background).
pub fn wait_verified(e: &Effect, timeout: std::time::Duration) -> String {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let (s, ok) = verify(e);
        if ok || std::time::Instant::now() > deadline {
            return if ok || s.is_empty() {
                s
            } else {
                format!("{s} (not finished after {} s)", timeout.as_secs())
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Whether an effect has begun within `timeout` (some item arrived or left).
pub fn wait_started(e: &Effect, timeout: std::time::Duration) -> (String, bool) {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let started = match (e.kind, &e.dest) {
            (EffectKind::Move | EffectKind::Copy, Some(dest)) => e.items.iter().any(|p| {
                let name = file_name(p);
                (!e.already_there.contains(&name) && Path::new(dest).join(&name).exists())
                    || (e.kind == EffectKind::Move && !Path::new(p).exists())
            }),
            (EffectKind::Trash | EffectKind::DeleteNow, _) => {
                e.items.iter().any(|p| !Path::new(p).exists())
            }
            _ => true,
        };
        if started {
            return (String::new(), true);
        }
        if std::time::Instant::now() > deadline {
            let (s, _) = verify(e);
            return (s, false);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A Finder window's view mode, from its file list.
pub fn view_mode(snap: &Snapshot) -> Option<String> {
    file_list(snap).and_then(|l| l.description.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes() {
        assert_eq!(volume_name(Path::new("/Volumes/USB/a/b.flac")), "USB");
        assert_eq!(volume_name(Path::new("/Users/me/x")), "the startup disk");
        assert!(same_volume(Path::new("/usr/bin"), Path::new("/usr/lib")));
    }

    #[test]
    fn menu_titles() {
        let sel = vec!["/tmp/a.flac".to_string()];
        assert_eq!(
            menu_effect("Move to Trash", &sel, None).unwrap().kind,
            EffectKind::Trash
        );
        assert_eq!(
            menu_effect("Delete Immediately…", &sel, None).unwrap().kind,
            EffectKind::DeleteNow
        );
        assert_eq!(
            menu_effect("Empty Trash…", &sel, None).unwrap().kind,
            EffectKind::EmptyTrash
        );
        assert!(menu_effect("Duplicate", &sel, None).is_none());
        assert!(menu_effect("Get Info", &sel, None).is_none());
    }

    #[test]
    fn names_are_shortened() {
        let items: Vec<String> = (0..5).map(|i| format!("/x/f{i}.png")).collect();
        assert_eq!(names(&items, 2), "f0.png, f1.png and 3 more");
    }
}
