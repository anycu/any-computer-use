import AppKit
import ApplicationServices
import SwiftUI

/// How the agent's cursor moves: a quick eased glide to the target. `travel`
/// must match the runtime's `travel_ms` (crates/anycu-runtime/src/lib.rs): the input
/// goes out when the cursor has had that long to get there.
enum CursorMotion {
    static func travel(_ d: CGFloat) -> CFTimeInterval { d < straight ? 0 : min(max(160 + 0.3 * d, 160), 400) / 1000 }
    /// Under this distance (pt) the cursor goes straight.
    static let straight: CGFloat = 10
    /// Bézier handles as parts of the distance, the bend (part of the distance, at most
    /// `maxBend` pt), the end handle's share of it, and how far control points stay inside the window.
    static let startHandle: CGFloat = 0.42, endHandle: CGFloat = 0.15
    static let bend: CGFloat = 0.28, maxBend: CGFloat = 80, endBend: CGFloat = 0.35, margin: CGFloat = 20
    static var timing: CAMediaTimingFunction { CAMediaTimingFunction(controlPoints: 0.4, 0.0, 0.2, 1.0) }
    /// Short hops lean toward where they go and stretch along it.
    static let hop: ClosedRange<CGFloat> = 10...196, lean: CGFloat = 12 * .pi / 180, stretch: CGFloat = 0.12, squash: CGFloat = 0.06
    static let pressScale: CGFloat = 0.82, press: CFTimeInterval = 0.18
    /// A right click presses with a turn to the right; a scroll nudges the cursor the way it scrolls.
    static let rightTurn: CGFloat = 18 * .pi / 180, nudge: CGFloat = 10, nudgeTime: CFTimeInterval = 0.32
    /// The glow: a blurred copy of the cursor, `glowSpread` wider all round; breathing dims it to `glowLow` and back.
    static let glowRadius: CGFloat = 7, glowSpread: CGFloat = 3, glowOpacity: Float = 0.95, glowLow: Float = 0.4
    static let breath: CFTimeInterval = 2.4
    static let appearScale: CGFloat = 0.6, appear: CFTimeInterval = 0.15
    static let opacity: Float = 0.85, pausedOpacity: Float = 0.45
    /// Waiting: a rocking about the tip: at rest 0.4 s, a turn
    /// of `rock` (positive: counter-clockwise on screen, as the layers are y up) over 0.3 s,
    /// held 0.4 s, back over 0.3 s; it starts `rockDelay` after a move ends.
    static let rock: CGFloat = 20 * .pi / 180, rockPeriod: CFTimeInterval = 1.4, rockDelay: CFTimeInterval = 0.6
    static let rockTimes: [NSNumber] = [0, 0.286, 0.5, 0.786, 1]
    /// Floating: the cursor rises `float` pt above its place and comes back, upright
    /// (up and down only; sideways as well was too much).
    static let float: CGFloat = 3, floatPeriod: CFTimeInterval = 2.4
    /// A move that catches the cursor turned brings it upright over this long.
    static let unrock: CFTimeInterval = 0.12
    /// Reduce Motion: the cursor cross-fades to its new place.
    static let fade: CFTimeInterval = 0.12
}

/// Draws each agent's own cursor (with its name) where it last acted, over the
/// window it is using. Each overlay is a click-through window exactly as big as its
/// target and ordered directly above it, so it is covered by whatever covers the target
/// and clipped to it, as if it were part of that window. Each tick checks the window
/// server's own order and puts it back only when something was raised over it.
@MainActor
final class OverlayController {
    static let shared = OverlayController()
    private var overlays: [String: Overlay] = [:]
    private var timer: Timer?
    private var observing = false

    /// The user sent the cursors home with a click on the Dock icon (until the next click or a restart).
    var docked = false
    var hasCursors: Bool { !overlays.isEmpty }

    func update() {
        let core = Core.shared
        let cursors = (core.settings?.preview.cursor_on_windows ?? true) && !docked
        var live = Set<String>()
        var fresh: [Overlay] = []
        // Only while a task is open: a connection between turns leaves nothing on screen.
        if cursors {
            for task in core.openTasks {
                let runs = core.runs(of: task)
                guard let t = PreviewController.shared.target(of: task), t.window_id != 0, !runs.isEmpty,
                      let wid = PreviewController.shared.windowID(of: task),
                      let frame = PreviewController.shared.shownFrame(of: task) else { continue }
                live.insert(task.id)
                let o = overlays[task.id] ?? Overlay()
                if overlays[task.id] == nil { fresh.append(o) }
                overlays[task.id] = o
                o.task = task.id
                if o.model.agent != task.agent { o.model.agent = task.agent }
                if o.model.showCursor != cursors { o.model.showCursor = cursors }
                let paused = runs.allSatisfy { $0.state == .paused } || core.stage == .paused
                if o.model.paused != paused { o.model.paused = paused }
                o.cursor.paused = paused
                let p = core.settings?.preview
                let glow = (p?.cursor_glow ?? true) ? NSColor(Theme.hex(p?.cursor_glow_color ?? "") ?? Theme.agentColor(task.agent)).cgColor : nil
                o.cursor.setGlow(glow, breathes: p?.cursor_glow_breathes ?? true)
                o.cursor.idle = p?.cursor_idle ?? .float
                o.target(windowID: wid, frame: frame, event: t)
            }
        }
        for (id, o) in overlays where !live.contains(id) {
            o.close(home: cursors || docked)
            overlays.removeValue(forKey: id)
        }
        if overlays.isEmpty {
            timer?.invalidate()
            timer = nil
        } else {
            observe()
            if timer == nil {
                // Follow window moves, resizes, minimizing and raising.
                timer = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { _ in
                    Task { @MainActor in OverlayController.shared.track(settle: true) }
                }
            }
            track()
            fresh.forEach { $0.launch() }
        }
        DockPanel.shared.showTile(out: !overlays.isEmpty)
    }

    /// A raise by another app is seen at once, not at the next tick; a Space change hides every
    /// overlay until a tick sees its target on screen again (never shown on the wrong Space).
    private func observe() {
        guard !observing else { return }
        observing = true
        let ws = NSWorkspace.shared.notificationCenter
        ws.addObserver(forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { OverlayController.shared.track() }
        }
        ws.addObserver(forName: NSWorkspace.didTerminateApplicationNotification, object: nil, queue: .main) { n in
            let pid = (n.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)?.processIdentifier
            MainActor.assumeIsolated { OverlayController.shared.overlays.values.forEach { if $0.observedPid == pid { $0.stopObserving() } } }
        }
        ws.addObserver(forName: NSWorkspace.activeSpaceDidChangeNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { OverlayController.shared.overlays.values.forEach { $0.hide() } }
        }
    }

    private var poked = false
    private var following = false

    /// An event from a target app or an overlay window: look at once (one pass for a burst of
    /// them), and again shortly after: the window server's list can lag the app's notification.
    fileprivate func poke() {
        guard !poked else { return }
        poked = true
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                OverlayController.shared.poked = false
                OverlayController.shared.track()
            }
        }
        guard !following else { return }
        following = true
        for (i, ms) in [30, 80, 150].enumerated() {
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(ms)) {
                MainActor.assumeIsolated {
                    OverlayController.shared.track()
                    if i == 2 { OverlayController.shared.following = false }
                }
            }
        }
    }

    private func track(settle: Bool = false) {
        guard !overlays.isEmpty else { return }
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        // Nothing of ours in an app's full-screen Space, unless that window is the agent's own.
        let full = WindowGroups.fullScreenWindow(in: WindowGroups.parse(list))
        for o in overlays.values { o.track(list, settle: settle, hiddenBy: full) }
    }

    /// Dev hooks: each overlay's window number and its target's (preview-state.json).
    var devInfo: [[String: Any]] {
        overlays.map { ["task": $0.key, "window": $0.value.windowNumber, "target": $0.value.windowID] }
    }
}

/// The AXObserver callback (it runs on the main run loop).
private let axEvent: AXObserverCallback = { _, _, _, _ in
    MainActor.assumeIsolated { OverlayController.shared.poke() }
}

@MainActor
@Observable
final class OverlayModel {
    var agent = ""
    var showCursor = true
    var paused = false
    /// Cursor position in the overlay's own coordinates (y down).
    var cursor: CGPoint?
    /// The user's pointer is over the agent's cursor: its name shows.
    var hover = false
    /// Glide between two points; off when the overlay is shown again or aimed at another window.
    var glide = true
}

@MainActor
final class Overlay {
    let model = OverlayModel()
    let cursor = CursorView()
    private let window: NSWindow
    /// The last target event drawn: a new one moves the cursor.
    private var last: TargetEvent?
    private(set) var windowID: UInt32 = 0
    var task = ""
    /// The cursor's place in the target window (y down), so it moves with the window.
    private var rel: CGPoint?
    /// The windows of the target's app that were between it and the overlay at the last look.
    private var stuck: [Int?]?
    var windowNumber: Int { window.windowNumber }
    /// The target app's Accessibility observer (a raise, move or resize is seen when it happens, not at the next tick).
    private var observer: AXObserver?
    private(set) var observedPid: pid_t = 0
    private var occlusion: NSObjectProtocol?
    /// The cursor is on its way from the Dock (or about to be): it isn't drawn here until it lands.
    private var flying = true
    private var flight: CAShapeLayer?

    init() {
        window = NSWindow(contentRect: .zero, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isOpaque = false
        window.backgroundColor = .clear
        window.hasShadow = false
        window.ignoresMouseEvents = true
        window.level = .normal
        // Shown in the Space its target is in (ordered only while the target is on screen).
        window.collectionBehavior = [.managed, .ignoresCycle, .moveToActiveSpace]
        window.isReleasedWhenClosed = false
        window.animationBehavior = .none
        let content = NSView()
        let label = NSHostingView(rootView: OverlayView(model: model))
        for v in [cursor, label] {
            v.autoresizingMask = [.width, .height]
            content.addSubview(v)
        }
        window.contentView = content
        occlusion = NotificationCenter.default.addObserver(forName: NSWindow.didChangeOcclusionStateNotification, object: window, queue: .main) { _ in
            MainActor.assumeIsolated { OverlayController.shared.poke() }
        }
    }

    /// Watches the target's app for windows raised, moved, resized or minimized. Set up off the main
    /// thread (a hung app answers late); if anything fails the 0.2 s tick still does the job.
    private func observe(pid: pid_t) {
        guard pid != observedPid else { return }
        stopObserving()
        observedPid = pid
        DispatchQueue.global(qos: .userInteractive).async {
            var obs: AXObserver?
            guard AXObserverCreate(pid, axEvent, &obs) == .success, let obs else { return }
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, 0.2)
            for n in [kAXMainWindowChangedNotification, kAXFocusedWindowChangedNotification, kAXApplicationActivatedNotification,
                      kAXWindowMovedNotification, kAXWindowResizedNotification, kAXWindowMiniaturizedNotification,
                      kAXWindowDeminiaturizedNotification] {
                AXObserverAddNotification(obs, app, n as CFString, nil)
            }
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard self.observedPid == pid, self.observer == nil else { return }
                    CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(obs), .commonModes)
                    self.observer = obs
                }
            }
        }
    }

    func stopObserving() {
        if let observer { CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .commonModes) }
        observer = nil
        observedPid = 0
    }

    func target(windowID: UInt32, frame: CGRect, event t: TargetEvent) {
        if self.windowID != windowID { model.glide = false }
        self.windowID = windowID
        if let p = t.point, p.count == 2 { rel = CGPoint(x: p[0] - frame.minX, y: p[1] - frame.minY) }
        window.title = "AnyCU cursor \(windowID)"
        guard t != last else { return }
        last = t
        cursor.agent = model.agent
        // A hidden overlay shows its cursor appearing at its place when it is shown again (`track`).
        guard !flying, t.point != nil || t.action == "scroll", let p = rel, window.isVisible else { return }
        if !model.glide || !cursor.placed {
            cursor.appear(at: p)
        } else {
            cursor.move(to: p, travelMs: t.travel_ms ?? 0, gesture: Self.gesture(t))
        }
    }

    /// What the cursor plays at its point for an input that is about to go out: a click's kind or
    /// a scroll's direction. A scroll with no point of its own plays where the cursor is.
    static func gesture(_ t: TargetEvent?) -> String? {
        guard let t, t.before == true || (t.point == nil && t.action == "scroll") else { return nil }
        switch t.action {
        case "click": return t.gesture.flatMap { $0.isEmpty ? nil : $0 } ?? "click"
        case "scroll": return t.gesture.map { "scroll:" + $0 }
        default: return nil
        }
    }

    func hide() {
        if window.isVisible { window.orderOut(nil) }
    }

    /// Follows the target as the window server lists it (front to back, on screen only): gone with
    /// it, same frame, and directly above it, re-ordered only when something was raised over it.
    func track(_ list: [[String: Any]], settle: Bool, hiddenBy full: UInt32?) {
        let number = { (d: [String: Any]) in d[kCGWindowNumber as String] as? Int }
        guard let i = list.firstIndex(where: { number($0) == Int(windowID) }),
              let b = list[i][kCGWindowBounds as String] as? [String: CGFloat],
              let primary = NSScreen.screens.first, full == nil || full == windowID else {
            hide()
            return
        }
        if let pid = list[i][kCGWindowOwnerPID as String] as? pid_t { observe(pid: pid) }
        let f = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
        // Window-server coordinates are top-left based on the primary screen.
        let h = primary.frame.height
        let cocoa = CGRect(x: f.minX, y: h - f.maxY, width: f.width, height: f.height)
        if window.frame != cocoa { window.setFrame(cocoa, display: false) }
        let c = rel
        if model.cursor != c { model.cursor = c }
        if let p = c {
            // The overlay takes no mouse events (clicks must reach the app), so the hover is
            // read from where the user's pointer is: within the cursor's box, y up from the screen's bottom.
            let m = NSEvent.mouseLocation
            let over = abs(m.x - (f.minX + p.x + AgentCursor.length / 2)) < AgentCursor.length
                && abs((h - m.y) - (f.minY + p.y + AgentCursor.length / 2)) < AgentCursor.length
            if model.hover != over { model.hover = over }
        }
        let mine = window.windowNumber
        let at = list.firstIndex { number($0) == mine }
        // The windows between it and the target (nil: it is not above it). Those of the target's app can stay
        // however often it is put back (macOS keeps its sharing badge right on a window that is captured):
        // the same ones again are left, anything else is not.
        let between = at.flatMap { $0 < i ? list[($0 + 1)..<i] : nil }
        let own = between.flatMap { b in
            b.allSatisfy { $0[kCGWindowOwnerPID as String] as? Int == list[i][kCGWindowOwnerPID as String] as? Int } ? b.map(number) : nil
        }
        let again = own != nil && own == stuck
        stuck = own
        if own != [], !again {
            if at == nil {
                model.glide = false
                if let c, !flying { cursor.appear(at: c) }
            }
            window.order(.above, relativeTo: Int(windowID))
        } else if settle && !model.glide {
            model.glide = true
        }
    }

    /// After the first `track`: the cursor flies out of the Dock icon to its point, or the window's
    /// middle when the agent has only looked; without a flight it shows as before.
    func launch() {
        let f = window.frame
        let p = rel ?? CGPoint(x: (f.width / 2).rounded(), y: (f.height / 2).rounded())
        let at = seen(p)
        if window.isVisible, let l = DockPanel.shared.cursorOut(to: at.point, scale: at.scale, agent: model.agent, landed: { [weak self] in
            self?.land(at: p)
        }) {
            flight = l
            return
        }
        flying = false
        if window.isVisible, let c = rel { cursor.appear(at: c) }
    }

    /// Where the user sees this cursor at `p` (window points, y down), as a screen point (Cocoa) and
    /// its size there: on the window, or in the preview's live picture when another window covers it.
    private func seen(_ p: CGPoint) -> (point: CGPoint, scale: CGFloat) {
        let f = window.frame
        let on = CGPoint(x: f.minX + p.x, y: f.maxY - p.y)
        guard f.width > 0, f.height > 0, let h = NSScreen.screens.first?.frame.height,
              let v = PreviewController.shared.liveRect(of: task) else { return (on, 1) }
        // Front to back: a normal window of another app at this point before the target covers it.
        for w in WindowGroups.onScreen() {
            if w.id == windowID { return (on, 1) }
            if w.layer == 0, w.pid != getpid(), w.bounds.contains(CGPoint(x: on.x, y: h - on.y)) { break }
        }
        let s = min(v.width / f.width, v.height / f.height)
        return (CGPoint(x: v.midX + (p.x - f.width / 2) * s, y: v.midY - (p.y - f.height / 2) * s), s)
    }

    /// The flight is in: the cursor is drawn here from the same turn, where the flight ended,
    /// and goes on to a point that came while it was in the air.
    private func land(at p: CGPoint) {
        flying = false
        flight = nil
        if rel == nil { rel = p }
        guard window.isVisible, let r = rel else { return }
        cursor.appear(at: p, animated: false)
        if r != p { cursor.move(to: r, travelMs: 0, gesture: Self.gesture(last), from: p) }
    }

    /// `home`: the cursor flies back into the Dock icon (when it is on screen and docks).
    func close(home: Bool) {
        if home {
            var shown = window.isVisible ? cursor.shown : nil
            var scale: CGFloat = 1
            if let tip = shown?.tip {
                let at = seen(CGPoint(x: tip.x - window.frame.minX, y: window.frame.maxY - tip.y))
                shown?.tip = at.point
                scale = at.scale
            }
            DockPanel.shared.cursorHome(flight, from: shown, scale: scale, agent: model.agent)
        } else if let flight {
            DockPanel.drop(flight)
        }
        stopObserving()
        if let occlusion { NotificationCenter.default.removeObserver(occlusion) }
        window.orderOut(nil)
        window.close()
    }
}

/// The agent's name next to its resting cursor while the user's pointer is over it (`CursorView` draws the cursor).
struct OverlayView: View {
    @Bindable var model: OverlayModel

    var body: some View {
        ZStack(alignment: .topLeading) {
            if model.showCursor, model.hover, let c = model.cursor {
                AgentCursor.nameTag(model.agent, Theme.agentColor(model.agent))
                    .offset(x: c.x - AgentCursor.pad + AgentCursor.length, y: c.y - AgentCursor.pad + AgentCursor.length)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .allowsHitTesting(false)
    }
}

/// An agent's cursor: the AnyCU Cursor in the agent's colour, a little see-through so
/// it reads as not the user's own. Its tip is `pad` in from the view's top left. The
/// agent's name shows only while the user's pointer is over it (`named`).
struct AgentCursor: View {
    static let pad: CGFloat = 4
    static let length: CGFloat = 22
    /// The white edge: the length / φ⁵ (1.98), in whole points.
    static let edge: CGFloat = (length * BrandPath.fifth).rounded()
    let name: String
    let color: Color
    var named = false
    /// Dimmed while it waits, as on a real window; the name stays readable.
    var paused = false

    var body: some View {
        let path = Path(BrandPath.cursor(tip: CGPoint(x: Self.pad, y: Self.pad), length: Self.length))
        ZStack(alignment: .topLeading) {
            path.fill(color)
                .overlay(path.stroke(.white, style: StrokeStyle(lineWidth: Self.edge, lineJoin: .round)))
                .compositingGroup()
                .shadow(color: .black.opacity(0.3), radius: 2, y: 1)
                .opacity(Double(paused ? CursorMotion.pausedOpacity : CursorMotion.opacity))
            if named {
                Self.nameTag(name, color).offset(x: Self.length, y: Self.length)
            }
        }
        .frame(width: Self.length + Self.pad * 2, height: Self.length + Self.pad * 2, alignment: .topLeading)
        .accessibilityLabel("\(name)'s cursor")
    }

    static func nameTag(_ name: String, _ color: Color) -> some View {
        Text(name)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(.white)
            .padding(.horizontal, 7).padding(.vertical, 3)
            .background(color, in: .capsule)
            .fixedSize()
    }
}

/// The agent's cursor on its window, drawn with Core Animation: the render server runs each
/// move and the idle rocking, so they cost the app no CPU (the session suite's idle budget),
/// and a keyframe animation can follow a curve. Its layers are y up (a flipped geometry was drawn
/// both flipped and not, seen on screen), so points from the overlay (y down) go through `up`.
@MainActor
final class CursorView: NSView {
    private let shape = CAShapeLayer()
    /// Shown at a point (the next point glides there; before it, it appears).
    private(set) var placed = false
    /// When the running move (and press) ends: the rocking starts a little after it.
    private var settled: CFTimeInterval = 0
    var paused = false {
        didSet { if paused != oldValue { rest() } }
    }
    var agent = "" {
        didSet {
            guard agent != oldValue else { return }
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            shape.fillColor = NSColor(Theme.agentColor(agent)).cgColor
            CATransaction.commit()
            setAccessibilityLabel("\(agent)'s cursor")
        }
    }

    init() {
        super.init(frame: .zero)
        let root = CALayer()  // layer-hosting: the tree is ours
        layer = root
        wantsLayer = true
        var flip = CGAffineTransform(scaleX: 1, y: -1)
        let path = BrandPath.cursor(tip: .zero, length: AgentCursor.length).copy(using: &flip)!
        let b = path.boundingBoxOfPath
        shape.path = path
        shape.bounds = b
        shape.anchorPoint = CGPoint(x: -b.minX / b.width, y: -b.minY / b.height)  // the tip
        shape.strokeColor = .white
        shape.lineWidth = AgentCursor.edge
        shape.lineJoin = .round
        shape.shadowColor = .black
        shape.shadowOpacity = 0.3
        shape.shadowRadius = 2
        shape.shadowOffset = CGSize(width: 0, height: -1)
        shape.shadowPath = path
        shape.opacity = CursorMotion.opacity
        shape.isHidden = true
        root.addSublayer(shape)
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func setFrameSize(_ newSize: NSSize) {
        let grew = newSize.height - frame.height
        super.setFrameSize(newSize)
        // The cursor keeps its place from the window's top. shortcut: a move in flight ends at the
        // old place and then jumps; fine while targets rarely resize mid-move.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        shape.position.y += grew
        CATransaction.commit()
    }

    /// A point of the overlay (y down) in the layers' space (y up).
    private func up(_ p: CGPoint) -> CGPoint { CGPoint(x: p.x, y: bounds.height - p.y) }

    private var reduceMotion: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }
    private var now: CFTimeInterval { shape.convertTime(CACurrentMediaTime(), from: nil) }

    private func place(_ p: CGPoint) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        shape.position = p
        shape.isHidden = false
        CATransaction.commit()
    }

    /// Where the cursor is drawn now, for its flight home: its tip on screen, its turn and opacity.
    var shown: (tip: CGPoint, turn: CGFloat, opacity: Float)? {
        guard placed, let w = window else { return nil }
        let s = shape.presentation() ?? shape
        guard !s.isHidden else { return nil }
        return (w.convertPoint(toScreen: convert(s.position, to: nil)),
                s.value(forKeyPath: "transform.rotation.z") as? CGFloat ?? 0, s.opacity)
    }

    /// No path: the cursor fades (and grows) in at `p`; not `animated`: it is just there (a flight landed).
    func appear(at p: CGPoint, animated: Bool = true) {
        placed = true
        shape.removeAllAnimations()
        place(up(p))
        settled = now
        guard animated else { return rest() }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0
        fade.toValue = paused ? CursorMotion.pausedOpacity : CursorMotion.opacity
        fade.duration = CursorMotion.appear
        shape.add(fade, forKey: "appear")
        if !reduceMotion {
            let grow = CABasicAnimation(keyPath: "transform.scale")
            grow.fromValue = CursorMotion.appearScale
            grow.toValue = 1
            grow.duration = CursorMotion.appear
            shape.add(grow, forKey: "grow")
        }
        settled += CursorMotion.appear
        rest()
    }

    /// Glides from where the cursor is now (also mid-flight; `start` when it was only just placed there)
    /// to `p` along a curve, then plays `gesture` there (`Overlay.gesture`).
    func move(to target: CGPoint, travelMs: UInt32, gesture: String?, from start: CGPoint? = nil) {
        let p = up(target)
        let from = start.map(up) ?? (shape.presentation() ?? shape).position
        let v = CGVector(dx: p.x - from.x, dy: p.y - from.y), d = hypot(v.dx, v.dy)
        guard d >= 0.5 || gesture != nil else { return }
        let turned = (shape.presentation()?.value(forKeyPath: "transform.rotation.z") as? CGFloat) ?? 0
        shape.removeAllAnimations()
        place(p)
        if abs(turned) > 0.01 {
            // Caught mid-rock: turn back upright instead of snapping.
            let back = CABasicAnimation(keyPath: "transform.rotation.z")
            back.fromValue = turned
            back.toValue = 0
            back.duration = CursorMotion.unrock
            shape.add(back, forKey: "unrock")
        }
        var duration: CFTimeInterval = 0
        if reduceMotion {
            let fade = CATransition()
            fade.type = .fade
            fade.duration = CursorMotion.fade
            layer?.add(fade, forKey: "fade")
        } else if d >= 0.5 {
            duration = travelMs > 0 ? CFTimeInterval(travelMs) / 1000 : CursorMotion.travel(d)
        }
        if duration > 0 {
            let path = CAKeyframeAnimation(keyPath: "position")
            path.path = curve(from, p, v, d)
            path.duration = duration
            path.timingFunction = CursorMotion.timing
            shape.add(path, forKey: "move")
            if CursorMotion.hop.contains(d) {
                let c = v.dx / d, s = v.dy / d
                // Additive on a resting transform: lean toward the travel (clockwise going right), stretch
                // along it, back by the end.
                for (key, peak) in [("transform.rotation.z", -CursorMotion.lean * c),
                                    ("transform.scale.x", CursorMotion.stretch * c * c - CursorMotion.squash * s * s),
                                    ("transform.scale.y", CursorMotion.stretch * s * s - CursorMotion.squash * c * c)] {
                    let a = CAKeyframeAnimation(keyPath: key)
                    a.values = [0, peak, 0]
                    a.keyTimes = [0, 0.35, 1]
                    a.isAdditive = true
                    a.duration = duration
                    shape.add(a, forKey: key)
                }
            }
        }
        settled = now + duration
        if let gesture, !reduceMotion { settled += play(gesture, at: settled) }
        rest()
    }

    /// A click presses once, a double click twice, a right click with a turn to the right, a held
    /// click stays down for its time; a scroll nudges the cursor the way it scrolls. Returns how long it takes.
    private func play(_ gesture: String, at begin: CFTimeInterval) -> CFTimeInterval {
        let down = CursorMotion.pressScale, t = CursorMotion.press
        let a = CAKeyframeAnimation(keyPath: "transform.scale")
        a.beginTime = begin
        switch gesture {
        case "click", "right":
            a.values = [1, down, 1]
            a.duration = t
            if gesture == "right" {
                let turn = CAKeyframeAnimation(keyPath: "transform.rotation.z")
                turn.values = [0, -CursorMotion.rightTurn, 0]  // clockwise (the layers are y up)
                turn.isAdditive = true
                turn.beginTime = begin
                turn.duration = t
                shape.add(turn, forKey: "turn")
            }
        case "double":
            a.values = [1, down, 1, down, 1]
            a.duration = 2 * t
        case _ where gesture.hasPrefix("hold:"):
            let held = (Double(gesture.dropFirst(5)) ?? 0) / 1000
            a.values = [1, down, down, 1]
            a.duration = t + held
            a.keyTimes = [0, NSNumber(value: t / 2 / a.duration), NSNumber(value: 1 - t / 2 / a.duration), 1]
        default:
            let n = CursorMotion.nudge
            guard let v = ["up": CGPoint(x: 0, y: n), "down": CGPoint(x: 0, y: -n), "left": CGPoint(x: -n, y: 0),
                           "right": CGPoint(x: n, y: 0)][String(gesture.dropFirst(7))] else { return 0 }
            let slide = CAKeyframeAnimation(keyPath: "position")
            slide.values = [CGPoint.zero, v, CGPoint.zero].map { NSValue(point: $0) }
            slide.keyTimes = [0, 0.4, 1]
            slide.isAdditive = true
            slide.beginTime = begin
            slide.duration = CursorMotion.nudgeTime
            slide.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            shape.add(slide, forKey: "nudge")
            return slide.duration
        }
        shape.add(a, forKey: "press")
        return a.duration
    }

    var idle = CursorIdle.float {
        didSet { if idle != oldValue { rest() } }
    }
    private var glow: CGColor?
    private var breathes = true
    private var outline: CGPath?

    /// The glow around the cursor in `color` (nil: none, the plain soft shadow), breathing or still.
    func setGlow(_ color: CGColor?, breathes b: Bool) {
        guard color != glow || b != breathes else { return }
        glow = color
        breathes = b
        if outline == nil, let p = shape.path {
            // The cursor a little wider all round, so the glow shows past its white edge.
            let m = CGMutablePath()
            m.addPath(p)
            m.addPath(p.copy(strokingWithWidth: 2 * CursorMotion.glowSpread, lineCap: .round, lineJoin: .round, miterLimit: 1))
            outline = m
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        shape.shadowColor = color ?? .black
        shape.shadowOpacity = color == nil ? 0.3 : CursorMotion.glowOpacity
        shape.shadowRadius = color == nil ? 2 : CursorMotion.glowRadius
        shape.shadowOffset = color == nil ? CGSize(width: 0, height: -1) : .zero
        shape.shadowPath = color == nil ? shape.path : outline
        CATransaction.commit()
        rest()
    }

    /// The curve from `a` to `b`: bent up on screen, or down when up would leave the window, else straight.
    private func curve(_ a: CGPoint, _ b: CGPoint, _ v: CGVector, _ d: CGFloat) -> CGPath {
        var n = CGVector(dx: v.dy / d, dy: -v.dx / d)
        if n.dy < 0 { n = CGVector(dx: -n.dx, dy: -n.dy) }  // up on screen
        let bend = d < CursorMotion.straight ? 0 : min(CursorMotion.bend * d, CursorMotion.maxBend)
        let room = bounds.insetBy(dx: CursorMotion.margin, dy: CursorMotion.margin)
        let controls = { (k: CGFloat) in
            (CGPoint(x: a.x + CursorMotion.startHandle * v.dx + k * n.dx, y: a.y + CursorMotion.startHandle * v.dy + k * n.dy),
             CGPoint(x: b.x - CursorMotion.endHandle * v.dx + CursorMotion.endBend * k * n.dx,
                     y: b.y - CursorMotion.endHandle * v.dy + CursorMotion.endBend * k * n.dy))
        }
        let (c1, c2) = [bend, -bend].map(controls).first { room.contains($0.0) && room.contains($0.1) } ?? controls(0)
        let path = CGMutablePath()
        path.move(to: a)
        path.addCurve(to: b, control1: c1, control2: c2)
        return path
    }

    /// The resting look: paused is dimmer and still; otherwise it rocks while the agent waits, once the move is over.
    private func rest() {
        for key in ["rock", "float"] { shape.removeAnimation(forKey: key) }
        shape.removeAnimation(forKey: "breathe")
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        shape.opacity = paused ? CursorMotion.pausedOpacity : CursorMotion.opacity
        CATransaction.commit()
        guard placed, !paused, !reduceMotion else { return }
        if glow != nil, breathes {
            let b = CABasicAnimation(keyPath: "shadowOpacity")
            b.fromValue = CursorMotion.glowOpacity
            b.toValue = CursorMotion.glowLow
            b.duration = CursorMotion.breath / 2
            b.autoreverses = true
            b.repeatCount = .infinity
            b.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            shape.add(b, forKey: "breathe")
        }
        let begin = max(settled, now) + CursorMotion.rockDelay
        if idle == .still { return }
        if idle == .float {
            let f = CABasicAnimation(keyPath: "position.y")
            f.fromValue = 0
            f.toValue = CursorMotion.float  // up: the layers are y up
            f.isAdditive = true
            f.beginTime = begin
            f.duration = CursorMotion.floatPeriod / 2
            f.autoreverses = true
            f.repeatCount = .infinity
            f.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            shape.add(f, forKey: "float")
            return
        }
        let a = CAKeyframeAnimation(keyPath: "transform.rotation.z")
        a.values = [0, 0, CursorMotion.rock, CursorMotion.rock, 0]
        a.keyTimes = CursorMotion.rockTimes
        let still = CAMediaTimingFunction(name: .linear), turn = CAMediaTimingFunction(name: .easeInEaseOut)
        a.timingFunctions = [still, turn, still, turn]
        a.beginTime = begin
        a.duration = CursorMotion.rockPeriod
        a.repeatCount = .infinity
        shape.add(a, forKey: "rock")
    }
}
