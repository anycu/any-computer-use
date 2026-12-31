import SwiftUI

/// Every Settings pane `AnyCU --render-ui` draws, as wide as in the window and as tall as its rows, over
/// sample settings: no agent is asked about and none of the user's settings are read.
@MainActor
enum RenderSettings {
    /// The window (`WindowOpener`), and what its sidebar leaves of its width.
    static let window = CGSize(width: 880, height: 620)
    private static let pane = CGSize(width: 670, height: 620)

    /// `save`: view, size (its height the least), file name, and what to set just before it is drawn.
    static func draw(_ look: String, _ save: (AnyView, CGSize, String, @escaping () -> Void) -> Void) {
        guard let sample = sample() else { return }
        Core.shared.version = Core.shared.command(["cmd": "state"])["version"] as? String ?? ""
        func put(_ view: some View, _ name: String, _ change: @escaping (inout Settings) -> Void = { _ in }) {
            save(AnyView(view.formStyle(.grouped)), pane, "\(look)-settings-\(name)") {
                var s = sample
                change(&s)
                Core.shared.settings = s
            }
        }
        put(GeneralPane(), "general")
        put(GeneralPane(), "general-no-dock") { $0.general.show_in_dock = false }
        put(AgentsPane(loaded: agents), "agents")
        put(AppsPane(), "apps")
        put(ApprovalsPane(), "approvals")
        put(ApprovalsPane(), "approvals-autonomous") { $0.approvals.autonomy = .autonomous }
        put(ApprovalsPane(), "approvals-unattended") { $0.approvals.autonomy = .unattended }
        put(ApprovalsPane(), "approvals-every-step") { $0.approvals.autonomy = .ask_every_step }
        put(BrowsersPane(), "browsers")
        put(PreviewPane(), "preview")
        put(PrivacyPane(), "privacy")
        put(AdvancedPane(), "advanced")
        let file = #"{"version": 7, "approvals": {"autonomy": "autonomous", "ask_before_magic": true}, "privacy": {"keep_days": 30}, "apps": {"blocked": []}}"#
        // The file is read against the core's own settings, so it gets the sample first.
        if let data = try? JSONEncoder().encode(sample), let s = try? JSONSerialization.jsonObject(with: data) {
            Core.shared.command(["cmd": "set_settings", "settings": s])
        }
        if let found = SettingsTransfer.read(file, name: "AnyCU Settings.json") {
            save(AnyView(ImportSheet(found: found)), CGSize(width: 540, height: 480), "\(look)-settings-import-sheet") {
                Core.shared.settings = sample
                Core.shared.settings?.approvals.require_auth_to_loosen = true
            }
        }
        let plan = ["Disconnects Claude Code", "Disconnects Codex", "Removes the file that tells Chrome where AnyCU is",
                    "Removes AnyCU from the apps that open at login", "Quits AnyCU and moves it to the Trash"]
        let failed = Uninstall.Failure(what: "Codex is still connected.", why: "codex is not installed",
                                       by_hand: "Remove \"anycu\" from the MCP servers in Codex's settings.")
        for (name, sheet) in [("uninstall-sheet", UninstallSheet(plan: plan)), ("uninstall-failed", UninstallSheet(plan: plan, failures: [failed]))] {
            save(AnyView(sheet), CGSize(width: 540, height: 610), "\(look)-settings-\(name)") {}
        }
        save(AnyView(ExportOption().padding()), CGSize(width: 320, height: 50), "\(look)-settings-export-option") {}
    }

    private struct ExportOption: NSViewRepresentable {
        func makeNSView(context: Context) -> NSButton { SettingsTransfer.agentsBox() }
        func updateNSView(_ v: NSButton, context: Context) {}
    }

    static func sample() -> Settings? {
        guard var s = defaults() else { return nil }
        s.apps.blocked = ["com.apple.Photos"]
        s.apps.rules = ["com.apple.Notes": .full, "com.apple.mail": .see]
        s.approvals.extra_risky_words = ["wire"]
        s.approvals.extra_messaging_apps = ["com.apple.Notes"]
        s.agents.rules = [
            "Claude Code": .init(enabled: true, max_tier: .full, identity: "team:Q6L2SF6YDW",
                                 program: "~/.local/share/claude/versions/2.1.357 (signed: com.anthropic.claude-code, team Q6L2SF6YDW)"),
            "Codex": .init(enabled: true, max_tier: .type, identity: "team:2DC432GLL2",
                            program: "/opt/homebrew/bin/codex (signed: codex, team 2DC432GLL2)"),
            "my-script": .init(enabled: false, max_tier: .full, identity: "path:/usr/local/bin/my-script"),
        ]
        s.browsers.allowed_sites = ["en.wikipedia.org", "github.com"]
        s.browsers.blocked_sites = ["bank.example.com"]
        return s
    }

    private static let agents: [AgentStatus] = [
        .init(id: "claude-code", name: "Claude Code", installed: true, connected: true, current: true, bypass_servers: []),
        .init(id: "codex", name: "Codex (and ChatGPT)", installed: true, connected: true, current: false, bypass_servers: ["computer-use"]),
        .init(id: "cursor", name: "Grok Build (Cursor)", installed: true, connected: false, current: false, bypass_servers: []),
        .init(id: "zed", name: "Zed", installed: false, connected: false, current: false, bypass_servers: []),
    ]
}
