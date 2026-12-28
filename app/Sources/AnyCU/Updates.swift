import AppKit
import CAnyCU
import Observation
import SwiftUI

/// Updates: asks GitHub for the newest version's number, and lets AnyCU's own installer do the rest. What it does and
/// when: docs/behaviour.md, "Updates".
@MainActor
@Observable
final class Updates: NSObject {
    static let shared = Updates()

    /// Dev builds only (the `update` suite): where a test keeps its release.
    private static let testBase = take(us_update_base())

    /// Whether this copy looks for updates: a build people use. Without it there is no menu item, no settings row and
    /// no request.
    static let available = testBase != nil || (!us_is_dev() && !Core.isProbe)

    enum State: Equatable {
        case none
        /// There is this version; the user has not chosen it yet.
        case found(String)
        /// The user chose it, and an agent works or something is paused.
        case waiting(String)
        case downloading(String)
    }
    private(set) var state = State.none
    /// The user asked and has no answer yet.
    private(set) var checking = false
    /// The last answer from GitHub.
    private(set) var checked: Date?

    nonisolated static let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""

    static func note(_ state: State) -> String? {
        switch state {
        case .none: nil
        case .found(let version): "AnyCU \(version) is available"
        case .waiting: Core.shared.stage == .paused ? "AnyCU updates after you resume" : "AnyCU updates when your agents are done"
        case .downloading(let version): "Downloading AnyCU \(version)…"
        }
    }

    /// The last try, with or without an answer: the daily check counts from here.
    @ObservationIgnored private var tried: Date?
    /// The installer's process, which may still be waiting for a quit that an agent's new task has put off.
    @ObservationIgnored private var installing = false
    /// A dev build shares the installed app's defaults: it keeps nothing.
    @ObservationIgnored private let saved = us_is_dev() ? nil : UserDefaults.standard

    func start() {
        guard Self.available else { return }
        checked = saved?.object(forKey: "update.checked") as? Date
        tried = saved?.object(forKey: "update.tried") as? Date
        if let v = saved?.string(forKey: "update.version"), LaunchRules.newer(v, than: Self.version) { state = .found(v) }
        daily()
        let timer = Timer.scheduledTimer(withTimeInterval: 3600, repeats: true) { _ in MainActor.assumeIsolated { Updates.shared.daily() } }
        timer.tolerance = 600
        if let why = Self.take(us_update_failure()) { DispatchQueue.main.async { self.tellFailure(why) } }
    }

    /// Runs, tasks, a pause or the settings changed.
    func coreChanged() {
        if case .waiting(let version) = state, !installing, mayRelaunch { install(version) }
    }

    // MARK: The check

    private func daily() {
        guard Core.shared.settings?.general.check_for_updates == true, state == .none || isFound, LaunchRules.checkDue(last: tried, now: Date()) else { return }
        ask(patient: true) { _ in }
    }

    private var isFound: Bool { if case .found = state { true } else { false } }

    /// The user asks: they get an answer in any case. `asks` false: a test, which can't click.
    func check(asks: Bool = true) {
        ask(patient: false) { answer in
            guard asks else { return self.note(Self.note(self.state) ?? "") }
            switch answer {
            case .newer: self.question()
            case .newest: self.tell("AnyCU \(Self.version) is the newest version.", "")
            case .unclear: self.tell("AnyCU could not look for a new version", "GitHub could not be reached or gave no answer. Try again later.")
            }
        }
    }

    /// One request for one line. It carries the address and "AnyCU" as the program's name, and nothing of the system's:
    /// macOS would add its own version and the user's languages.
    /// `patient`: waits up to an hour for a connection, so a Mac that starts offline doesn't miss the day.
    private func ask(patient: Bool, then: @escaping (LaunchRules.Answer) -> Void) {
        guard Self.available, patient || !checking, let url = URL(string: (Self.testBase ?? Links.repo + "/releases/latest/download") + "/VERSION") else { return }
        if !patient { checking = true }
        tried = Date()
        saved?.set(tried, forKey: "update.tried")
        let how = URLSessionConfiguration.ephemeral
        how.httpAdditionalHeaders = ["User-Agent": "AnyCU", "Accept-Language": "*"]
        how.waitsForConnectivity = patient
        how.timeoutIntervalForRequest = 20
        how.timeoutIntervalForResource = patient ? 3600 : 30
        let session = URLSession(configuration: how)
        session.dataTask(with: url) { data, response, _ in
            let ok = (response as? HTTPURLResponse).map { $0.statusCode == 200 } ?? true
            let answer = LaunchRules.answer(ok ? data : nil, running: Self.version)
            DispatchQueue.main.async {
                if !patient { self.checking = false }
                self.heard(answer)
                then(answer)
            }
        }.resume()
        session.finishTasksAndInvalidate()
    }

    private func heard(_ answer: LaunchRules.Answer) {
        guard answer != .unclear else { return }
        checked = Date()
        saved?.set(checked, forKey: "update.checked")
        guard state == .none || isFound else { return }
        if case .newer(let version) = answer { state = .found(version) } else { state = .none }
        if case .newer(let version) = answer { saved?.set(version, forKey: "update.version") } else { saved?.removeObject(forKey: "update.version") }
    }

    // MARK: The update

    static func questionAlert(_ version: String, have: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = "AnyCU \(version) is available"
        alert.informativeText = "You have \(have). AnyCU downloads it from GitHub, checks that it is signed by AnyCU, and opens again. Your settings and permissions stay."
        ["Update and Relaunch", "What's New", "Later"].forEach { alert.addButton(withTitle: $0) }
        return alert
    }

    func question() {
        guard case .found(let version) = state else { return }
        NSApp.activate()
        switch Self.questionAlert(version, have: Self.version).runModal() {
        case .alertFirstButtonReturn: update()
        case .alertSecondButtonReturn: Links.open(Links.repo + "/releases/tag/v" + version)
        default: break
        }
    }

    /// "Update and Relaunch".
    func update() {
        guard case .found(let version) = state else { return }
        if mayRelaunch, !installing { return install(version) }
        state = .waiting(version)
        tell(Self.note(state) ?? "", Core.shared.stage == .paused
            ? "AnyCU is paused, and a new version would start without the pause."
            : "An agent is still working or paused. AnyCU downloads the new version and opens again when the last one is done, or when you stop them.")
    }

    private var mayRelaunch: Bool {
        let core = Core.shared
        return LaunchRules.mayRelaunch(openTasks: core.openTasks.count,
                                       paused: core.stage == .paused || core.runs.contains { $0.state == .paused })
    }

    private func install(_ version: String) {
        state = .downloading(version)
        installing = true
        let folder = Bundle.main.bundleURL.deletingLastPathComponent().path
        DispatchQueue.global(qos: .userInitiated).async {
            // The installer asks AnyCU to quit when the new version is ready: it returns only when something failed.
            let why = Self.take(us_update(version, folder)) ?? ""
            DispatchQueue.main.async {
                self.installing = false
                if case .waiting = self.state { return self.coreChanged() }  // put off, below
                self.state = .found(version)
                self.tellFailure(why)
            }
        }
    }

    /// The installer asks AnyCU to quit, but an agent has begun something during the download: not now. It gives up, and
    /// the update starts again when the agent is done. A quit by the user, or by macOS at log out, always goes through.
    var putsOffQuit: Bool {
        guard case .downloading(let version) = state, !mayRelaunch, let event = NSAppleEventManager.shared().currentAppleEvent,
              event.eventID == kAEQuitApplication, event.attributeDescriptor(forKeyword: AEKeyword(kAEQuitReason)) == nil,
              event.paramDescriptor(forKeyword: AEKeyword(kAEQuitReason)) == nil else { return false }
        state = .waiting(version)
        return true
    }

    // MARK: Telling

    private func tell(_ title: String, _ text: String) {
        note(title + "\n" + text)
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = text
        NSApp.activate()
        alert.runModal()
    }

    private func tellFailure(_ why: String) {
        let folder = Bundle.main.bundleURL.deletingLastPathComponent().path
        let alert = Self.failureAlert(why, folder: folder)
        note(alert.messageText + "\n" + alert.informativeText)
        NSApp.activate()
        if alert.runModal() == .alertSecondButtonReturn {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(Self.command(folder), forType: .string)
        }
    }

    static func failureAlert(_ why: String, folder: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = "AnyCU was not updated"
        alert.informativeText = why + "\n\nYou can also update from a terminal:"
        let line = NSTextField(wrappingLabelWithString: command(folder))
        line.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
        line.isSelectable = true
        line.frame.size = line.sizeThatFits(NSSize(width: 250, height: 200))
        alert.accessoryView = line
        alert.addButton(withTitle: "OK")
        alert.addButton(withTitle: "Copy Command")
        return alert
    }

    private static func command(_ folder: String) -> String {
        let raw = Links.repo.replacingOccurrences(of: "https://github.com/", with: "https://raw.githubusercontent.com/")
        // The script picks /Applications by itself; a copy elsewhere must be named, or there would be two.
        let place = folder == "/Applications" ? "" : "ANYCU_INSTALL_DIR='\(folder.replacingOccurrences(of: "'", with: "'\\''"))' "
        return "curl -fsSL \(raw)/main/install.sh | \(place)sh"
    }

    /// Tests read what was said.
    private func note(_ text: String) {
        guard Core.devHooks, let dir = ProcessInfo.processInfo.environment["ANYCU_DIR"] else { return }
        try? text.write(toFile: dir + "/update-alert.txt", atomically: true, encoding: .utf8)
    }

    private nonisolated static func take(_ s: UnsafeMutablePointer<CChar>?) -> String? {
        guard let s else { return nil }
        defer { us_free(s) }
        return String(cString: s)
    }
}

/// Settings → General, "Updates".
struct UpdateSettings: View {
    static let privacy = "To look for a newer version, AnyCU asks GitHub once a day for its number; nothing about you or your Mac is sent."

    // Given by the offscreen renderer; the app shows what is.
    var state = Updates.shared.state
    var checked = Updates.shared.checked

    var body: some View {
        Section("Updates") {
            LabeledContent {
                if case .found(let version) = state {
                    Button("Update to \(version)…") { Updates.shared.question() }
                } else {
                    Button("Check Now") { Updates.shared.check() }.disabled(state != .none || Updates.shared.checking)
                }
            } label: {
                Text("AnyCU \(Updates.version)")
                Text(Updates.note(state) ?? checked.map { "Last checked: \(Self.day.string(from: $0))" } ?? "Not checked yet")
            }.settingRow("check-now")
            Toggle(isOn: setting(\.general.check_for_updates, default: true)) {
                Text("Check for updates every day")
                Text("AnyCU asks GitHub for the number of the newest version. Nothing about you or your Mac is sent.")
            }.settingRow("updates")
        }
    }

    private static let day: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .medium
        f.timeStyle = .short
        f.doesRelativeDateFormatting = true
        return f
    }()
}
