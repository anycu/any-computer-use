import SwiftUI

/// The first-run window: what to do on the left, what you get on the right (docs/behaviour.md, Onboarding).
struct WelcomeView: View {
    static let size = CGSize(width: 880, height: 560)
    @Bindable var model: OnboardingModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                if model.form == .setup { progress.padding(.bottom, 16) }
                VStack(alignment: .leading, spacing: 0) {
                    content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    footer.padding(.top, 12)
                }
                .id(model.step)
                .transition(reduceMotion ? .opacity : .asymmetric(insertion: .opacity.combined(with: .offset(x: 8)),
                                                                  removal: .opacity.combined(with: .offset(x: -8))))
            }
            .animation(.easeOut(duration: 0.2), value: model.step)
            .padding(.leading, 32).padding(.trailing, 24).padding(.top, 52).padding(.bottom, 20)
            .frame(width: 360)
            // One side after the other for VoiceOver and Tab, not by height across the window.
            .accessibilityElement(children: .contain)
            StageView(model: model).padding([.top, .bottom, .trailing], 12)
        }
        .frame(width: Self.size.width, height: Self.size.height)
    }

    private var progress: some View {
        let now = model.steps.firstIndex(of: model.step) ?? 0
        return HStack(spacing: 4) {
            ForEach(model.steps.indices, id: \.self) { i in
                Capsule().fill(i <= now ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.quaternary)).frame(width: 22, height: 4)
            }
        }
        .spoken("Step \(now + 1) of \(model.steps.count)")
    }

    @ViewBuilder private var content: some View {
        switch model.step {
        case .welcome: WelcomeStep()
        case .permissions: PermissionsStep(model: model)
        case .agents: AgentsStep(model: model)
        case .task: TaskStep(model: model)
        case .done: DoneStep(model: model)
        }
    }

    // MARK: - Footer

    private var footer: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: model.step == .done ? .bottom : .center, spacing: 14) {
                if model.step == .done {
                    links
                } else if model.step != .welcome, model.form == .setup {
                    Button("Back") { model.back() }.buttonStyle(.borderless).disabled(model.connecting)
                }
                Spacer(minLength: 0)
                primary
            }
            .frame(minHeight: 28)
            if model.step == .welcome {
                Text("Free and open source. No account, no analytics.").font(.caption).foregroundStyle(.tertiary)
            }
        }
    }

    private var links: some View {
        VStack(alignment: .leading, spacing: 7) {
            Button { Links.open(Links.repo) } label: { Label("Star on GitHub", systemImage: "star").labelStyle(TightLabel()) }
            Button("Send feedback") { Links.open(Links.feedback) }
            Button("Open Settings") { if model.live { WindowOpener.shared.open("settings") } }
        }
        .buttonStyle(.link)
    }

    /// Always the next thing to do; disabled only while it waits: Connect for a tick, Continue for the first task.
    @ViewBuilder private var primary: some View {
        switch model.step {
        case .welcome: main("Get started") { model.next() }
        case .permissions:
            if let p = model.needed {
                main("Open System Settings") { model.openSystemSettings(p) }
            } else if model.form == .again {
                main("Done") { model.finish() }
            } else {
                main("Continue") { model.next() }
            }
        case .agents:
            if model.connecting {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small).accessibilityHidden(true)
                    Text("Connecting…").foregroundStyle(.secondary)
                }
            } else if model.toConnect.isEmpty, !model.awaitsTick {
                main("Continue") { model.next() }
            } else {
                Button("Skip") { model.next() }.buttonStyle(.link)
                main("Connect") { Task { await model.connect() } }.disabled(model.awaitsTick)
            }
        case .task:
            if model.firstTask == nil {
                Button("Skip for now") { model.next() }.buttonStyle(.link)
            }
            main("Continue") { model.next() }.disabled(model.firstTask == nil)
        case .done: main("Done") { model.finish() }
        }
    }

    private func main(_ title: String, _ action: @escaping () -> Void) -> some View {
        Button(title, action: action).glassButton(prominent: true).controlSize(.large).keyboardShortcut(.defaultAction)
    }
}

/// A symbol close to its text, for a link.
private struct TightLabel: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) { configuration.icon; configuration.title }
    }
}

/// Title, lead and what the step asks for.
private struct StepLayout<Content: View>: View {
    let title: String
    let lead: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title).font(.largeTitle.weight(.semibold)).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text(lead).font(.title3).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.top, 6)
            content.padding(.top, 12)
        }
    }
}

private extension View {
    func card(_ radius: CGFloat = 18) -> some View {
        frame(maxWidth: .infinity, alignment: .leading)
            .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: radius, style: .continuous))
    }

    /// VoiceOver reads the whole view as this one text.
    func spoken(_ text: String) -> some View {
        accessibilityElement(children: .ignore).accessibilityLabel(text).accessibilityAddTraits(.isStaticText)
    }

    /// Text that wraps to as many lines as it needs.
    func wraps() -> some View { fixedSize(horizontal: false, vertical: true) }
}

private struct Hairline: View {
    var body: some View { Divider().padding(.horizontal, 12) }
}

// MARK: - 1. Welcome

private struct WelcomeStep: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 72, height: 72)
                // The icon's own margin: its edge lines up with the text.
                .padding(.leading, -7).padding(.top, 34).accessibilityHidden(true)
            StepLayout(title: "Computer use for any agent.",
                       lead: "AnyCU lets the agents you already use work in the apps on your Mac, in the background, with a cursor of their own.") {}
        }
    }
}

// MARK: - 2. Permissions

private struct PermissionsStep: View {
    let model: OnboardingModel

    var body: some View {
        let again = model.form == .again
        StepLayout(title: again ? "AnyCU needs a permission again" : "Two permissions from macOS",
                   lead: again ? "macOS no longer lets AnyCU work in your apps. Allow it again to go on."
                               : "AnyCU needs them to work in your apps. Only AnyCU gets them, never an agent.") {
            ScrollView {
                VStack(spacing: 0) {
                    SetupPermissionRow(model: model, permission: .control)
                    Hairline()
                    SetupPermissionRow(model: model, permission: .recording)
                    if model.showsChrome {
                        Hairline()
                        SetupChromeRow(model: model)
                    }
                }
                .card()
                .animation(.easeOut(duration: 0.25), value: model.activeRow)
            }
            .scrollBounceBehavior(.basedOnSize)
            .clipShape(.rect(cornerRadius: 18, style: .continuous))
        }
    }
}

/// A row's first line: a status glyph, the name, and at the right what is allowed.
private struct RowHeader: View {
    let name: String
    let done: Bool
    var active = false
    var tag: String?
    var state = ""
    /// What VoiceOver says while it isn't done.
    var missing = "Not allowed yet"

    var body: some View {
        HStack(spacing: 8) {
            ZStack {
                Image(systemName: "circle").foregroundStyle(.tertiary).opacity(done ? 0 : 1)
                Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).opacity(done ? 1 : 0).scaleEffect(done ? 1 : 0.8)
            }
            .font(.system(size: 15))
            .animation(.easeOut(duration: 0.25), value: done)
            Text(name).fontWeight(active ? .semibold : .regular)
            if let tag, !done {
                Text(tag).font(.caption2.weight(.medium)).foregroundStyle(.secondary)
                    .padding(.horizontal, 6).padding(.vertical, 2).background(.quaternary, in: .capsule)
            }
            Spacer(minLength: 4)
            if done { Text(state).font(.caption).foregroundStyle(.secondary).fixedSize() }
        }
        .lineLimit(1)
        .spoken([name, done ? nil : tag, done ? state : missing].compactMap { $0 }.joined(separator: ", "))
    }
}

private struct SetupPermissionRow: View {
    @Bindable var model: OnboardingModel
    let permission: Permission
    @State private var careful = false

    private var row: PermissionGuide.Row { model.row(permission) }
    private var active: Bool { model.activeRow == (permission == .control ? .control : .recording) }
    private var chosen: Bool { permission == .control && model.control == .chosen }
    private var done: Bool { permission == .control ? model.controlled : model.recording }
    private var late: Bool { permission == .recording && model.waitedLong }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            RowHeader(name: row.name, done: done, active: active, state: chosen ? "Allowed for chosen apps" : "Allowed")
            if active {
                open
            } else if chosen {
                Text("Agents can use only the apps you chose. Change this in System Settings at any time.")
                    .font(.caption).foregroundStyle(.secondary).wraps()
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    @ViewBuilder private var open: some View {
        // The steps are in one place, beside System Settings; until then, what it is for and what macOS will say.
        if model.guiding == permission {
            Following(app: "System Settings")
        } else {
            Text(row.detail).font(.callout).foregroundStyle(.secondary).wraps()
            if let warning = row.warning { InsetNote(text: warning) }
            if let text = row.careful {
                Button("Prefer to pick the apps yourself?") { careful = true }.buttonStyle(.link)
                    .popover(isPresented: $careful, arrowEdge: .bottom) {
                        Text(text).wraps().frame(width: 280).padding(16)
                    }
            }
        }
        if late {
            VStack(alignment: .leading, spacing: 5) {
                Text("Turned it on, and nothing changed here?").font(.callout).foregroundStyle(.secondary).wraps()
                Button("Quit and Reopen AnyCU") { model.reopen() }.controlSize(.small)
            }
            .padding(.top, 2)
        }
    }
}

/// While a guide's panel shows the steps beside another app.
private struct Following: View {
    let app: String
    var body: some View {
        HStack(spacing: 6) {
            ProgressView().controlSize(.small).accessibilityHidden(true)
            Text("Follow the steps beside \(app).").font(.callout).wraps()
        }
    }
}

private struct InsetNote: View {
    let text: String
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 7) {
            Image(systemName: "info.circle").foregroundStyle(.secondary).accessibilityHidden(true)
            Text(text).wraps()
        }
        .font(.callout)
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 10, style: .continuous))
    }
}

/// Chrome's extension, never needed to go on: its button starts a guide of its own (`ExtensionGuide`).
private struct SetupChromeRow: View {
    let model: OnboardingModel

    var body: some View {
        let active = model.activeRow == .chrome
        VStack(alignment: .leading, spacing: 6) {
            RowHeader(name: "Chrome extension", done: model.chromeConnected, active: active, tag: "Recommended", state: "Connected",
                      missing: "Not connected")
            if active, model.guidingChrome {
                Following(app: "Chrome")
            } else if active {
                VStack(alignment: .leading, spacing: 9) {
                    Text("Lets agents use Chrome in the background, in a tab group of their own.")
                        .font(.callout).foregroundStyle(.secondary).wraps()
                    Button("Set up…") { model.setUpChrome() }.glassButton()
                }
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }
}

// MARK: - 3. Agents

private struct AgentsStep: View {
    @Bindable var model: OnboardingModel
    @State private var other = false

    var body: some View {
        StepLayout(title: "Connect your agents",
                   lead: "Tick the agents AnyCU may add itself to. You can disconnect any of them in Settings\u{a0}→\u{a0}Agents.") {
            VStack(alignment: .leading, spacing: 10) {
                if model.agents == nil {
                    ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(.vertical, 20)
                } else if model.found.isEmpty {
                    Text("No agent that AnyCU knows was found on this Mac.").wraps()
                    OtherAgentSnippet(mcpPath: model.mcpPath).labeledContentStyle(StackedContent()).padding(14).card()
                } else {
                    // As tall as its rows, and scrolling only when they need more than there is.
                    ViewThatFits(in: .vertical) {
                        rows.card()
                        ScrollView { rows }.scrollIndicatorsFlash(onAppear: true).card().clipShape(.rect(cornerRadius: 18, style: .continuous))
                    }
                    Text("An agent sees AnyCU in its next session.").font(.caption).foregroundStyle(.secondary)
                    Button("Another agent?") { other = true }.buttonStyle(.link)
                        .popover(isPresented: $other, arrowEdge: .bottom) {
                            OtherAgentSnippet(mcpPath: model.mcpPath).labeledContentStyle(StackedContent()).frame(width: 340).padding(16)
                        }
                }
            }
        }
    }
}

private extension AgentsStep {
    var rows: some View {
        VStack(spacing: 0) {
            ForEach(model.found) { a in
                if a.id != model.found.first?.id { Hairline() }
                AgentRow(model: model, agent: a)
            }
        }
    }
}

private struct AgentRow: View {
    @Bindable var model: OnboardingModel
    let agent: AgentStatus

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if agent.current {
                Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).frame(width: 16).accessibilityHidden(true)
            } else {
                Toggle(agent.name, isOn: Binding(get: { model.ticked.contains(agent.id) }, set: { on in
                    if on { model.ticked.insert(agent.id) } else { model.ticked.remove(agent.id) }
                }))
                .toggleStyle(.checkbox).labelsHidden().disabled(model.connecting).frame(width: 16)
            }
            Circle().fill(Theme.agentColor(agent.name)).frame(width: 8, height: 8)
                .alignmentGuide(.firstTextBaseline) { $0[.bottom] + 1 }
            VStack(alignment: .leading, spacing: 2) {
                // Read once: here with the state, or as the checkbox's own name.
                Text(agent.name).accessibilityLabel("\(agent.name), connected").accessibilityHidden(!agent.current)
                if let e = model.errors[agent.id] {
                    Text(e).font(.caption).foregroundStyle(.red).wraps()
                } else if let d = agent.detail {
                    Text(d).font(.caption).foregroundStyle(.secondary).wraps()
                }
                if let n = model.notes[agent.id] {
                    Text(n).font(.caption).foregroundStyle(.secondary).wraps()
                }
            }
            Spacer(minLength: 4)
            if agent.current { Text("Connected").font(.callout).foregroundStyle(.secondary).accessibilityHidden(true) }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
        .animation(.easeOut(duration: 0.25), value: agent.current)
    }
}

/// How any other agent gets AnyCU: also in Settings → Agents.
struct OtherAgentSnippet: View {
    var title: String?
    let mcpPath: String

    var body: some View {
        // A line of its own for the path, cut in its middle: what it ends with is what tells it apart.
        let lines = ["{", "  \"mcpServers\": {", "    \"anycu\": {", "      \"command\": \"\(mcpPath)\"", "    }", "  }", "}"]
        LabeledContent {
            CopyButton(text: lines.joined(separator: "\n"))
        } label: {
            if let title { Text(title) }
            Text("Add this MCP server to any agent or harness that supports MCP:")
            VStack(alignment: .leading, spacing: 1) {
                ForEach(Array(lines.enumerated()), id: \.offset) { Text($0.element).lineLimit(1).truncationMode(.middle) }
            }
            .font(.system(.caption, design: .monospaced))
            .spoken("The server's settings: anycu, command \(mcpPath)")
        }
    }
}

/// The label over the control, for a narrow place.
private struct StackedContent: LabeledContentStyle {
    func makeBody(configuration: Configuration) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            configuration.label.fixedSize(horizontal: false, vertical: true)
            configuration.content
        }
    }
}

struct CopyButton: View {
    let text: String
    @State private var copies = 0
    @State private var copied = false

    var body: some View {
        Button(copied ? "Copied" : "Copy") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            copied = true
            copies += 1
        }
        .task(id: copies) {
            guard copied, (try? await Task.sleep(for: .seconds(2))) != nil else { return }
            copied = false
        }
        .onChange(of: text) { copied = false }
    }
}

// MARK: - 4. First task

private struct TaskStep: View {
    @Bindable var model: OnboardingModel

    var body: some View {
        StepLayout(title: "Give it something to do",
                   lead: "Start a new session in your agent and paste this. Or ask for anything you would do in a Mac app.") {
            VStack(alignment: .leading, spacing: 12) {
                VStack(alignment: .leading, spacing: 10) {
                    // Room for the longest prompt, so the card keeps its height.
                    Text(model.prompt.text).font(.system(.callout, design: .monospaced)).lineSpacing(2).textSelection(.enabled)
                        .lineLimit(3, reservesSpace: true)
                    HStack {
                        Spacer()
                        CopyButton(text: model.prompt.text)
                    }
                }
                .padding(14).card(14)
                Picker("Prompt", selection: $model.prompt) {
                    ForEach(OnboardingModel.Prompt.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented).labelsHidden().controlSize(.small)
                HStack(spacing: 8) {
                    if let line = model.taskLine {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).accessibilityHidden(true)
                        Text(line)
                    } else {
                        ProgressView().controlSize(.small).accessibilityHidden(true)
                        Text("Waiting for your agent's first action…").foregroundStyle(.secondary)
                    }
                }
                .padding(.top, 6)
                .animation(.easeOut(duration: 0.25), value: model.taskLine)
            }
        }
    }
}

// MARK: - 5. Done

private struct DoneStep: View {
    let model: OnboardingModel

    var body: some View {
        StepLayout(title: "You're set", lead: "AnyCU lives in your menu bar. Your agents use it whenever a job needs an app.") {
            VStack(alignment: .leading, spacing: 16) {
                VStack(spacing: 0) {
                    line("stop.circle", "Stop every agent", model.stopShortcut)
                    Hairline()
                    line("pause.circle", "Pause or resume them", model.pauseShortcut)
                    Hairline()
                    line("hand.raised", "AnyCU asks before anything that can't be undone.", "")
                }
                .card()
                Toggle("Open AnyCU when I log in", isOn: Binding(get: { model.launchAtLogin }, set: model.setLaunchAtLogin))
                    .toggleStyle(.checkbox)
            }
        }
    }

    private func line(_ symbol: String, _ text: String, _ shortcut: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: symbol).font(.system(size: 16)).foregroundStyle(.secondary).frame(width: 20)
            Text(text).wraps()
            Spacer(minLength: 4)
            if !shortcut.isEmpty { Keycaps(shortcut: shortcut) }
        }
        .padding(.horizontal, 12).padding(.vertical, 12)
        .spoken(shortcut.isEmpty ? text : "\(text), \(Hotkeys.spoken(shortcut))")
    }
}

/// A shortcut as Settings writes it ("⌃⌥⌘P"), one cap for each key.
struct Keycaps: View {
    let shortcut: String

    var body: some View {
        let shown = Hotkeys.display(shortcut)
        let modifiers = shown.prefix { "⌃⌥⇧⌘".contains($0) }
        HStack(spacing: 2) {
            ForEach(Array((modifiers.map(String.init) + [String(shown.dropFirst(modifiers.count))]).enumerated()), id: \.offset) { _, key in
                Text(key).font(.system(size: 11, weight: .medium)).padding(.horizontal, 2).frame(minWidth: 18, minHeight: 19)
                    .background(.background, in: .rect(cornerRadius: 5))
                    .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(.quaternary, lineWidth: 1))
            }
        }
    }
}
