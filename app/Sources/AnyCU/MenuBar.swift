import AppKit
import SwiftUI

/// The menu bar icon and its menu: a plain macOS menu, built again each time it opens.
@MainActor
final class StatusItem: NSObject, NSMenuDelegate {
    static let shared = StatusItem()
    private var item: NSStatusItem?
    private let menu = NSMenu()

    func install() {
        guard item == nil else { return }
        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        menu.delegate = self
        menu.autoenablesItems = false
        item?.menu = menu
        refresh()
    }

    func refresh() {
        let core = Core.shared
        item?.isVisible = core.settings?.general.show_menu_bar_icon ?? true
        // Working = a task is open (a connection alone, between turns, is not working).
        let working = !core.openTasks.isEmpty
        item?.button?.image = BrandPath.templateImage(size: 18, badge: working && core.stage != .paused, paused: core.stage == .paused,
                                                      update: Updates.shared.state != .none)
        let n = core.openTasks.count
        item?.button?.toolTip = core.stage == .paused ? "AnyCU: paused" : n == 0 ? "AnyCU" : "AnyCU: " + Self.working(n)
        // Approvals waiting: show the count next to the icon.
        let waiting = core.approvals.count
        item?.length = waiting > 0 ? NSStatusItem.variableLength : NSStatusItem.squareLength
        item?.button?.title = waiting > 0 ? " \(waiting)" : ""
        item?.button?.imagePosition = .imageLeading
    }

    /// Tests: opens the menu and closes it again after 3 s, so it can be looked at.
    func peek() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { self.menu.cancelTracking() }
        item?.button?.performClick(nil)
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        let core = Core.shared
        core.loadRecent()
        menu.removeAllItems()
        switch Updates.shared.state {
        case .none: break
        case .found(let version): menu.addItem(Item("Update to \(version)…") { Updates.shared.question() })
        case .waiting, .downloading: menu.addItem(note(Updates.note(Updates.shared.state) ?? ""))
        }
        menu.addItem(note(Self.status))
        if core.locked {
            menu.addItem(note(Self.lockedNote))
        } else if !OnboardingModel.finished {
            menu.addItem(Item("Finish Setup…") { WindowOpener.shared.open("welcome") })
        } else if core.needsPermissions {
            menu.addItem(Item("Set Up Permissions…") { WindowOpener.shared.open("welcome") })
        }
        if !core.approvals.isEmpty {
            menu.addItem(Item(Self.approvalsWaiting) { PreviewController.shared.show() })
        }
        menu.addItem(.separator())

        for r in core.runs {
            let it = NSMenuItem(title: "\(r.agent): \(Self.state(of: r))", action: nil, keyEquivalent: "")
            it.image = dot(NSColor(Theme.agentColor(r.agent)))
            let sub = NSMenu()
            sub.addItem(note(clip(Self.detail(of: r))))
            sub.addItem(.separator())
            if r.state == .paused || r.state == .stopped {
                sub.addItem(Item("Resume") { core.resume(r) })
            } else {
                sub.addItem(Item("Pause") { core.pause(r) })
            }
            sub.addItem(Item("Stop", enabled: r.state != .stopped) { core.stop(r) })
            it.submenu = sub
            menu.addItem(it)
        }
        allItems().forEach(menu.addItem)
        menu.addItem(.separator())

        if let keys = core.settings?.general.appshot_shortcut, !keys.isEmpty {
            // The menu has closed by the time this runs, so the Appshot is of the app behind it.
            let shot = Item("Take Appshot") { DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { core.appshot() } }
            shot.toolTip = "Keeps the window in front for your agents (\(Hotkeys.display(keys)))"
            menu.addItem(shot)
            if !core.appshotNote.isEmpty { menu.addItem(note(clip(core.appshotNote))) }
        }
        menu.addItem(Item("Show Preview") { PreviewController.shared.show() })
        menu.addItem(.separator())

        if !core.recent.isEmpty {
            menu.addItem(.sectionHeader(title: "Recent"))
            for e in core.recent.prefix(2) { menu.addItem(step(e)) }
        }
        let activity = NSMenuItem(title: "Activity", action: nil, keyEquivalent: "")
        let list = NSMenu()
        for e in core.recent.prefix(12) { list.addItem(step(e)) }
        if !core.recent.isEmpty { list.addItem(.separator()) }
        list.addItem(Item("Open Activity…") { WindowOpener.shared.open("activity") })
        activity.submenu = list
        menu.addItem(activity)
        menu.addItem(.separator())

        if Updates.available, Updates.shared.state == .none {
            menu.addItem(Item("Check for Updates…", enabled: !Updates.shared.checking) { Updates.shared.check() })
        }
        menu.addItem(Item("About AnyCU") { Self.showAbout() })
        menu.addItem(Item("Settings…", key: ",") { WindowOpener.shared.open("settings") })
        menu.addItem(Item("Quit AnyCU", key: "q") { NSApp.terminate(nil) })
    }

    /// The Dock icon's menu (when AnyCU is in the Dock).
    func dockMenu() -> NSMenu {
        let m = NSMenu()
        m.autoenablesItems = false
        allItems().forEach(m.addItem)
        m.addItem(.separator())
        m.addItem(Item("Settings…") { WindowOpener.shared.open("settings") })
        return m
    }

    /// Pause All (or Resume All) and Stop All.
    private func allItems() -> [NSMenuItem] {
        let core = Core.shared
        let pause = core.stage == .paused
            ? Item("Resume All") { core.resumeAll() }
            : Item("Pause All", enabled: !core.runs.isEmpty) { core.pauseAll() }
        return [pause, Item("Stop All", enabled: !core.runs.isEmpty) { core.stopAll() }]
    }

    // Lines shared by the menu and the Dock panel.
    static var status: String {
        let core = Core.shared, n = core.openTasks.count
        return core.stage == .paused ? "Paused" : n == 0 ? "Ready" : working(n)
    }
    static func working(_ n: Int) -> String { n == 0 ? "No agents working" : LaunchRules.counted(n, "agent") + " working" }
    static let lockedNote = "The Mac is locked. Agents can't act until you unlock it."
    static var approvalsWaiting: String {
        LaunchRules.counted(Core.shared.approvals.count, "Approval") + " Waiting…"
    }
    static func state(of r: RunInfo) -> String {
        let working = r.state != .active || Core.shared.openTasks.contains { $0.runs.contains(r.id) }
        return working ? Theme.stateLabel(r) : "Connected"
    }
    static func detail(of r: RunInfo) -> String { r.app.map { "\($0) · \(r.last)" } ?? r.last }

    static func showAbout() { About.show() }

    /// One step of the activity: a short line, and the whole of it in a submenu.
    private func step(_ e: Entry) -> NSMenuItem {
        let it = NSMenuItem(title: clip(e.summary, 34), action: nil, keyEquivalent: "")
        it.image = NSImage(systemSymbolName: e.symbol, accessibilityDescription: e.decision)
        let sub = NSMenu()
        sub.addItem(note([e.agent, e.app, relativeTime(e.ts)].filter { !$0.isEmpty }.joined(separator: " · ")))
        sub.addItem(.separator())
        // The whole text, a line of about 44 characters each.
        var line = ""
        for word in e.summary.split(separator: " ") {
            if line.count + word.count > 44, !line.isEmpty { sub.addItem(note(line)); line = "" }
            line += (line.isEmpty ? "" : " ") + word
        }
        if !line.isEmpty { sub.addItem(note(clip(line, 200))) }
        it.submenu = sub
        return it
    }

    private func note(_ text: String) -> NSMenuItem {
        let it = NSMenuItem(title: text, action: nil, keyEquivalent: "")
        it.isEnabled = false
        return it
    }

    private func clip(_ s: String, _ n: Int = 40) -> String {
        s.count > n ? s.prefix(n - 1) + "…" : s
    }

    private func dot(_ color: NSColor) -> NSImage {
        NSImage(size: NSSize(width: 10, height: 10), flipped: false) { r in
            color.setFill()
            NSBezierPath(ovalIn: r.insetBy(dx: 1, dy: 1)).fill()
            return true
        }
    }
}

/// A menu item that runs a closure.
private final class Item: NSMenuItem {
    private let run: () -> Void

    init(_ title: String, key: String = "", enabled: Bool = true, _ run: @escaping () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(fire), keyEquivalent: key)
        target = self
        isEnabled = enabled
    }

    required init(coder: NSCoder) { fatalError("not used") }

    @objc private func fire() { run() }
}
