import AppKit
import SwiftUI

/// The floating Preview of what agents are doing, driven by tasks (runtime/src/tasks.rs).
///
/// - One agent: the app's window itself, live, shaped like it and resizing smoothly when it
///   changes, with a few small controls on top (like Codex's preview).
/// - Minimized ("pill"): a tab at the screen's right edge with the apps agents work in, or
///   nothing at all (Settings); a click on the tab brings the window back.
/// - Two or more agents: a deck of cards. Tasks waiting on an approval come to the front.
/// - Every pending approval shows: on its task's front card, or as a card of its own under
///   it (a second approval of a task, one on a card further back, or one whose task isn't
///   listed any more).
/// - When a task ends: the app's icon with a check for a moment, then the preview goes away,
///   which also stops the capture (and the system's sharing indicator).
///
/// Drag anywhere on it to move it; the position is kept across tasks and launches. × hides it
/// for the current task only; Settings → Preview picks when it appears (always, only for an
/// approval, or never: then approvals show as a card without the live window).
@MainActor
final class PreviewController {
    static let shared = PreviewController()

    enum Mode: String { case hidden, window, pill, deck }

    private var panel: PreviewPanel?
    private(set) var mode: Mode = .hidden
    /// Tasks the user hid with ×: hidden until the task ends.
    private var closedTasks: Set<String> = []
    /// The size the content wants (the panel animates to it).
    private var wanted: CGSize = .zero
    let model = PreviewModel()

    private var core: Core { Core.shared }
    private var prefs: Settings.Preview? { core.settings?.preview }

    // MARK: - Inputs

    func tasksChanged() { update() }
    func approvalsChanged() { update() }
    func targetsChanged() { update() }
    func settingsChanged() { update() }
    func runsChanged() { update() }

    /// Menu bar "Show preview": shows hidden tasks again.
    func show() {
        closedTasks.removeAll()
        if style == .pill { core.update { $0.preview.style = .window } }
        update(force: true)
    }

    /// × on the preview: hidden for the tasks shown now (they come back with the next task).
    func close() {
        closedTasks.formUnion(model.tasks.map(\.id))
        update()
    }

    func setStyle(_ style: PreviewStyle) {
        core.update { $0.preview.style = style }
        update()
    }

    // MARK: - State

    private func approval(for t: TaskInfo) -> ApprovalInfo? {
        core.approvals.first { t.runs.contains($0.run) }
    }

    /// How high an approval's card is at that width (`compact`: under an open deck): measured, so what the user allows is never cut.
    static func approvalHeight(_ a: ApprovalInfo, width: CGFloat, compact: Bool = false) -> CGFloat {
        let key = Measured(approval: a, width: width, compact: compact)
        if let known = measured[key] { return known }
        let card = ApprovalCard(approval: a, compact: compact).frame(width: width).fixedSize(horizontal: false, vertical: true)
        let height = NSHostingView(rootView: card).fittingSize.height.rounded(.up)
        if measured.count > 50 { measured = [:] }
        measured[key] = height
        return height
    }

    private struct Measured: Hashable { let approval: ApprovalInfo, width: CGFloat, compact: Bool }
    private static var measured: [Measured: CGFloat] = [:]

    /// The deck's panel for a width of the preview, with the other approvals' cards under it.
    static func deckSize(_ model: PreviewModel, width w: CGFloat, open: Bool, loose: [ApprovalInfo]) -> CGSize {
        let list = model.deck, open = open && list.count > 1
        let height = LaunchRules.deckHeight(w, cards: list.count, open: open ? openHeight(list, width: w, live: model.live) : nil, live: model.live,
                                            approval: model.frontApproval.map { approvalHeight($0, width: open ? w : w - 16, compact: open) })
        return CGSize(width: w + 24, height: height + looseHeight(loose, width: w + 24))
    }

    /// How high the cards of an open deck lie: two rows fill the deck; two cards in one row are both as high as the
    /// higher one needs, whatever their windows' shapes.
    static func openHeight(_ list: [TaskInfo], width w: CGFloat, live: Bool) -> CGFloat {
        let room = LaunchRules.deckHeight(w) - 52  // (the deck's padding, its header and the space under that)
        guard list.count == 2 else { return room }
        return min(room, list.map { TaskCard(task: $0, open: (w - 8) / 2, live: live).height }.max() ?? room)
    }

    private static func looseHeight(_ loose: [ApprovalInfo], width: CGFloat) -> CGFloat {
        loose.map { 8 + LooseApproval.nameHeight + approvalHeight($0, width: width) }.reduce(0, +)
    }

    private var style: PreviewStyle { prefs?.style ?? .window }

    /// How many times the preview was updated (dev hooks report it: a loop shows up here).
    private(set) var updates = 0

    func update(force: Bool = false) {
        updates += 1
        let tasks = core.tasks
        closedTasks.formIntersection(tasks.map(\.id))
        let show = prefs?.show ?? .always
        watchObserving()
        let hide = prefs?.hide_when_watching ?? true
        // In an app's full-screen Space nothing shows but an approval.
        let fullScreen = (prefs?.hide_in_full_screen ?? true) && WindowGroups.fullScreenWindow(in: WindowGroups.onScreen()) != nil
        let nowWatched = Set(tasks.filter { hide && isWatched($0) }.map(\.id))
        var shown = tasks.filter { t in
            let asks = approval(for: t) != nil
            if asks { return true }  // an approval always shows (it would decline by itself)
            if show != .always || closedTasks.contains(t.id) || nowWatched.contains(t.id) || fullScreen { return false }
            return true
        }
        watched = nowWatched
        watchTimer(tasks)
        // A task that ends while hidden is not brought back just to show its end state.
        let wasShown = Set(model.tasks.map(\.id))
        shown = shown.filter { $0.state != .done || wasShown.contains($0.id) || force }
        model.tasks = shown
        model.live = show != .never
        // An approval shows even when its run is in no listed task (say the turn ended while a
        // parallel call waits on it): it would otherwise decline by itself, unseen.
        let asking = !core.approvals.isEmpty
        let newMode: Mode
        if shown.isEmpty && !asking {
            newMode = .hidden
        } else if style == .pill && !asking {
            // Minimized stays minimized, with several agents too.
            newMode = prefs?.minimized_hidden == true ? .hidden : .pill
        } else if shown.count >= 2 {
            newMode = .deck
        } else {
            newMode = .window
        }
        apply(newMode)
        refreshStreams()
        // After the streams: the hub is not observed, so the live view redraws on this.
        model.tick += 1
        DevHooks.shared.report()
    }

    // MARK: - Watching

    /// Tasks whose window the user is in (or whose tab they are on): the preview would only repeat it.
    private(set) var watched: Set<String> = []
    private var watchObserved = false
    private var watchTick: Timer?

    private func isWatched(_ t: TaskInfo) -> Bool {
        guard let app = NSWorkspace.shared.frontmostApplication else { return false }
        if let wid = windowID(of: t) {
            // The app's front normal window (a pop-up counts as the window it sits on), and really
            // on screen: a parked sliver is not it.
            let all = WindowGroups.onScreen()
            let own = all.filter { $0.pid == app.processIdentifier && $0.layer == 0 }
            guard let i = LaunchRules.frontWindow(own.map(\.bounds)), WindowGroups.host(of: own[i].id) == wid else { return false }
            return WindowGroups.mostlyOnScreen(WindowGroups.bounds(of: wid) ?? own[i].bounds)
        }
        return tabPicture(of: t)?.showing == true && t.bundle_id == app.bundleIdentifier
    }

    /// Changes of the front app or Space re-check at once; no timer runs for them.
    private func watchObserving() {
        guard !watchObserved else { return }
        watchObserved = true
        let ws = NSWorkspace.shared.notificationCenter
        for n in [NSWorkspace.didActivateApplicationNotification, NSWorkspace.activeSpaceDidChangeNotification] {
            ws.addObserver(forName: n, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { PreviewController.shared.update() }
                // The window list may still show the old Space when this arrives: look once more.
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
                    MainActor.assumeIsolated { PreviewController.shared.update() }
                }
            }
        }
    }

    /// While the front app is a task's app, the user may switch between its windows: poll
    /// for that (half a second), and update only when the watched set changed.
    private func watchTimer(_ tasks: [TaskInfo]) {
        let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let inTaskApp = (prefs?.hide_when_watching ?? true) && tasks.contains { t in
            windowID(of: t).flatMap(WindowGroups.pid(of:)) == pid
        }
        guard inTaskApp else {
            watchTick?.invalidate()
            watchTick = nil
            return
        }
        guard watchTick == nil else { return }
        watchTick = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in
            MainActor.assumeIsolated {
                let p = PreviewController.shared
                let now = Set(p.core.tasks.filter { p.isWatched($0) }.map(\.id))
                if now != p.watched { p.update() }
            }
        }
    }

    private func apply(_ m: Mode) {
        let changed = m != mode
        mode = m
        model.mode = m
        guard m != .hidden else {
            if changed { panel?.orderOut(nil) }
            return
        }
        ensurePanel()
        let size = contentSize()
        let animate = panel?.isVisible == true
        if size != wanted || changed || panel?.isVisible != true {
            wanted = size
            place(size: size, animated: animate)
        }
        panel?.orderFrontRegardless()
    }

    /// The task the onboarding shows live on its stage, besides (or without) the floating preview.
    private var stage: TaskInfo?

    func setStage(_ t: TaskInfo?) {
        guard t != stage else { return }
        stage = t
        refreshStreams()
        model.tick += 1
    }

    /// The size of what a task's live picture shows, nil while nothing is known.
    func pictureSize(of t: TaskInfo) -> CGSize? { shownFrame(of: t)?.size ?? tabPicture(of: t)?.image.size }

    /// Streams only for the tasks drawn (the single window, the deck's cards, the onboarding's stage) that are
    /// still working, while shown live, and never for a window whose sharing the user stopped
    /// during that task. A task that ended keeps its last frame for the end state without
    /// capturing.
    func refreshStreams() {
        let hub = StreamHub.shared
        hub.forgetUserStops(keeping: Set(core.tasks.map(\.id)))
        var drawn = switch mode {
        case .deck: model.deck
        case .window: Array(model.tasks.prefix(1))
        case .hidden, .pill: [TaskInfo]()
        }
        if let stage { drawn.append(stage) }
        guard !drawn.isEmpty, model.live else {
            hub.stopAll()
            return
        }
        let fps = Int(prefs?.fps ?? 30)
        var capture = Set<UInt32>(), freeze = Set<UInt32>()
        for t in drawn {
            guard let wid = windowID(of: t) else { continue }
            if t.state == .done || hub.stoppedByUser(wid, task: t.id) {
                freeze.insert(wid)
            } else {
                capture.insert(wid)
            }
        }
        for wid in capture { _ = hub.stream(for: wid, fps: fps) }
        hub.retain(only: capture, freeze: freeze)
    }

    /// The window shown for a task: the agent's window, or, when that is a pop-up an app
    /// draws as a window of its own (Chrome's dialogs, find bar), the window it sits on
    /// (`WindowGroups`).
    func windowID(of t: TaskInfo) -> UInt32? {
        if let w = target(of: t)?.window_id, w != 0 { return WindowGroups.host(of: w) }
        if let w = t.window_id, w != 0 { return WindowGroups.host(of: w) }
        return nil
    }

    /// The frame of the window shown for a task (see `windowID(of:)`).
    func shownFrame(of t: TaskInfo) -> CGRect? {
        guard let target = target(of: t) else { return nil }
        let host = WindowGroups.host(of: target.window_id)
        if host != target.window_id, let b = WindowGroups.bounds(of: host) { return b }
        return target.frame.cg
    }

    /// Where a task's live window is drawn on screen (Cocoa), when the preview shows just that one.
    /// shortcut: not in the deck or the pill, there a covered window's cursor flies to the window; add those if it matters.
    func liveRect(of id: String) -> CGRect? {
        guard mode == .window, model.live, let t = model.tasks.first, t.id == id, let f = panel?.frame, panel?.isVisible == true else { return nil }
        let h = min(videoSize(for: t).height, f.height)
        return CGRect(x: f.minX, y: f.maxY - h, width: f.width, height: h)
    }

    /// A click on a task's preview: its window (or its browser tab) comes to the front.
    func reveal(_ t: TaskInfo) {
        var cmd: [String: Any] = ["cmd": "show_task", "id": t.id]
        if let wid = windowID(of: t), let pid = WindowGroups.pid(of: wid) {
            cmd["pid"] = Int(pid)
            cmd["window"] = Int(wid)
        }
        _ = core.command(cmd)
        // The click was on our panel, which takes no focus: hand the front over as the app in front would.
        if let pid = cmd["pid"] as? Int, let app = NSRunningApplication(processIdentifier: pid_t(pid)) {
            NSApp.yieldActivation(to: app)
            app.activate()
        }
    }

    func target(of t: TaskInfo) -> TargetEvent? {
        t.runs.reversed().compactMap { core.targets[$0] }.first
    }

    /// The picture of the browser tab a task works in, when that tab is not showing (so
    /// there is no window to capture): the runtime keeps the latest one for each run.
    func tabPicture(of t: TaskInfo) -> (image: NSImage, point: CGPoint?, showing: Bool)? {
        t.runs.reversed().compactMap { tabShots[$0] }.first
    }

    /// The runtime kept a new picture for this run: fetch it and redraw only the preview.
    func tabPictureChanged(_ run: String) {
        let r = core.command(["cmd": "tab_picture", "run": run])
        guard let b64 = r["jpeg"] as? String,
              let data = Data(base64Encoded: b64), let img = NSImage(data: data) else { return }
        // Where the agent's pointer is, as a share of the picture's width and height.
        let at = (r["point"] as? [Double]).flatMap { $0.count == 2 ? CGPoint(x: $0[0], y: $0[1]) : nil }
        let sized = tabShots[run]?.image.size == img.size
        let was = tabShots[run]?.showing
        // The onboarding's stage keeps its task's last picture after the run is gone.
        tabShots = tabShots.filter { id, _ in core.runs.contains { $0.id == id } || stage?.runs.contains(id) == true }
        tabShots[run] = (img, at, r["showing"] as? Bool ?? false)
        // The first picture (or a new shape) changes the preview's size; later ones only redraw.
        if sized && was == tabShots[run]?.showing { model.tick += 1 } else { update() }
    }

    var tabShots: [String: (image: NSImage, point: CGPoint?, showing: Bool)] = [:]

    /// The last window shape seen per agent: a new task starts in that shape instead of a
    /// placeholder (agents usually go on in the same window), then follows the real one.
    private var lastShape: [String: CGRect] = [:]

    // MARK: - Size and place

    /// The live window's shape, fitted in a box set by Settings → Preview → width.
    func videoSize(for t: TaskInfo) -> CGSize {
        let w = CGFloat(prefs?.width ?? 320)
        let box = CGSize(width: w + 40, height: w * 0.95)
        var frame = shownFrame(of: t)
        if frame == nil, let p = tabPicture(of: t) { frame = CGRect(origin: .zero, size: p.image.size) }
        if let f = frame, f.width > 10 { lastShape[t.agent] = f } else { frame = lastShape[t.agent] }
        guard let f = frame, f.width > 10, f.height > 10 else {
            return CGSize(width: box.width, height: box.width * 0.62)
        }
        // The hover bar is 178 pt wide: a narrow window is shown a little larger (up to a quarter
        // taller than the box) rather than with strips beside it.
        let s = min(max(min(box.width / f.width, box.height / f.height), 180 / f.width), box.height * 1.25 / f.height)
        return CGSize(width: max(180, (f.width * s).rounded()), height: max(110, (f.height * s).rounded()))
    }

    private func contentSize() -> CGSize {
        switch mode {
        case .hidden: return .zero
        case .pill: return CGSize(width: EdgeTab.width, height: EdgeTab.height(model.tasks.count))
        case .deck:
            return Self.deckSize(model, width: CGFloat(prefs?.width ?? 320), open: model.fanned, loose: model.loose)
        case .window:
            var s: CGSize
            if let t = model.tasks.first {
                s = model.live ? videoSize(for: t) : CGSize(width: 300, height: 56)
            } else {
                // Only approvals whose task isn't listed: no spacing above the first.
                s = CGSize(width: 300, height: -8)
            }
            if model.frontApproval != nil || !model.loose.isEmpty { s.width = max(s.width, 300) }
            s.height += Self.looseHeight(model.loose, width: s.width) + (model.frontApproval.map { 8 + Self.approvalHeight($0, width: s.width) } ?? 0)
            return s
        }
    }

    /// Opens or closes the deck. With an approval the two need different heights; a lower one waits for the double-click
    /// time, so the second click of a double click on Review never lands in the app below.
    func fan(_ open: Bool) {
        model.fanned = open
        guard mode == .deck else { return }
        guard contentSize().height < wanted.height else { return apply(.deck) }
        DispatchQueue.main.asyncAfter(deadline: .now() + NSEvent.doubleClickInterval) {
            MainActor.assumeIsolated { if self.mode == .deck { self.apply(.deck) } }
        }
    }

    /// The pointer left the open deck. While an approval waits, the closed deck has a yes and can be higher: it closes
    /// only once the pointer is off the place it will take, so no yes comes up under a click meant for what lies there.
    func pointerLeft(_ again: Bool = false) {
        guard model.fanned else { return }
        let p = NSEvent.mouseLocation
        if again, panelFrame?.contains(p) == true { return }  // back on the deck: its next leaving counts
        if !core.approvals.isEmpty, let now = home ?? panel?.frame {
            let size = Self.deckSize(model, width: CGFloat(prefs?.width ?? 320), open: false, loose: model.loose)
            if PreviewPosition.clamp(PreviewPosition.resize(now, to: size)).contains(p) {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { MainActor.assumeIsolated { self.pointerLeft(true) } }
                return
            }
        }
        fan(false)
    }

    private func ensurePanel() {
        guard panel == nil else { return }
        let p = PreviewPanel()
        let host = NSHostingView(rootView: PreviewRoot(model: model))
        host.sizingOptions = []
        p.contentView = host
        p.onDragEnd = { frame in
            MainActor.assumeIsolated { PreviewController.shared.dragEnded(at: frame) }
        }
        p.onRelease = {
            MainActor.assumeIsolated { PreviewController.shared.dragEnded() }
        }
        panel = p
    }

    /// Keeps the edge nearest the screen's side fixed while the size changes, so a preview
    /// in the top-right corner grows left and down.
    private func place(size s: CGSize, animated: Bool) {
        guard let panel else { return }
        // While the user presses on the preview (a drag may start any moment), resize when they
        // let go: a frame change under the press would fight the drag.
        if panel.isPressed {
            placeAfterDrag = true
            return
        }
        let frame: CGRect
        if mode == .pill {
            // The tab sits on the right edge of the screen the preview was on, at its height.
            if !docked, panel.isVisible, panel.frame.width > 0 { undocked = panel.frame }
            docked = true
            let base = undocked ?? PreviewPosition.load() ?? PreviewPosition.corner(prefs?.corner ?? .top_right, size: s)
            let vf = PreviewPosition.screen(for: base)?.visibleFrame ?? base
            frame = CGRect(x: vf.maxX - s.width, y: base.maxY - s.height, width: s.width, height: s.height)
        } else if docked {
            // Back from the tab: to where the preview was.
            docked = false
            frame = PreviewPosition.resize(undocked ?? PreviewPosition.load() ?? PreviewPosition.corner(prefs?.corner ?? .top_right, size: s), to: s)
        } else if panel.isVisible, panel.frame.width > 0 {
            frame = PreviewPosition.resize(home ?? panel.frame, to: s)
        } else if let saved = PreviewPosition.load() {
            frame = PreviewPosition.resize(saved, to: s)
        } else {
            frame = PreviewPosition.corner(prefs?.corner ?? .top_right, size: s)
        }
        if mode != .pill { home = frame }
        let fitted = PreviewPosition.clamp(frame)
        if fitted.maxY != panel.frame.maxY { model.moves += 1 }
        if animated {
            panel.frameAnimations += 1
            NSAnimationContext.runAnimationGroup({ ctx in
                ctx.duration = 0.25
                ctx.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
                panel.animator().setFrame(fitted, display: true)
            }, completionHandler: {
                MainActor.assumeIsolated {
                    panel.frameAnimations = max(0, panel.frameAnimations - 1)
                    panel.invalidateShadow()
                }
            })
        } else {
            panel.setFrame(fitted, display: true)
        }
        // A clear window's shadow is cut from what it last drew: redo it once the new size is drawn,
        // or the old outline stays beside the preview (seen 2026-12-21).
        DispatchQueue.main.async { panel.invalidateShadow() }
    }

    private var placeAfterDrag = false
    /// Where the preview would be if the screen had room below it: one that had to grow upwards goes back down when it shrinks.
    private var home: CGRect?
    /// The panel shows the edge tab; `undocked` is where the preview was before (it goes back there).
    private var docked = false
    private var undocked: CGRect?

    /// The user dropped the preview at `frame`: that place is kept. The tab only slides
    /// along its edge: it keeps the height it was dropped at and goes back to the edge.
    func dragEnded(at frame: CGRect) {
        if mode == .pill {
            var b = undocked ?? frame
            b.origin.y = frame.maxY - b.height
            undocked = b
            placeAfterDrag = true
        } else {
            PreviewPosition.save(frame)
            home = frame
        }
        dragEnded()
    }

    /// The user picked a card in the deck: the deck's order changes, so its streams do too
    /// (the newly drawn card starts capturing, the one dropped from the deck stops).
    func select(_ id: String) {
        model.selected = (id, model.tasks.contains { $0.id == id && $0.state == .done })
        update()
    }

    /// The user let go of the preview: apply a size change that came during the press.
    func dragEnded() {
        guard placeAfterDrag, mode != .hidden else { placeAfterDrag = false; return }
        placeAfterDrag = false
        place(size: wanted, animated: true)
    }

    /// Dev hooks: move the preview as a drag would (same code path as a real drag end).
    func devDrag(dx: CGFloat, dy: CGFloat) {
        guard let panel else { return }
        panel.setFrameOrigin(NSPoint(x: panel.frame.minX + dx, y: panel.frame.minY + dy))
        panel.onDragEnd?(panel.frame)
    }

    var panelFrame: CGRect? { panel?.isVisible == true ? panel?.frame : nil }
}

/// Where the preview was left, in screen coordinates (kept in the app's defaults).
enum PreviewPosition {
    private static let key = "PreviewFrame"

    static func save(_ f: CGRect) {
        UserDefaults.standard.set([f.minX, f.minY, f.width, f.height], forKey: key)
    }

    static func load() -> CGRect? {
        guard let a = UserDefaults.standard.array(forKey: key) as? [Double], a.count == 4 else { return nil }
        let f = CGRect(x: a[0], y: a[1], width: a[2], height: a[3])
        // Only while that place is still on a screen.
        return NSScreen.screens.contains { $0.visibleFrame.intersects(f) } ? f : nil
    }

    static func screen(for f: CGRect) -> NSScreen? {
        NSScreen.screens.first { $0.frame.contains(CGPoint(x: f.midX, y: f.midY)) }
            ?? NSScreen.screens.max { $0.visibleFrame.intersection(f).width < $1.visibleFrame.intersection(f).width }
            ?? NSScreen.main
    }

    /// `f` resized to `s`: the top edge stays, and the side nearer the screen's edge stays.
    static func resize(_ f: CGRect, to s: CGSize) -> CGRect {
        let vf = screen(for: f)?.visibleFrame ?? f
        let right = f.midX > vf.midX
        let x = right ? f.maxX - s.width : f.minX
        return CGRect(x: x, y: f.maxY - s.height, width: s.width, height: s.height)
    }

    static func corner(_ c: Corner, size s: CGSize) -> CGRect {
        let vf = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame ?? .zero
        let m: CGFloat = 14
        var o = CGPoint(x: vf.maxX - s.width - m, y: vf.maxY - s.height - m)
        switch c {
        case .top_right: break
        case .top_left: o.x = vf.minX + m
        case .bottom_right: o.y = vf.minY + m
        case .bottom_left: o = CGPoint(x: vf.minX + m, y: vf.minY + m)
        }
        return CGRect(origin: o, size: s)
    }

    /// Keeps the whole preview on its screen.
    static func clamp(_ f: CGRect) -> CGRect {
        guard let vf = screen(for: f)?.visibleFrame else { return f }
        var r = f
        r.origin.x = min(max(r.minX, vf.minX), vf.maxX - r.width)
        r.origin.y = min(max(r.minY, vf.minY), vf.maxY - r.height)
        return r
    }
}

/// Non-activating floating panel; clicks work without stealing focus. A press that moves
/// more than a few points drags the panel (anywhere on it, also over its video and
/// buttons), and the button under it is not pressed.
///
/// The drag moves the panel by each step of the mouse from where the panel is now (never
/// from an origin remembered at the press), so a frame change during the press can't send
/// it back. While a resize animation runs the panel doesn't follow the mouse (it would be
/// overwritten by the animation's next step); it follows again once the animation ends.
final class PreviewPanel: NSPanel {
    var onDragEnd: ((CGRect) -> Void)?
    /// Every press on the panel ended without a drag (a deferred resize may now run).
    var onRelease: (() -> Void)?
    private var downAt: NSPoint?
    private var lastMouse: NSPoint = .zero
    private var dragging = false
    /// Animated frame changes still running (`PreviewController.place`).
    var frameAnimations = 0
    /// The left button is down on the panel: a click, or a drag (now or about to start).
    var isPressed: Bool { downAt != nil && NSEvent.pressedMouseButtons & 1 != 0 }

    /// How far a drag moves the panel for one mouse step: the step itself, or nothing while
    /// a resize animation owns the frame.
    nonisolated static func dragStep(from last: NSPoint, to p: NSPoint, animating: Bool) -> CGVector? {
        animating ? nil : CGVector(dx: p.x - last.x, dy: p.y - last.y)
    }

    init() {
        super.init(
            contentRect: CGRect(x: 0, y: 0, width: 320, height: 220),
            styleMask: [.nonactivatingPanel, .borderless, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        isFloatingPanel = true
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        isMovableByWindowBackground = false
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        animationBehavior = .utilityWindow
        isReleasedWhenClosed = false
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    override func sendEvent(_ e: NSEvent) {
        switch e.type {
        case .leftMouseDown:
            downAt = NSEvent.mouseLocation
            lastMouse = NSEvent.mouseLocation
            dragging = false
            super.sendEvent(e)
        case .leftMouseDragged:
            guard let d = downAt else { return super.sendEvent(e) }
            let p = NSEvent.mouseLocation
            let dx = p.x - d.x, dy = p.y - d.y
            // A click with a small wobble is still a click (a limit of 3 pt lost clicks).
            if !dragging && hypot(dx, dy) > 6 { dragging = true }
            if dragging {
                let step = PreviewPanel.dragStep(from: lastMouse, to: p, animating: frameAnimations > 0)
                lastMouse = p
                if let step {
                    setFrameOrigin(NSPoint(x: frame.minX + step.dx, y: frame.minY + step.dy))
                }
            } else {
                super.sendEvent(e)
            }
        case .leftMouseUp:
            guard dragging else {
                super.sendEvent(e)
                let pressed = downAt != nil
                downAt = nil
                if pressed { onRelease?() }
                return
            }
            downAt = nil
            // Release the press outside the panel so no button acts on a drag.
            if let up = NSEvent.mouseEvent(with: .leftMouseUp, location: NSPoint(x: -10_000, y: -10_000),
                                          modifierFlags: e.modifierFlags, timestamp: e.timestamp,
                                          windowNumber: windowNumber, context: nil, eventNumber: e.eventNumber,
                                          clickCount: 1, pressure: 0) {
                super.sendEvent(up)
            }
            let f = PreviewPosition.clamp(frame)
            if f != frame { setFrame(f, display: true, animate: true) }
            dragging = false
            onDragEnd?(f)
        default:
            super.sendEvent(e)
        }
    }
}

@MainActor
@Observable
final class PreviewModel {
    var mode: PreviewController.Mode = .hidden
    var tasks: [TaskInfo] = []
    /// Live window video on (off with "never": approvals only).
    var live = true
    /// The card the user picked, and whether its task had ended by then (`LaunchRules.deckOrder`).
    var selected: (id: String, done: Bool)?
    /// The deck is open, its cards beside each other: from the pointer's coming until it leaves or the user presses Review.
    var fanned = false
    var tick = 0
    /// How often the panel's top edge moved on the screen: everything in it moved, which no view sees in its own window.
    var moves = 0

    private static let deckSize = 4

    /// The deck's cards, front first (at most four; `LaunchRules.deckOrder`). Only these are captured.
    var deck: [TaskInfo] {
        let approvals = Core.shared.approvals
        return LaunchRules.deckOrder(tasks, size: Self.deckSize, asking: { t in approvals.contains { t.runs.contains($0.run) } },
                                     done: { $0.state == .done }, picked: { $0.id == selected?.id }, pickedDone: selected?.done ?? false)
    }

    /// The task drawn in front: the single window, or the deck's front card.
    var front: TaskInfo? {
        switch mode {
        case .window: tasks.first
        case .deck: deck.first
        case .pill, .hidden: nil
        }
    }

    /// The user answered the deck's front card: it stays in front (as picked), so no other card slides under the pointer.
    func keepFront(_ a: ApprovalInfo) {
        if mode == .deck, let t = front, t.runs.contains(a.run) { selected = (t.id, t.state == .done) }
    }

    /// The approval drawn on the front task's card.
    var frontApproval: ApprovalInfo? {
        guard let t = front else { return nil }
        return Core.shared.approvals.first { t.runs.contains($0.run) }
    }

    /// Every other pending approval, drawn as a card of its own under the front one.
    var loose: [ApprovalInfo] {
        guard mode == .window || mode == .deck else { return [] }
        let f = frontApproval?.id
        return Core.shared.approvals.filter { $0.id != f }
    }
}

// MARK: - Views

struct PreviewRoot: View {
    @Bindable var model: PreviewModel

    var body: some View {
        VStack(spacing: 8) {
            switch model.mode {
            case .hidden: Color.clear
            case .pill: EdgeTab(tasks: model.tasks)
            case .window: if let t = model.tasks.first { SingleView(task: t, live: model.live) }
            case .deck: DeckView(model: model)
            }
            ForEach(model.loose) { a in LooseApproval(approval: a) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}

/// An approval not drawn on a task's card: says whose it is.
struct LooseApproval: View {
    let approval: ApprovalInfo
    /// The row of names and the space under it: `approvalHeight` doesn't count them.
    static let nameHeight: CGFloat = 18
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(nsImage: AppIcons.icon(approval.bundle_id)).resizable().frame(width: 14, height: 14)
                Text("\(approval.agent) · \(approval.app)").font(.system(size: 11, weight: .semibold)).lineLimit(1)
            }
            .frame(height: Self.nameHeight - 4)
            .padding(.horizontal, 4)
            ApprovalCard(approval: approval)
        }
    }
}

/// Codex-style: just the app's window, live, with small controls on top.
struct SingleView: View {
    let task: TaskInfo
    let live: Bool
    @State private var hovering = false
    private var core: Core { Core.shared }

    var body: some View {
        let approval = PreviewController.shared.model.frontApproval
        VStack(spacing: 8) {
            if live {
                ZStack(alignment: .top) {
                    LiveWindow(task: task)
                    if task.state == .done { EndState(task: task) }
                }
                // Nothing over the picture until the pointer is on it: then one glass bar. An overlay,
                // so the bar can never widen the picture (it did on a narrow window, 2026-12-21: the
                // picture slid aside and a dark strip stayed).
                .overlay(alignment: .top) {
                    if hovering {
                        TaskToolbar(task: task, bar: true)
                            .padding(.horizontal, 8).padding(.vertical, 5)
                            .glassEffect(.regular, in: .capsule)
                            .padding(6)
                            .transition(.opacity)
                    }
                }
                .clipShape(.rect(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.white.opacity(0.12), lineWidth: 0.5))
                .onHover { h in withAnimation(.easeOut(duration: 0.15)) { hovering = h } }
                // A click on the picture (not on a control) goes to the window itself.
                .contentShape(.rect)
                .onTapGesture { PreviewController.shared.reveal(task) }
                .help("Click to go to this window")
            } else {
                HStack(spacing: 8) {
                    Image(nsImage: AppIcons.icon(task.bundle_id)).resizable().frame(width: 22, height: 22)
                    Text("\(task.agent) · \(task.app ?? "…")").font(.system(size: 12, weight: .semibold)).lineLimit(1)
                    Spacer(minLength: 4)
                    TaskToolbar(task: task, prominent: true, showClose: false)
                }
                .padding(.horizontal, 12).frame(height: 56)
                .glassEffect(.regular, in: .rect(cornerRadius: 16))
            }
            if let approval { ApprovalCard(approval: approval) }
        }
    }
}

/// The live window, or its app icon while there is no picture.
struct LiveWindow: View {
    let task: TaskInfo
    private var core: Core { Core.shared }

    var body: some View {
        // Read so a new tab picture redraws this view.
        let _ = PreviewController.shared.model.tick
        ZStack {
            if let wid = PreviewController.shared.windowID(of: task), core.permissions.screen_recording,
               let s = StreamHub.shared.existing(wid) {
                Rectangle().fill(.black.opacity(0.35))
                StreamView(stream: s).id(ObjectIdentifier(s))
            } else if let picture = PreviewController.shared.tabPicture(of: task) {
                // A browser tab in the background: Chrome's own pictures of it, with the
                // agent's cursor where it last pointed.
                Image(nsImage: picture.image).resizable().aspectRatio(contentMode: .fit)
                    .overlay {
                        GeometryReader { g in
                            if let p = picture.point {
                                AgentCursor(name: task.agent, color: Theme.agentColor(task.agent))
                                    .scaleEffect(0.7, anchor: .topLeading)
                                    .offset(x: p.x * g.size.width - AgentCursor.pad * 0.7, y: p.y * g.size.height - AgentCursor.pad * 0.7)
                                    .animation(.spring(response: 0.45, dampingFraction: 0.78), value: p)
                            }
                        }
                    }
            } else {
                Color.clear.panelGlass(in: .rect(cornerRadius: 12))
                VStack(spacing: 6) {
                    Image(nsImage: AppIcons.icon(task.bundle_id)).resizable().frame(width: 40, height: 40).opacity(0.85)
                    if !core.permissions.screen_recording {
                        Text("Allow Screen Recording to see the window live").font(.caption2).foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                    }
                }.padding(8)
            }
        }
        // Rounder than the end state's glass over it (12): with the same corners its edge would show around the glass.
        .clipShape(.rect(cornerRadius: task.state == .done ? 16 : 0))
    }
}

extension TaskInfo {
    var title: String { "\(agent) in \(app ?? "an app")" }

    /// Task-level: the runtime holds the agent's later connections too (a new connection
    /// joins the task paused; a stopped task's session stays stopped).
    @MainActor var isPaused: Bool {
        let runs = Core.shared.runs(of: self)
        return paused == true || (!runs.isEmpty && runs.allSatisfy { $0.state == .paused })
    }

    /// What the dot on its chip shows.
    @MainActor var chipState: RunState {
        switch state {
        case .done: .stopped
        case _ where isPaused: .paused
        case .working: .active
        case .idle: .waiting
        }
    }
}

/// The small controls: who is working, Pause/Resume, Take over, Stop, Minimize, Close.
struct TaskToolbar: View {
    let task: TaskInfo
    var prominent = true
    var showClose = true
    /// Inside the glass bar over the live window: the mark on the left, plain buttons.
    var bar = false
    /// On a card of an open deck: only the controls, each naming its agent, and no press in the card's first moments.
    var compact = false
    var takeOver = true
    /// When these controls came to this place (as `ApprovalCard.placed`); only a compact card asks.
    @State private var placed = TimeInterval.infinity
    private var core: Core { Core.shared }

    var body: some View {
        if compact {
            HStack(spacing: 5) { controls }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global).integral } action: { _ in placed = ProcessInfo.processInfo.systemUptime }
                .onChange(of: PreviewController.shared.model.moves) { placed = ProcessInfo.processInfo.systemUptime }
        } else {
            full
        }
    }

    /// The cards slide when the deck opens, closes or changes its order: a press meant for one agent never reaches another.
    private func press(_ act: () -> Void) {
        guard !compact || LaunchRules.mayAnswer(placed: placed, now: ProcessInfo.processInfo.systemUptime, doubleClick: NSEvent.doubleClickInterval) else { return }
        act()
    }

    @ViewBuilder private var controls: some View {
        let paused = task.isPaused
        let name = task.agent
        CircleButton(symbol: paused ? "play.fill" : "pause.fill", help: (paused ? "Resume" : "Pause") + (compact ? " \(name)" : ""), glass: !bar) {
            press { paused ? core.resumeTask(task) : core.pauseTask(task) }
        }
        if takeOver {
            CircleButton(symbol: "hand.raised.fill", help: compact ? "Take over from \(name) (pauses it)" : "Take over (pauses the agent)", glass: !bar) {
                press { core.takeOverTask(task) }
            }
        }
        CircleButton(symbol: "stop.fill", help: compact ? "Stop \(name)" : "Stop this agent", tint: bar ? nil : .red, glass: !bar) {
            press { core.stopTask(task) }
        }
    }

    private var full: some View {
        HStack(spacing: 5) {
            if bar {
                BrandMark(size: 16).help(task.title)
            } else if showClose {
                AgentChip(name: task.agent, state: task.chipState)
            }
            Spacer(minLength: 4)
            if task.state != .done { controls }
            if showClose {
                CircleButton(symbol: "minus", help: "Minimize to a pill (remembered)", glass: !bar) {
                    PreviewController.shared.setStyle(.pill)
                }
                CircleButton(symbol: "xmark", help: "Hide the preview for this task (the agent keeps working)", tint: bar ? .red : nil, glass: !bar) {
                    PreviewController.shared.close()
                }
            }
        }
        .opacity(prominent ? 1 : 0.55)
        .animation(.easeOut(duration: 0.15), value: prominent)
    }
}

/// The end of a task: the app's icon with a check (or a stop sign when stopped).
struct EndState: View {
    let task: TaskInfo
    /// On a card of an open deck: the sign and the button only, the rest is help text (`narrow`: smaller still).
    var compact = false
    var narrow = false

    var body: some View {
        let icon: CGFloat = compact ? (narrow ? 28 : 36) : 52
        ZStack {
            Color.clear.panelGlass(in: .rect(cornerRadius: 12))
            VStack(spacing: compact ? 6 : 8) {
                ZStack(alignment: .bottomTrailing) {
                    Image(nsImage: AppIcons.icon(task.bundle_id)).resizable().frame(width: icon, height: icon)
                    Image(systemName: task.end_reason == .stopped ? "stop.circle.fill" : "checkmark.circle.fill")
                        .font(.system(size: compact ? 14 : 20, weight: .bold))
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(.white, task.end_reason == .stopped ? Color.red : Color.green)
                        .offset(x: compact ? 4 : 6, y: compact ? 4 : 6)
                }
                if !compact, let leftOpen {
                    Text(leftOpen)
                        .font(.caption2).foregroundStyle(.secondary).lineLimit(2)
                        .multilineTextAlignment(.center).padding(.horizontal, 10)
                }
                if let n = task.tabs_open, n > 0 {
                    Button(n == 1 ? "Close its tab" : "Close its " + LaunchRules.counted(n, "tab")) { Core.shared.closeTaskTabs(task) }
                        .controlSize(narrow ? .mini : .small).lineLimit(1)
                }
                if !compact, let used {
                    Text(used)
                        .font(.caption2).foregroundStyle(.secondary)
                }
            }
        }
        .help(compact ? [leftOpen, used].compactMap { $0 }.joined(separator: "\n") : "")
        .transition(.opacity)
    }

    private var leftOpen: String? { task.left_open.isEmpty ? nil : "Left open: " + task.left_open.joined(separator: ", ") }
    private var used: String? { task.tokens.flatMap { $0 > 0 ? "About " + LaunchRules.counted($0, "token") : nil } }
}

/// Minimized: a tab on the screen's right edge, one app icon per working agent with a dot
/// in the agent's colour. A click brings the preview back.
struct EdgeTab: View {
    static let width: CGFloat = 34
    static func height(_ tasks: Int) -> CGFloat { 16 + 28 * CGFloat(min(max(tasks, 1), 4)) }
    let tasks: [TaskInfo]

    var body: some View {
        Button { PreviewController.shared.setStyle(.window) } label: {
            VStack(spacing: 6) {
                ForEach(tasks.prefix(4)) { t in
                    Image(nsImage: AppIcons.icon(t.bundle_id)).resizable().frame(width: 22, height: 22)
                        .overlay(alignment: .bottomTrailing) {
                            Circle().fill(Theme.agentColor(t.agent)).frame(width: 8, height: 8)
                                .overlay(Circle().strokeBorder(.white, lineWidth: 1))
                                .offset(x: 2, y: 2)
                        }
                        .opacity(t.state == .working ? 1 : 0.6)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: UnevenRoundedRectangle(topLeadingRadius: 12, bottomLeadingRadius: 12))
        .help(tasks.map(\.title).joined(separator: ", ") + ". Click to show the preview.")
        .accessibilityLabel("Show the preview")
    }
}

/// Two or more agents: stacked cards; the pointer opens the deck (`LaunchRules.deckCell`), but not while an approval waits: its card stays whole.
struct DeckView: View {
    @Bindable var model: PreviewModel

    var body: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                BrandMark(size: 16)
                Text(StatusItem.working(model.tasks.count { $0.state != .done })).font(.system(size: 12, weight: .semibold))
                Spacer()
                CircleButton(symbol: "xmark", help: "Hide for these tasks") { PreviewController.shared.close() }
            }
            .frame(height: 20)
            GeometryReader { geo in
                let list = model.deck
                let fanned = model.fanned && list.count > 1
                // The open cards' room never counts an approval's, so one that comes or goes moves no card.
                let high = PreviewController.openHeight(list, width: geo.size.width, live: model.live)
                let room = CGSize(width: geo.size.width, height: high)
                let edges = CGFloat(min(list.count - 1, 3)) * 7  // (of the cards behind the front one)
                VStack(spacing: 8) {
                    ZStack(alignment: .topLeading) {
                        ForEach(Array(list.enumerated()).reversed(), id: \.element.id) { i, t in
                            let cell = LaunchRules.deckCell(i, of: list.count, in: room)
                            // Only the front card shows its approval (cards behind are covered; an open deck has it
                            // under its cards); other approvals are drawn on their own under the deck.
                            let behind = !fanned && i > 0
                            // The front card opens its window; a card behind comes to the front of the deck.
                            let press = {
                                if i == 0 { PreviewController.shared.reveal(t) } else { withAnimation(.snappy) { PreviewController.shared.select(t.id) } }
                            }
                            TaskCard(task: t, open: fanned ? cell.width : nil, behind: behind, live: model.live, showApproval: i == 0)
                                .frame(width: fanned ? cell.width : geo.size.width, height: fanned ? cell.height : nil)
                                .background {
                                    // All VoiceOver reads of a card behind: its hidden content says nothing.
                                    if behind {
                                        Color.clear.accessibilityElement().accessibilityLabel(t.title)
                                            .accessibilityHint("Brings this card to the front")
                                            .accessibilityAddTraits(.isButton).accessibilityAction(.default, press)
                                    }
                                }
                                .scaleEffect(fanned ? 1 : 1 - CGFloat(i) * 0.05, anchor: .top)
                                .offset(x: fanned ? cell.minX : 0, y: fanned ? cell.minY : CGFloat(i) * -7)
                                .opacity(fanned || i == 0 ? 1 : 0.75 - Double(i) * 0.15)
                                .zIndex(Double(list.count - i))
                                .contentShape(.rect)
                                .onTapGesture(perform: press)
                        }
                    }
                    .frame(width: geo.size.width, height: fanned ? high : geo.size.height - edges, alignment: .topLeading)
                    .padding(.top, fanned ? 0 : edges)
                    if fanned, let approval = model.frontApproval { ApprovalCard(approval: approval, compact: true) }
                }
                .animation(.spring(duration: 0.35), value: model.fanned)
            }
        }
        .padding(12)
        .panelGlass(in: .rect(cornerRadius: 22))
        // Decided when the pointer comes in: an approval that comes or goes later moves no card under it.
        .onHover { inside in
            if !inside {
                PreviewController.shared.pointerLeft()
            } else if Core.shared.approvals.isEmpty {
                PreviewController.shared.fan(true)
            }
        }
        .onDisappear { model.fanned = false }
    }
}

struct TaskCard: View {
    let task: TaskInfo
    /// Its width in an open deck. That alone decides its form, so all cards of a deck have the same; nil: stacked.
    var open: CGFloat?
    /// Under the front card of a stacked deck: its surface only.
    var behind = false
    var live = true
    var showApproval = true
    private var core: Core { Core.shared }

    var body: some View {
        let asks = core.approvals.first { task.runs.contains($0.run) }
        let pad: CGFloat = narrow ? 4 : 8
        VStack(alignment: .leading, spacing: narrow ? 4 : 6) {
            HStack(spacing: 6) {
                Image(nsImage: AppIcons.icon(task.bundle_id)).resizable().frame(width: 14, height: 14)
                Text(task.app ?? "…").font(.system(size: 11, weight: .semibold)).lineLimit(1)
                if open == nil {
                    Spacer(minLength: 2)
                    chip
                }
            }
            .frame(height: open == nil ? 19 : 14)
            .help(task.title)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(task.title)
            .accessibilityAddTraits(.isStaticText)
            if narrow { openChip.frame(height: 19) }
            if live {
                let ended = open != nil && task.state == .done
                Group {
                    if ended {
                        // (Not in the picture's shape: the sign and its button need the whole room.)
                        EndState(task: task, compact: true, narrow: narrow)
                    } else {
                        ZStack {
                            LiveWindow(task: task)
                            if task.state == .done { EndState(task: task) }
                        }
                        .clipShape(.rect(cornerRadius: 12))  // as the end state's glass
                        .aspectRatio(aspect, contentMode: .fit)
                    }
                }
                // A narrow window's picture sits in the middle of its card.
                .frame(maxWidth: .infinity, maxHeight: open == nil ? 170 : .infinity)
            }
            if let open {
                if !narrow || task.state != .done {
                    HStack(spacing: 0) {
                        if !narrow {
                            openChip
                            Spacer(minLength: 5)
                        }
                        if task.state != .done { TaskToolbar(task: task, compact: true, takeOver: open >= 180) }
                    }
                    .frame(maxWidth: .infinity)
                    .frame(height: 20)
                }
            } else if showApproval, let asks {
                ApprovalCard(approval: asks)
            } else {
                TaskToolbar(task: task, prominent: true, showClose: false)
            }
        }
        .opacity(behind ? 0 : 1)
        .padding(pad)
        .background(.background.opacity(0.001))
        .panelGlass(tint: open == nil ? nil : asks?.tint.opacity(0.18), in: .rect(cornerRadius: 16))
        // Real glass has a rim of its own; the offscreen drawing's cards would have no edge.
        .overlay { if PanelGlass.flat { RoundedRectangle(cornerRadius: 16).strokeBorder(.primary.opacity(0.15), lineWidth: 0.5) } }
    }

    private var chip: some View { AgentChip(name: task.agent, state: task.chipState) }
    /// (The card's first row says the agent's name to VoiceOver.)
    private var openChip: some View { chip.help(task.title).accessibilityHidden(true) }

    /// Too narrow for the chip of "Claude Code" (88) beside two controls (45): it has a row of its own.
    private var narrow: Bool { (open ?? .infinity) < 150 }

    /// What a card of an open deck needs: its rows, and the picture as high as its width gives (an end needs 66).
    var height: CGFloat {
        let picture = ((open ?? 0) - (narrow ? 8 : 16)) / aspect
        return (narrow ? 73 : 62) + (live ? max(66, min(170, picture)) : 0)
    }

    private var aspect: CGFloat {
        guard let f = PreviewController.shared.shownFrame(of: task), f.height > 10 else { return 16 / 10 }
        return max(0.5, min(2.6, f.width / f.height))
    }
}

struct AgentChip: View {
    let name: String
    let state: RunState
    var body: some View {
        HStack(spacing: 4) {
            Circle().fill(Theme.stateColor(state)).frame(width: 6, height: 6)
            Text(name).font(.system(size: 10, weight: .semibold)).lineLimit(1)
        }
        .padding(.horizontal, 7).padding(.vertical, 3)
        .panelGlass(tint: Theme.agentColor(name).opacity(0.25), in: .capsule)
    }
}

extension Entry {
    /// The symbol for how a step ended (the Activity list and the menu bar use it).
    var symbol: String {
        switch decision {
        case "ok": "checkmark.circle"
        case "failed": "exclamationmark.triangle"
        case "refused", "declined", "declined, in the agent's chat", "stopped": "nosign"
        default: "hand.raised"
        }
    }
}

struct StepRow: View {
    let entry: Entry
    var body: some View {
        HStack(alignment: .top, spacing: 6) {
            Image(systemName: entry.symbol).symbolVariant(.fill).font(.caption2).foregroundStyle(color).frame(width: 12)
            VStack(alignment: .leading, spacing: 1) {
                Text(entry.summary).font(.caption).lineLimit(2)
                Text(relativeTime(entry.ts)).font(.caption2).foregroundStyle(.tertiary)
            }
        }
    }
    var color: Color {
        switch entry.decision {
        case "ok": .green
        case "failed": .orange
        case "refused", "declined", "declined, in the agent's chat", "stopped": .red
        default: .secondary
        }
    }
}

struct CircleButton: View {
    let symbol: String
    let help: String
    var tint: Color? = nil
    var glass = true
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 9, weight: .bold)).frame(width: 20, height: 20)
                .foregroundStyle(tint ?? .primary)
        }
        .buttonStyle(.plain)
        .contentShape(.circle)
        .panelGlass(glass ? .regular.interactive() : .identity, in: .circle)
        .help(help)
        .accessibilityLabel(help)
    }
}

// MARK: - Dev hooks (tests)

/// In a dev build launched with ANYCU_DEV_HOOKS=1 (`Core.devHooks`; tests only): writes the preview's state to
/// `<ANYCU_DIR>/preview-state.json` whenever it changed (looking twice a second), and takes
/// commands as distributed notifications `io.github.anycu.dev.preview` with `action` =
/// drag (dx, dy) | close | pill | window | show | watch (on) | open-settings | open-welcome | welcome-step (step, 1 to 5) |
/// open-activity. They call the same code as the controls.
@MainActor
final class DevHooks {
    static let shared = DevHooks()
    private var path: String?

    func install() {
        let env = ProcessInfo.processInfo.environment
        guard Core.devHooks, let dir = env["ANYCU_DIR"], !dir.isEmpty else { return }
        path = (dir as NSString).appendingPathComponent("preview-state.json")
        DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("io.github.anycu.dev.preview"), object: nil, queue: .main
        ) { n in
            let info = n.userInfo ?? [:]
            let action = info["action"] as? String ?? ""
            let dx = CGFloat((info["dx"] as? NSNumber)?.doubleValue ?? 0)
            let dy = CGFloat((info["dy"] as? NSNumber)?.doubleValue ?? 0)
            MainActor.assumeIsolated {
                let p = PreviewController.shared
                switch action {
                case "drag": p.devDrag(dx: dx, dy: dy)
                case "close": p.close()
                case "pill": p.setStyle(.pill)
                case "window": p.setStyle(.window)
                case "show": p.show()
                case "watch": Core.shared.update { $0.preview.hide_when_watching = (info["on"] as? NSNumber)?.boolValue ?? true }
                case "open-settings": WindowOpener.shared.open("settings")
                case "open-welcome":
                    DevHooks.shared.listSamples()
                    // In front, as a user sees it: this instance was started in the background.
                    NSApp.activate(ignoringOtherApps: true)
                    WindowOpener.shared.open("welcome")
                // `state`: a sample by its name (`OnboardingSamples`) instead of the live model; `appearance`: light | dark.
                case "welcome-step":
                    let name = info["state"] as? String
                    let sample = name.flatMap { n in OnboardingSamples.all.first { $0.name == n }?.model }
                    if let name, sample == nil {
                        NSLog("AnyCU dev hook: no onboarding state called %@", name)
                        break
                    }
                    WindowOpener.shared.showWelcome(sample ?? .shared, look: DevHooks.look(info))
                    if sample == nil { OnboardingModel.shared.show(step: (info["step"] as? NSNumber)?.intValue ?? 1) }
                // A guide's panel by itself (`name`: control | recording | extension): System Settings and Chrome stay closed.
                case "show-panel": DevHooks.shared.showPanel(info["name"] as? String ?? "", look: DevHooks.look(info))
                case "hide-panel": DevHooks.shared.hidePanel()
                case "open-activity": WindowOpener.shared.open("activity")
                default: break
                }
                DevHooks.shared.report()
            }
        }
        Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in
            MainActor.assumeIsolated { DevHooks.shared.report() }
        }
    }

    private static func look(_ info: [AnyHashable: Any]) -> NSAppearance.Name? {
        switch info["appearance"] as? String {
        case "light": .aqua
        case "dark": .darkAqua
        default: nil
        }
    }

    private var guidePanel: NSPanel?
    private var written: NSDictionary?

    /// `welcome-states.json` beside the state file: the samples `welcome-step` can show.
    private func listSamples() {
        guard let path, let d = try? JSONSerialization.data(withJSONObject: OnboardingSamples.all.map {
            ["step": $0.model.step.rawValue, "state": $0.name] as [String: Any]
        }) else { return }
        try? d.write(to: URL(fileURLWithPath: path).deletingLastPathComponent().appendingPathComponent("welcome-states.json"), options: .atomic)
    }

    private func showPanel(_ name: String, look: NSAppearance.Name?) {
        hidePanel()
        guard let view = OnboardingSamples.panels.first(where: { $0.name == name })?.view, let screen = NSScreen.screens.first else { return }
        let w = SidePanel.make(view)
        w.appearance = look.flatMap(NSAppearance.init(named:))
        w.setFrameOrigin(CGPoint(x: screen.visibleFrame.midX - w.frame.width / 2, y: screen.visibleFrame.midY - w.frame.height / 2))
        w.orderFrontRegardless()
        guidePanel = w
    }

    private func hidePanel() {
        guidePanel?.close()
        guidePanel = nil
    }

    func report() {
        guard let path else { return }
        let p = PreviewController.shared
        let f = p.panelFrame
        let state: [String: Any] = [
            "mode": p.mode.rawValue,
            "visible": f != nil,
            "frame": f.map { [$0.minX, $0.minY, $0.width, $0.height] } ?? [],
            "saved": UserDefaults.standard.array(forKey: "PreviewFrame") ?? [],
            "tasks": p.model.tasks.map { ["id": $0.id, "state": $0.state.rawValue, "end_reason": $0.end_reason?.rawValue ?? "",
                                          "agent": $0.agent, "left_open": $0.left_open] },
            "all_tasks": Core.shared.tasks.map(\.id),
            "streams": StreamHub.shared.count,
            "updates": p.updates,
            "style": Core.shared.settings?.preview.style.rawValue ?? "",
            "watched": p.watched.sorted(),
            "overlays": OverlayController.shared.devInfo,
            "active": NSApp.isActive,
            "guide_panel": guidePanel?.windowNumber ?? 0,
            "front": NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "",
        ]
        // Only news is written: the file must not be part of what the idle app costs.
        guard written != state as NSDictionary else { return }
        written = state as NSDictionary
        if let d = try? JSONSerialization.data(withJSONObject: state) {
            try? d.write(to: URL(fileURLWithPath: path), options: .atomic)
        }
    }
}
