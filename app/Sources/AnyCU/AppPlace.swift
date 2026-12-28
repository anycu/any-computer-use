import AppKit
import CAnyCU

/// AnyCU runs from an Applications folder: the agents' settings and Chrome point at files inside the app.
@MainActor
enum AppPlace {
    /// Called before anything else at launch. False: the app is on its way out (it moves, or the user quit).
    static func settled() -> Bool {
        let app = Bundle.main.bundleURL, home = FileManager.default.homeDirectoryForCurrentUser
        if us_is_dev() || Core.isProbe || LaunchRules.place(of: app.path, home: home.path) == .applications { return true }
        if ask("Move AnyCU to your Applications folder",
               "Your agents and Chrome are pointed at the app, so it needs a place that doesn't change.",
               "Move to Applications", "Quit") {
            let system = URL(fileURLWithPath: "/Applications")
            move(app, to: FileManager.default.isWritableFile(atPath: system.path) ? system : home.appendingPathComponent("Applications"))
        } else {
            NSApp.terminate(nil)
        }
        return false
    }

    private static func move(_ app: URL, to folder: URL) {
        let place = folder.appendingPathComponent("AnyCU.app")
        let there = FileManager.default.fileExists(atPath: place.path)
        if there {
            let version = { LaunchRules.info($0, "CFBundleShortVersionString") ?? "of an unknown version" }
            guard ask("There is already an AnyCU in \(folder.path)",
                      "That one is \(version(place)); this one is \(version(app)). If it is open, it quits first.",
                      "Replace", "Quit") else { return NSApp.terminate(nil) }
        }
        // As install.sh does it: the slow part first, then the quit, the wait and the swap.
        let new: URL, old: URL?
        do { new = try LaunchRules.copy(app, into: folder) } catch { return fail(error.localizedDescription) }
        func stop(_ why: String) { try? FileManager.default.removeItem(at: new); fail(why) }
        if there {
            let giveUp = Date().addingTimeInterval(LaunchRules.settleLimit)
            repeat {
                let settled = Date().addingTimeInterval(LaunchRules.unsettled(place, besides: LaunchRules.own))
                guard quit(copies(of: place)) else { return stop("The AnyCU that is there is still running. Quit it from its menu bar icon first.") }
                // Its file must not go right after its start (install.sh, SETTLE), even though it has quit.
                while Date() < settled || LaunchRules.unsettled(place, besides: LaunchRules.own) > 0 {
                    guard Date() < giveUp else { return stop("An agent keeps starting the AnyCU that is there. Stop your agents first.") }
                    RunLoop.main.run(until: Date().addingTimeInterval(0.2))
                }
            } while !copies(of: place).isEmpty  // an agent's call opened it again meanwhile
        }
        do { old = try LaunchRules.swap(new, to: place) } catch { return stop(error.localizedDescription) }
        // One look right after the swap: what an agent's call has opened again until now runs from the old copy.
        var rest: TimeInterval = 0
        if let old {
            // (macOS may name its programs by either path.)
            rest = max(LaunchRules.unsettled(place, besides: LaunchRules.own), LaunchRules.unsettled(old, besides: LaunchRules.own))
            let left = copies(of: place) + copies(of: old), looked = Date()
            if !quit(left) {
                left.filter { !$0.isTerminated }.forEach { kill($0.processIdentifier, SIGTERM) }
                // As install.sh, end_old: macOS may start nothing while it still counts the dying copy.
                if !gone(left, within: 5) { NSLog("AnyCU move: the old version is still closing. Opening the new one anyway.") }
            }
            rest -= Date().timeIntervalSince(looked)
        }
        let how = NSWorkspace.OpenConfiguration()
        how.createsNewApplicationInstance = true  // else macOS only brings this copy to the front
        NSWorkspace.shared.openApplication(at: place, configuration: how) { _, error in
            DispatchQueue.main.asyncAfter(deadline: .now() + max(0, rest)) {
                if let old { try? FileManager.default.removeItem(at: old) }
                if let error { fail("It is in \(folder.path), but could not be opened: \(error.localizedDescription)") } else { NSApp.terminate(nil) }
            }
        }
    }

    /// Asks them to quit, and waits for it. True when none is left.
    private static func quit(_ copies: [NSRunningApplication]) -> Bool {
        copies.forEach { $0.terminate() }
        return gone(copies, within: 20)
    }

    private static func gone(_ copies: [NSRunningApplication], within limit: TimeInterval) -> Bool {
        let end = Date().addingTimeInterval(limit)
        while copies.contains(where: { !$0.isTerminated }), Date() < end { RunLoop.main.run(until: Date().addingTimeInterval(0.2)) }
        return copies.allSatisfy(\.isTerminated)
    }

    private static func copies(of place: URL) -> [NSRunningApplication] {
        NSRunningApplication.runningApplications(withBundleIdentifier: Bundle.main.bundleIdentifier ?? "")
            .filter { $0.bundleURL?.resolvingSymlinksInPath().path == place.resolvingSymlinksInPath().path }
    }

    private static func fail(_ why: String) {
        _ = ask("AnyCU could not be moved", why + "\n\nTo do it by hand: quit, drag AnyCU into the Applications folder in the Finder, and open it from there.", "Quit")
        NSApp.terminate(nil)
    }

    /// True: the first button.
    private static func ask(_ title: String, _ text: String, _ buttons: String...) -> Bool {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = text
        buttons.forEach { alert.addButton(withTitle: $0) }
        NSApp.activate()
        return alert.runModal() == .alertFirstButtonReturn
    }
}
