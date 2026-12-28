import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

/// Apps such as Chrome draw a tab's dialogs ("Reload site?", "Leave site?"), the find bar,
/// address suggestions and permission bubbles as small windows of their own on top of the
/// browser window. The preview treats them as part of that window: it keeps showing the
/// window they sit on (`host(of:)`) and draws them over it (`children(of:)`), so a pop-up
/// never becomes a second window in the preview.
enum WindowGroups {
    struct Info {
        let id: UInt32
        let pid: Int32
        let bounds: CGRect
        let layer: Int
        let name: String
    }

    /// On-screen windows, front to back (window-server coordinates, top-left origin).
    static func onScreen() -> [Info] {
        parse(CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? [])
    }

    static func parse(_ list: [[String: Any]]) -> [Info] {
        list.compactMap { d in
            guard let id = d[kCGWindowNumber as String] as? UInt32,
                  let pid = d[kCGWindowOwnerPID as String] as? Int32,
                  let b = d[kCGWindowBounds as String] as? [String: CGFloat] else { return nil }
            let layer = d[kCGWindowLayer as String] as? Int ?? 0
            let r = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
            guard r.width > 1, r.height > 1 else { return nil }
            return Info(id: id, pid: pid, bounds: r, layer: layer, name: d[kCGWindowName as String] as? String ?? "")
        }
    }

    /// The window of the active Space's app that is full screen (nil: none). A zoomed window
    /// has the same frame as a full-screen one, so a window that covers a display (below the menu
    /// bar at most) is asked for AXFullScreen; the answer is kept for a second.
    @MainActor private static var fullScreenAnswer: (id: UInt32, at: Date, full: Bool)?
    @MainActor static func fullScreenWindow(in all: [Info]) -> UInt32? {
        guard let app = NSWorkspace.shared.frontmostApplication else { return nil }
        var ids = [CGDirectDisplayID](repeating: 0, count: 8)
        var n: UInt32 = 0
        CGGetActiveDisplayList(8, &ids, &n)
        let displays = ids.prefix(Int(n)).map { CGDisplayBounds($0) }
        // Not the first window: a full-screen window has a title bar window of its own in front.
        guard let w = all.first(where: { w in
            w.pid == app.processIdentifier && w.layer == 0 && displays.contains {
                w.bounds.minX == $0.minX && w.bounds.width == $0.width && w.bounds.maxY == $0.maxY && w.bounds.minY - $0.minY <= 40
            }
        }) else { return nil }
        if let a = fullScreenAnswer, a.id == w.id, Date().timeIntervalSince(a.at) < 1 { return a.full ? w.id : nil }
        let ax = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(ax, 0.2)
        var win: CFTypeRef?
        var flag: CFTypeRef?
        let full = AXUIElementCopyAttributeValue(ax, "AXFocusedWindow" as CFString, &win) == .success
            && AXUIElementCopyAttributeValue(win as! AXUIElement, "AXFullScreen" as CFString, &flag) == .success
            && (flag as? Bool) == true
        fullScreenAnswer = (w.id, Date(), full)
        return full ? w.id : nil
    }

    /// `inner` lies inside `outer` (a few points of slack: shadows, rounding) and is smaller.
    private static func sitsOn(_ inner: CGRect, _ outer: CGRect) -> Bool {
        outer.insetBy(dx: -4, dy: -4).contains(inner)
            && inner.width * inner.height < outer.width * outer.height * 0.9
    }

    /// Last host found per window, for pop-ups that have since closed.
    @MainActor private static var known: [UInt32: UInt32] = [:]

    /// The window `wid` belongs to: the normal window of the same app it sits on, else itself.
    @MainActor static func host(of wid: UInt32) -> UInt32 {
        let all = onScreen()
        guard let i = all.firstIndex(where: { $0.id == wid }) else { return known[wid] ?? wid }
        let w = all[i]
        // The nearest window behind it that it sits on.
        let host = all[(i + 1)...].first { $0.pid == w.pid && $0.layer == 0 && sitsOn(w.bounds, $0.bounds) }
        if known.count > 200 { known.removeAll() }
        known[wid] = host?.id ?? wid
        return host?.id ?? wid
    }

    /// Windows of the same app in front of `host` that sit on it, and the agent's cursor
    /// overlay on it (`Overlay`: ours, named for its target), so a recording of the window shows the cursor.
    static func children(of host: UInt32, in all: [Info] = onScreen()) -> [UInt32] {
        guard let i = all.firstIndex(where: { $0.id == host }) else { return [] }
        let h = all[i]
        let cursor = "AnyCU cursor \(host)"
        return all[..<i].filter {
            ($0.pid == h.pid && $0.layer >= 0 && sitsOn($0.bounds, h.bounds))
                || ($0.pid == getpid() && $0.name == cursor)
        }.map(\.id)
    }

    static func bounds(of wid: UInt32) -> CGRect? {
        (CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(wid)) as? [[String: Any]])?.first
            .flatMap { $0[kCGWindowBounds as String] as? [String: CGFloat] }
            .map { CGRect(x: $0["X"] ?? 0, y: $0["Y"] ?? 0, width: $0["Width"] ?? 0, height: $0["Height"] ?? 0) }
    }

    static func pid(of wid: UInt32) -> Int32? {
        (CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(wid)) as? [[String: Any]])?.first?[kCGWindowOwnerPID as String] as? Int32
    }

    /// At least half of the window (window-server coordinates) is on a screen: a parked sliver is not.
    static func mostlyOnScreen(_ r: CGRect) -> Bool {
        var ids = [CGDirectDisplayID](repeating: 0, count: 8)
        var n: UInt32 = 0
        CGGetActiveDisplayList(8, &ids, &n)
        let seen = ids.prefix(Int(n)).reduce(CGFloat(0)) { sum, d in
            let i = CGDisplayBounds(d).intersection(r)
            return sum + (i.isNull ? 0 : i.width * i.height)
        }
        return seen * 2 >= r.width * r.height
    }
}
