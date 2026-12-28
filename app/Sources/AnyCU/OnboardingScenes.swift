import SwiftUI

enum SceneKind: CaseIterable {
    case background, inCharge, seeEverything, anyAgent, tabs, menuBar, signIn, offLimits

    /// Seconds. The sign-in has more steps than the others.
    var length: Double { self == .signIn ? 10 : 9 }

    var title: String {
        switch self {
        case .background: "In the background"
        case .inCharge: "You stay in charge"
        case .seeEverything: "See everything"
        case .anyAgent: "Any agent, any app"
        case .tabs: "Your tabs stay yours"
        case .menuBar: "In your menu bar"
        case .signIn: "Sign-ins are yours"
        case .offLimits: "Off-limits"
        }
    }

    var line: String {
        switch self {
        case .background: "Your agent works in its own window with its own cursor. Yours never moves."
        case .inCharge: "Anything that can't be undone waits for your OK: sending, paying, deleting."
        case .seeEverything: "A live preview shows what each agent is doing. Pause or stop it at any moment."
        case .anyAgent: "One connection for every agent you use, and every app that has a window."
        case .tabs: "With the Chrome extension, an agent's pages open in a tab group of its own. You stay on your tab."
        case .menuBar: "Pause, stop or watch any agent from the menu bar, or with a shortcut."
        case .signIn: "AnyCU never types a password. At a sign-in the agent waits and you take the step."
        case .offLimits: "Terminal, password managers and System Settings are hidden from agents. Block any other app yourself."
        }
    }

    /// The moment that says it all: shown with Reduce Motion.
    var poster: Double {
        switch self {
        case .background: 6.4
        case .inCharge: 3.0
        case .seeEverything: 5.4
        case .anyAgent: 4.0
        case .tabs: 5.0
        case .menuBar: 2.6
        case .signIn: 2.6
        case .offLimits: 4.6
        }
    }
}

/// A scene in a playlist, with its own line under the title where a step needs one.
struct SceneItem: Equatable {
    let kind: SceneKind
    let line: String
    /// Whose cursors `anyAgent` shows, three at most.
    var agents = ["Claude", "Codex", "OpenCode"]
    /// The keys `menuBar` presses, as Settings writes them; "" when the user cleared the shortcut.
    var pauseShortcut = "ctrl+option+cmd+p"

    init(_ kind: SceneKind, line: String? = nil) {
        self.kind = kind
        self.line = line ?? kind.line
    }
}

/// A scene at second `t`: a pure function of time. Points are the stage's (508 × 536, y down).
struct SceneView: View {
    let scene: SceneItem
    let t: Double

    var body: some View {
        ZStack(alignment: .topLeading) {
            switch scene.kind {
            case .background: BackgroundScene(t: t)
            case .inCharge: InChargeScene(t: t)
            case .seeEverything: SeeEverythingScene(t: t)
            case .anyAgent: AnyAgentScene(t: t, agents: scene.agents)
            case .tabs: TabsScene(t: t)
            case .menuBar: MenuBarScene(t: t, shortcut: scene.pauseShortcut)
            case .signIn: SignInScene(t: t)
            case .offLimits: OffLimitsScene(t: t)
            }
        }
        .frame(width: StageView.size.width, height: StageView.size.height, alignment: .topLeading)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

// MARK: - 1. In the background

private struct BackgroundScene: View {
    let t: Double

    private static let agent = CursorTrack(
        start: CGPoint(x: 432, y: 200),
        moves: [.init(at: 1.2, length: 0.65, to: CGPoint(x: 369, y: 154)),
                .init(at: 3.6, length: 0.4, to: CGPoint(x: 369, y: 182)),
                .init(at: 5.0, length: 0.5, to: CGPoint(x: 332, y: 219))],
        presses: [1.9, 4.05, 5.6])
    private static let note = "Move the launch call to Friday. Ask Sam about the slides and book the big room."

    var body: some View {
        MockWindow(title: "Budget", rect: CGRect(x: 192, y: 72, width: 264, height: 174)) { grid }
        MockWindow(title: "Notes", front: true, rect: CGRect(x: 40, y: 212, width: 236, height: 196)) { notes }
        ScenePointerAgent(name: "Claude", track: Self.agent, t: t).opacity(beat(t, 0.8, 0.3))
        ScenePointerUser(track: CursorTrack(start: CGPoint(x: 212, y: 356)), t: t)
    }

    // The user types for the whole scene, a letter at a time.
    private var notes: some View {
        VStack(alignment: .leading, spacing: 9) {
            Bar(width: 104, height: 9)
            Bar(width: 196)
            Bar(width: 172)
            Text("\(typed)\(Text(verbatim: "|").foregroundStyle(Color.accentColor))")
                .font(.system(size: 12))
                .lineSpacing(3)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 2)
        }
        .padding(16)
    }

    private var typed: Substring { Self.note.prefix(12 + Int(t / SceneKind.background.length * Double(Self.note.count - 12))) }

    // The two cells Claude fills: in the third column, one under the other.
    private var grid: some View {
        BudgetSheet(color: Theme.agentColor("Claude"), total: beat(t, 6.0, 0.25)) { row, col in
            col != 2 || row == 0 ? nil : row == 1 ? typedText("1,240", t, from: 2.3) : typedText("860", t, from: 4.3)
        } chosen: { row, col in
            col == 2 && (row == 1 ? t >= 1.9 && t < 4.05 : row == 2 && t >= 4.05 && t < 5.6)
        }
    }
}

/// `text` as far as it is typed at `t`, a character every 0.18 s.
func typedText(_ text: String, _ t: Double, from start: Double, each: Double = 0.18) -> Substring {
    t < start ? "" : text.prefix(Int((t - start) / each) + 1)
}

/// What the window "Budget" (264 × 174) shows: a grid, and a button that adds it up.
struct BudgetSheet: View {
    static let cell = CGSize(width: 59, height: 28)
    let color: Color
    /// How far the total has appeared; nil: no Sum button.
    var total: Double?
    /// What is typed in a cell; nil: it holds something already.
    let text: (_ row: Int, _ col: Int) -> Substring?
    let chosen: (_ row: Int, _ col: Int) -> Bool

    /// The middle of a cell, in the window's points.
    static func middle(_ row: Int, _ col: Int) -> CGPoint {
        CGPoint(x: 14 + (Double(col) + 0.5) * cell.width, y: 28 + 8 + (Double(row) + 0.5) * cell.height)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Grid(horizontalSpacing: 0, verticalSpacing: 0) {
                ForEach(0..<3, id: \.self) { row in
                    GridRow { ForEach(0..<4, id: \.self) { col in cell(row, col) } }
                }
            }
            .clipShape(.rect(cornerRadius: 4))
            .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(.quaternary, lineWidth: 1))
            if let total {
                HStack(spacing: 14) {
                    Text("Sum").font(.system(size: 11, weight: .medium))
                        .frame(width: 48, height: 22)
                        .background(.quaternary, in: .rect(cornerRadius: 6))
                    HStack(spacing: 5) {
                        Text("2,100").font(.system(size: 13, weight: .semibold)).monospacedDigit()
                        Image(systemName: "checkmark.circle.fill").font(.system(size: 12)).foregroundStyle(.green)
                    }
                    .opacity(total)
                }
                .padding(.leading, 88)
            }
        }
        .padding(.horizontal, 14).padding(.top, 8)
    }

    private func cell(_ row: Int, _ col: Int) -> some View {
        ZStack(alignment: .leading) {
            Color.clear
            if let text = text(row, col) {
                Text(text).font(.system(size: 11, weight: .medium)).monospacedDigit()
            } else {
                Bar(width: [34, 24, 30, 22][(row + col) % 4], height: row == 0 ? 7 : 5)
            }
        }
        .padding(.leading, 8)
        .frame(width: Self.cell.width, height: Self.cell.height)
        .overlay(Rectangle().strokeBorder(.quaternary, lineWidth: 0.5))
        .overlay { if chosen(row, col) { Rectangle().strokeBorder(color, lineWidth: 2) } }
    }
}

// MARK: - 2. You stay in charge

private struct InChargeScene: View {
    let t: Double

    private static let agent = CursorTrack(
        start: CGPoint(x: 176, y: 300),
        moves: [.init(at: 1.0, length: 0.75, to: CGPoint(x: 346, y: 388))],
        presses: [5.0])
    private static let user = CursorTrack(
        start: CGPoint(x: 420, y: 330),
        moves: [.init(at: 3.4, length: 0.8, to: CGPoint(x: 458, y: 88)), .init(at: 4.9, length: 0.7, to: CGPoint(x: 430, y: 300))],
        presses: [4.4])

    var body: some View {
        MockWindow(title: "Mail", rect: CGRect(x: 44, y: 116, width: 330, height: 292)) {
            ZStack {
                mail.opacity(1 - beat(t, 5.3, 0.4))
                VStack(spacing: 8) {
                    Image(systemName: "checkmark.circle.fill").font(.system(size: 38)).foregroundStyle(.green)
                    Text("Sent").font(.system(size: 15, weight: .semibold))
                }
                .opacity(beat(t, 5.7, 0.5))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(.bottom, MockWindow<EmptyView>.bar)
            }
        }
        ScenePointerAgent(name: "Codex", track: Self.agent, t: t).opacity(beat(t, 0.5, 0.3))
        let up = beat(t, 1.9, 0.25) - beat(t, 4.7, 0.25)
        if up > 0 {
            SampleApproval().frame(width: 240)
                .opacity(up)
                .offset(x: StageView.size.width - 240 - 20 + 12 * (1 - up), y: 20)
        }
        ScenePointerUser(track: Self.user, t: t)
    }

    private var mail: some View {
        VStack(alignment: .leading, spacing: 0) {
            field("To", "Sam")
            field("Subject", "Launch call moved to Friday")
            VStack(alignment: .leading, spacing: 10) {
                Bar(width: 80)
                Bar(width: 282)
                Bar(width: 264)
                Bar(width: 274)
                Bar(width: 146)
            }
            .padding(.top, 16)
            Spacer()
            HStack {
                Spacer()
                Text("Send").font(.system(size: 12, weight: .semibold)).foregroundStyle(.white)
                    .frame(width: 58, height: 26)
                    .background(Theme.blue, in: .capsule)
            }
        }
        .padding(.horizontal, 18).padding(.bottom, 14)
    }

    private func field(_ name: String, _ text: String) -> some View {
        HStack(spacing: 8) {
            Text(name).font(.system(size: 11)).foregroundStyle(.secondary).frame(width: 44, alignment: .leading)
            Text(text).font(.system(size: 12, weight: .medium))
            Spacer()
        }
        .frame(height: 30)
        .overlay(alignment: .bottom) { Rectangle().fill(.quaternary).frame(height: 0.5) }
    }
}

/// The app's own approval card with a sample. A view with no input, so a scene's frames don't rebuild its timer.
private struct SampleApproval: View {
    var body: some View {
        let now = Date().timeIntervalSince1970
        ApprovalCard(approval: ApprovalInfo(id: .max, run: "", agent: "Codex", app: "Mail", bundle_id: "", kind: "risky",
                                            title: "Codex wants to click “Send”", detail: "Mail", created: now, expires: now + 330))
    }
}

// MARK: - 3. See everything

private struct SeeEverythingScene: View {
    let t: Double

    private static let name = "T3 Code"
    private static let paused = 5.1, resumed = 6.6
    private static let docs = CGRect(x: 28, y: 132, width: 300, height: 268)
    private static let card = CGRect(x: 278, y: 28, width: 210, height: 0)
    private static let copy = (card.width - 16) / docs.width
    /// The pause button's middle, from the card's layout below.
    private static let pause = CGPoint(x: card.maxX - 8 - 60, y: card.minY + 8 + docs.height * copy + 8 + 10)
    private static let user = CursorTrack(
        start: CGPoint(x: 410, y: 366),
        moves: [.init(at: 4.2, length: 0.75, to: CGPoint(x: pause.x + 5, y: pause.y + 6)),
                .init(at: 7.2, length: 0.6, to: CGPoint(x: 424, y: 330))],
        presses: [paused, resumed])

    /// The agent's own second: it stands still while the user has it paused.
    private var agentTime: Double { t < Self.paused ? t : max(Self.paused, t - (Self.resumed - Self.paused)) }

    var body: some View {
        let paused = t >= Self.paused && t < Self.resumed
        let window = DocsWindow(t: agentTime, paused: paused, size: Self.docs.size)
        window.offset(x: Self.docs.minX, y: Self.docs.minY)
        ScenePreview(name: Self.name, paused: paused, picture: Self.docs.size) { window }
            .offset(x: Self.card.minX, y: Self.card.minY)
        ScenePointerUser(track: Self.user, t: t)
    }
}

/// The preview's card: the live picture of what the agent sees, who it is, and its controls.
struct ScenePreview<Picture: View>: View {
    static var width: CGFloat { 210 }
    let name: String
    var paused = false
    /// The size `content` is drawn at; the card shows it smaller.
    let picture: CGSize
    @ViewBuilder let content: Picture

    var body: some View {
        let copy = (Self.width - 16) / picture.width
        VStack(alignment: .leading, spacing: 8) {
            content.frame(width: picture.width, height: picture.height, alignment: .topLeading)
                .clipShape(.rect(cornerRadius: 14))
                .scaleEffect(copy, anchor: .topLeading)
                .frame(width: picture.width * copy, height: picture.height * copy, alignment: .topLeading)
            HStack(spacing: 5) {
                AgentChip(name: name, state: paused ? .paused : .active)
                Spacer(minLength: 0)
                CircleButton(symbol: paused ? "play.fill" : "pause.fill", help: "") {}
                CircleButton(symbol: "hand.raised.fill", help: "") {}
                CircleButton(symbol: "stop.fill", help: "", tint: .red) {}
            }
        }
        .padding(8)
        .frame(width: Self.width)
        .panelGlass(in: .rect(cornerRadius: 16))
    }
}

/// The agent's window with its cursor in it: drawn once on the desktop and once, smaller, in the preview.
private struct DocsWindow: View {
    let t: Double
    let paused: Bool
    let size: CGSize

    private static let agent = CursorTrack(
        start: CGPoint(x: 214, y: 220),
        moves: [.init(at: 0.3, length: 0.5, to: CGPoint(x: 150, y: 170)),
                .init(at: 2.1, length: 0.6, to: CGPoint(x: 61, y: 148)),
                .init(at: 5.0, length: 0.8, to: CGPoint(x: 144, y: 199))],
        presses: [2.9, 5.85])

    var body: some View {
        MockWindow(title: "Docs", rect: CGRect(origin: .zero, size: size)) {
            VStack(alignment: .leading, spacing: 0) {
                Capsule().fill(.quaternary.opacity(0.6)).frame(height: 18)
                    .overlay { Bar(width: 70, height: 5) }
                    .padding(.horizontal, 44).padding(.bottom, 8)
                Rectangle().fill(.quaternary).frame(height: 0.5)
                ZStack(alignment: .topLeading) {
                    start.offset(y: -58 * beat(t, 1.0, 0.9)).opacity(1 - beat(t, 3.0, 0.25))
                    pricing.opacity(beat(t, 3.15, 0.3))
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .clipped()
            }
        }
        .overlay(alignment: .topLeading) {
            ScenePointerAgent(name: "T3 Code", track: Self.agent, t: t, paused: paused)
        }
        .frame(width: size.width, height: size.height, alignment: .topLeading)
    }

    private var start: some View {
        VStack(alignment: .leading, spacing: 11) {
            Bar(width: 128, height: 12)
            Bar(width: 250)
            Bar(width: 236)
            Bar(width: 190).padding(.bottom, 8)
            Bar(width: 250)
            Bar(width: 214)
            link("Pricing")
            Bar(width: 244)
            Bar(width: 226)
            Bar(width: 168)
            Bar(width: 240)
        }
        .padding(20)
    }

    private var pricing: some View {
        VStack(alignment: .leading, spacing: 14) {
            Bar(width: 92, height: 12)
            HStack(spacing: 10) {
                ForEach(0..<3, id: \.self) { i in
                    VStack(alignment: .leading, spacing: 8) {
                        Bar(width: 34)
                        Bar(width: 50, height: 11)
                        Bar(width: 42, height: 5)
                    }
                    .padding(10)
                    .frame(width: 80, height: 74, alignment: .topLeading)
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.quaternary, lineWidth: 1))
                }
            }
            HStack(spacing: 8) {
                Bar(width: 66)
                link("Compare")
            }
            Bar(width: 220)
        }
        .padding(20)
    }

    private func link(_ text: String) -> some View {
        Text(text).font(.system(size: 12, weight: .medium)).foregroundStyle(.link).underline().frame(height: 12)
    }
}
