import AppKit
import SwiftUI

/// The two macOS permissions AnyCU needs.
enum Permission: CaseIterable {
    case control, recording

    var guide: PermissionGuide.Row {
        self == .control ? PermissionGuide.shared.control : PermissionGuide.shared.recording
    }
}

/// Names, links and steps for this macOS, written in the core (`permissions.rs`), where they are tested.
struct PermissionGuide: Decodable {
    struct Step: Decodable {
        var text = ""
        /// The floating panel's line: these words, then the control to click, drawn.
        var short = ""
        var draw = ""
    }

    struct Row: Decodable {
        /// What it lets AnyCU do, for the onboarding; `title` is macOS's name for the pane.
        var name = ""
        var title = ""
        var detail = ""
        var url = ""
        var steps: [Step] = []
        var warning: String?
        var careful: String?
        /// The steps when only chosen apps are allowed.
        var widen: [Step]?
    }

    var control = Row()
    var recording = Row()

    static let shared = load()
    /// AnyCU's name as macOS lists it.
    static let app = Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String ?? "AnyCU"

    /// `perApp` (the renderer): the texts of macOS 27.3 and later, or of the ones before; nil: this Mac's.
    static func load(perApp: Bool? = nil) -> PermissionGuide {
        var cmd: [String: Any] = ["cmd": "permission_guide", "app": app]
        cmd["per_app"] = perApp
        guard let guide = Core.run(cmd)["guide"],
              let data = try? JSONSerialization.data(withJSONObject: guide),
              let decoded = try? JSONDecoder().decode(PermissionGuide.self, from: data) else { return PermissionGuide() }
        return decoded
    }
}

/// One permission: its state, a button, and (after a click on it) the steps in System Settings.
/// Used in Settings → General (the onboarding draws its own rows from the same guide and helper).
struct PermissionRow: View {
    let permission: Permission
    private var core: Core { Core.shared }
    private var helper: PermissionHelper { PermissionHelper.shared }
    private var row: PermissionGuide.Row { permission.guide }
    private var chosen: Bool { permission == .control && core.permissions.control == .chosen }
    private var granted: Bool {
        permission == .control ? core.permissions.accessibility : core.permissions.screen_recording
    }
    private var showsSteps: Bool { helper.opened.contains(permission) && (!granted || chosen) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.title)
                    Text(row.detail).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: 6) {
                    if granted {
                        Label(chosen ? "Allowed for chosen apps" : "Allowed", systemImage: "checkmark.circle.fill")
                            .foregroundStyle(.green)
                    } else {
                        Text("Needed").foregroundStyle(.secondary)
                    }
                    if !granted || chosen {
                        Button("Open System Settings") { helper.start(permission) }
                    }
                }
                .fixedSize()
            }
            if showsSteps { steps }
        }
    }

    @ViewBuilder private var steps: some View {
        if !chosen, let warning = row.warning { note(warning) }
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(helper.steps(permission).enumerated()), id: \.offset) { i, step in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text("\(i + 1).").monospacedDigit().foregroundStyle(.secondary)
                    Text(step.text).fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
        }
        if !chosen, let careful = row.careful { note(careful) }
        if permission == .recording {
            HStack {
                note("Turned it on, and it still says Needed here?")
                Button("Quit and Reopen AnyCU") { helper.reopen() }
            }
        }
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }
}

/// Takes the user through the steps: opens the right pane and keeps a small panel with the steps
/// beside the System Settings window until the permission is there.
@MainActor
@Observable
final class PermissionHelper {
    static let shared = PermissionHelper()

    /// The permissions whose steps the user asked for.
    private(set) var opened: Set<Permission> = []
    private(set) var done = false
    /// Screen Recording was asked for half a minute ago: time to offer "Quit and Reopen".
    private(set) var waitedLong = false

    /// The one the panel guides through now.
    private(set) var current: Permission?
    @ObservationIgnored private var wasChosen = false
    @ObservationIgnored private let panel = SidePanel(beside: "com.apple.systempreferences")

    func steps(_ p: Permission) -> [PermissionGuide.Step] {
        let chosen = p == .control && Core.shared.permissions.control == .chosen
        return chosen ? p.guide.widen ?? [] : p.guide.steps
    }

    func start(_ p: Permission) {
        stop()
        ExtensionGuide.shared.stop()
        current = p
        wasChosen = p == .control && Core.shared.permissions.control == .chosen
        done = false
        if p == .recording, !opened.contains(p) {
            DispatchQueue.main.asyncAfter(deadline: .now() + 30) { self.waitedLong = true }
        }
        opened.insert(p)
        Core.shared.command(["cmd": "request_permission", "which": p == .control ? "control" : "recording"])
        if let url = URL(string: p.guide.url) { NSWorkspace.shared.open(url) }
        panel.show(PermissionPanelView(title: p.guide.title, steps: steps(p)), gone: { self.stop() }) { self.check() }
    }

    func stop() {
        panel.close()
        current = nil
    }

    private var granted: Bool {
        let now = Core.shared.permissions
        guard current == .control else { return now.screen_recording }
        return wasChosen ? now.control == .all : now.control != .none
    }

    /// Once a second. Whether the permission is there.
    private func check() -> Bool {
        Core.shared.refreshPermissions(fresh: true)
        if granted, !done {
            done = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { self.finish() }
        }
        return done
    }

    private func finish() {
        guard done, current != nil else { return }
        // With chosen apps the user may still be adding some: System Settings keeps the front.
        let comeBack = !(current == .control && Core.shared.permissions.control == .chosen)
        stop()
        if comeBack { panel.comeBack() }
    }

    /// Quits AnyCU and opens it again, for a macOS that applies the permission only then.
    func reopen() {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", "while /bin/kill -0 \(ProcessInfo.processInfo.processIdentifier) 2>/dev/null; do sleep 0.2; done; /usr/bin/open \"$0\"",
                       Bundle.main.bundlePath]
        guard (try? p.run()) != nil else { return }
        NSApp.terminate(nil)
    }
}

/// The floating panel: one line for each step, with the control to click drawn beside it.
struct PermissionPanelView: View {
    let title: String
    let steps: [PermissionGuide.Step]
    private var helper: PermissionHelper { PermissionHelper.shared }

    var body: some View {
        GuidePanel(title: helper.done ? "Allowed" : title, done: helper.done, close: helper.stop) {
            ForEach(Array(steps.enumerated()), id: \.offset) { i, step in
                GuideLine(number: i + 1, spoken: step.text) {
                    words(step.short)
                    drawing(step.draw)
                }
            }
        }
    }

    /// The step's words, with AnyCU's icon before its name: that icon is what the user looks for in macOS's list.
    @ViewBuilder private func words(_ text: String) -> some View {
        if let at = text.range(of: PermissionGuide.app) {
            HStack(spacing: 4) {
                Text(text[..<at.lowerBound].trimmingCharacters(in: .whitespaces))
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 16, height: 16)
                Text(text[at.lowerBound...])
            }
        } else {
            Text(text)
        }
    }

    @ViewBuilder private func drawing(_ what: String) -> some View {
        switch what {
        case "": EmptyView()
        case "+":
            Image(systemName: "plus").font(.caption.weight(.semibold)).frame(width: 20, height: 18)
                .background(.quaternary, in: .rect(cornerRadius: 5))
        case "switch":
            Capsule().fill(.green).frame(width: 28, height: 16)
                .overlay(alignment: .trailing) { Circle().fill(.white).padding(2) }
        default: Chip(text: what)
        }
    }
}
