import SwiftUI

// MARK: - 4. Any agent, any app

struct AnyAgentScene: View {
    let t: Double
    let agents: [String]

    private static let budget = CGRect(x: 24, y: 28, width: 264, height: 174)
    private static let canvas = CGRect(x: 282, y: 56, width: 202, height: 180)
    private static let calendar = CGRect(x: 124, y: 214, width: 252, height: 180)
    private static let day = CGSize(width: 44.8, height: 36)

    private static let a = CursorTrack(
        start: CGPoint(x: 244, y: 156),
        moves: [.init(at: 1.0, length: 0.8, to: CGPoint(x: 201, y: 110)), .init(at: 5.0, length: 0.5, to: CGPoint(x: 164, y: 174))],
        presses: [1.85, 5.6])
    private static let b = CursorTrack(
        start: CGPoint(x: 236, y: 358),
        moves: [.init(at: 1.8, length: 0.8, to: CGPoint(x: 296, y: 296)), .init(at: 5.0, length: 0.5, to: CGPoint(x: 207, y: 332))],
        presses: [2.65, 5.6])
    private static let c = CursorTrack(
        start: CGPoint(x: 394, y: 192),
        moves: [.init(at: 2.6, length: 0.8, to: CGPoint(x: 330, y: 122)), .init(at: 3.55, length: 1.0, to: CGPoint(x: 390, y: 122)),
                .init(at: 5.0, length: 0.5, to: CGPoint(x: 390, y: 174))],
        presses: [5.6], held: 3.5...4.6)

    var body: some View {
        MockWindow(title: "Budget", rect: Self.budget) {
            BudgetSheet(color: color(0), total: agents.count > 0 ? beat(t, 5.75, 0.25) : 0) { row, col in
                col != 2 || row == 0 ? nil : row == 1 ? (agents.isEmpty ? "" : typedText("1,240", t, from: 2.0)) : "860"
            } chosen: { row, col in
                row == 1 && col == 2 && !agents.isEmpty && t >= 1.85 && t < 5.6
            }
        }
        MockWindow(title: "Canvas", rect: Self.canvas) { shapes }
        MockWindow(title: "Calendar", rect: Self.calendar) { days }
        if agents.count > 0 { ScenePointerAgent(name: agents[0], track: Self.a, t: t).opacity(beat(t, 0.6, 0.3)) }
        if agents.count > 1 { ScenePointerAgent(name: agents[1], track: Self.b, t: t).opacity(beat(t, 1.4, 0.3)) }
        if agents.count > 2 { ScenePointerAgent(name: agents[2], track: Self.c, t: t).opacity(beat(t, 2.2, 0.3)) }
        ScenePointerUser(track: CursorTrack(start: CGPoint(x: 250, y: 420)), t: t)
    }

    private func color(_ i: Int) -> Color { agents.indices.contains(i) ? Theme.agentColor(agents[i]) : .clear }

    private var days: some View {
        VStack(alignment: .leading, spacing: 9) {
            Bar(width: 76, height: 9)
            Grid(horizontalSpacing: 0, verticalSpacing: 0) {
                ForEach(0..<3, id: \.self) { row in
                    GridRow { ForEach(0..<5, id: \.self) { col in dayCell(row, col) } }
                }
            }
            .clipShape(.rect(cornerRadius: 4))
            .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(.quaternary, lineWidth: 1))
        }
        .padding(.horizontal, 14).padding(.top, 8)
    }

    private func dayCell(_ row: Int, _ col: Int) -> some View {
        // What was there before, and the two the agent adds.
        let old = [1, 7, 13].contains(row * 5 + col)
        let start = (row, col) == (0, 3) ? 2.7 : (row, col) == (1, 1) ? 5.65 : nil
        return VStack(alignment: .leading, spacing: 4) {
            Text("\(row * 7 + col + 2)").font(.system(size: 9)).foregroundStyle(.secondary)
            if old {
                Bar(width: 30, height: 8)
            } else if let start, agents.count > 1 {
                Capsule().fill(color(1)).frame(width: 34 * beat(t, start, 0.25), height: 8)
            }
        }
        .padding(.leading, 5).padding(.top, 4)
        .frame(width: Self.day.width, height: Self.day.height, alignment: .topLeading)
        .overlay(Rectangle().strokeBorder(.quaternary, lineWidth: 0.5))
    }

    private var shapes: some View {
        // The circle goes where the cursor drags it.
        let dragged = agents.count > 2 ? Self.c.point(min(max(t, 3.5), 4.6)) : Self.c.point(3.5)
        let circle = CGPoint(x: dragged.x - 4 - Self.canvas.minX, y: dragged.y - 6 - Self.canvas.minY - 28)
        return ZStack(alignment: .topLeading) {
            Color.clear
            RoundedRectangle(cornerRadius: 10, style: .continuous).fill(.quaternary).frame(width: 48, height: 48)
                .overlay {
                    if agents.count > 2, t >= 5.6 {
                        RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(color(2), lineWidth: 2)
                    }
                }
                .offset(x: 94, y: 70)
            Circle().fill(.tertiary).frame(width: 44, height: 44).offset(x: circle.x - 22, y: circle.y - 22)
        }
    }
}

// MARK: - 5. Your tabs stay yours

struct TabsScene: View {
    let t: Double

    private static let window = CGRect(x: 24, y: 56, width: 460, height: 326)
    private static let page = CGSize(width: 300, height: 200)
    private static let row: CGFloat = 32
    private static let user = CursorTrack(
        start: CGPoint(x: 216, y: 326),
        moves: [.init(at: 3.5, length: 1.0, to: CGPoint(x: 176, y: 172))],
        presses: [4.6])

    var body: some View {
        MockWindow(title: "", front: true, rect: Self.window) { inbox }
        tabs.offset(x: Self.window.minX + 58, y: Self.window.minY)
        ScenePointerUser(track: Self.user, t: t)
        ScenePreview(name: "Claude", picture: Self.page) { FlightsPage(t: t) }
            .opacity(beat(t, 3.0, 0.3))
            .offset(x: StageView.size.width - 20 - ScenePreview<EmptyView>.width, y: 268)
    }

    private var tabs: some View {
        let color = Theme.agentColor("Claude")
        return HStack(spacing: 4) {
            tab("Inbox", selected: true)
            tab("Docs")
            HStack(spacing: 4) {
                // The group's name, as the app gives it to Chrome.
                Text("Claude · AnyCU").font(.system(size: 10, weight: .semibold)).foregroundStyle(.white)
                    .padding(.horizontal, 7).frame(height: 17).background(color, in: .rect(cornerRadius: 5))
                tab("Flights")
            }
            .overlay(alignment: .bottom) { color.frame(height: 2).clipShape(.capsule).offset(y: 2) }
            .opacity(beat(t, 0.8, 0.25)).offset(x: 8 * (1 - beat(t, 0.8, 0.25)))
            tab("Hotels")
                .overlay(alignment: .bottom) { color.frame(height: 2).padding(.leading, -5).offset(y: 2) }
                .opacity(beat(t, 2.4, 0.25)).offset(x: 8 * (1 - beat(t, 2.4, 0.25)))
        }
        .frame(height: MockWindow<EmptyView>.bar)
    }

    private func tab(_ name: String, selected: Bool = false) -> some View {
        Text(name).font(.system(size: 11, weight: selected ? .semibold : .regular)).foregroundStyle(selected ? .primary : .secondary)
            .frame(width: 60, height: 21)
            .background(selected ? AnyShapeStyle(.quaternary) : AnyShapeStyle(.clear), in: .rect(cornerRadius: 6))
    }

    private var inbox: some View {
        VStack(alignment: .leading, spacing: 0) {
            Capsule().fill(.quaternary.opacity(0.6)).frame(height: 18)
                .overlay { Bar(width: 90, height: 5) }
                .padding(.horizontal, 60).padding(.vertical, 6)
            Rectangle().fill(.quaternary).frame(height: 0.5).padding(.bottom, 6)
            ForEach(0..<6, id: \.self) { i in
                HStack(spacing: 14) {
                    Circle().fill(i < 2 ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.clear)).frame(width: 6, height: 6)
                    Capsule().fill(i < 2 ? .secondary : .quaternary).frame(width: 70, height: i < 2 ? 8 : 6)
                    Capsule().fill(i < 2 ? .secondary : .quaternary).frame(width: [190, 230, 170, 214, 150, 200][i], height: i < 2 ? 8 : 6)
                    Spacer()
                }
                .padding(.horizontal, 12)
                .frame(height: Self.row)
                .background(.tint.opacity(i == 1 && t >= 4.6 ? 0.18 : 0), in: .rect(cornerRadius: 8))
            }
            .padding(.horizontal, 10)
        }
    }
}

/// The agent's page as the preview shows a tab in the background: a picture of the page, with no window around it.
private struct FlightsPage: View {
    let t: Double
    private static let agent = CursorTrack(
        start: CGPoint(x: 206, y: 168),
        moves: [.init(at: 3.5, length: 0.6, to: CGPoint(x: 116, y: 102)), .init(at: 4.5, length: 0.5, to: CGPoint(x: 275, y: 104))],
        presses: [4.2, 5.4])

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Flights").font(.system(size: 15, weight: .semibold)).frame(height: 40, alignment: .center)
            ForEach(0..<4, id: \.self) { i in
                let picked = i == 1 && t >= 5.4
                HStack(spacing: 10) {
                    Circle().fill(.quaternary).frame(width: 14, height: 14)
                    Bar(width: [104, 92, 112, 84][i])
                    Spacer()
                    Capsule().fill(.secondary).frame(width: 30, height: 8)
                    Text("Select").font(.system(size: 11, weight: .medium)).foregroundStyle(picked ? .white : .primary)
                        .frame(width: 50, height: 22)
                        .background(picked ? AnyShapeStyle(Theme.blue) : AnyShapeStyle(.quaternary), in: .capsule)
                }
                .padding(.horizontal, 8)
                .frame(height: 38)
                .background(.primary.opacity(i == 1 && t >= 4.2 ? 0.07 : 0), in: .rect(cornerRadius: 8))
            }
        }
        .padding(.horizontal, 10)
        .frame(width: 300, height: 200, alignment: .topLeading)
        .background(Color(nsColor: .textBackgroundColor))
        .overlay(alignment: .topLeading) { ScenePointerAgent(name: "Claude", track: Self.agent, t: t, named: false) }
    }
}

// MARK: - 6. In your menu bar

struct MenuBarScene: View {
    let t: Double
    let shortcut: String

    private static let budget = CGRect(x: 24, y: 188, width: 264, height: 150)
    private static let mark = CGPoint(x: 376, y: 12)
    private static let paused = 3.85, resumed = 6.1
    /// The cells Codex fills, one a second.
    private static let cells: [(row: Int, col: Int, text: String)] =
        [(0, 1, "420"), (1, 1, "1,240"), (2, 1, "860"), (0, 2, "95"), (1, 2, "310"), (2, 2, "1,100"), (0, 3, "75")]
    private static let agent = CursorTrack(
        start: CGPoint(x: 210, y: 326),
        moves: cells.enumerated().map { i, c in
            let p = BudgetSheet.middle(c.row, c.col)
            return .init(at: Double(i) + 0.15, length: 0.4, to: CGPoint(x: budget.minX + p.x + 14, y: budget.minY + p.y + 5))
        },
        presses: cells.indices.map { Double($0) + 0.6 })
    private static let user = CursorTrack(
        start: CGPoint(x: 366, y: 396),
        moves: [.init(at: 1.0, length: 0.8, to: CGPoint(x: mark.x + 8, y: mark.y + 4)),
                .init(at: 3.0, length: 0.6, to: CGPoint(x: 352, y: 97)), .init(at: 4.3, length: 0.8, to: CGPoint(x: 366, y: 396))],
        presses: [1.9, 3.7])

    /// Without a shortcut nothing starts it again.
    private var resumes: Double { shortcut.isEmpty ? .infinity : Self.resumed }
    private var isPaused: Bool { t >= Self.paused && t < resumes }
    private var agentTime: Double { t < Self.paused ? t : max(Self.paused, t - (resumes - Self.paused)) }

    var body: some View {
        MockWindow(title: "Budget", rect: Self.budget) {
            BudgetSheet(color: Theme.agentColor("Codex")) { row, col in
                Self.cells.firstIndex { ($0.row, $0.col) == (row, col) }
                    .map { typedText(Self.cells[$0].text, agentTime, from: Double($0) + 0.7, each: 0.08) }
            } chosen: { row, col in
                let now = agentTime < 0.6 ? -1 : Int(agentTime - 0.6)
                return Self.cells.indices.contains(now) && (Self.cells[now].row, Self.cells[now].col) == (row, col)
            }
        }
        ScenePointerAgent(name: "Codex", track: Self.agent, t: agentTime, paused: isPaused)
        let open = beat(t, 2.0, 0.12) - beat(t, 3.75, 0.15)
        strip(open: open)
        if open > 0 {
            SampleMenu(highlighted: t >= 3.4).opacity(open).offset(x: StageView.size.width - SampleMenu.width - 8, y: 29)
        }
        if !shortcut.isEmpty {
            let press = t - 6.0
            Keycaps(shortcut: shortcut)
                .scaleEffect((press > 0 && press < 0.09 ? 0.95 : 1) * 1.5)
                .padding(.horizontal, 26).padding(.vertical, 13)
                .panelGlass(in: .rect(cornerRadius: 14))
                .opacity(beat(t, 5.5, 0.25) - beat(t, 7.6, 0.3))
                .frame(width: StageView.size.width).offset(y: 82)
        }
        ScenePointerUser(track: Self.user, t: t)
    }

    private func strip(open: Double) -> some View {
        ZStack(alignment: .topLeading) {
            Rectangle().fill(.black.opacity(0.35)).frame(height: 24)
            RoundedRectangle(cornerRadius: 5).fill(.white.opacity(0.2 * open)).frame(width: 30, height: 20).position(Self.mark)
            Image(nsImage: BrandPath.templateImage(size: 18, badge: !isPaused, paused: isPaused))
                .renderingMode(.template).foregroundStyle(.white).position(Self.mark)
            ForEach(Array(["wifi", "battery.75percent", "switch.2"].enumerated()), id: \.offset) { i, name in
                Image(systemName: name).font(.system(size: 12)).foregroundStyle(.white.opacity(0.45))
                    .position(x: 408 + 32 * Double(i), y: 12)
            }
        }
        .frame(height: 24)
    }
}

/// The menu bar menu (`StatusItem`) while one agent works: its rows and words, but for Recent, Take Appshot, About and Quit.
private struct SampleMenu: View {
    static let width: CGFloat = 230
    /// "Pause All" is under the pointer.
    let highlighted: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            row("1 agent working").foregroundStyle(.tertiary)
            line
            row("Codex: Working", dot: Theme.agentColor("Codex"), more: true)
            row("Pause All").foregroundStyle(highlighted ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
                .background(highlighted ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.clear), in: .rect(cornerRadius: 6))
            row("Stop All")
            line
            row("Show Preview")
            line
            row("Activity", more: true)
            line
            row("Settings…", key: "⌘,")
        }
        .padding(5)
        .frame(width: Self.width)
        .panelGlass(in: .rect(cornerRadius: 10, style: .continuous))
        .shadow(color: .black.opacity(0.3), radius: 12, y: 6)
    }

    private var line: some View { Divider().padding(.horizontal, 9).frame(height: 9) }

    private func row(_ title: String, dot: Color? = nil, key: String = "", more: Bool = false) -> some View {
        HStack(spacing: 6) {
            if let dot { Circle().fill(dot).frame(width: 8, height: 8) }
            Text(title)
            Spacer()
            if !key.isEmpty { Text(key).foregroundStyle(.secondary) }
            if more { Image(systemName: "chevron.right").font(.system(size: 9, weight: .semibold)).foregroundStyle(.secondary) }
        }
        .font(.system(size: 13))
        .padding(.horizontal, 9)
        .frame(height: 22)
    }
}

// MARK: - 7. Sign-ins are yours

struct SignInScene: View {
    let t: Double

    private static let window = CGRect(x: 44, y: 146, width: 420, height: 274)
    /// The form's place in the window, and its measures from its top.
    private static let form = CGRect(x: 110, y: 62, width: 200, height: 196)
    private static func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
        CGPoint(x: window.minX + form.minX + x, y: window.minY + form.minY + y)
    }
    private static let agent = CursorTrack(
        start: CGPoint(x: 420, y: 396),
        moves: [.init(at: 0.8, length: 0.8, to: at(192, 122)),
                .init(at: 8.6, length: 0.5, to: CGPoint(x: window.minX + 150, y: window.minY + 120))],
        presses: [9.2])
    private static let user = CursorTrack(
        start: CGPoint(x: 330, y: 432),
        moves: [.init(at: 3.0, length: 0.8, to: CGPoint(x: 458, y: 99)), .init(at: 4.4, length: 0.6, to: at(150, 124)),
                .init(at: 6.2, length: 0.6, to: at(150, 168))],
        presses: [3.9, 5.05, 6.9])

    var body: some View {
        // In front from "Show page" on: the user is in it, and AnyCU leaves them there when the form is gone.
        MockWindow(title: "example.com", front: t >= 3.95, rect: Self.window) {
            ZStack(alignment: .topLeading) {
                page.opacity(1 - beat(t, 7.2, 0.25))
                next.opacity(beat(t, 7.3, 0.3))
            }
        }
        ScenePointerAgent(name: "Codex", track: Self.agent, t: t).opacity(beat(t, 0.5, 0.3))
        // It looks once a second and wants to see the form gone twice.
        let up = beat(t, 1.8, 0.25) - beat(t, 8.3, 0.25)
        if up > 0 {
            SampleHandOff(shown: t >= 3.95).frame(width: 240)
                .opacity(up)
                .offset(x: StageView.size.width - 240 - 20 + 12 * (1 - up), y: 20)
        }
        ScenePointerUser(track: Self.user, t: t)
    }

    private var address: some View {
        Capsule().fill(.quaternary.opacity(0.6)).frame(height: 18)
            .overlay { Bar(width: 90, height: 5) }
            .padding(.horizontal, 90)
    }

    private var page: some View {
        ZStack(alignment: .topLeading) {
            address
            VStack(alignment: .leading, spacing: 0) {
                Bar(width: 92, height: 12)
                label("Email").padding(.top, 14)
                field { Bar(width: 96) }
                label("Password").padding(.top, 8)
                field(focused: t >= 5.05 && t < 6.9) {
                    HStack(spacing: 4) {
                        ForEach(0..<8, id: \.self) { i in
                            Circle().fill(.primary).frame(width: 6, height: 6).opacity(t >= 5.2 + Double(i) * 0.11 ? 1 : 0)
                        }
                    }
                }
                Text("Sign in").font(.system(size: 12, weight: .semibold)).foregroundStyle(.white)
                    .frame(maxWidth: .infinity).frame(height: 28)
                    .background(Theme.blue, in: .rect(cornerRadius: 7)).padding(.top, 14)
            }
            .padding(16)
            .frame(width: Self.form.width, height: Self.form.height, alignment: .topLeading)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(.quaternary, lineWidth: 1))
            .offset(x: Self.form.minX, y: Self.form.minY - 28)
        }
    }

    private func label(_ text: String) -> some View {
        Text(text).font(.system(size: 10)).foregroundStyle(.secondary).frame(height: 12).padding(.bottom, 4)
    }

    private func field(focused: Bool = false, @ViewBuilder _ content: () -> some View) -> some View {
        content().padding(.horizontal, 9).frame(maxWidth: .infinity, alignment: .leading).frame(height: 26)
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(focused ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.tertiary),
                                                                    lineWidth: focused ? 2 : 1))
    }

    private var next: some View {
        VStack(alignment: .leading, spacing: 0) {
            address.padding(.horizontal, -24)
            Bar(width: 128, height: 12).padding(.top, 24).padding(.bottom, 14).padding(.leading, 8)
            ForEach(0..<3, id: \.self) { i in
                HStack(spacing: 12) {
                    RoundedRectangle(cornerRadius: 5).fill(.quaternary).frame(width: 22, height: 22)
                    Bar(width: [190, 160, 210][i])
                    Spacer()
                    Bar(width: 40)
                }
                .padding(.horizontal, 8).frame(height: 40)
                .background(.primary.opacity(i == 0 && t >= 9.2 ? 0.07 : 0), in: .rect(cornerRadius: 8))
            }
        }
        .padding(.horizontal, 24)
    }
}

/// The app's own hand-off card with a sample. Only `shown` is an input, so a scene's frames don't rebuild its timer.
private struct SampleHandOff: View {
    let shown: Bool

    var body: some View {
        let now = Date().timeIntervalSince1970
        ApprovalCard(approval: ApprovalInfo(id: .max, run: "", agent: "Codex", app: "Google Chrome", bundle_id: "", kind: "hand_off",
                                            title: "Codex needs you to sign in",
                                            detail: "example.com in Google Chrome. AnyCU never types passwords.",
                                            created: now, expires: now + 330, can_continue: false, asked: false, shown: shown))
    }
}

// MARK: - 8. Off-limits

struct OffLimitsScene: View {
    @Environment(\.colorScheme) private var look
    let t: Double

    private static let side: CGFloat = 64, step: CGFloat = 99, left: CGFloat = 24, top: CGFloat = 90, bottom: CGFloat = 262
    private static let agent = CursorTrack(
        start: CGPoint(x: 340, y: 126),
        moves: [.init(at: 1.2, length: 0.8, to: CGPoint(x: 74, y: 122)), .init(at: 3.0, length: 0.6, to: CGPoint(x: 250, y: 300)),
                .init(at: 3.6, length: 0.6, to: CGPoint(x: 173, y: 122))],
        presses: [2.1, 4.35])
    private static let user = CursorTrack(
        start: CGPoint(x: 356, y: 410),
        moves: [.init(at: 5.0, length: 0.8, to: CGPoint(x: 367, y: 306)), .init(at: 6.7, length: 0.6, to: CGPoint(x: 350, y: 410))],
        presses: [5.9])

    var body: some View {
        let lock = beat(t, 0.6, 0.3), added = beat(t, 6.1, 0.3)
        tile(0, Self.top, "tablecells", "Budget", chosen: t >= 2.1 && t < 4.35)
        tile(1, Self.top, "envelope", "Mail", chosen: t >= 4.35)
        tile(2, Self.top, "globe", "Browser")
        label("Agents can use", Self.top)
        Rectangle().fill(.white.opacity(0.14)).frame(width: 460, height: 1).offset(x: Self.left, y: 208)
        tile(0, Self.bottom, "terminal", "Terminal", locked: lock)
        tile(1, Self.bottom, "key", "Passwords", locked: lock)
        tile(2, Self.bottom, "gearshape", "System Settings", locked: lock)
        tile(3, Self.bottom, "building.columns", "Bank", locked: 1).opacity(added).offset(x: -8 * (1 - added))
        RoundedRectangle(cornerRadius: 15, style: .continuous)
            .strokeBorder(.white.opacity(0.45), style: StrokeStyle(lineWidth: 1.5, dash: [5, 4]))
            .overlay { Image(systemName: "plus").font(.system(size: 20, weight: .medium)).foregroundStyle(.white.opacity(0.7)) }
            .frame(width: Self.side, height: Self.side)
            .offset(x: Self.left + Self.step * (3 + added), y: Self.bottom)
        label("Hidden from agents", Self.bottom)
        ScenePointerAgent(name: "Claude", track: Self.agent, t: t).opacity(beat(t, 1.0, 0.3))
        ScenePointerUser(track: Self.user, t: t)
    }

    private func tile(_ i: Int, _ y: CGFloat, _ symbol: String, _ name: String, chosen: Bool = false, locked: Double = 0) -> some View {
        VStack(spacing: 7) {
            RoundedRectangle(cornerRadius: 15, style: .continuous).fill(Color(nsColor: .textBackgroundColor))
                .overlay { Image(systemName: symbol).font(.system(size: 25)).foregroundStyle(.secondary) }
                .overlay { RoundedRectangle(cornerRadius: 15, style: .continuous).strokeBorder(.white.opacity(0.14), lineWidth: 0.5) }
                .overlay {
                    if chosen { RoundedRectangle(cornerRadius: 15, style: .continuous).strokeBorder(Theme.agentColor("Claude"), lineWidth: 2) }
                }
                .frame(width: Self.side, height: Self.side)
                // A dark tile at 35 % is gone on the dark stage.
                .opacity(1 - (look == .dark ? 0.4 : 0.65) * locked)
            Text(name).font(.system(size: 10, weight: .medium)).foregroundStyle(.white.opacity(0.85)).fixedSize()
                .opacity(1 - 0.35 * locked)
        }
        .frame(width: Self.side)
        .overlay(alignment: .topTrailing) {
            Image(systemName: "lock.fill").font(.system(size: 9, weight: .bold)).foregroundStyle(Theme.hex(0x0A0C14))
                .frame(width: 18, height: 18).background(.white, in: .circle).offset(x: 4, y: -4).opacity(locked)
        }
        .offset(x: Self.left + Self.step * Double(i), y: y)
    }

    private func label(_ text: String, _ y: CGFloat) -> some View {
        Text(text).font(.caption).foregroundStyle(.white.opacity(0.7)).fixedSize()
            .offset(x: Self.left, y: y - 26)
    }
}
