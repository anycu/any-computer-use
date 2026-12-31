import Foundation

// Swift mirrors of the Rust core's JSON (crates/anycu-runtime and
// anycu-policy). Property names match the JSON keys exactly.

enum Stage: String, Codable { case running, paused }

enum RunState: String, Codable {
    case active, paused, waiting, stopped
}

struct RunInfo: Codable, Identifiable, Equatable {
    var id: String
    var agent: String
    var client: String
    var started: Double
    var state: RunState
    var app: String?
    var bundle_id: String?
    var window_title: String?
    var pid: Int32?
    var window_id: UInt32?
    var last: String
    var actions: Int
    var last_shot: String?
    var color: String? = nil
    /// Its app can show AnyCU's questions in its chat.
    var elicits: Bool? = nil
}

enum Answer: String, Codable { case allow_once, allow_always, deny, done }

struct ApprovalInfo: Codable, Identifiable, Hashable {
    var id: UInt64
    var run: String
    var agent: String
    var app: String
    var bundle_id: String
    var kind: String          // app_access | risky | step | site | hand_off | new_agent
    var title: String
    var detail: String
    var shot: String?
    var created: Double
    var expires: Double
    var pid: Int32?
    /// A hand-off: the agent's own action can go ahead / the agent asked with its own words.
    var can_continue: Bool?
    var asked: Bool?
    /// The user was shown the window of a hand-off and is doing the step now.
    var shown: Bool?
    /// A risky action that is money or gone for good, as the core judged it: money | delete.
    var critical: String?

    var isHandOff: Bool { kind == "hand_off" }
    // A website approval offers "Always allow" like an app's first use.
    var isAppAccess: Bool { kind == "app_access" || kind == "site" }
    /// A program new to AnyCU: both answers are remembered (for one that can't be identified, until it disconnects).
    var isNewAgent: Bool { kind == "new_agent" }
}

struct Entry: Codable, Identifiable, Equatable {
    var ts: Double
    var run: String
    var agent: String
    var app: String
    var tool: String
    var summary: String
    var decision: String
    var shot: String?
    var id: String { "\(ts)-\(run)-\(tool)-\(summary.hashValue)" }
    var date: Date { Date(timeIntervalSince1970: ts) }
}

struct RectJ: Codable, Equatable {
    var x: Double, y: Double, width: Double, height: Double
    var cg: CGRect { CGRect(x: x, y: y, width: width, height: height) }
}

struct TargetEvent: Codable, Equatable {
    var run: String
    var agent: String
    var pid: Int32
    var window_id: UInt32
    var frame: RectJ
    var point: [Double]?
    var action: String
    /// Sent right before the input; the runtime waits `travel_ms` for the cursor to get there.
    var before: Bool?
    var travel_ms: UInt32?
    /// How the cursor shows the input: "double", "right", "hold:<ms>", a scroll's direction, or empty.
    var gesture: String?
}

// MARK: - Settings

enum Tier: String, Codable, CaseIterable, Identifiable {
    case blocked, ask, see, click, type, full
    var id: String { rawValue }
    var label: String {
        switch self {
        case .blocked: "Blocked"
        case .ask: "Ask first"
        case .see: "See only"
        case .click: "See and click"
        case .type: "See, click and type"
        case .full: "Full access"
        }
    }
    var detail: String {
        switch self {
        case .blocked: "Agents never see this app."
        case .ask: "Agents ask before using it the first time."
        case .see: "Agents can read it but not click or type."
        case .click: "Agents can read and click, but not type."
        case .type: "Agents can read, click and type. Risky actions still ask."
        case .full: "Agents can do anything without risky actions asking. What asks in every mode still does."
        }
    }
}

enum Autonomy: String, Codable, CaseIterable, Identifiable {
    case ask_every_step, balanced, autonomous, unattended
    var id: String { rawValue }
    var label: String {
        switch self {
        case .ask_every_step: "Ask every step"
        case .balanced: "Balanced"
        case .autonomous: "Autonomous"
        case .unattended: "Unattended"
        }
    }
    var detail: String {
        switch self {
        case .ask_every_step: "Agents ask before every action in an app. Looking doesn't ask."
        case .balanced: "Agents ask before what can't be undone, such as sending, paying or deleting for good. Recommended."
        case .autonomous: "Agents ask only before paying and the few other things listed below, and you can answer those in the agent's chat too, except sign-ins. Blocked apps, blocked websites and password fields stay off-limits."
        case .unattended: "Agents ask nothing, because nobody is there to answer: not before paying, typing into a terminal or giving away a file, and no sign-in is handed to you. At your own risk. Blocked apps, blocked websites and password fields stay off-limits."
        }
    }
}

/// What agents do in the window you're using right now.
enum NewAgents: String, Codable, CaseIterable, Identifiable {
    case ask, allow, refuse
    var id: String { rawValue }
    var label: String {
        switch self {
        case .ask: "Ask first"
        case .allow: "Allow"
        case .refuse: "Don't allow"
        }
    }
}

enum UserWindow: String, Codable, CaseIterable, Identifiable {
    case wait, refuse
    var id: String { rawValue }
    var label: String {
        switch self {
        case .wait: "Act while you pause"
        case .refuse: "Use their own window"
        }
    }
}

enum SameWindow: String, Codable, CaseIterable, Identifiable {
    case wait, refuse, share
    var id: String { rawValue }
    var label: String {
        switch self {
        case .wait: "Wait their turn"
        case .refuse: "Turn them away"
        case .share: "Share the window"
        }
    }
}

enum Corner: String, Codable, CaseIterable, Identifiable {
    case top_right, top_left, bottom_right, bottom_left
    var id: String { rawValue }
    var label: String {
        switch self {
        case .top_right: "Top right"
        case .top_left: "Top left"
        case .bottom_right: "Bottom right"
        case .bottom_left: "Bottom left"
        }
    }
}

struct Settings: Codable, Equatable {
    struct General: Codable, Equatable {
        var launch_at_login: Bool
        var show_menu_bar_icon: Bool
        var show_in_dock: Bool
        var dock_cursor: Bool
        var dock_cursor_keeps_color: Bool
        var stop_all_shortcut: String
        var pause_all_shortcut: String
        var appshot_shortcut: String
        var check_for_updates: Bool
        var keep_awake_while_working: Bool
    }
    struct Apps: Codable, Equatable {
        var default_tier: Tier
        var rules: [String: Tier]
        var blocked: [String]
    }
    struct Approvals: Codable, Equatable {
        var autonomy: Autonomy
        var ask_for_risky_buttons: Bool
        var ask_for_send_keys: Bool
        var ask_for_unknown_targets: Bool
        var ask_for_file_transfers: Bool
        var ask_for_sensitive_text: Bool
        var ask_for_payments: Bool
        var ask_for_terminals: Bool
        var hand_off_sign_ins: Bool
        var extra_risky_words: [String]
        var extra_messaging_apps: [String]
        var timeout_seconds: UInt32
        var sound: Bool
        var require_auth_to_loosen: Bool
    }
    struct AgentRule: Codable, Equatable {
        var enabled: Bool
        var max_tier: Tier
        /// The program's signing identity when first seen (set by the core).
        var identity: String? = nil
        /// That program and its signer when it last connected (set by the core).
        var program: String = ""
        /// An answer its app passes on from its chat counts.
        var answers_in_chat: Bool = true
        /// Also to what every mode asks, sign-ins aside. (Autonomous allows that without it.)
        var answers_all_in_chat: Bool = false
    }
    struct Agents: Codable, Equatable {
        var new_agents: NewAgents
        var rules: [String: AgentRule]
        /// Kept by the core (`Theme.agentColor` asks it); here so that saving doesn't drop them.
        var colors: [String: Int]
        var idle_end_seconds: UInt32
        var hooked_idle_end_seconds: UInt32
        var close_blank_windows: Bool
        var same_window: SameWindow
        var same_window_wait_seconds: UInt32
        var user_window: UserWindow
    }
    struct Browsers: Codable, Equatable {
        var tabs_in: TabsIn
        var pages_in_tabs: Bool
        var ask_new_sites: Bool
        var allowed_sites: [String]
        var blocked_sites: [String]
        var close_tabs_at_end: Bool
        var close_own_window_at_end: Bool
        var keep_windows_drawing: Bool
    }
    struct Preview: Codable, Equatable {
        var show: PreviewShow
        var style: PreviewStyle
        var corner: Corner
        var width: UInt32
        var fps: UInt32
        var minimized_hidden: Bool
        var cursor_on_windows: Bool
        var cursor_glow: Bool
        var cursor_glow_breathes: Bool
        /// "#RRGGBB", or empty for the agent's colour.
        var cursor_glow_color: String
        var cursor_idle: CursorIdle
        var hide_when_watching: Bool
        var hide_in_full_screen: Bool
    }
    struct Privacy: Codable, Equatable {
        var keep_days: UInt32
        var keep_screenshots: Bool
        var max_screenshot_mb: UInt32
        var redact_secrets: Bool
    }
    struct Advanced: Codable, Equatable {
        var screenshots_for_agents: Bool
        var screenshot_max_edge: UInt32
        var screenshot_quality: UInt32
        var max_tree_nodes: UInt32
        var efficient_mode: Bool
    }
    var version: UInt32
    var general: General
    var apps: Apps
    var approvals: Approvals
    var agents: Agents
    var browsers: Browsers
    var preview: Preview
    var privacy: Privacy
    var advanced: Advanced
}

struct Permissions: Codable, Equatable {
    /// Which apps macOS lets AnyCU control. "Chosen" (macOS 27.3 and later) is a complete setup, not a missing one.
    enum Control: String, Codable { case none, chosen, all }
    /// `control` is anything but none.
    var accessibility: Bool
    var control: Control
    var screen_recording: Bool
}

struct AgentStatus: Codable, Identifiable, Equatable {
    var id: String
    var name: String
    var installed: Bool
    var connected: Bool
    var current: Bool
    var bypass_servers: [String]
    /// T3 Code only: which of its agents have AnyCU, and where.
    var detail: String?
    var color: String? = nil
}

struct AppRow: Codable, Identifiable, Equatable {
    var name: String
    var bundle_id: String
    var running: Bool
    var path: String?
    var tier: Tier
    var built_in_blocked: Bool
    var id: String { bundle_id }
}

/// The `state` command's reply.
/// When the preview shows.
enum PreviewShow: String, Codable { case always, approvals, never }
enum PreviewStyle: String, Codable { case window, pill }
/// Where an agent's tab group is, in Chrome with AnyCU's extension.
enum TabsIn: String, Codable { case my_window, own_window }

enum CursorIdle: String, Codable { case float, rock, still }

enum TaskState: String, Codable { case working, idle, done }
enum EndReason: String, Codable { case turn_ended, idle, agent_quit, stopped }

/// One agent session's turn of work (see runtime/src/tasks.rs): what the preview shows.
struct TaskInfo: Codable, Identifiable, Equatable {
    var id: String
    var agent: String
    var program: String
    var color: String? = nil
    var started: Double
    var last_call: Double
    var state: TaskState
    var runs: [String]
    var app: String?
    var bundle_id: String?
    var window_title: String?
    var pid: Int32?
    var window_id: UInt32?
    var last: String
    var actions: Int
    var ended: Double?
    var end_reason: EndReason?
    var left_open: [String]
    var closed: [String]
    var idle_end_seconds: UInt32
    /// The user paused the task: its connections, including ones that join later, wait.
    var paused: Bool?
    /// About how many tokens AnyCU's replies cost the agent in this task.
    var tokens: UInt64?
    /// Tabs the agent opened that are still open when its task ended.
    var tabs_open: UInt32?
}

struct CoreState: Codable {
    var stage: Stage
    var runs: [RunInfo]
    var tasks: [TaskInfo]?
    var approvals: [ApprovalInfo]
    var settings: Settings
    var permissions: Permissions
    var locked: Bool?
    var chrome_extension: Bool?
    var chrome_extension_version: String?
    var activity_dir: String
    var version: String
}

/// Events pushed by the core.
enum CoreEvent {
    case runs([RunInfo])
    case tasks([TaskInfo])
    case stage(Stage)
    case action(Entry)
    case approval(ApprovalInfo)
    case approvalClosed(UInt64)
    case target(TargetEvent)
    case settings(Settings)
    case tabPicture(String)

    static func decode(_ data: Data) -> CoreEvent? {
        struct Tag: Decodable { var type: String }
        struct Runs: Decodable { var runs: [RunInfo] }
        struct Tasks: Decodable { var tasks: [TaskInfo] }
        struct StageE: Decodable { var stage: Stage }
        struct ActionE: Decodable { var entry: Entry }
        struct ApprovalE: Decodable { var approval: ApprovalInfo }
        struct Closed: Decodable { var id: UInt64 }
        struct SettingsE: Decodable { var settings: Settings }
        struct Picture: Decodable { var run: String }
        let d = JSONDecoder()
        guard let tag = try? d.decode(Tag.self, from: data) else { return nil }
        switch tag.type {
        case "runs": return (try? d.decode(Runs.self, from: data)).map { .runs($0.runs) }
        case "tasks": return (try? d.decode(Tasks.self, from: data)).map { .tasks($0.tasks) }
        case "stage": return (try? d.decode(StageE.self, from: data)).map { .stage($0.stage) }
        case "action": return (try? d.decode(ActionE.self, from: data)).map { .action($0.entry) }
        case "approval": return (try? d.decode(ApprovalE.self, from: data)).map { .approval($0.approval) }
        case "approval_closed": return (try? d.decode(Closed.self, from: data)).map { .approvalClosed($0.id) }
        case "target": return (try? d.decode(TargetEvent.self, from: data)).map { .target($0) }
        case "settings": return (try? d.decode(SettingsE.self, from: data)).map { .settings($0.settings) }
        case "tab_picture": return (try? d.decode(Picture.self, from: data)).map { .tabPicture($0.run) }
        default: return nil
        }
    }
}
