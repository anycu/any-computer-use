import SwiftUI

/// The preview's stacked cards as `AnyCU --render-ui` draws them: a narrow and a wide window in every state.
@MainActor
enum RenderDeck {
    private static let narrow = CGSize(width: 230, height: 408), wide = CGSize(width: 1200, height: 750)

    static func draw(_ look: String, _ save: (AnyView, CGSize, String) -> Void) {
        for (shape, size) in [("narrow", narrow), ("wide", wide)] {
            let approval = ApprovalInfo(id: shape == "narrow" ? 1 : 2, run: "ask-\(shape)", agent: "Claude Code", app: "Notes", bundle_id: "com.apple.Notes", kind: "step",
                                        title: "Claude Code wants to click \"New Note\" in Notes", detail: "", created: 0,
                                        expires: Date().timeIntervalSince1970 + 299)
            Core.shared.approvals.removeAll { $0.run == approval.run }  // (from the other look)
            Core.shared.approvals.append(approval)
            for t in [task("working-\(shape)", size), task("ask-\(shape)", size), task("finished-\(shape)", size) { $0.state = .done; $0.tokens = 1; $0.tabs_open = 1 },
                      task("stopped-\(shape)", size) { $0.state = .done; $0.end_reason = .stopped; $0.tokens = 12_400; $0.tabs_open = 2 },
                      task("paused-\(shape)", size) { $0.paused = true }] {
                for (compact, width) in [(false, CGFloat(320)), (true, 156)] {
                    let open = TaskCard(task: t, open: compact ? width : nil)
                    let card = open.frame(width: width, height: compact ? open.height : nil).fixedSize(horizontal: false, vertical: true)
                    let height = NSHostingView(rootView: card).fittingSize.height
                    save(AnyView(card.padding(10)), CGSize(width: width + 20, height: height + 20), "\(look)-deck-card-\(t.id)\(compact ? "-compact" : "")")
                }
            }
        }
        let ended = task("ended", narrow) { $0.state = .done }, other = task("ended-2", wide) { $0.state = .done }
        // The ended task was picked while it worked, or (the last one) after it ended.
        for (name, tasks, done) in [("0-working", [ended, other], false), ("1-working", [ended, task("again", narrow)], false),
                                    ("2-working", [task("one", wide), task("two", narrow), ended], false),
                                    ("1-working-ended-picked", [task("again", narrow), ended], true)] {
            let model = PreviewModel()
            model.tasks = tasks
            model.selected = ("ended", done)
            save(AnyView(DeckView(model: model)), PreviewController.deckSize(model, width: 320, open: false, loose: []), "\(look)-deck-\(name)")
        }
        // A pick while an approval waits: the approval stays in front, whole, or under the cards of a deck that was open before it came.
        for (name, fanned) in [("", false), ("-open", true)] {
            let model = PreviewModel()
            model.tasks = [task("picked", narrow), task("ask-wide", wide)]
            model.selected = ("picked", false)
            (model.mode, model.fanned) = (.deck, fanned)
            save(AnyView(DeckView(model: model)), PreviewController.deckSize(model, width: 320, open: fanned, loose: []), "\(look)-deck-pick-while-approval\(name)")
        }
        // Four agents at work: stacked, and as the pointer opens the deck. The panel is as large as the app makes it.
        let four = [("Claude", "Budget"), ("Codex", "Calendar"), ("OpenCode", "Canvas"), ("T3 Code", "Docs")]
        let long = [("Claude Code", "Google Chrome"), ("Codex", "Visual Studio Code"), ("OpenCode", "System Preferences Pane"), ("T3 Code", "Mail")]
        func deck(_ name: String, _ agents: [(String, String)], width: CGFloat = 320, open: Bool = true, asks: ApprovalInfo? = nil, second: ApprovalInfo? = nil,
                  shapes: [CGSize]? = nil, _ change: (inout TaskInfo) -> Void = { _ in }) {
            let model = PreviewModel()
            model.tasks = agents.enumerated().map { i, who in
                let (agent, app) = who
                // (With an approval, or two cards, one narrow window among the wide ones.)
                return task("\(name)-\(app)", shapes?[i] ?? (app == "Calendar" && (asks != nil || agents.count == 2) ? narrow : wide)) {
                    ($0.agent, $0.program, $0.app, $0.bundle_id) = (agent, agent, app, nil)
                    change(&$0)
                }
            }
            for var asks in [asks, second].compactMap({ $0 }) {
                asks.run = "\(name)-\(asks.app)"
                Core.shared.approvals.removeAll { $0.run == asks.run }  // (from the other look)
                Core.shared.approvals.append(asks)
            }
            (model.mode, model.fanned) = (.deck, open)
            // (As `PreviewRoot` draws it, whose own list would hold the other pictures' approvals.)
            let view = VStack(spacing: 8) {
                DeckView(model: model)
                if let second { LooseApproval(approval: second) }
            }
            save(AnyView(view), PreviewController.deckSize(model, width: width, open: open, loose: second.map { [$0] } ?? []), "\(look)-deck-\(name)")
        }
        func ask(_ id: UInt64, _ agent: String, _ app: String, _ kind: String, _ title: String, _ detail: String, shown: Bool? = nil, critical: String? = nil) -> ApprovalInfo {
            ApprovalInfo(id: id, run: "", agent: agent, app: app, bundle_id: "", kind: kind, title: title, detail: detail, created: 0,
                         expires: Date().timeIntervalSince1970 + 299, asked: false, shown: shown, critical: critical)
        }
        func ends(_ t: inout TaskInfo) {
            guard t.agent == "Codex" || t.agent == "T3 Code" else { return }
            (t.state, t.tokens, t.left_open) = (.done, 12_400, ["Mail"])
            if t.agent == "Codex" { t.tabs_open = 1 } else { t.end_reason = .stopped }
        }
        let post = ask(11, "OpenCode", "Canvas", "risky", "OpenCode wants to click \"Post\" in Canvas", "This may send or post something for you, which can't be taken back.")
        deck("4-working", four, open: false)
        deck("fanned-2", Array(four.prefix(2)))
        deck("fanned-3", Array(four.prefix(3)))
        deck("fanned-4", four) { $0.paused = $0.agent == "Codex" }
        deck("fanned-4-long", long)
        deck("fanned-4-ended", four, ends)
        deck("fanned-4-ask", four, asks: post)
        let order = ask(12, "Codex", "Calendar", "risky", "Codex wants to click \"Place your order\" on shop.example.com", "This may spend money or place an order.", critical: "money")
        deck("fanned-2-ask", Array(four.prefix(2)), asks: order, shapes: [wide, wide])
        deck("fanned-2-ask-narrow", Array(four.prefix(2)), asks: order)
        deck("4-ask-stacked", four, open: false, asks: post)
        deck("2-ask-second", [four[2], four[1]], open: false, asks: post, second: order)
        for (name, shown) in [("", false), ("-shown", true)] {
            deck("fanned-3-handoff\(name)", Array(four.prefix(3)),
                 asks: ask(shown ? 14 : 13, "Claude", "Budget", "hand_off", "Claude needs you to sign in", "github.com in Google Chrome. AnyCU never types passwords.", shown: shown))
        }
        deck("fanned-4-w200", long, width: 200)
        deck("fanned-4-w200-ask", four, width: 200, asks: post, ends)
        deck("fanned-4-w480", long, width: 480)
    }

    /// A task whose "window" is a picture of that size.
    private static func task(_ id: String, _ size: CGSize, _ change: (inout TaskInfo) -> Void = { _ in }) -> TaskInfo {
        Core.shared.targets[id] = TargetEvent(run: id, agent: "Claude Code", pid: 0, window_id: 0,
                                              frame: RectJ(x: 0, y: 0, width: size.width, height: size.height), action: "")
        let picture = NSImage(size: size, flipped: false) { r in
            NSGradient(starting: .systemTeal, ending: .systemIndigo)?.draw(in: r, angle: 60)
            NSColor.white.setStroke()
            let edge = NSBezierPath(rect: r.insetBy(dx: 8, dy: 8))
            edge.lineWidth = 8
            edge.stroke()
            return true
        }
        PreviewController.shared.tabShots[id] = (picture, nil, false)
        var t = TaskInfo(id: id, agent: "Claude Code", program: "Claude Code", started: 0, last_call: 0, state: .working, runs: [id],
                         app: "Notes", bundle_id: "com.apple.Notes", last: "", actions: 1, left_open: [], closed: [], idle_end_seconds: 10)
        change(&t)
        return t
    }
}
