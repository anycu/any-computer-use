//! macOS Accessibility for AnyCU: elements, actions and compact snapshots.
//!
//! No policy lives here; this crate only reads and acts on the AX tree.

mod cf;
pub use cf::cfstr;

/// Converts a CFString to a Rust `String`.
///
/// # Safety
/// `r` must be a valid CFString (it is not retained or released).
pub unsafe fn cf_string(r: anycu_sys::CFStringRef) -> String {
    cf::string_from(r)
}
mod element;
mod tree;

pub use anycu_sys::{CGPoint, CGRect, CGSize};
pub use element::{
    Access, AxError, Element, KeepAlive, Value, access, has_per_app_access, is_trusted,
    may_control, request_trust,
};
pub use tree::{
    CURLY_QUOTES, FULL_TEXT, FrameRule, Held, Limits, MAX_TIME as SNAPSHOT_MAX_TIME, Node,
    RICH_EDIT_ATTRS, Refs, RowWindow, STATE_VALUE_ROLES, Snapshot, TextControlFacts, clean,
    counted, cut, cut_start, held, held_places, in_web, inner_frames, is_native_text_control,
    is_secure, keep_whole, line, read_node, row_context, secure_places, settle_left, was_secure,
    web_ancestry,
};
