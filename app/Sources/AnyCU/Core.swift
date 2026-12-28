import AppKit
import LocalAuthentication
import CAnyCU
import notify
import Observation
import ServiceManagement

/// The app's view of the Rust core: state, events and commands.
@MainActor
@Observable
final class Core {
    static let shared = Core()

    var started = false
    var stage: Stage = .running
    var runs: [RunInfo] = []
    /// Agent tasks, including ones that just ended (shown as the end state for a moment).
    var tasks: [TaskInfo] = []
    var approvals: [ApprovalInfo] = []
    var settings: Settings?
    var permissions = Permissions(accessibility: false, control: .none, screen_recording: false)
    var locked = false
    /// AnyCU's Chrome extension is connected.
    var chromeExtension = false
    var chromeExtensionVersion: String?
    var recent: [Entry] = []
    /// Latest target per run (window, frame, cursor point).
    var targets: [String: TargetEvent] = [:]
    var version = ""
    var activityDir = ""
    var startError: String?

    var activeRuns: [RunInfo] { runs.filter { $0.state != .stopped } }
    var openTasks: [TaskInfo] { tasks.filter { $0.state != .done } }

    /// The runs (connections) of a task that are still connected.
    func runs(of t: TaskInfo) -> [RunInfo] { runs.filter { t.runs.contains($0.id) } }
    /// Also in the Dock: the setting, never for a test instance (the suites expect a menu bar app).
    var inDock: Bool { !Core.devHooks && (settings?.general.show_in_dock ?? false) }
    var needsPermissions: Bool { !permissions.accessibility || !permissions.screen_recording }

    var mcpPath: String {
        Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/anycu-mcp").path
    }

    private init() {}

    /// Test hooks (`ANYCU_DEV_HOOKS=1`): honoured only by a dev build (`us_is_dev`), so
    /// an installed copy never takes test commands from other processes, writes its state for
    /// tests, or skips its login item and shortcuts because of an environment variable.
    static let devHooks: Bool =
        us_is_dev() && ProcessInfo.processInfo.environment["ANYCU_DEV_HOOKS"] == "1"

    /// The build for trying a first install (`scripts/build-app.sh --probe`): macOS has never seen it. It
    /// keeps its own state folder, connects no agent and registers nothing with the system.
    nonisolated static let isProbe = Bundle.main.bundleIdentifier == "io.github.anycu.probe"
    /// `~/Library/Application Support/AnyCU Probe`
    nonisolated static let probeDir = FileManager.default.homeDirectoryForCurrentUser.path + "/Library/Application Support/AnyCU Probe"

    func start() {
        guard !started else { return }
        // Dev hooks (tests): the test's own state folder, socket and scope; only dev builds
        // honour them (us_start_dev is us_start in a release build).
        let begin = Core.isProbe ? us_start_probe : Core.devHooks ? us_start_dev : us_start_default
        let ok = begin({ json, _ in
            guard let json else { return }
            let data = Data(String(cString: json).utf8)
            guard let event = CoreEvent.decode(data) else { return }
            DispatchQueue.main.async { Core.shared.handle(event) }
        }, nil)
        started = ok
        if !ok {
            startError = "AnyCU could not start its agent connection. Another copy may be running."
        }
        if Core.isProbe { command(["cmd": "watch_permissions", "log": Core.probeDir + "/permissions.log"]) }
        refresh()
        PreviewController.shared.tasksChanged()
        watchPermissions()
    }

    /// Asks macOS for the permissions (and whether the screen is locked) when one of them may have changed,
    /// not on a clock: when tccd says a permission of any app changed, when AnyCU becomes active, when Settings
    /// or the setup opens (`WindowOpener`), when a task starts, and at a lock or unlock.
    private func watchPermissions() {
        var token: Int32 = 0
        notify_register_dispatch("com.apple.tcc.access.changed", &token, .main) { _ in
            MainActor.assumeIsolated { Core.shared.askPermissions() }
        }
        NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { Core.shared.askPermissions() }
        }
        for name in ["com.apple.screenIsLocked", "com.apple.screenIsUnlocked"] {
            DistributedNotificationCenter.default().addObserver(forName: .init(name), object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { Core.shared.askPermissions() }
            }
        }
        askPermissions()
    }

    @ObservationIgnored private var permissionClock: Timer?

    /// Asks in the background, waits for the answer and shows it. Goes on every 2 s while a permission is
    /// missing or Settings or the setup is open (they also show whether the Chrome extension is connected).
    func askPermissions() {
        Task.detached {
            let r = Core.run(["cmd": "state", "wait": true])
            guard let data = try? JSONSerialization.data(withJSONObject: r),
                  let s = try? JSONDecoder().decode(CoreState.self, from: data) else { return }
            await MainActor.run {
                self.take(s)
                let on = self.needsPermissions || WindowOpener.shared.showsPermissions
                if !on {
                    self.permissionClock?.invalidate()
                    self.permissionClock = nil
                } else if self.permissionClock == nil {
                    self.permissionClock = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { _ in
                        MainActor.assumeIsolated { Core.shared.askPermissions() }
                    }
                }
            }
        }
    }

    /// What the last Appshot was of, or why none was taken (shown in the menu bar panel).
    var appshotNote = ""

    /// Takes an Appshot of the window in front: its picture and text, kept for the user's
    /// agents (`get_app_state("appshot")`). Off the main thread: a slow app takes a second.
    func appshot() {
        DispatchQueue.global(qos: .userInitiated).async {
            let r = Core.run(["cmd": "appshot"])
            let ok = r["ok"] as? Bool ?? false
            let note = ok ? "Appshot of \(r["app"] as? String ?? "the window"): ask your agent to look at it."
                          : (r["error"] as? String ?? "No Appshot was taken.")
            DispatchQueue.main.async {
                self.appshotNote = note
                NSLog("AnyCU appshot: %@", note)
                NSSound(named: ok ? "Tink" : "Basso")?.play()
            }
        }
    }

    // MARK: - Commands

    @discardableResult
    func command(_ cmd: [String: Any]) -> [String: Any] { Core.run(cmd) }

    /// One command to the core (safe from any thread).
    nonisolated static func run(_ cmd: [String: Any]) -> [String: Any] {
        guard let data = try? JSONSerialization.data(withJSONObject: cmd),
              let text = String(data: data, encoding: .utf8) else { return [:] }
        guard let out = us_command(text) else { return [:] }
        defer { us_free(out) }
        let reply = Data(String(cString: out).utf8)
        return (try? JSONSerialization.jsonObject(with: reply)) as? [String: Any] ?? [:]
    }

    func decode<T: Decodable>(_ cmd: [String: Any], key: String, as: T.Type) -> T? {
        let r = command(cmd)
        guard let v = r[key], let d = try? JSONSerialization.data(withJSONObject: v) else { return nil }
        return try? JSONDecoder().decode(T.self, from: d)
    }

    func refresh() {
        guard let data = try? JSONSerialization.data(withJSONObject: command(["cmd": "state"])),
              let s = try? JSONDecoder().decode(CoreState.self, from: data) else { return }
        stage = s.stage
        Theme.learn(s.runs.map { ($0.agent, $0.color) } + (s.tasks ?? []).map { ($0.agent, $0.color) })
        runs = s.runs
        tasks = s.tasks ?? []
        approvals = s.approvals
        settings = s.settings
        updateAwake()
        permissions = s.permissions
        locked = s.locked ?? false
        chromeExtension = s.chrome_extension ?? false
        chromeExtensionVersion = s.chrome_extension_version
        version = s.version
        activityDir = s.activity_dir
        if recent.isEmpty { loadRecent() }
    }

    /// `fresh`: the user is changing a permission now (the guide is open), so macOS is asked anew each time.
    func refreshPermissions(fresh: Bool = false) {
        guard let data = try? JSONSerialization.data(withJSONObject: command(["cmd": "state", "fresh": fresh])),
              let s = try? JSONDecoder().decode(CoreState.self, from: data) else { return }
        take(s)
    }

    private func take(_ s: CoreState) {
        if s.permissions != permissions { permissions = s.permissions }
        if (s.locked ?? false) != locked { locked = s.locked ?? false }
        if (s.chrome_extension ?? false) != chromeExtension { chromeExtension = s.chrome_extension ?? false }
        if s.chrome_extension_version != chromeExtensionVersion { chromeExtensionVersion = s.chrome_extension_version }
    }

    func handle(_ e: CoreEvent) {
        switch e {
        case .runs(let r):
            Theme.learn(r.map { ($0.agent, $0.color) })
            runs = r
            let ids = Set(r.map(\.id))
            targets = targets.filter { ids.contains($0.key) }
        case .tasks(let t):
            Theme.learn(t.map { ($0.agent, $0.color) })
            if openTasks.isEmpty, t.contains(where: { $0.state != .done }) { askPermissions() }
            tasks = t
            updateAwake()
            PreviewController.shared.tasksChanged()
        case .stage(let s): stage = s
        case .action(let entry):
            recent.insert(entry, at: 0)
            if recent.count > 300 { recent.removeLast(recent.count - 300) }
        case .approval(let a):
            // A hand-off is sent again when its window was shown: the same card, further along.
            if let i = approvals.firstIndex(where: { $0.id == a.id }) {
                approvals[i] = a
                ApprovalPanel.shared.update()
                return
            }
            approvals.append(a)
            if settings?.approvals.sound ?? true { NSSound(named: "Glass")?.play() }
            PreviewController.shared.tasksChanged()
            ApprovalPanel.shared.update()
        case .approvalClosed(let id):
            approvals.removeAll { $0.id == id }
            ApprovalPanel.shared.update()
            PreviewController.shared.tasksChanged()
        case .target(let t):
            targets[t.run] = t
            PreviewController.shared.targetsChanged()
            OverlayController.shared.update()
        case .settings(let s):
            settings = s
            applySideEffects(s)
        case .tabPicture(let run): PreviewController.shared.tabPictureChanged(run)
        }
    }

    // MARK: - Actions

    func answer(_ a: ApprovalInfo, _ answer: Answer) {
        command(["cmd": "answer", "id": a.id, "answer": answer.rawValue])
        PreviewController.shared.model.keepFront(a)
        approvals.removeAll { $0.id == a.id }
        ApprovalPanel.shared.update()
    }

    /// "Show page" on a hand-off card: the agent's window or tab comes to the front; the card stays.
    func show(_ a: ApprovalInfo) {
        command(["cmd": "show_approval", "id": a.id])
        // The click was on our panel, which takes no focus: hand the front over as the app in front would.
        if let pid = a.pid, let app = NSRunningApplication(processIdentifier: pid) {
            NSApp.yieldActivation(to: app)
            app.activate()
        }
    }

    func pauseAll() { command(["cmd": "pause_all"]) }
    func resumeAll() { command(["cmd": "resume_all"]) }
    func stopAll() { command(["cmd": "stop_all"]) }
    func pause(_ r: RunInfo) { command(["cmd": "pause_run", "id": r.id]) }
    func resume(_ r: RunInfo) { command(["cmd": "resume_run", "id": r.id]) }
    func stop(_ r: RunInfo) { command(["cmd": "stop_run", "id": r.id]) }
    func takeOver(_ r: RunInfo) { command(["cmd": "take_over", "id": r.id]) }

    // A task's controls act on the task, not on its current connections: an agent that
    // connects again joins the task paused (or, once stopped, stays stopped for its session).
    func pauseTask(_ t: TaskInfo) { command(["cmd": "pause_task", "id": t.id]) }
    func resumeTask(_ t: TaskInfo) { command(["cmd": "resume_task", "id": t.id]) }
    func stopTask(_ t: TaskInfo) { command(["cmd": "stop_task", "id": t.id]) }
    /// Closes the browser tabs the task's agent opened (it can take a moment: off the main thread).
    func closeTaskTabs(_ t: TaskInfo) {
        let id = t.id
        Task.detached { _ = Core.run(["cmd": "close_task_tabs", "id": id]) }
    }
    /// Pauses every run of the task (and later ones) and brings its app to the front.
    func takeOverTask(_ t: TaskInfo) { command(["cmd": "take_over_task", "id": t.id]) }

    /// Saves settings. When "Confirm with Touch ID to loosen a rule" is on and the
    /// change gives agents more freedom, the core refuses it until the user
    /// confirms with Touch ID or the password (the core decides what loosens).
    func save(_ s: Settings) {
        guard let data = try? JSONEncoder().encode(s),
              let obj = try? JSONSerialization.jsonObject(with: data) else { return }
        let r = command(["cmd": "set_settings", "settings": obj])
        if (r["ok"] as? Bool) == true {
            settings = s
            return
        }
        guard (r["needs_auth"] as? Bool) == true else { return }
        let reasons = (r["reasons"] as? [String]) ?? []
        let reason = reasons.isEmpty ? "change AnyCU's safety settings" : reasons.prefix(3).joined(separator: ", ")
        let ctx = LAContext()
        ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { ok, _ in
            guard ok else { return }
            DispatchQueue.main.async {
                let r = Core.shared.command(["cmd": "set_settings", "settings": obj, "authorized": true])
                if (r["ok"] as? Bool) == true { Core.shared.settings = s }
            }
        }
    }

    func update(_ f: (inout Settings) -> Void) {
        guard var s = settings else { return }
        f(&s)
        save(s)
    }

    func loadRecent() {
        recent = decode(["cmd": "activity", "days": 1, "limit": 300], key: "entries", as: [Entry].self) ?? []
    }

    func activity(days: Int) -> [Entry] {
        decode(["cmd": "activity", "days": days, "limit": 2000], key: "entries", as: [Entry].self) ?? []
    }

    func clearActivity() {
        command(["cmd": "clear_activity"])
        recent = []
    }

    func apps() -> [AppRow] {
        decode(["cmd": "apps"], key: "apps", as: [AppRow].self) ?? []
    }

    func agents() -> [AgentStatus] {
        let all = decode(["cmd": "agents", "mcp_path": mcpPath], key: "agents", as: [AgentStatus].self) ?? []
        Theme.learn(all.map { ($0.name, $0.color) })
        return all
    }

    func connect(_ agent: String) -> (Bool, String) {
        if Core.isProbe { return (false, "This trial copy of AnyCU doesn't connect agents.") }
        let r = command(["cmd": "connect_agent", "agent": agent, "mcp_path": mcpPath])
        return ((r["ok"] as? Bool) == true, (r["message"] as? String) ?? (r["error"] as? String) ?? "")
    }

    /// `agents` and `connect` off the main thread, for the onboarding: finding an agent can run the user's
    /// login shell, and connecting one its command.
    func agentsInBackground() async -> [AgentStatus] {
        let path = mcpPath
        return await Task.detached {
            guard let rows = Core.run(["cmd": "agents", "mcp_path": path])["agents"],
                  let data = try? JSONSerialization.data(withJSONObject: rows) else { return [] }
            return (try? JSONDecoder().decode([AgentStatus].self, from: data)) ?? []
        }.value
    }

    /// (`connect` says what it did; this says only why it failed, or why the agent can't be used yet.)
    func connectInBackground(_ agent: String) async -> (Bool, String) {
        if Core.isProbe { return connect(agent) }
        let path = mcpPath
        return await Task.detached {
            let r = Core.run(["cmd": "connect_agent", "agent": agent, "mcp_path": path])
            return ((r["ok"] as? Bool) == true, (r["note"] as? String) ?? (r["error"] as? String) ?? "")
        }.value
    }

    /// Repairs the agents the user connected (an entry of an older copy, turn-end hooks); never connects or
    /// disconnects one. Only for an installed copy, so a dev build never edits agents' settings on its own.
    func repairAgents() {
        if Core.isProbe { return }
        let path = Bundle.main.bundlePath
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        guard path.hasPrefix("/Applications/") || path.hasPrefix(home + "/Applications/") else { return }
        let mcp = mcpPath
        DispatchQueue.global(qos: .utility).async {
            guard let data = try? JSONSerialization.data(withJSONObject: ["cmd": "repair_agents", "mcp_path": mcp]),
                  let text = String(data: data, encoding: .utf8), let out = us_command(text) else { return }
            let reply = String(cString: out)
            us_free(out)
            NSLog("AnyCU agent repair: %@", reply)
        }
    }

    func disconnect(_ agent: String) -> (Bool, String) {
        if Core.isProbe { return (false, "This trial copy of AnyCU doesn't change agents.") }
        let r = command(["cmd": "disconnect_agent", "agent": agent])
        return ((r["ok"] as? Bool) == true, (r["message"] as? String) ?? (r["error"] as? String) ?? "")
    }

    func shotURL(_ name: String?) -> URL? {
        guard let name, !activityDir.isEmpty else { return nil }
        return URL(fileURLWithPath: activityDir).appendingPathComponent("shots").appendingPathComponent(name)
    }

    private var awake: NSObjectProtocol?

    /// Holds one "display stays on" token while a task is open and the setting is on.
    private func updateAwake() {
        let want = !openTasks.isEmpty && (settings?.general.keep_awake_while_working ?? true)
        if want, awake == nil {
            awake = ProcessInfo.processInfo.beginActivity(options: [.idleDisplaySleepDisabled, .userInitiated], reason: "An agent is working")
        } else if !want, let a = awake {
            ProcessInfo.processInfo.endActivity(a)
            awake = nil
        }
    }

    private func applySideEffects(_ s: Settings) {
        // A test instance (dev hooks, dev builds only) never registers a login item or global
        // shortcuts.
        let testing = Core.devHooks || Core.isProbe
        let service = SMAppService.mainApp
        if testing {
            // nothing system-wide
        } else if s.general.launch_at_login, service.status != .enabled {
            try? service.register()
        } else if !s.general.launch_at_login, service.status == .enabled {
            try? service.unregister()
        }
        // In the Dock (and ⌘-Tab) only when asked. Info.plist keeps LSUIElement: no Dock flash.
        // Set every time: `activationPolicy()` can read back .accessory after a switch to .regular.
        NSApp.setActivationPolicy(inDock ? .regular : .accessory)
        updateAwake()
        PreviewController.shared.settingsChanged()
        OverlayController.shared.update()
        if !testing {
            Hotkeys.shared.install(stop: s.general.stop_all_shortcut, pause: s.general.pause_all_shortcut,
                                   appshot: s.general.appshot_shortcut)
        }
    }

    func applyInitialSideEffects() {
        if let s = settings { applySideEffects(s) }
    }
}

/// Starts the core with the default folder and socket.
private func us_start_default(_ cb: us_event_callback?, _ ctx: UnsafeMutableRawPointer?) -> Bool {
    us_start(nil, nil, cb, ctx)
}

/// Starts the core of the probe build, in its own folder.
private func us_start_probe(_ cb: us_event_callback?, _ ctx: UnsafeMutableRawPointer?) -> Bool {
    us_start(Core.probeDir, Core.probeDir + "/engine.sock", cb, ctx)
}
