import AppKit
import SwiftUI
import UniformTypeIdentifiers

enum SettingsPane: String, CaseIterable, Identifiable {
    case general, agents, apps, approvals, browsers, preview, privacy, advanced
    var id: String { rawValue }
    var title: String {
        switch self {
        case .general: "General"
        case .agents: "Agents"
        case .apps: "Apps"
        case .approvals: "Approvals"
        case .browsers: "Browsers"
        case .preview: "Preview"
        case .privacy: "Privacy"
        case .advanced: "Advanced"
        }
    }
    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .agents: "person.2"
        case .apps: "square.grid.2x2"
        case .approvals: "hand.raised"
        case .browsers: "globe"
        case .preview: "pip"
        case .privacy: "lock.shield"
        case .advanced: "slider.horizontal.3"
        }
    }
}

@MainActor
@Observable
final class SettingsModel {
    static let shared = SettingsModel()
    var pane: SettingsPane = .general
    var query = ""
    /// The row a search result points at: scrolled to and marked for a moment.
    var target: String?

    /// A pane, or a search result's row (opens its pane and scrolls to it).
    func choose(_ id: String) {
        if let p = SettingsPane(rawValue: id) {
            pane = p
        } else if let r = SettingItem.all.first(where: { $0.id == id }) {
            pane = r.pane
            target = r.id
        }
    }

    private init() {
        // Tests (dev hooks only): `io.github.anycu.dev.settings` with `query` (typed into the search field,
        // which a posted AXValue doesn't reach) and/or `choose` (a pane or a result's row id).
        guard Core.devHooks else { return }
        DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("io.github.anycu.dev.settings"), object: nil, queue: .main
        ) { n in
            let info = n.userInfo ?? [:]
            MainActor.assumeIsolated {
                let m = SettingsModel.shared
                if let q = info["query"] as? String { m.query = q }
                if let c = info["choose"] as? String { m.choose(c) }
            }
        }
    }
}

struct SettingsWindow: View {
    @Bindable var model = SettingsModel.shared

    init() {
        #if DEBUG
        SettingItem.selfCheck()
        #endif
    }

    private var results: [SettingItem] {
        let q = model.query.trimmingCharacters(in: .whitespaces)
        return SettingItem.all.filter { "\($0.title) \($0.keywords) \($0.pane.title)".localizedStandardContains(q) }
    }

    /// Panes while the search field is empty, matching rows while it isn't.
    private var selection: Binding<String?> {
        Binding(
            get: { model.query.isEmpty ? model.pane.rawValue : model.target },
            set: { v in if let v { model.choose(v) } })
    }

    var body: some View {
        NavigationSplitView {
            List(selection: selection) {
                if model.query.isEmpty {
                    ForEach(SettingsPane.allCases) { p in
                        Label(p.title, systemImage: p.symbol).tag(p.rawValue)
                    }
                } else {
                    ForEach(results) { r in
                        Label {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(r.title).lineLimit(2)
                                Text(r.pane.title).font(.caption).foregroundStyle(.secondary)
                            }
                        } icon: {
                            Image(systemName: r.pane.symbol)
                        }
                        .tag(r.id)
                    }
                }
            }
            .overlay {
                if !model.query.isEmpty && results.isEmpty { ContentUnavailableView.search(text: model.query) }
            }
            .searchable(text: $model.query, placement: .sidebar, prompt: "Search")
            .navigationSplitViewColumnWidth(min: 190, ideal: 210)
        } detail: {
            ScrollViewReader { proxy in
                Group {
                    switch model.pane {
                    case .general: GeneralPane()
                    case .agents: AgentsPane()
                    case .apps: AppsPane()
                    case .approvals: ApprovalsPane()
                    case .browsers: BrowsersPane()
                    case .preview: PreviewPane()
                    case .privacy: PrivacyPane()
                    case .advanced: AdvancedPane()
                    }
                }
                .formStyle(.grouped)
                .navigationTitle(model.pane.title)
                .task(id: model.target) {
                    guard let id = model.target else { return }
                    // The pane may have just been switched: let its rows lay out first.
                    try? await Task.sleep(for: .milliseconds(120))
                    withAnimation { proxy.scrollTo(id, anchor: .center) }
                    try? await Task.sleep(for: .seconds(1.5))
                    if model.target == id { withAnimation { model.target = nil } }
                }
            }
        }
        .frame(minWidth: 760, minHeight: 540)
    }
}

// MARK: - Search index

/// One searchable row: `id` is the row's `.settingRow(id)` in its pane.
struct SettingItem: Identifiable {
    let id: String
    let pane: SettingsPane
    let title: String
    let keywords: String

    static let all: [SettingItem] = [
        .init(id: "accessibility", pane: .general, title: PermissionGuide.shared.control.title, keywords: "permission privacy allow grant control apps accessibility system app protection override"),
        .init(id: "screen-recording", pane: .general, title: PermissionGuide.shared.recording.title, keywords: "permission privacy allow grant capture screenshot picture screen recording"),
        .init(id: "login", pane: .general, title: "Open at login", keywords: "startup launch start boot"),
        .init(id: "menu-bar", pane: .general, title: "Show in the menu bar", keywords: "icon status item menubar hide"),
        .init(id: "dock", pane: .general, title: "Show in the Dock", keywords: "dock icon launcher command tab"),
        .init(id: "dock-cursor", pane: .general, title: "The agent's cursor rests in the Dock icon", keywords: "dock icon cursor pointer fly animation"),
        .init(id: "awake", pane: .general, title: "Keep the Mac awake while an agent works", keywords: "sleep display screen caffeinate energy power"),
        .init(id: "stop-all", pane: .general, title: "Stop all", keywords: "shortcut hotkey keyboard kill emergency halt"),
        .init(id: "pause-all", pane: .general, title: "Pause or resume all", keywords: "shortcut hotkey keyboard"),
        .init(id: "updates", pane: .general, title: "Check for updates every day", keywords: "new version upgrade github release"),
        .init(id: "check-now", pane: .general, title: "Check for updates now", keywords: "new version upgrade current installed"),

        .init(id: "connect", pane: .agents, title: "Connected agents", keywords: "connect disconnect mcp claude code codex t3 install status"),
        .init(id: "other-agent", pane: .agents, title: "Any other agent", keywords: "mcp server json config harness snippet"),
        .init(id: "allow-new", pane: .agents, title: "A new program", keywords: "allow new agents unknown programs ask signature block"),
        .init(id: "agent-list", pane: .agents, title: "Agents AnyCU knows", keywords: "turn off disable most access limit forget signer"),
        .init(id: "answers-in-chat", pane: .agents, title: "Answers in chat", keywords: "elicitation approve allow question card conversation reply agent app"),
        .init(id: "answers-all-in-chat", pane: .agents, title: "Also paying and other questions asked in every mode", keywords: "answers in chat elicitation approve pay card number terminal clipboard files opt in autonomous"),
        .init(id: "user-window", pane: .agents, title: "The window you're using", keywords: "focus keyboard coexist my window front"),
        .init(id: "same-window", pane: .agents, title: "Two agents, one window", keywords: "share wait busy conflict lease"),
        .init(id: "same-window-wait", pane: .agents, title: "Longest wait", keywords: "timeout busy window two agents"),

        .init(id: "hidden-apps", pane: .apps, title: "Always hidden from agents", keywords: "blocked fixed terminal automation system settings keychain password manager agent"),
        .init(id: "blocked-apps", pane: .apps, title: "Blocked apps", keywords: "block hide never deny forbid app"),
        .init(id: "app-rules", pane: .apps, title: "Apps with their own rule", keywords: "per app tier access full ask see click type"),
        .init(id: "default-tier", pane: .apps, title: "Access for other apps", keywords: "default tier every other app new apps see click type full ask first"),

        .init(id: "autonomy", pane: .approvals, title: "How much agents do on their own", keywords: "autonomous unattended balanced ask every step yolo confirm no questions"),
        .init(id: "payments", pane: .approvals, title: "Paying", keywords: "ask before pay buy purchase order checkout subscribe donate money every mode autonomous"),
        .init(id: "sign-ins", pane: .approvals, title: "Sign-ins are handed to me", keywords: "login log in password sign in hand off every mode autonomous"),
        .init(id: "sensitive-text", pane: .approvals, title: "Card numbers and keys typed into a web page", keywords: "ask before credit card iban ssn social security api key sensitive"),
        .init(id: "terminals", pane: .approvals, title: "Typing into a terminal", keywords: "ask before shell console command vs code cursor xterm every mode autonomous"),
        .init(id: "risky-buttons", pane: .approvals, title: "Risky buttons", keywords: "ask before send buy delete post share merge deploy"),
        .init(id: "send-keys", pane: .approvals, title: "Return in messaging and mail apps", keywords: "ask before send message enter chat slack mail"),
        .init(id: "file-transfers", pane: .approvals, title: "Files going to another drive", keywords: "ask before copy move usb disk server volume finder"),
        .init(id: "unknown-targets", pane: .approvals, title: "Clicks on unlabeled spots", keywords: "ask before coordinates pixel unknown target"),
        .init(id: "risky-words", pane: .approvals, title: "More risky words", keywords: "custom words buttons labels"),
        .init(id: "messaging-apps", pane: .approvals, title: "More messaging apps", keywords: "custom return sends chat"),
        .init(id: "timeout", pane: .approvals, title: "Decline after", keywords: "timeout answer wait expire card"),
        .init(id: "sound", pane: .approvals, title: "Play a sound", keywords: "approval card alert notification chime audio"),
        .init(id: "touch-id", pane: .approvals, title: "Confirm with Touch ID to loosen a rule", keywords: "password authenticate security lock protect"),

        .init(id: "extension", pane: .browsers, title: "Chrome extension", keywords: "chrome extension connected version install"),
        .init(id: "tabs-in", pane: .browsers, title: "With the Chrome extension, an agent's pages open in", keywords: "tab group chrome own my window"),
        .init(id: "close-tabs", pane: .browsers, title: "Close an agent's tab group when it's done", keywords: "tabs clean up end task"),
        .init(id: "close-window", pane: .browsers, title: "Close an agent's own browser window when it's done", keywords: "window clean up end task safari firefox"),
        .init(id: "new-sites", pane: .browsers, title: "Ask before a new website", keywords: "sites domains allow first visit"),
        .init(id: "allowed-sites", pane: .browsers, title: "Allowed websites", keywords: "sites domains allow list forget remove"),
        .init(id: "blocked-sites", pane: .browsers, title: "Blocked websites", keywords: "sites domains block list deny forbid"),

        .init(id: "show", pane: .preview, title: "Show the preview", keywords: "live window picture in picture never approvals"),
        .init(id: "minimized", pane: .preview, title: "When minimized", keywords: "tab edge hidden pill"),
        .init(id: "size", pane: .preview, title: "Size", keywords: "width preview small large"),
        .init(id: "cursor", pane: .preview, title: "Agent cursor on windows", keywords: "pointer overlay mouse colour"),
        .init(id: "cursor-idle", pane: .preview, title: "While an agent waits", keywords: "cursor pointer float rock swivel still idle motion animation"),
        .init(id: "cursor-glow", pane: .preview, title: "Cursor glow", keywords: "pointer halo light shine colour color breathe pulse"),
        .init(id: "hide-watching", pane: .preview, title: "Hide the preview while I'm in the agent's window", keywords: "watching front hide"),
        .init(id: "hide-full-screen", pane: .preview, title: "Hide the preview while an app is full screen", keywords: "video fullscreen hide"),

        .init(id: "where-data-goes", pane: .privacy, title: "Where agents' data goes", keywords: "model provider anthropic openai cloud local updates github"),
        .init(id: "redact", pane: .privacy, title: "Hide secrets from agents", keywords: "redact passwords one-time codes otp tokens api keys"),
        .init(id: "keep-days", pane: .privacy, title: "Keep activity for", keywords: "activity log history retention days"),
        .init(id: "keep-shots", pane: .privacy, title: "Keep screenshots", keywords: "activity log pictures images"),
        .init(id: "shot-space", pane: .privacy, title: "Space for screenshots", keywords: "disk storage megabytes limit"),
        .init(id: "activity-files", pane: .privacy, title: "Delete all activity", keywords: "clear erase log show in finder"),

        .init(id: "pictures", pane: .advanced, title: "Pictures for agents", keywords: "screenshots efficient mode tokens cost tree elements"),
        .init(id: "idle-end", pane: .advanced, title: "End a task after a pause of", keywords: "idle timeout turn finish done"),
        .init(id: "close-blank", pane: .advanced, title: "Close empty windows the agent opened", keywords: "blank untitled new tab clean up"),
        .init(id: "export", pane: .advanced, title: "Export Settings…", keywords: "save share backup json file configuration script"),
        .init(id: "import", pane: .advanced, title: "Import Settings…", keywords: "load restore json file configuration script"),
        .init(id: "diagnostics", pane: .advanced, title: "Diagnostics", keywords: "version socket mcp bridge path"),
        .init(id: "reset", pane: .advanced, title: "Reset All Settings…", keywords: "defaults restore factory"),
        .init(id: "uninstall", pane: .advanced, title: "Uninstall AnyCU…", keywords: "remove delete trash disconnect clean up"),
    ].filter { Updates.available || !["updates", "check-now"].contains($0.id) }

    #if DEBUG
    static func selfCheck() {
        let ids = all.map(\.id)
        assert(Set(ids).count == ids.count, "duplicate settings search id")
        assert(all.allSatisfy { SettingsPane.allCases.contains($0.pane) && !$0.title.isEmpty && !$0.keywords.isEmpty })
    }
    #endif
}

extension View {
    /// Marks a row for search: scrolled to, and highlighted for a moment, when chosen.
    func settingRow(_ id: String) -> some View {
        self.id(id).background {
            if SettingsModel.shared.target == id {
                RoundedRectangle(cornerRadius: 6).fill(Color(nsColor: .selectedContentBackgroundColor).opacity(0.18)).padding(-6)
            }
        }
    }
}

// MARK: - Helpers

/// Binding into a settings field that saves on change.
@MainActor
func setting<T>(_ kp: WritableKeyPath<Settings, T>, default d: T) -> Binding<T> {
    Binding(
        get: { Core.shared.settings?[keyPath: kp] ?? d },
        set: { v in Core.shared.update { $0[keyPath: kp] = v } }
    )
}

@MainActor
func defaults() -> Settings? {
    Core.shared.decode(["cmd": "defaults"], key: "settings", as: Settings.self)
}

/// A list of words or bundle ids, edited one item at a time: added on Return or +, never saved per keystroke.
struct ItemList: View {
    let items: [String]
    let placeholder: String
    var label: (String) -> AnyView = { AnyView(Text($0)) }
    /// Nil: items can only be removed. Otherwise called with the typed text (never empty).
    var add: ((String) -> Void)?
    /// What + adds while the field is empty (an app picked in a panel), if anything.
    var choose: (() -> String?)?
    let remove: (String) -> Void
    @State private var draft = ""

    var body: some View {
        ForEach(items, id: \.self) { item in
            HStack {
                label(item)
                Spacer()
                Button("Remove", systemImage: "minus.circle") { remove(item) }
                    .labelStyle(.iconOnly).buttonStyle(.borderless)
            }
        }
        if let add {
            HStack {
                TextField("New item", text: $draft, prompt: Text(placeholder)).labelsHidden().onSubmit(commit)
                Button("Add", systemImage: "plus.circle") {
                    if draft.isEmpty, let v = choose?() { add(v) } else { commit() }
                }
                    .labelStyle(.iconOnly).buttonStyle(.borderless)
            }
        }
    }

    private func commit() {
        let v = draft.trimmingCharacters(in: .whitespaces)
        draft = ""
        if !v.isEmpty { add?(v) }
    }
}

/// An app's icon and name for a bundle id.
@MainActor
func appLabel(_ bundle: String) -> AnyView {
    let name = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle)
        .map { FileManager.default.displayName(atPath: $0.path).replacingOccurrences(of: ".app", with: "") } ?? bundle
    return AnyView(Label {
        Text(name)
    } icon: {
        Image(nsImage: AppIcons.icon(bundle)).resizable().frame(width: 18, height: 18)
    })
}

// MARK: - General

struct GeneralPane: View {
    private var core: Core { Core.shared }
    private var g: Settings.General? { core.settings?.general }
    var body: some View {
        Form {
            Section("Permissions") {
                PermissionRow(permission: .control).settingRow("accessibility")
                PermissionRow(permission: .recording).settingRow("screen-recording")
            }
            Section("AnyCU") {
                Toggle(isOn: setting(\.general.launch_at_login, default: true)) {
                    Text("Open at login")
                    Text("Agents can reach AnyCU as soon as you log in.")
                }.settingRow("login")
                Toggle(isOn: setting(\.general.show_menu_bar_icon, default: true)) {
                    Text("Show in the menu bar")
                    Text("Pause, Stop all, the Preview and Activity are in its menu. When it's hidden, open AnyCU again while no agent is working: you get Settings.")
                }.settingRow("menu-bar")
                Toggle(isOn: setting(\.general.show_in_dock, default: true)) {
                    Text("Show in the Dock")
                    Text("Click the Dock icon to hide the agents' cursors or bring them back; right-click it to pause or stop agents. AnyCU also appears in ⌘-Tab.")
                }.settingRow("dock")
                let dock = g?.show_in_dock ?? true
                Toggle(isOn: setting(\.general.dock_cursor, default: true)) {
                    Text("The agent's cursor rests in the Dock icon")
                    Text(dock ? "It leaves the icon when an agent starts and returns when it is done." : "Only while AnyCU is in the Dock.")
                }.settingRow("dock-cursor").disabled(!dock)
            }
            Section("While agents work") {
                Toggle(isOn: setting(\.general.keep_awake_while_working, default: true)) {
                    Text("Keep the Mac awake while an agent works")
                    Text("The display stays on while a task is open, so apps keep drawing what agents read. It sleeps as usual afterwards.")
                }.settingRow("awake")
            }
            Section("Shortcuts") {
                shortcut("Stop all", "Stops every agent at once, from any app.", \.general.stop_all_shortcut, "stop-all")
                shortcut("Pause or resume all", "Pauses every agent; press again to resume.", \.general.pause_all_shortcut, "pause-all")
            }
            if Updates.available { UpdateSettings() }
        }
    }

    private func shortcut(_ title: String, _ detail: String, _ kp: WritableKeyPath<Settings, String>, _ id: String) -> some View {
        let all = [g?.stop_all_shortcut, g?.pause_all_shortcut, g?.appshot_shortcut].compactMap { $0 }
        let value = setting(kp, default: "")
        return LabeledContent {
            ShortcutRecorder(value: value, others: all.filter { $0 != value.wrappedValue })
        } label: {
            Text(title)
            Text(detail)
        }
        .settingRow(id)
    }
}

/// Records a global shortcut the way macOS does: click, then press the keys. Escape cancels,
/// Delete clears (no shortcut). Stored in the same "ctrl+option+cmd+p" form `Hotkeys.parse` reads.
struct ShortcutRecorder: View {
    @Binding var value: String
    /// The other shortcuts: the same keys can't do two things.
    let others: [String]
    @State private var monitor: Any?

    var body: some View {
        Button {
            monitor == nil ? start() : stop()
        } label: {
            Text(monitor != nil ? "Type shortcut…" : (value.isEmpty ? "None" : Hotkeys.display(value))).frame(minWidth: 96)
        }
        .onDisappear(perform: stop)
    }

    private func start() {
        // While recording, the current shortcuts must not fire (pressing ⌃⌥⌘. would stop every agent).
        if !Core.devHooks { Hotkeys.shared.install(stop: "", pause: "", appshot: "") }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { e in
            record(e)
            return nil
        }
    }

    private func stop() {
        if let m = monitor { NSEvent.removeMonitor(m) }
        monitor = nil
        if !Core.devHooks, let g = Core.shared.settings?.general {
            Hotkeys.shared.install(stop: g.stop_all_shortcut, pause: g.pause_all_shortcut, appshot: g.appshot_shortcut)
        }
    }

    private func record(_ e: NSEvent) {
        let f = e.modifierFlags.intersection([.control, .option, .shift, .command])
        if f.isEmpty && e.keyCode == 53 { return stop() }                    // Escape
        if f.isEmpty && (e.keyCode == 51 || e.keyCode == 117) {             // Delete, Forward Delete
            value = ""
            return stop()
        }
        guard let key = Hotkeys.keyCodes.filter({ $0.value == UInt32(e.keyCode) }).map(\.key).sorted().first,
              !f.intersection([.control, .option, .command]).isEmpty else { return NSSound.beep() }
        let spec = ([(f.contains(.control), "ctrl"), (f.contains(.option), "option"), (f.contains(.shift), "shift"),
                     (f.contains(.command), "cmd")].filter(\.0).map(\.1) + [key]).joined(separator: "+")
        guard let parsed = Hotkeys.parse(spec),
              !others.contains(where: { o in Hotkeys.parse(o).map { $0 == parsed } ?? false }) else { return NSSound.beep() }
        value = spec
        stop()
    }
}

// MARK: - Agents

struct AgentsPane: View {
    // The Form waits for the list: rows inserted into a grouped Form after its first layout lose their section's card.
    @State private var loaded: [AgentStatus]?
    private var agents: [AgentStatus] { loaded ?? [] }
    @State private var message = ""
    private var core: Core { Core.shared }

    /// `loaded`: given by the offscreen renderer; the app asks each time the pane opens.
    init(loaded: [AgentStatus]? = nil) { _loaded = State(initialValue: loaded) }

    var body: some View {
        if loaded == nil {
            Color.clear.task { loaded = core.agents() }
        } else {
            Form {
                Section {
                    ForEach(agents) { a in
                        LabeledContent {
                            HStack {
                                if !a.current {
                                    Button(a.connected ? "Update" : "Connect") { run { core.connect(a.id) } }
                                        .disabled(!a.installed)
                                }
                                if a.connected { Button("Disconnect") { run { core.disconnect(a.id) } } }
                            }
                        } label: {
                            Label {
                                Text(a.name)
                                Text(status(a))
                                if !a.bypass_servers.isEmpty {
                                    Text("Also has \(a.bypass_servers.joined(separator: ", ")), which controls apps without AnyCU's rules.")
                                        .foregroundStyle(.orange)
                                }
                            } icon: {
                                Image(systemName: a.connected || a.current ? "checkmark.circle.fill" : "circle.dashed")
                                    .foregroundStyle(a.connected || a.current ? .green : .secondary)
                            }
                        }
                    }
                    if !message.isEmpty { Text(message).foregroundStyle(.secondary) }
                    OtherAgentSnippet(title: "Any other agent", mcpPath: core.mcpPath).settingRow("other-agent")
                } header: {
                    Text("Your agents").settingRow("connect")
                } footer: {
                    Text("Connecting adds an \"anycu\" MCP server to that agent's settings, so every session of it uses AnyCU until you disconnect it here. T3 Code uses the agents it runs: connecting it adds AnyCU to those only inside T3 Code. For Claude Code and Codex it also lets AnyCU's tools run without a second prompt in the agent, because AnyCU asks you itself.")
                }

                Section("New programs") {
                    Picker(selection: setting(\.agents.new_agents, default: .ask)) {
                        ForEach(NewAgents.allCases) { Text($0.label).tag($0) }
                    } label: {
                        Text("A new program")
                        Text("Any agent or tool on this Mac that starts AnyCU's bridge and isn't in the list below.")
                    }.settingRow("allow-new")
                }

                Section {
                    let names = (core.settings?.agents.rules ?? [:]).keys.sorted()
                    if names.isEmpty { Text("None yet").foregroundStyle(.secondary) }
                    ForEach(names, id: \.self) { AgentRuleRow(name: $0, first: $0 == names.first) }
                } header: {
                    Text("Agents AnyCU knows").settingRow("agent-list")
                } footer: {
                    Text("Each agent is tied to the program that first used its name (by code signature); another program using the name shows up as a separate agent. Control-click an agent to forget it.")
                }

                Section("Next to you") {
                    Picker(selection: setting(\.agents.user_window, default: .wait)) {
                        ForEach(UserWindow.allCases) { Text($0.label).tag($0) }
                    } label: {
                        Text("The window you're using")
                        Text("Agents never take your keyboard: they wait for you to pause and give your window back. Or keep them out of it.")
                    }.settingRow("user-window")
                    Picker(selection: setting(\.agents.same_window, default: .wait)) {
                        ForEach(SameWindow.allCases) { Text($0.label).tag($0) }
                    } label: {
                        Text("Two agents, one window")
                        Text("What happens when an agent wants a window another agent is using.")
                    }.settingRow("same-window")
                    if core.settings?.agents.same_window == .wait {
                        Picker(selection: setting(\.agents.same_window_wait_seconds, default: 120)) {
                            Text("30 seconds").tag(UInt32(30))
                            Text("2 minutes").tag(UInt32(120))
                            Text("10 minutes").tag(UInt32(600))
                            Text("1 hour").tag(UInt32(3600))
                        } label: {
                            Text("Longest wait")
                            Text("How long the second agent waits before giving up.")
                        }.settingRow("same-window-wait")
                    }
                }
            }
        }
    }

    private func status(_ a: AgentStatus) -> String {
        if !a.installed { return "Not installed" }
        if let d = a.detail { return d }
        if a.connected && a.current { return "Connected" }
        if a.connected { return "Connected to a different copy of AnyCU" }
        return "Not connected"
    }

    private func run(_ f: () -> (Bool, String)) {
        let (_, msg) = f()
        message = msg
        loaded = core.agents()
    }
}

/// One agent's access: Off, or the most it may do. A single picker for `enabled` and `max_tier`. Below it, whether
/// its chat may answer, and what.
struct AgentRuleRow: View {
    let name: String
    /// The search leads to the first agent's switch.
    let first: Bool
    private var core: Core { Core.shared }
    private var rule: Settings.AgentRule? { core.settings?.agents.rules[name] }

    var body: some View {
        Picker(selection: Binding<Tier?>(
            get: { rule?.enabled == false ? nil : (rule?.max_tier ?? .full) },
            set: { v in
                core.update {
                    var r = $0.agents.rules[name] ?? .init(enabled: true, max_tier: .full)
                    if let v { r.enabled = true; r.max_tier = v } else { r.enabled = false }
                    $0.agents.rules[name] = r
                }
            }
        )) {
            Text("Turned off").tag(Tier?.none)
            Divider()
            ForEach([Tier.see, .click, .type, .full]) { Text($0.label).tag(Tier?.some($0)) }
        } label: {
            Text(name)
            if let by = rule.flatMap(who) { Text(by) }
        }
        .contextMenu {
            Button("Forget \(name)") { core.update { $0.agents.rules.removeValue(forKey: name) } }
        }
        Toggle(isOn: Binding(
            get: { chat },
            set: { on in core.update { $0.agents.rules[name]?.answers_in_chat = on } }
        )) {
            Text("Answers in chat")
            Text((noChat ? "Its app can't show questions in its chat. " : "")
                + "Its app may show AnyCU's questions in its chat and pass on your answer. An agent that can run commands could answer for you.")
        }
        .accessibilityLabel("Answers in chat, \(name)")
        .disabled(noChat && !chat)
        .settingRow(first ? "answers-in-chat" : "answers-in-chat \(name)")
        Toggle(isOn: Binding(
            get: { chat && (autonomous || rule?.answers_all_in_chat == true) },
            set: { on in core.update { $0.agents.rules[name]?.answers_all_in_chat = on } }
        )) {
            Text("Also paying and other questions asked in every mode")
            Text((!chat ? "Turn on Answers in chat first. " : autonomous ? "On because agents work on their own (Approvals). " : "")
                + "A yes from its chat is that app's word that you answered. Sign-ins always stay on this Mac.")
        }
        .accessibilityLabel("Also paying and other questions asked in every mode, \(name)")
        .disabled(!chat || autonomous)
        .settingRow(first ? "answers-all-in-chat" : "answers-all-in-chat \(name)")
    }

    private var chat: Bool { rule?.answers_in_chat ?? false }
    private var autonomous: Bool { [.autonomous, .unattended].contains(core.settings?.approvals.autonomy) }

    /// The agent is connected, and its app said that it can't show questions.
    private var noChat: Bool {
        let runs = core.runs.filter { $0.agent.lowercased() == name.lowercased() }
        return !runs.isEmpty && !runs.contains { $0.elicits == true }
    }

    /// Who signed the program behind the agent, then the program: one form for all of them.
    private func who(_ r: Settings.AgentRule) -> String? {
        guard let id = r.identity else { return nil }
        if id.isEmpty { return "AnyCU can't tell which program this is." }
        let rest = String(id.drop { $0 != ":" }.dropFirst())
        let unsigned = "Not signed by a known developer"
        let signer = id.hasPrefix("team:") ? "Signed by team \(rest)" : id.hasPrefix("apple:") ? "Signed by Apple" : unsigned
        // The core writes "<path> (<signer>)" (`server.rs`); of an unsigned program the identity is the path.
        let path = r.program.range(of: " (", options: .backwards).map { String(r.program[..<$0.lowerBound]) } ?? r.program
        return [signer, path.isEmpty && signer == unsigned ? rest : path].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

// MARK: - Apps

struct AppsPane: View {
    private enum Adding: Identifiable { case rule, blocked; var id: Self { self } }
    @State private var adding: Adding?
    @State private var kinds: [String] = []
    private var core: Core { Core.shared }
    private var blocked: [String] { sorted(core.settings?.apps.blocked ?? []) }
    /// Apps with a tier of their own.
    private var ruled: [String] {
        sorted((core.settings?.apps.rules ?? [:]).keys.filter { !blocked.contains($0) })
    }

    var body: some View {
        Form {
            Section("Always hidden from agents") {
                Text(kinds.formatted(.list(type: .and)).sentence + ". Agents never see these, and nothing here changes that.")
                    .settingRow("hidden-apps")
            }
            Section {
                if blocked.isEmpty { Text("None yet").foregroundStyle(.secondary) }
                ItemList(items: blocked, placeholder: "", label: appLabel,
                         remove: { b in core.update { $0.apps.blocked.removeAll { $0 == b } } })
                Button("Add App…") { adding = .blocked }
            } header: {
                Text("Blocked apps").settingRow("blocked-apps")
            } footer: {
                Text("Agents never see these either. An app you remove goes back to the access every other app has.")
            }
            Section {
                if ruled.isEmpty { Text("None yet").foregroundStyle(.secondary) }
                ForEach(ruled, id: \.self) { AppTierRow(bundle: $0) }
                Button("Add App…") { adding = .rule }
            } header: {
                Text("Apps with their own rule").settingRow("app-rules")
            }
            Section("Every other app") {
                Picker(selection: setting(\.apps.default_tier, default: .type)) {
                    ForEach([Tier.ask, .see, .click, .type, .full]) { Text($0.label).tag($0) }
                } label: {
                    Text("Access for other apps")
                    Text((core.settings?.apps.default_tier ?? .type).detail)
                }.settingRow("default-tier")
            }
        }
        // Read before the first layout's end: the list is fixed.
        .onAppear { kinds = core.command(["cmd": "blocked_kinds"])["kinds"] as? [String] ?? [] }
        .sheet(item: $adding) { what in
            AddAppSheet(existing: Set(ruled + blocked)) { bundle in
                core.update {
                    // A new rule starts at the current default, so adding never loosens anything.
                    if what == .blocked { $0.apps.blocked.append(bundle) } else { $0.apps.rules[bundle] = $0.apps.default_tier }
                }
            }
        }
    }

    private func sorted(_ bundles: some Sequence<String>) -> [String] {
        bundles.sorted { name($0).localizedStandardCompare(name($1)) == .orderedAscending }
    }

    private func name(_ b: String) -> String {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: b).map { FileManager.default.displayName(atPath: $0.path) } ?? b
    }
}

private extension String {
    /// With a capital first letter, the rest as it is.
    var sentence: String { prefix(1).uppercased() + dropFirst() }
}

struct AppTierRow: View {
    let bundle: String
    private var core: Core { Core.shared }
    private var apps: Settings.Apps? { core.settings?.apps }

    var body: some View {
        Picker(selection: Binding<Tier?>(
            get: { apps?.blocked.contains(bundle) == true ? .blocked : apps?.rules[bundle] },
            set: { t in
                core.update {
                    $0.apps.blocked.removeAll { $0 == bundle }
                    $0.apps.rules.removeValue(forKey: bundle)
                    if t == .blocked { $0.apps.blocked.append(bundle) } else if let t { $0.apps.rules[bundle] = t }
                }
            }
        )) {
            Text("Default (\((apps?.default_tier ?? .type).label))").tag(Tier?.none)
            Divider()
            ForEach(Tier.allCases) { Text($0.label).tag(Tier?.some($0)) }
        } label: {
            appLabel(bundle)
        }
    }
}

/// Installed apps without a rule, to pick one for a new rule.
struct AddAppSheet: View {
    let existing: Set<String>
    let add: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var apps: [AppRow] = []
    @State private var search = ""
    @State private var pick: String?

    private var shown: [AppRow] {
        apps.filter { !$0.built_in_blocked && !existing.contains($0.bundle_id)
            && (search.isEmpty || $0.name.localizedStandardContains(search)) }
    }

    var body: some View {
        VStack(spacing: 0) {
            List(shown, selection: $pick) { app in
                appLabel(app.bundle_id).tag(app.bundle_id)
            }
            .searchable(text: $search, placement: .toolbar, prompt: "Search apps")
            .contextMenu(forSelectionType: String.self) { _ in } primaryAction: { ids in
                if let b = ids.first { add(b); dismiss() }
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Add") { if let pick { add(pick) }; dismiss() }
                    .keyboardShortcut(.defaultAction).disabled(pick == nil)
            }
            .padding()
        }
        .frame(width: 420, height: 460)
        .task { apps = Core.shared.apps() }
    }
}

extension Tier: Comparable {
    static func < (a: Tier, b: Tier) -> Bool { a.level < b.level }
    var level: Int {
        switch self {
        case .blocked: -1
        case .ask: 0
        case .see: 1
        case .click: 2
        case .type: 3
        case .full: 4
        }
    }
}

// MARK: - Approvals

struct ApprovalsPane: View {
    private var core: Core { Core.shared }
    private var a: Settings.Approvals? { core.settings?.approvals }
    /// Why the rows of "Balanced also asks before" don't count now (`Policy::check`); nil: they do.
    private var unused: String? {
        switch a?.autonomy {
        case .autonomous: "Not asked in Autonomous. "
        case .unattended: "Not asked in Unattended. "
        case .ask_every_step: "Every step is asked. "
        default: nil
        }
    }

    var body: some View {
        Form {
            Section {
                Picker("How much agents do on their own", selection: mode) {
                    ForEach(Autonomy.allCases) { x in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(x.label)
                            Text(x.detail).font(.callout).foregroundStyle(.secondary)
                        }.tag(x)
                    }
                }
                .pickerStyle(.radioGroup)
                .labelsHidden()
                .settingRow("autonomy")
            } header: {
                Text("How much agents do on their own")
            } footer: {
                Text("An app with Full access (Settings → Apps) asks as in Autonomous, whatever you choose here.")
            }
            .confirmationDialog("Let agents work unattended?", isPresented: $confirmUnattended) {
                Button("Turn On Unattended", role: .destructive) { core.update { $0.approvals.autonomy = .unattended } }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Agents will pay, type into terminals and give files to websites without asking, and no sign-in is handed to you. Nothing AnyCU does can undo a payment or take a file back. Turn this on only if you accept that.")
            }
            Section {
                Toggle(isOn: setting(\.approvals.ask_for_payments, default: true)) {
                    Text("Paying")
                    Text("Buttons and links such as Pay, Buy, Place order, Subscribe and Donate.")
                }.settingRow("payments")
                Toggle(isOn: setting(\.approvals.hand_off_sign_ins, default: true)) {
                    Text("Sign-ins are handed to me")
                    Text("When a page asks for a sign-in, AnyCU asks you to do it and the agent waits. Agents never type or read passwords, on or off.")
                }.settingRow("sign-ins")
                Toggle(isOn: setting(\.approvals.ask_for_sensitive_text, default: true)) {
                    Text("Card numbers and keys typed into a web page")
                    Text("Card numbers, IBANs, Social Security numbers and API keys. The card shows them masked and names the site.")
                }.settingRow("sensitive-text")
                Toggle(isOn: setting(\.approvals.ask_for_terminals, default: true)) {
                    Text("Typing into a terminal")
                    Text("Before an agent types into a terminal inside an editor or a web page. A terminal runs what is typed as a command.")
                }.settingRow("terminals")
            } header: {
                Text("Asked in every mode but Unattended")
            } footer: {
                Text((a?.autonomy == .unattended ? "Unattended asks none of these, whatever the switches say. " : "") + "Turning one off loosens a rule. Autonomous asks only these and what has no switch: pasting your clipboard, opening files on this Mac in a browser, and the first use of an app you set to \"Ask first\". It doesn't ask before files go to a website, except hidden files, key files and files it can't name.")
            }
            .disabled(a?.autonomy == .unattended)
            Section {
                Toggle(isOn: setting(\.approvals.ask_for_risky_buttons, default: true)) {
                    Text("Risky buttons")
                    Text(line("Send, post, delete, share, book, confirm, merge, deploy and similar; also Pay and Buy while \"Paying\" is off."))
                }.settingRow("risky-buttons")
                Toggle(isOn: setting(\.approvals.ask_for_send_keys, default: true)) {
                    Text("Return in messaging and mail apps")
                    Text(line("Return, or a line break in typed text, usually sends a message there. Also in larger text boxes on web pages."))
                }.settingRow("send-keys")
                Toggle(isOn: setting(\.approvals.ask_for_file_transfers, default: true)) {
                    Text("Files going to another drive")
                    Text(line("Moving or copying files to another disk, a USB drive or a server. The card names the files."))
                }.settingRow("file-transfers")
                Toggle(isOn: setting(\.approvals.ask_for_unknown_targets, default: true)) {
                    Text("Clicks on unlabeled spots")
                    Text(line("When AnyCU can't tell what a click will hit."))
                }.settingRow("unknown-targets")
            } header: {
                Text("Balanced also asks before")
            } footer: {
                Text("Balanced always asks before deleting files for good, emptying the Trash, sharing files and keys that delete. Moving to the Trash doesn't ask: it can be undone.")
            }
            .disabled(unused != nil)
            Section("Your own words and apps") {
                let words = unused ?? (a?.ask_for_risky_buttons == false ? "Only while \"Risky buttons\" is on. " : nil)
                LabeledContent {} label: {
                    Text("More risky words")
                    Text((words ?? "") + "Balanced also asks before clicks on buttons with these words.")
                }.settingRow("risky-words")
                ItemList(items: a?.extra_risky_words ?? [], placeholder: "Add a word",
                         add: { w in core.update { if !$0.approvals.extra_risky_words.contains(w) { $0.approvals.extra_risky_words.append(w) } } },
                         remove: { w in core.update { $0.approvals.extra_risky_words.removeAll { $0 == w } } })
                    .disabled(words != nil)
                let apps = unused ?? (a?.ask_for_send_keys == false ? "Only while \"Return in messaging and mail apps\" is on. " : nil)
                LabeledContent {} label: {
                    Text("More messaging apps")
                    Text((apps ?? "") + "Apps where Return may send, on top of the ones AnyCU knows.")
                }.settingRow("messaging-apps")
                ItemList(items: a?.extra_messaging_apps ?? [], placeholder: "Bundle id, or + to choose an app", label: appLabel,
                         add: { b in core.update { if !$0.approvals.extra_messaging_apps.contains(b) { $0.approvals.extra_messaging_apps.append(b) } } },
                         choose: chooseApp,
                         remove: { b in core.update { $0.approvals.extra_messaging_apps.removeAll { $0 == b } } })
                    .disabled(apps != nil)
            }
            Section("The card") {
                Picker(selection: setting(\.approvals.timeout_seconds, default: 300)) {
                    Text("30 seconds").tag(UInt32(30))
                    Text("1 minute").tag(UInt32(60))
                    Text("5 minutes").tag(UInt32(300))
                    Text("15 minutes").tag(UInt32(900))
                    Text("1 hour").tag(UInt32(3600))
                } label: {
                    Text("Decline after")
                    Text("If you don't answer in time, the request is declined.")
                }.settingRow("timeout")
                Toggle(isOn: setting(\.approvals.sound, default: true)) {
                    Text("Play a sound")
                    Text("When an agent needs your answer.")
                }.settingRow("sound")
            }
            Section {
                Toggle(isOn: setting(\.approvals.require_auth_to_loosen, default: false)) {
                    Text("Confirm with Touch ID to loosen a rule")
                    Text("Any change in Settings that gives agents more freedom asks for Touch ID or your password first. If you cancel, nothing changes.")
                }.settingRow("touch-id")
            }
        }
    }

    private func line(_ text: String) -> String { (unused ?? "") + text }

    @State private var confirmUnattended = false
    /// The mode, with a question before the one that asks nothing is turned on.
    private var mode: Binding<Autonomy> {
        Binding(
            get: { a?.autonomy ?? .balanced },
            set: { v in
                if v == .unattended && a?.autonomy != .unattended {
                    confirmUnattended = true
                } else {
                    core.update { $0.approvals.autonomy = v }
                }
            }
        )
    }

    /// The bundle id of an app the user picks in an Open panel.
    private func chooseApp() -> String? {
        let p = NSOpenPanel()
        p.allowedContentTypes = [.application]
        p.directoryURL = URL(fileURLWithPath: "/Applications")
        p.prompt = "Choose"
        guard p.runModal() == .OK, let url = p.url else { return nil }
        return Bundle(url: url)?.bundleIdentifier
    }
}

// MARK: - Browsers

struct BrowsersPane: View {
    private var core: Core { Core.shared }
    var body: some View {
        Form {
            Section {
                LabeledContent {
                    HStack {
                        if !core.chromeExtension, ExtensionGuide.chrome != nil {
                            Button("Set Up…") { ExtensionGuide.shared.start() }
                        }
                        Button("Show Folder") { ExtensionGuide.shared.showFolder() }
                    }
                } label: {
                    Text(core.chromeExtension
                         ? "Chrome extension: connected" + (core.chromeExtensionVersion.map { " (version \($0))" } ?? "")
                         : "Chrome extension: not connected")
                    Text(core.chromeExtension
                         ? "Agents work in their own tabs without showing them; you keep the tab you are on. Chrome shows its \"started debugging\" bar while an agent works."
                         : ExtensionGuide.shared.running ? "Follow the steps beside Chrome."
                         : "Lets agents use Chrome in the background, in a tab group of their own.")
                }.settingRow("extension")
            } header: {
                Text("Chrome extension")
            }
            Section("Pages") {
                Picker(selection: setting(\.browsers.tabs_in, default: .my_window)) {
                    Text("A tab group in my window").tag(TabsIn.my_window)
                    Text("A window of its own").tag(TabsIn.own_window)
                } label: {
                    Text("With the Chrome extension, an agent's pages open in")
                    Text("A tab group in the Chrome window you use, or a minimized window of the agent's own. You keep the tab you are on either way. Without the extension, and in other browsers, an agent gets a window of its own.")
                }.settingRow("tabs-in")
                Toggle(isOn: setting(\.browsers.close_tabs_at_end, default: false)) {
                    Text("Close an agent's tab group when it's done")
                    Text("The tabs an agent opened close when its turn ends or you stop it. Off: they stay, and the preview offers to close them.")
                }.settingRow("close-tabs")
                Toggle(isOn: setting(\.browsers.close_own_window_at_end, default: true)) {
                    Text("Close an agent's own browser window when it's done")
                    Text("The window an agent opened without the extension closes when its turn ends or you stop it. It stays if you used it, it is in front, it has a tab the agent didn't open, or a page asks before closing.")
                }.settingRow("close-window")
            }
            Section {
                let mode = core.settings?.approvals.autonomy
                let autonomous = mode == .autonomous || mode == .unattended
                Toggle(isOn: setting(\.browsers.ask_new_sites, default: false)) {
                    Text("Ask before a new website")
                    Text(mode == .unattended
                         ? "While agents are Unattended (Settings → Approvals), no website and no file is asked about, whatever this switch says."
                         : autonomous
                         ? "While agents are Autonomous (Settings → Approvals), websites are not asked about, whatever this switch says. Opening files on this Mac in a browser still asks."
                         : "On: the first time an agent uses a website you are asked, and \"Always allow\" remembers it. Off: agents may use any website you haven't blocked. Opening files on this Mac in a browser always asks, on or off.")
                }.settingRow("new-sites")
                let sites = core.settings?.browsers.allowed_sites ?? []
                LabeledContent("Allowed websites") {
                    if sites.isEmpty { Text("None yet") }
                }.settingRow("allowed-sites")
                ItemList(items: sites, placeholder: "",
                         remove: { s in core.update { $0.browsers.allowed_sites.removeAll { $0 == s } } })
            } header: {
                Text("Websites")
            } footer: {
                Text("Allowed websites are the ones you chose \"Always allow\" for. \"example.com\" covers its subdomains. A site you remove asks again while \"Ask before a new website\" is on. \"files on this Mac\" in this list means any file opened in a browser; remove it to be asked again.")
            }
            Section {
                ItemList(items: core.settings?.browsers.blocked_sites ?? [], placeholder: "example.com",
                         add: { v in
                             guard let s = site(v) else { return NSSound.beep() }
                             core.update { if !$0.browsers.blocked_sites.contains(s) { $0.browsers.blocked_sites.append(s) } }
                         },
                         remove: { s in core.update { $0.browsers.blocked_sites.removeAll { $0 == s } } })
            } header: {
                Text("Blocked websites").settingRow("blocked-sites")
            } footer: {
                Text("Agents can't open or use these, in any mode, even if they are also allowed above. \"example.com\" covers its subdomains.")
            }
        }
    }

    /// The host of what was typed (a name or a whole address), in the form browsers report it; nil when it is none.
    private func site(_ typed: String) -> String? {
        var s = URLComponents(string: typed.contains("://") ? typed : "https://\(typed)")?.encodedHost?.lowercased() ?? ""
        if s.hasPrefix("*.") { s.removeFirst(2) }
        // (www.com is a website of its own, not all of .com.)
        if s.hasPrefix("www."), s.dropFirst(4).contains(".") { s.removeFirst(4) }
        // "%": a name encodedHost could not turn into its ASCII ("xn--") form; it would never match.
        return s.isEmpty || !s.allSatisfy(\.isASCII) || s.contains { "*%".contains($0) } ? nil : s
    }
}

// MARK: - Preview

struct PreviewPane: View {
    private var core: Core { Core.shared }
    var body: some View {
        Form {
            Section {
                Picker(selection: setting(\.preview.show, default: .always)) {
                    Text("While agents work").tag(PreviewShow.always)
                    Text("Only for approvals").tag(PreviewShow.approvals)
                    Text("Never (approvals as a card)").tag(PreviewShow.never)
                } label: {
                    Text("Show the preview")
                    Text("A small live window of the app an agent is using. It closes by itself when the agent's turn ends; × hides it until the next task.")
                }.settingRow("show")
                Picker(selection: setting(\.preview.minimized_hidden, default: false)) {
                    Text("Tab at the screen's edge").tag(false)
                    Text("Hidden").tag(true)
                } label: {
                    Text("When minimized")
                    Text("A small tab at the right edge of the screen shows which apps agents are working in; click it to bring the preview back. Hidden: Show Preview in the menu bar brings it back. An approval always shows.")
                }.settingRow("minimized")
                Slider(value: Binding(
                    get: { Double(core.settings?.preview.width ?? 320) },
                    set: { v in core.update { $0.preview.width = UInt32((v / 20).rounded() * 20) } }
                ), in: 240...560) {
                    Text("Size")
                } minimumValueLabel: {
                    Text("Small")
                } maximumValueLabel: {
                    Text("Large")
                }.settingRow("size")
            }
            Section("On screen") {
                Toggle(isOn: setting(\.preview.cursor_on_windows, default: true)) {
                    Text("Agent cursor on windows")
                    Text("Draws each agent's own cursor, in that agent's colour, on the window it works in. Point at it to see whose it is. Your cursor never moves.")
                }.settingRow("cursor")
                if core.settings?.preview.cursor_on_windows ?? true {
                    Picker(selection: setting(\.preview.cursor_idle, default: .float)) {
                        Text("Floats").tag(CursorIdle.float)
                        Text("Rocks").tag(CursorIdle.rock)
                        Text("Stays still").tag(CursorIdle.still)
                    } label: {
                        Text("While an agent waits")
                        Text("What its cursor does between actions.")
                    }.settingRow("cursor-idle")
                    Toggle(isOn: setting(\.preview.cursor_glow, default: true)) {
                        Text("Cursor glow")
                        Text("A soft glow around each agent's cursor, so it is easy to find.")
                    }.settingRow("cursor-glow")
                    if core.settings?.preview.cursor_glow ?? true {
                        let own = (core.settings?.preview.cursor_glow_color ?? "").isEmpty
                        Picker("Glow colour", selection: Binding(
                            get: { own },
                            set: { v in core.update { $0.preview.cursor_glow_color = v ? "" : Theme.hex(Theme.blue) } }
                        )) {
                            Text("The agent's colour").tag(true)
                            Text("One colour for all").tag(false)
                        }
                        if !own {
                            // shortcut: saves on every change while the picker is dragged; save on close if that shows as lag.
                            ColorPicker("Colour", selection: Binding(
                                get: { Theme.hex(core.settings?.preview.cursor_glow_color ?? "") ?? Theme.blue },
                                set: { c in core.update { $0.preview.cursor_glow_color = Theme.hex(c) } }
                            ), supportsOpacity: false)
                        }
                        Toggle(isOn: setting(\.preview.cursor_glow_breathes, default: true)) {
                            Text("Glow breathes")
                            Text("Off: the glow is still.")
                        }
                    }
                }
                Toggle(isOn: setting(\.preview.hide_when_watching, default: true)) {
                    Text("Hide the preview while I'm in the agent's window")
                    Text("You are already watching it. In Chrome, while you are on the agent's tab. An approval always shows.")
                }.settingRow("hide-watching")
                Toggle(isOn: setting(\.preview.hide_in_full_screen, default: true)) {
                    Text("Hide the preview while an app is full screen")
                    Text("Nothing of the preview shows over a full-screen video or app. An approval always shows.")
                }.settingRow("hide-full-screen")
            }
        }
    }
}

// MARK: - Privacy

struct PrivacyPane: View {
    @State private var confirmClear = false
    private var core: Core { Core.shared }
    var body: some View {
        Form {
            Section {
                Label {
                    Text("AnyCU runs on this Mac. What an agent reads from your apps is sent to that agent's model provider (for example Anthropic or OpenAI) as part of its conversation. Block apps that must never leave your Mac."
                        + (Updates.available ? " " + UpdateSettings.privacy : ""))
                } icon: { Image(systemName: "info.circle") }
                    .settingRow("where-data-goes")
                Toggle(isOn: setting(\.privacy.redact_secrets, default: true)) {
                    Text("Hide secrets from agents")
                    Text("Replaces likely one-time codes, API keys, tokens, card numbers and private keys with [redacted].")
                }.settingRow("redact")
            }
            Section("Activity") {
                Picker(selection: setting(\.privacy.keep_days, default: 7)) {
                    Text("1 day").tag(UInt32(1))
                    Text("7 days").tag(UInt32(7))
                    Text("30 days").tag(UInt32(30))
                    Text("90 days").tag(UInt32(90))
                } label: {
                    Text("Keep activity for")
                    Text("Every action and decision, stored only on this Mac.")
                }.settingRow("keep-days")
                Toggle(isOn: setting(\.privacy.keep_screenshots, default: true)) {
                    Text("Keep screenshots")
                    Text("Save the window pictures agents saw alongside the log.")
                }.settingRow("keep-shots")
                if core.settings?.privacy.keep_screenshots != false {
                    Picker(selection: setting(\.privacy.max_screenshot_mb, default: 200)) {
                        Text("100 MB").tag(UInt32(100))
                        Text("200 MB").tag(UInt32(200))
                        Text("500 MB").tag(UInt32(500))
                        Text("1 GB").tag(UInt32(1024))
                        Text("No limit").tag(UInt32(0))
                    } label: {
                        Text("Space for screenshots")
                        Text("The oldest screenshots are removed first when they need more.")
                    }.settingRow("shot-space")
                }
                HStack {
                    Button("Open Activity") { WindowOpener.shared.open("activity") }
                    Button("Show in Finder") { NSWorkspace.shared.open(URL(fileURLWithPath: core.activityDir)) }
                    Spacer()
                    Button("Delete All Activity…", role: .destructive) { confirmClear = true }
                }.settingRow("activity-files")
            }
        }
        .confirmationDialog("Delete all activity and screenshots?", isPresented: $confirmClear) {
            Button("Delete", role: .destructive) { core.clearActivity() }
        }
    }
}

// MARK: - Activity (its own window)

struct ActivityPane: View {
    @State private var days = 1
    @State private var entries: [Entry] = []
    @State private var agentFilter = "All agents"
    @State private var selection: Entry.ID?
    private var core: Core { Core.shared }

    var agents: [String] { ["All agents"] + Array(Set(entries.map(\.agent))).sorted() }
    var shown: [Entry] { agentFilter == "All agents" ? entries : entries.filter { $0.agent == agentFilter } }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Picker("Show", selection: $days) {
                    Text("Today").tag(1)
                    Text("7 days").tag(7)
                    Text("30 days").tag(30)
                }.frame(width: 160)
                Picker("Agent", selection: $agentFilter) {
                    ForEach(agents, id: \.self) { Text($0) }
                }.frame(width: 200)
                Spacer()
                Button("Refresh", systemImage: "arrow.clockwise") { entries = core.activity(days: days) }
                    .labelStyle(.iconOnly)
            }
            .padding(12)
            HSplitView {
                Table(shown, selection: $selection) {
                    TableColumn("Time") { e in Text(e.date, style: .time).monospacedDigit() }.width(70)
                    TableColumn("Agent", value: \.agent).width(90)
                    TableColumn("App", value: \.app).width(90)
                    TableColumn("Action", value: \.summary)
                    TableColumn("Result") { e in StepRow(entry: Entry(ts: e.ts, run: e.run, agent: e.agent, app: e.app, tool: e.tool, summary: e.decision, decision: e.decision)) }.width(110)
                }
                if let sel = selection, let e = entries.first(where: { $0.id == sel }), let url = core.shotURL(e.shot), let img = NSImage(contentsOf: url) {
                    Image(nsImage: img).resizable().scaledToFit().padding(8).frame(minWidth: 240)
                }
            }
        }
        .frame(minWidth: 700, minHeight: 400)
        .task(id: days) { entries = core.activity(days: days) }
    }
}

// MARK: - Advanced

struct AdvancedPane: View {
    @State private var confirmReset = false
    @State private var importing: SettingsImport?
    @State private var uninstalling = false
    private var core: Core { Core.shared }

    var body: some View {
        Form {
            Section("Agents' work") {
                Picker(selection: Binding(
                    get: {
                        // Screenshots off with efficient mode on has no row of its own: Never is
                        // closest, and nothing is written until the user picks another row.
                        let a = core.settings?.advanced
                        return a?.screenshots_for_agents == false ? 2 : (a?.efficient_mode == true ? 1 : 0)
                    },
                    set: { v in core.update { $0.advanced.screenshots_for_agents = v != 2; $0.advanced.efficient_mode = v == 1 } }
                )) {
                    ForEach([(0, "With every look", "Agents get a picture of the window each time they look at an app."),
                             (1, "Only when asked", "Only when the agent asks for one, and it reads at most 600 elements of a window. Uses fewer tokens; agents may need an extra call in visual apps."),
                             (2, "Never", "Agents get only the accessibility tree.")], id: \.0) { v, title, detail in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(title)
                            Text(detail).font(.callout).foregroundStyle(.secondary)
                        }.tag(v)
                    }
                } label: {
                    Text("Pictures for agents")
                    Text("Each task's token estimate is in Activity.")
                }
                .pickerStyle(.radioGroup)
                .settingRow("pictures")
                Picker(selection: setting(\.agents.idle_end_seconds, default: 10)) {
                    Text("5 seconds").tag(UInt32(5))
                    Text("10 seconds").tag(UInt32(10))
                    Text("30 seconds").tag(UInt32(30))
                    Text("1 minute").tag(UInt32(60))
                } label: {
                    Text("End a task after a pause of")
                    Text("For agents that don't say when their turn ends. Claude Code and Codex connected by AnyCU say so right away.")
                }.settingRow("idle-end")
                Toggle(isOn: setting(\.agents.close_blank_windows, default: true)) {
                    Text("Close empty windows the agent opened")
                    Text("A new tab or an empty untitled document. Windows that show something stay open and are named in the preview.")
                }.settingRow("close-blank")
            }
            Section("This configuration") {
                LabeledContent {
                    Button("Export Settings…", action: SettingsTransfer.export)
                } label: {
                    Text("Export")
                    Text("Writes your settings to a file you can read, edit and share.")
                }.settingRow("export")
                LabeledContent {
                    Button("Import Settings…") { importing = SettingsTransfer.choose() }
                } label: {
                    Text("Import")
                    Text("Shows what the file changes before anything does.")
                }.settingRow("import")
            }
            Section("Diagnostics") {
                LabeledContent("Version", value: core.version).settingRow("diagnostics")
                LabeledContent("Agent socket", value: (FileManager.default.homeDirectoryForCurrentUser.path as NSString).appendingPathComponent("Library/Application Support/AnyCU/v2/engine.sock"))
                LabeledContent("MCP bridge", value: core.mcpPath)
            }
            Section {
                LabeledContent {
                    Button("Reset All Settings…", role: .destructive) { confirmReset = true }
                } label: {
                    Text("Reset")
                    Text("Every setting goes back to its default. Your agents' connections and their access are kept.")
                }.settingRow("reset")
                LabeledContent {
                    Button("Uninstall AnyCU…", role: .destructive) { uninstalling = true }.disabled(!Uninstall.available)
                } label: {
                    Text("Uninstall")
                    Text(Uninstall.available ? "Takes AnyCU out of your agents and Chrome, then moves it to the Trash. You see the list first."
                         : "Only for the copy in your Applications folder.")
                }.settingRow("uninstall")
            }
        }
        .sheet(isPresented: $uninstalling) { UninstallSheet() }
        .sheet(item: $importing) { ImportSheet(found: $0) }
        .confirmationDialog("Reset all settings to their defaults?", isPresented: $confirmReset) {
            Button("Reset", role: .destructive, action: resetAll)
        } message: {
            Text("Apps, approvals, browsers, the preview and privacy go back to their defaults, and allowed websites are forgotten.")
        }
    }

    /// Defaults for everything but the agents' access (resetting it would forget who they are);
    /// their connections live in the agents' own files. Through `save`, so Touch ID applies if it loosens.
    private func resetAll() {
        guard var d = defaults(), let cur = core.settings?.agents else { return }
        d.agents.rules = cur.rules
        d.agents.colors = cur.colors
        core.save(d)
    }
}
