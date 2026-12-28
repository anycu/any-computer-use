import AppKit
import CAnyCU
import ServiceManagement
import SwiftUI

/// Uninstall AnyCU… (Settings → Advanced). The core takes AnyCU out of the agents and Chrome
/// (`anycu-runtime/src/uninstall.rs`); the login item, the state folder and the app itself go from here.
@MainActor
enum Uninstall {
    struct Failure: Decodable, Identifiable {
        var what: String
        var why: String
        var by_hand: String
        var id: String { what }
    }

    /// Only a copy that was installed: a dev or trial build must not disconnect agents that use another one.
    static var available: Bool {
        !us_is_dev() && !Core.isProbe
            && LaunchRules.place(of: Bundle.main.bundleURL.path, home: FileManager.default.homeDirectoryForCurrentUser.path) == .applications
    }

    static func plan(data: Bool) -> [String] {
        Core.shared.command(["cmd": "uninstall_plan", "data": data])["plan"] as? [String] ?? []
    }

    /// Does it. Nothing failed: the app is gone and this doesn't return. Otherwise what failed, and whether the app
    /// is in the Trash all the same. While an agent still points at AnyCU, AnyCU and its settings stay.
    static func run(deletes: Bool) async -> (failures: [Failure], trashed: Bool) {
        guard available else { return ([], false) }
        Core.shared.stopAll()
        // (Off the main thread: it runs the agents' own commands.)
        let data = await Task.detached { try? JSONSerialization.data(withJSONObject: Core.run(["cmd": "uninstall"])) }.value
        guard let r = data.flatMap({ try? JSONDecoder().decode(Reply.self, from: $0) }) else {
            return ([.init(what: "AnyCU could not be uninstalled.", why: "It gave no answer.", by_hand: "Quit AnyCU, open it and try again.")], false)
        }
        var failures = r.failed
        if SMAppService.mainApp.status == .enabled {
            do { try await SMAppService.mainApp.unregister() } catch {
                failures.append(.init(what: "AnyCU still opens at login.", why: error.localizedDescription,
                                      by_hand: "Remove it in System Settings → General → Login Items."))
            }
        }
        guard r.clear else { return (failures, false) }
        // The app's file must not go right after the start of the app or of an agent's bridge (install.sh, SETTLE).
        let giveUp = Date().addingTimeInterval(LaunchRules.settleLimit)
        while LaunchRules.unsettled(Bundle.main.bundleURL) > 0 {
            guard Date() < giveUp else {
                failures.append(.init(what: "AnyCU could not be moved to the Trash.", why: "An agent keeps starting it.",
                                      by_hand: "Quit your agents and AnyCU, then drag it from the Applications folder to the Trash."))
                return (failures, false)
            }
            try? await Task.sleep(for: .seconds(1))
        }
        do { try FileManager.default.trashItem(at: Bundle.main.bundleURL, resultingItemURL: nil) } catch {
            failures.append(.init(what: "AnyCU could not be moved to the Trash.", why: error.localizedDescription,
                                  by_hand: "Quit AnyCU and drag it from the Applications folder to the Trash."))
            return (failures, false)
        }
        if deletes {
            let folder = r.folder
            do { try FileManager.default.removeItem(atPath: folder) } catch {
                failures.append(.init(what: "Your settings and activity could not be deleted.", why: error.localizedDescription,
                                      by_hand: "Delete the folder \(folder)."))
            }
            // (Only when it holds nothing else.)
            rmdir((folder as NSString).deletingLastPathComponent)
            UserDefaults.standard.removePersistentDomain(forName: Bundle.main.bundleIdentifier ?? "")
        }
        if failures.isEmpty { quit() }
        return (failures, true)
    }

    /// At once: a quit in the usual way would write the settings and the windows' places back.
    static func quit() -> Never {
        DockPanel.shared.resetTile()
        UserDefaults.standard.synchronize()
        exit(0)
    }

    private struct Reply: Decodable {
        var clear: Bool
        var failed: [Failure]
        var folder: String
    }
}

struct UninstallSheet: View {
    /// Given by the offscreen renderer; the app asks the core.
    var plan: [String]?
    @State var failures: [Uninstall.Failure] = []
    @State private var data = false
    @State private var working = false
    @State private var trashed = false
    @State private var listed: [String] = []
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            Form {
                if failures.isEmpty {
                    Section {
                        ForEach(plan ?? listed, id: \.self) { Text($0) }
                        Toggle("Also delete my settings and activity", isOn: $data).disabled(working)
                    } header: {
                        Text("Uninstall AnyCU?")
                        Text("Every agent stops now. Then AnyCU does this:")
                    }
                } else {
                    Section {
                        ForEach(failures) { f in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(f.what)
                                Text(f.by_hand)
                                Text(f.why).font(.callout).foregroundStyle(.secondary)
                            }
                        }
                    } header: {
                        Text(trashed ? "AnyCU is in the Trash, but this is left" : "AnyCU is still here: this could not be done")
                    } footer: {
                        if !trashed { Text("The rest is done. Your settings are kept. Do this by hand, then choose Uninstall AnyCU… again.") }
                    }
                }
                Section {
                    LabeledContent {
                        Button("Open System Settings") { open(PermissionGuide.shared.control.url) }
                    } label: {
                        Text(PermissionGuide.shared.control.title)
                        Text("Remove AnyCU from the list.")
                    }
                    LabeledContent {
                        Button("Open System Settings") { open(PermissionGuide.shared.recording.url) }
                    } label: {
                        Text(PermissionGuide.shared.recording.title)
                        Text("Remove AnyCU from the list.")
                    }
                    LabeledContent {
                        Button("Open Chrome") { ExtensionGuide.shared.openPage() }.disabled(ExtensionGuide.chrome == nil)
                    } label: {
                        Text("Chrome extension")
                        Text("If you added it, remove it on Chrome's Extensions page.")
                    }
                } header: {
                    Text("Only you can remove these")
                } footer: {
                    Text("Copies of your agents' settings from before AnyCU stay beside them (their names end in .anycu-backup).")
                }
            }
            .formStyle(.grouped)
            HStack {
                if working { ProgressView().controlSize(.small) }
                Spacer()
                if trashed {
                    Button("Quit AnyCU") { Uninstall.quit() }.keyboardShortcut(.defaultAction)
                } else {
                    Button(failures.isEmpty ? "Cancel" : "Close", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction).disabled(working)
                    if failures.isEmpty { Button("Uninstall", role: .destructive, action: go).disabled(working) }
                }
            }
            .padding()
        }
        .frame(width: 540, height: 610)
        .interactiveDismissDisabled(working || trashed)
        .task(id: data) { if plan == nil { listed = Uninstall.plan(data: data) } }
    }

    private func open(_ address: String) {
        if let url = URL(string: address) { NSWorkspace.shared.open(url) }
    }

    private func go() {
        working = true
        Task {
            (failures, trashed) = await Uninstall.run(deletes: data)
            working = false
        }
    }
}
