import SwiftUI

/// The onboarding in every state, filled with samples: drawn by the renderer (`RenderUI`) and shown in the real
/// window by the dev hook `welcome-step`.
@MainActor
enum OnboardingSamples {
    static func make(_ step: OnboardingModel.Step, perApp: Bool = true, _ fill: (OnboardingModel) -> Void = { _ in }) -> OnboardingModel {
        let m = OnboardingModel(live: false)
        m.frozen = true
        m.guide = .load(perApp: perApp)
        m.step = step
        m.chromeInstalled = true
        m.mcpPath = "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp"
        m.stopShortcut = "ctrl+option+cmd+."
        m.pauseShortcut = "ctrl+option+cmd+p"
        m.launchAtLogin = true  // as in new settings
        fill(m)
        return m
    }

    private static func agent(_ id: String, _ name: String, current: Bool = false, detail: String? = nil) -> AgentStatus {
        AgentStatus(id: id, name: name, installed: true, connected: current, current: current, bypass_servers: [], detail: detail)
    }

    private static let t3 = "Claude Code: everywhere, through its own connection. Codex: only inside T3 Code"
    private static let task = TaskInfo(id: "t", agent: "Claude", program: "Claude Code", started: 0, last_call: 0, state: .working, runs: [],
                                      app: "TextEdit", bundle_id: "com.apple.TextEdit", last: "", actions: 1, left_open: [], closed: [], idle_end_seconds: 10)

    /// By name: the renderer's files are called after them.
    static var all: [(name: String, model: OnboardingModel)] {
        [
            ("welcome", make(.welcome)),
            ("permissions-none", make(.permissions)),
            ("permissions-asked", make(.permissions) { $0.guiding = .control }),
            ("permissions-control-allowed", make(.permissions) { $0.control = .all }),
            ("permissions-recording-asked", make(.permissions) { $0.control = .all; $0.guiding = .recording }),
            ("permissions-recording-waited", make(.permissions) { $0.control = .all; $0.guiding = .recording; $0.waitedLong = true }),
            // The most text the card can hold.
            ("permissions-chosen-apps", make(.permissions) { $0.control = .chosen; $0.waitedLong = true }),
            ("permissions-both", make(.permissions) { $0.control = .all; $0.recording = true }),
            ("permissions-extension-asked", make(.permissions) { $0.control = .all; $0.recording = true; $0.guidingChrome = true }),
            ("permissions-all-done", make(.permissions) { $0.control = .all; $0.recording = true; $0.chromeConnected = true }),
            ("permissions-before-27.3", make(.permissions, perApp: false)),
            ("permissions-again", make(.permissions) { $0.form = .again; $0.recording = true }),
            ("permissions-again-allowed", make(.permissions) { $0.form = .again; $0.control = .all; $0.recording = true }),
            ("agents-looking", make(.agents)),
            ("agents-found", make(.agents) {
                $0.agents = [agent("claude-code", "Claude Code", current: true), agent("codex", "Codex (and ChatGPT)"), agent("t3-code", "T3 Code")]
                $0.ticked = ["codex", "t3-code"]
            }),
            // As the step opens on a new Mac: Connect waits for a tick.
            ("agents-none-ticked", make(.agents) {
                $0.agents = [agent("claude-code", "Claude Code"), agent("codex", "Codex (and ChatGPT)"), agent("t3-code", "T3 Code")]
            }),
            ("agents-connecting", make(.agents) {
                $0.agents = [agent("claude-code", "Claude Code", current: true), agent("codex", "Codex (and ChatGPT)"), agent("t3-code", "T3 Code")]
                $0.ticked = ["codex", "t3-code"]
                $0.connecting = true
            }),
            ("agents-one-error", make(.agents) {
                $0.agents = [agent("claude-code", "Claude Code", current: true), agent("codex", "Codex (and ChatGPT)"),
                             agent("t3-code", "T3 Code", current: true, detail: t3)]
                $0.errors = ["codex": "~/.codex/config.toml could not be read. Nothing was changed."]
            }),
            ("agents-one-note", make(.agents) {
                $0.agents = [agent("claude-code", "Claude Code", current: true), agent("codex", "Codex (and ChatGPT)"), agent("cursor", "Grok Build (Cursor)", current: true)]
                // newcomers.rs `connected`
                $0.notes = ["claude-code": "Claude Code starts turned off, because Claude, from the same maker, is turned off. You can turn it on in Settings → Agents.",
                            "cursor": "AnyCU refuses new programs now, so it will refuse Cursor. You can change that in Settings → Agents, under \"A new program\"."]
            }),
            ("agents-many", make(.agents) {
                $0.agents = [agent("claude-code", "Claude Code", current: true), agent("claude", "Claude"), agent("codex", "Codex (and ChatGPT)"),
                             agent("t3-code", "T3 Code", current: true, detail: t3), agent("cursor", "Grok Build (Cursor)"), agent("gemini", "Gemini CLI"),
                             agent("opencode", "OpenCode", detail: "Connected to another copy of AnyCU."), agent("windsurf", "Devin Desktop (Windsurf)", detail: "Connected for its older versions only."),
                             agent("zed", "Zed"), agent("vscode", "VS Code (Copilot)"), agent("antigravity", "Antigravity"),
                             agent("muse-code", "Muse Code"), agent("kiro", "Kiro"), agent("amp", "Amp"), agent("droid", "Factory Droid"),
                             agent("warp", "Warp"), agent("cline", "Cline CLI")]
                $0.ticked = ["claude", "codex", "cursor", "gemini", "opencode", "windsurf", "zed"]
            }),
            ("agents-none", make(.agents) { $0.agents = [] }),
            ("task-waiting", make(.task)),
            ("task-working", make(.task) { $0.firstTask = task }),
            ("task-finished", make(.task) { $0.firstTask = task; $0.firstTask?.state = .done }),
            ("done", make(.done)),
        ]
    }

    /// The guides' floating panels.
    static var panels: [(name: String, view: AnyView)] {
        let new = PermissionGuide.load(perApp: true), old = PermissionGuide.load(perApp: false)
        func permission(_ row: PermissionGuide.Row) -> AnyView { AnyView(PermissionPanelView(title: row.title, steps: row.steps)) }
        return [
            ("control", permission(new.control)),
            ("control-before-27.3", permission(old.control)),
            ("recording", permission(new.recording)),
            ("extension", AnyView(ExtensionPanelView(connected: false))),
            ("extension-connected", AnyView(ExtensionPanelView(connected: true))),
        ]
    }
}
