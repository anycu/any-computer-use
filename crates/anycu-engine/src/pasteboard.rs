//! Clipboard save/restore around a paste, keeping every type the user had
//! (text, images, files, rich text), not only plain text.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSString};

/// Everything on the general pasteboard: items × (type, data).
pub struct Saved(Vec<Vec<(Retained<NSString>, Retained<NSData>)>>);

// NSString and NSData are immutable here and safe to move between threads.
unsafe impl Send for Saved {}

/// Counts every change to the clipboard (by anyone).
pub fn change_count() -> isize {
    NSPasteboard::generalPasteboard().changeCount()
}

pub fn save() -> Saved {
    let pb = NSPasteboard::generalPasteboard();
    let mut items = Vec::new();
    if let Some(list) = pb.pasteboardItems() {
        for item in list.iter() {
            let mut entries = Vec::new();
            for ty in item.types().iter() {
                if let Some(data) = item.dataForType(&ty) {
                    entries.push((ty.clone(), data));
                }
            }
            items.push(entries);
        }
    }
    Saved(items)
}

pub fn set_text(text: &str) -> bool {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString })
}

/// Formatted text: HTML for apps that take it (Notes, Mail, TextEdit, web editors) and
/// plain text for the rest, on one clipboard item.
pub fn set_html(html: &str, plain: &str) -> bool {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    let item = NSPasteboardItem::new();
    let doc = format!("<meta charset=\"utf-8\">{html}");
    let a = item.setString_forType(
        &NSString::from_str(&doc),
        &NSString::from_str("public.html"),
    );
    let b = item.setString_forType(&NSString::from_str(plain), unsafe {
        NSPasteboardTypeString
    });
    let objs: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> =
        vec![ProtocolObject::from_retained(item)];
    a && b && pb.writeObjects(&NSArray::from_retained_slice(&objs))
}

pub fn restore(saved: Saved) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    if saved.0.is_empty() {
        return;
    }
    let mut objs: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
    for entries in saved.0 {
        let item = NSPasteboardItem::new();
        for (ty, data) in entries {
            item.setData_forType(&data, &ty);
        }
        objs.push(ProtocolObject::from_retained(item));
    }
    let arr = NSArray::from_retained_slice(&objs);
    pb.writeObjects(&arr);
}

/// Paths of the files on the clipboard (what Finder's "Move Item Here" and
/// "Paste Item" would act on). Read only to describe that action to the user.
pub fn file_paths() -> Vec<String> {
    let pb = NSPasteboard::generalPasteboard();
    let ty = NSString::from_str("public.file-url");
    let mut out = Vec::new();
    if let Some(list) = pb.pasteboardItems() {
        for item in list.iter() {
            if let Some(s) = item.stringForType(&ty) {
                // Finder writes file reference URLs (file:///.file/id=…):
                // resolve them to real paths so they can be named and checked.
                let resolved = objc2_foundation::NSURL::URLWithString(&s)
                    .and_then(|u| u.filePathURL())
                    .and_then(|u| u.path())
                    .map(|p| p.to_string());
                if let Some(p) = resolved.or_else(|| file_url_path(&s.to_string())) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// `file:///a/b%20c/` → `/a/b c`.
fn file_url_path(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let s = String::from_utf8(out).ok()?;
    let s = s.trim_end_matches('/');
    (!s.is_empty()).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_file_urls() {
        assert_eq!(
            super::file_url_path("file:///Volumes/X/Zara%20Sa.flac").as_deref(),
            Some("/Volumes/X/Zara Sa.flac")
        );
        assert_eq!(
            super::file_url_path("file:///tmp/dir/").as_deref(),
            Some("/tmp/dir")
        );
        assert!(super::file_url_path("https://x").is_none());
    }
}
