import AppKit
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ n: Notification) {
        MainActor.assumeIsolated {
            guard AppPlace.settled() else { return }
            let core = Core.shared
            core.start()
            guard core.started else {
                // Another copy already serves agents; this one has nothing to do.
                NSApp.terminate(nil)
                return
            }
            core.applyInitialSideEffects()
            DevHooks.shared.install()
            if Core.devHooks {
                DistributedNotificationCenter.default().addObserver(
                    forName: Notification.Name("io.github.anycu.dev.simulate-stop-sharing"), object: nil, queue: .main
                ) { _ in MainActor.assumeIsolated { StreamHub.shared.simulateUserStop() } }
                // Tests: `io.github.anycu.dev.do` with action = appshot | menu (opens the menu for 3 s) |
                // update-check | update (as the buttons, without the question).
                DistributedNotificationCenter.default().addObserver(
                    forName: Notification.Name("io.github.anycu.dev.do"), object: nil, queue: .main
                ) { n in
                    let action = n.userInfo?["action"] as? String ?? ""
                    MainActor.assumeIsolated {
                        switch action {
                        case "appshot": Core.shared.appshot()
                        case "menu": StatusItem.shared.peek()
                        case "update-check": Updates.shared.check(asks: false)
                        case "update": Updates.shared.update()
                        default: break
                        }
                    }
                }
            }
            // `--connect <agent id>` (e.g. `open -a AnyCU --args --connect t3-code`):
            // connects that agent as if from Settings → Agents.
            if let i = CommandLine.arguments.firstIndex(of: "--connect"),
               i + 1 < CommandLine.arguments.count {
                let (ok, msg) = core.connect(CommandLine.arguments[i + 1])
                NSLog("AnyCU connect %@: %@ %@", CommandLine.arguments[i + 1], ok ? "ok" : "failed", msg)
            }
            core.repairAgents()
            StatusItem.shared.install()
            DockPanel.shared.install()
            observe()
            if !OnboardingModel.finished || core.needsPermissions || Core.isProbe {
                WindowOpener.shared.open("welcome")
            }
            Updates.shared.start()
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ s: NSApplication) -> Bool { false }

    func applicationShouldTerminate(_ s: NSApplication) -> NSApplication.TerminateReply {
        MainActor.assumeIsolated { Updates.shared.putsOffQuit ? .terminateCancel : .terminateNow }
    }

    func applicationWillTerminate(_ n: Notification) {
        MainActor.assumeIsolated { DockPanel.shared.resetTile() }
    }

    /// Reopening the app (Dock, Finder, Spotlight) sends the agents' cursors home or out again
    /// while AnyCU is in the Dock (`DockPanel.toggle`), else Settings.
    func applicationShouldHandleReopen(_ s: NSApplication, hasVisibleWindows: Bool) -> Bool {
        MainActor.assumeIsolated {
            if Core.shared.inDock {
                DockPanel.shared.toggle()
            } else {
                WindowOpener.shared.open("settings")
            }
        }
        return false
    }

    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        MainActor.assumeIsolated { StatusItem.shared.dockMenu() }
    }

    /// Re-renders AppKit pieces (menu bar icon, preview, overlays) when state changes.
    @MainActor private func observe() {
        withObservationTracking {
            let core = Core.shared
            _ = core.runs
            _ = core.tasks
            _ = core.stage
            _ = core.approvals
            _ = core.settings
            _ = core.locked
            _ = Updates.shared.state
        } onChange: {
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    StatusItem.shared.refresh()
                    PreviewController.shared.runsChanged()
                    OverlayController.shared.update()
                    Updates.shared.coreChanged()
                    self.observe()
                }
            }
        }
    }
}

/// Owns the app's regular windows (Settings, Activity, Welcome), hosted in AppKit so any
/// code can open them.
@MainActor
final class WindowOpener: NSObject, NSWindowDelegate {
    static let shared = WindowOpener()
    private var windows: [String: NSWindow] = [:]

    func open(_ id: String) {
        if id == "welcome" { OnboardingModel.shared.appear() }
        let w = windows[id] ?? make(id)
        windows[id] = w
        NSApp.activate()
        w.makeKeyAndOrderFront(nil)
        if showsPermissions { Core.shared.askPermissions() }
    }

    /// Settings or the setup is open: both show the permissions as they are now.
    var showsPermissions: Bool { ["settings", "welcome"].contains { windows[$0]?.isVisible == true } }

    /// Tests: `model` in the welcome window (the live one, or a sample), in a look of its own when one is given.
    func showWelcome(_ model: OnboardingModel, look: NSAppearance.Name?) {
        open("welcome")
        guard let w = windows["welcome"], let host = w.contentViewController as? NSHostingController<WelcomeView> else { return }
        host.rootView = WelcomeView(model: model)
        w.appearance = look.flatMap(NSAppearance.init(named:))
    }

    func close(_ id: String) {
        windows[id]?.close()
    }

    private func make(_ id: String) -> NSWindow {
        let w: NSWindow
        switch id {
        case "welcome":
            w = NSWindow(contentRect: CGRect(origin: .zero, size: WelcomeView.size),
                         styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
            w.titlebarAppearsTransparent = true
            w.titleVisibility = .hidden
            w.isMovableByWindowBackground = true
            w.standardWindowButton(.miniaturizeButton)?.isHidden = true
            w.standardWindowButton(.zoomButton)?.isHidden = true
            let host = NSHostingController(rootView: WelcomeView(model: .shared))
            host.safeAreaRegions = []  // the panes go up under the clear title bar
            w.contentViewController = host
            w.setContentSize(WelcomeView.size)  // the controller made it empty: it must have its size to be centred
            w.title = "Welcome to AnyCU"
        case "activity":
            w = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 900, height: 560),
                         styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
            w.contentViewController = NSHostingController(rootView: ActivityPane())
            w.title = "Activity"
            if !Core.devHooks { w.setFrameAutosaveName("AnyCUActivity") }
        default:
            w = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 880, height: 620),
                         styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                         backing: .buffered, defer: false)
            w.contentViewController = NSHostingController(rootView: SettingsWindow())
            w.title = "AnyCU Settings"
            w.toolbarStyle = .unified
            // A test instance shares the installed app's defaults: it must not move the user's saved frame.
            if Core.devHooks {
                w.setContentSize(CGSize(width: 880, height: (NSScreen.main?.visibleFrame.height ?? 900) - 60))
            } else {
                w.setFrameAutosaveName("AnyCUSettings")
            }
        }
        w.isReleasedWhenClosed = false
        w.delegate = self
        w.center()
        return w
    }

    /// The onboarding's scenes play only while its window can be seen.
    func windowDidChangeOcclusionState(_ n: Notification) {
        guard let w = n.object as? NSWindow, w === windows["welcome"] else { return }
        OnboardingModel.shared.visible = w.occlusionState.contains(.visible)
    }

    func windowWillClose(_ n: Notification) {
        if let w = n.object as? NSWindow, w === windows["welcome"] { OnboardingModel.shared.disappear() }
        // Menu bar app: go back to the background when no windows are open.
        DispatchQueue.main.async {
            if !self.windows.values.contains(where: \.isVisible) { NSApp.hide(nil) }
        }
    }
}

struct AnyCUApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var delegate

    var body: some Scene {
        // Windows are AppKit-hosted (WindowOpener); this scene only satisfies `App`.
        SwiftUI.Settings { EmptyView() }
            // The main menu shows while AnyCU is in the Dock and in front: its About and
            // Settings… open ours, not SwiftUI's (empty) ones.
            .commands {
                CommandGroup(replacing: .appInfo) {
                    Button("About AnyCU") { StatusItem.showAbout() }
                }
                CommandGroup(replacing: .appSettings) {
                    Button("Settings…") { WindowOpener.shared.open("settings") }.keyboardShortcut(",")
                }
            }
    }
}
