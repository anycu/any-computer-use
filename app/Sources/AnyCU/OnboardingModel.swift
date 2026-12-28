import AppKit
import Observation
import SwiftUI

/// The addresses the app opens, in one place.
enum Links {
    static let repo = "https://github.com/anycu/any-computer-use"
    static let feedback = repo + "/issues/new/choose"

    @MainActor static func open(_ address: String) {
        if let url = URL(string: address) { NSWorkspace.shared.open(url) }
    }
}

/// Everything the onboarding shows. In the app it mirrors `Core.shared` while its window is open; the
/// offscreen renderer (`RenderUI`) fills one with samples instead (`live` false: it then does nothing).
@MainActor
@Observable
final class OnboardingModel {
    static let shared = OnboardingModel(live: true)

    enum Step: Int { case welcome = 1, permissions, agents, task, done }
    /// The whole setup, or only the permissions card because one went missing later.
    enum Form { case setup, again }
    enum Row { case control, recording, chrome }

    enum Prompt: String, CaseIterable {
        case note = "Write a note", sum = "Do a sum", lookup = "Look something up"
        var text: String {
            switch self {
            case .note: "Use AnyCU to open TextEdit and write a two-line poem about the menu bar."
            case .sum: "Use AnyCU to work out 1234 × 5678 in Calculator."
            case .lookup: "Use AnyCU to open wikipedia.org in my browser and tell me today's featured article."
            }
        }
    }

    @ObservationIgnored let live: Bool
    /// The renderer: scenes stand at their poster moment.
    @ObservationIgnored var frozen = false
    /// The window is on screen, not covered: scenes play only then.
    var visible = false

    var form = Form.setup
    var step = Step.welcome

    // Permissions
    @ObservationIgnored var guide: PermissionGuide?
    var control = Permissions.Control.none
    var recording = false
    /// The permission whose steps show beside System Settings now.
    var guiding: Permission?
    /// Screen Recording was asked for half a minute ago and still isn't there.
    var waitedLong = false
    var chromeInstalled = false
    var chromeConnected = false
    /// The steps for the extension show beside Chrome.
    var guidingChrome = false

    // Agents (nil: still looking)
    var agents: [AgentStatus]?
    var ticked: Set<String> = []
    var errors: [String: String] = [:]
    /// Connected, but it can't be used yet: why (`newcomers.rs`, `connected`).
    var notes: [String: String] = [:]
    var connecting = false
    var mcpPath = ""

    // First task
    var prompt = Prompt.note
    var firstTask: TaskInfo?
    var liveAspect: CGFloat = 1.6
    /// Tasks that were already over when the step appeared.
    @ObservationIgnored private var before: Set<String> = []

    // Done
    var stopShortcut = ""
    var pauseShortcut = ""
    var launchAtLogin = false

    @ObservationIgnored private var open = false
    private static let stepKey = "onboarding.step", doneKey = "onboarded"
    static var finished: Bool { UserDefaults.standard.bool(forKey: doneKey) }
    /// A test instance shares the installed app's defaults: it must not change what the user's window remembers.
    private var remembers: Bool { live && !Core.devHooks }

    init(live: Bool) { self.live = live }

    // MARK: - The window

    /// The window is about to show: which form and which step.
    func appear() {
        guard live, !open else { return }
        open = true
        defer { observe() }
        if Self.finished, Core.shared.needsPermissions, !Core.isProbe {
            form = .again
            step = .permissions
        } else {
            form = .setup
            let kept = Step(rawValue: UserDefaults.standard.integer(forKey: Self.stepKey)) ?? .welcome
            go(steps.contains(kept) ? kept : .welcome)
            // Early: the welcome's scene shows the user's own agents.
            if step != .agents, !Core.isProbe { Task { await loadAgents() } }
        }
    }

    /// The window closed: nothing is watched or captured for it any more.
    func disappear() {
        open = false
        visible = false
        firstTask = nil
        if live { PreviewController.shared.setStage(nil) }
    }

    var steps: [Step] { Core.isProbe ? [.welcome, .permissions, .done] : [.welcome, .permissions, .agents, .task, .done] }

    func go(_ s: Step) {
        step = s
        if remembers { UserDefaults.standard.set(s.rawValue, forKey: Self.stepKey) }
        guard live else { return }
        if s == .agents { Task { await loadAgents() } }
        if s == .task {
            before = Set(Core.shared.tasks.filter { $0.state == .done }.map(\.id))
            firstTask = nil
            follow(Core.shared.tasks)
        } else {
            firstTask = nil
            PreviewController.shared.setStage(nil)
        }
    }

    func next() { move(1) }
    func back() { move(-1) }
    private func move(_ by: Int) {
        guard let i = steps.firstIndex(of: step), steps.indices.contains(i + by) else { return }
        go(steps[i + by])
    }

    func finish() {
        if remembers {
            // Only the setup's last step ends the setup.
            if form == .setup { UserDefaults.standard.set(true, forKey: Self.doneKey) }
            UserDefaults.standard.removeObject(forKey: Self.stepKey)
        }
        if live { WindowOpener.shared.close("welcome") }
    }

    /// Tests: shows a step whatever the state.
    func show(step n: Int) {
        guard let s = Step(rawValue: n) else { return }
        form = .setup
        go(s)
    }

    // MARK: - Mirroring the core

    /// The core is being watched: closing and opening the window again must not start a second watch.
    @ObservationIgnored private var watching = false

    private func observe() {
        guard open else { return }
        // Only the core is read in here: reading this object too would make every change call itself.
        let core = Core.shared, helper = PermissionHelper.shared, chromeGuide = ExtensionGuide.shared
        let read = {
            // `tick`: a window's shape changed.
            _ = PreviewController.shared.model.tick
            return (core.permissions, core.chromeExtension, core.tasks, core.settings?.general, helper.current, helper.waitedLong,
                    chromeGuide.running)
        }
        let first = !watching
        watching = true
        let (permissions, chrome, tasks, general, current, waitedLong, guidingChrome) = first ? withObservationTracking(read, onChange: {
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    OnboardingModel.shared.watching = false
                    OnboardingModel.shared.observe()
                }
            }
        }) : read()
        set(\.control, permissions.control)
        set(\.recording, permissions.screen_recording)
        set(\.chromeConnected, chrome)
        set(\.chromeInstalled, ExtensionGuide.chrome != nil)
        set(\.guidingChrome, guidingChrome)
        set(\.guiding, current)
        set(\.waitedLong, waitedLong)
        set(\.mcpPath, core.mcpPath)
        set(\.stopShortcut, general?.stop_all_shortcut ?? "")
        set(\.pauseShortcut, general?.pause_all_shortcut ?? "")
        set(\.launchAtLogin, general?.launch_at_login ?? false)
        if step == .task { follow(tasks) }
    }

    private func set<T: Equatable>(_ key: ReferenceWritableKeyPath<OnboardingModel, T>, _ v: T) {
        if self[keyPath: key] != v { self[keyPath: key] = v }
    }

    // MARK: - Permissions

    var controlled: Bool { control != .none }
    var allowed: Bool { controlled && recording }
    /// The Chrome row: only in the setup. "A permission again" asks for nothing else.
    var showsChrome: Bool { chromeInstalled && form == .setup }

    /// The one row that is open: the first that still needs something.
    var activeRow: Row? {
        if !controlled { return .control }
        if !recording { return .recording }
        return showsChrome && !chromeConnected ? .chrome : nil
    }

    func row(_ p: Permission) -> PermissionGuide.Row {
        let g = guide ?? .shared
        return p == .control ? g.control : g.recording
    }

    /// The permission to ask for next.
    var needed: Permission? { !controlled ? .control : !recording ? .recording : nil }

    func openSystemSettings(_ p: Permission) {
        if live { PermissionHelper.shared.start(p) }
    }

    func reopen() {
        if live { PermissionHelper.shared.reopen() }
    }

    func setUpChrome() {
        if live { ExtensionGuide.shared.start() }
    }

    // MARK: - Agents

    var found: [AgentStatus] { (agents ?? []).filter(\.installed) }
    var toConnect: [AgentStatus] { found.filter { !$0.current && ticked.contains($0.id) } }
    /// Agents are there, none is connected, ticked or tried yet: Connect waits for a tick.
    var awaitsTick: Bool { !found.isEmpty && !found.contains(where: \.current) && toConnect.isEmpty && errors.isEmpty }

    /// Asked off the main thread: the core may run the user's login shell to find them.
    private func loadAgents() async {
        agents = await Core.shared.agentsInBackground()
    }

    func connect() async {
        guard live, !connecting else { return }
        connecting = true
        errors = [:]
        notes = [:]
        for a in toConnect {
            let (ok, message) = await Core.shared.connectInBackground(a.id)
            if ok {
                notes[a.id] = message.isEmpty ? nil : message
            } else {
                errors[a.id] = message.isEmpty ? "\(a.name) could not be connected." : message
                // Left as it is, and the way on is free; ticking it again tries again.
                ticked.remove(a.id)
            }
        }
        await loadAgents()
        connecting = false
    }

    // MARK: - First task

    /// The first task that starts after the step appeared (or works already), and what becomes of it.
    private func follow(_ tasks: [TaskInfo]) {
        if let now = firstTask.flatMap({ f in tasks.first { $0.id == f.id } }) {
            set(\.firstTask, now)
        } else if var gone = firstTask, gone.state != .done {
            gone.state = .done
            firstTask = gone
        }
        if firstTask == nil || firstTask?.state == .done,
           let new = tasks.first(where: { $0.state == .working && !before.contains($0.id) && $0.id != firstTask?.id }) {
            firstTask = new
        }
        PreviewController.shared.setStage(firstTask)
        if let t = firstTask, let f = PreviewController.shared.pictureSize(of: t), f.height > 10 { set(\.liveAspect, f.width / f.height) }
    }

    /// The stage's title over the live window, and once the task is over.
    var liveTitle: String {
        guard let t = firstTask else { return "" }
        let what = "\(t.agent) in \(t.app ?? "an app")"
        return t.state == .done ? "That was \(what)." : "This is \(what), live."
    }

    /// "Claude is working in TextEdit."
    var taskLine: String? {
        guard let t = firstTask else { return nil }
        let place = t.app.map { " in \($0)" } ?? ""
        return t.state == .done ? "\(t.agent) finished\(place)." : "\(t.agent) is working\(place)."
    }

    // MARK: - Done

    func setLaunchAtLogin(_ on: Bool) {
        launchAtLogin = on
        if live { Core.shared.update { $0.general.launch_at_login = on } }
    }

    // MARK: - The stage

    var playlist: [SceneItem] {
        switch step {
        case .welcome: return [SceneItem(.background), anyAgent, SceneItem(.inCharge)]
        case .permissions:
            switch activeRow {
            case .control:
                return [SceneItem(.background, line: "Control of apps is how AnyCU clicks and types in an app's window for your agent.")]
            case .recording:
                return [SceneItem(.seeEverything, line: "Screen recording is how AnyCU shows you the live preview, and how an agent sees its window.")]
            default: return [SceneItem(chromeInstalled ? .tabs : .inCharge)]
            }
        case .agents: return [anyAgent]
        case .task: return [SceneItem(.background)]
        case .done:
            var menu = SceneItem(.menuBar)
            menu.pauseShortcut = pauseShortcut
            return [menu, SceneItem(.signIn), SceneItem(.offLimits)]
        }
    }

    private var anyAgent: SceneItem {
        var s = SceneItem(.anyAgent)
        if !found.isEmpty { s.agents = sceneAgents }
        return s
    }

    /// The user's own agents for the stage: ticked ones, then connected ones, then the rest; one for each colour, three at most.
    private var sceneAgents: [String] {
        var colors: Set<String> = []
        let mine = toConnect + found.filter(\.current) + found.filter { !$0.current && !ticked.contains($0.id) }
        return Array(mine.map { $0.name.components(separatedBy: " (")[0] }
            .filter { colors.insert(Theme.hex(Theme.agentColor($0))).inserted }.prefix(3))
    }

    /// Changes when the playlist must start again: with the step, and with the open permission.
    var playlistKey: String { "\(step.rawValue) \(playlist.map(\.line))" }
}
