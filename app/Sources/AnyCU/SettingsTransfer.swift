import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// Export and Import (Settings → Advanced). What a file changes is worked out by the core
/// (`anycu-policy/src/transfer.rs`) and applied like every other change (`Core.save`).
struct SettingsImport: Decodable, Identifiable {
    struct Change: Decodable, Identifiable {
        var key: String
        var was: String
        var now: String
        var id: String { key }
    }
    var settings: Settings
    var changes: [Change]
    var loosens: [String]
    var unknown: [String]
    /// The file, set here.
    var name: String? = nil
    var text: String? = nil
    var id: String { name ?? "" }
}

@MainActor
enum SettingsTransfer {
    /// The one choice of the Export panel.
    static func agentsBox() -> NSButton {
        let box = NSButton(checkboxWithTitle: "Include the agents AnyCU knows", target: nil, action: nil)
        box.toolTip = "Their access and colours. They belong to the programs on this Mac."
        return box
    }

    static func export() {
        let panel = NSSavePanel(), box = agentsBox()
        panel.nameFieldStringValue = "AnyCU Settings.json"
        panel.allowedContentTypes = [.json]
        panel.accessoryView = padded(box)
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let r = Core.shared.command(["cmd": "export_settings", "agents": box.state == .on])
        do {
            guard let text = r["text"] as? String else { throw CocoaError(.fileWriteUnknown) }
            try text.write(to: url, atomically: true, encoding: .utf8)
        } catch {
            tell("The settings were not exported.", error.localizedDescription)
        }
    }

    /// The file the user picks, read but not applied; nil when they cancel or it can't be used (they are told why).
    static func choose() -> SettingsImport? {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        panel.prompt = "Choose"
        guard panel.runModal() == .OK, let url = panel.url else { return nil }
        // (Settings are a few kilobytes: anything large isn't read at all.)
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0
        let text = size < 1_000_000 ? (try? String(contentsOf: url, encoding: .utf8)) ?? "" : ""
        return read(text, name: url.lastPathComponent)
    }

    static func read(_ text: String, name: String) -> SettingsImport? {
        let r = Core.shared.command(["cmd": "read_settings", "text": text])
        guard let v = r["import"], let data = try? JSONSerialization.data(withJSONObject: v),
              var found = try? JSONDecoder().decode(SettingsImport.self, from: data) else {
            tell("“\(name)” can't be imported.", r["error"] as? String ?? "Nothing was changed.")
            return nil
        }
        found.name = name
        found.text = text
        return found
    }

    private static func tell(_ title: String, _ text: String) {
        let a = NSAlert()
        a.messageText = title
        a.informativeText = text
        a.runModal()
    }

    private static func padded(_ v: NSView) -> NSView {
        let box = NSStackView(views: [v])
        box.edgeInsets = NSEdgeInsets(top: 10, left: 16, bottom: 10, right: 16)
        return box
    }
}

/// What an import would do, before anything is changed.
struct ImportSheet: View {
    @State var found: SettingsImport
    @Environment(\.dismiss) private var dismiss
    private var confirms: Bool { Core.shared.settings?.approvals.require_auth_to_loosen == true }

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    if found.changes.isEmpty { Text("Nothing: every setting in this file is already as it is here.").foregroundStyle(.secondary) }
                    ForEach(found.changes) { c in
                        LabeledContent {
                            Text("\(c.was) → \(c.now)").multilineTextAlignment(.trailing)
                        } label: {
                            Text(c.key).font(.callout.monospaced())
                        }
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("\(c.key), from \(c.was) to \(c.now)")
                        .accessibilityAddTraits(.isStaticText)
                    }
                } header: {
                    Text("Import “\(found.name ?? "")”?")
                    Text(found.changes.count == 1 ? "1 setting changes. Everything else stays as it is." : "\(found.changes.count) settings change. Everything else stays as it is.")
                }
                if !found.loosens.isEmpty {
                    Section {
                        ForEach(found.loosens, id: \.self) { why in
                            Label { Text(why.prefix(1).uppercased() + why.dropFirst()) } icon: {
                                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                            }
                        }
                    } header: {
                        Text("Gives agents more freedom")
                    } footer: {
                        if confirms { Text("Import asks for Touch ID or your password first.") }
                    }
                }
                if !found.unknown.isEmpty {
                    Section {
                        ForEach(found.unknown, id: \.self) { Text($0).font(.callout.monospaced()) }
                    } header: {
                        Text("Not known to this version of AnyCU")
                    } footer: {
                        Text("These are left out.")
                    }
                }
            }
            .formStyle(.grouped)
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Import", action: apply).keyboardShortcut(.defaultAction).disabled(found.changes.isEmpty)
            }
            .padding()
        }
        .frame(width: 540, height: 480)
    }

    /// Read once more: a setting may have changed while the sheet was open. If that changes what the file does, the
    /// sheet shows it and asks again.
    private func apply() {
        guard let text = found.text, let now = SettingsTransfer.read(text, name: found.name ?? "") else { return dismiss() }
        guard now.changes.map({ $0.key + $0.was }) == found.changes.map({ $0.key + $0.was }), now.loosens == found.loosens else {
            found = now
            return
        }
        dismiss()
        Core.shared.save(now.settings)
    }
}
