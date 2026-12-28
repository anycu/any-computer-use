import AppKit
import SwiftUI

/// Approvals live on their agent's card in the Preview. This keeps the Preview
/// visible whenever an approval is waiting, even if it was minimized or closed.
@MainActor
final class ApprovalPanel {
    static let shared = ApprovalPanel()
    func update() {
        PreviewController.shared.approvalsChanged()
        StatusItem.shared.refresh()
    }
}

extension ApprovalInfo {
    /// The colour of its card, and of the asking agent's card in an open deck. Three tones (docs/behaviour.md, Preview): blue while
    /// nothing is at stake, orange for what can't be undone, red for money and what is gone for good.
    var tint: Color {
        if critical != nil { return .red }
        return kind == "risky" ? .orange : Theme.blue
    }
}

struct ApprovalCard: View {
    let approval: ApprovalInfo
    /// Under the cards of an open deck: no yes comes up under a pointer about to click something else, only `Review`.
    var compact = false
    @State private var now = Date()
    /// When this card came to this place, by the system's uptime. Until it is known, nothing is answered.
    @State private var placed = TimeInterval.infinity
    private let timer = Timer.publish(every: 1, on: .main, in: .common).autoconnect()

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            // (Only the agent's own words are cut short, never a title that names a website or an item.)
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: symbol)
                    .font(.system(size: 20, weight: .semibold))
                    .foregroundStyle(approval.tint)
                    .frame(width: 28)
                    .accessibilityLabel(spokenTone ?? "")
                    .accessibilityHidden(spokenTone == nil)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.system(size: 13, weight: .semibold)).lineLimit(approval.asked == true ? 6 : nil).fixedSize(horizontal: false, vertical: true)
                    if !approval.detail.isEmpty {
                        Text(approval.detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            GlassEffectContainer(spacing: 8) {
                VStack(spacing: 8) {
                    HStack(spacing: 8) {
                        Button(approval.isHandOff ? "Not now" : "Don't allow") { answer(.deny) }
                            .buttonStyle(.panel)
                        yes.buttonStyle(.panel(.prominent, tint: approval.tint))
                    }
                    if !compact { third.buttonStyle(.panel(.quiet)) }
                }
            }
            Text(footnote).font(.caption2).foregroundStyle(.tertiary)
        }
        .padding(10)
        .panelGlass(tint: approval.tint.opacity(0.18), in: .rect(cornerRadius: 14))
        .onReceive(timer) { now = $0 }
        // Another question in the same card, other buttons on it, or a move: its first moments start again.
        .onChange(of: [approval.id, compact ? 1 : 0, approval.shown == true ? 1 : 0], initial: true) { place() }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global).integral } action: { _ in place() }
        .onChange(of: PreviewController.shared.model.moves) { place() }
    }

    private func place() { placed = ProcessInfo.processInfo.systemUptime }

    /// Every button that answers comes here, however it was pressed.
    private func answer(_ a: Answer) {
        guard LaunchRules.mayAnswer(placed: placed, now: ProcessInfo.processInfo.systemUptime, doubleClick: NSEvent.doubleClickInterval) else { return }
        Core.shared.answer(approval, a)
    }

    @ViewBuilder private var yes: some View {
        if approval.isHandOff && approval.shown == true {
            // (After Show page a hand-off's Done allows nothing, so it is on a compact card too.)
            Button("Done") { answer(.done) }
        } else if compact {
            Button("Review") { PreviewController.shared.fan(false) }
                .accessibilityHint("Shows this on the agent's own card, with the answers that allow it")
        } else if approval.isHandOff {
            // A step the user does in the agent's window: show it, then say when it is done.
            Button(approval.asked == true ? "Show window" : "Show page") { Core.shared.show(approval) }
        } else {
            Button(approval.isAppAccess ? "Allow once" : "Allow") { answer(.allow_once) }
        }
    }

    /// The third answer some cards have, under the two.
    @ViewBuilder private var third: some View {
        if approval.isAppAccess {
            Button("Always allow") { answer(.allow_always) }
        } else if approval.isHandOff && approval.shown != true {
            if approval.can_continue == true {
                Button("Let it continue") { answer(.allow_once) }
            }
            if approval.asked == true {
                Button("Done") { answer(.done) }
            }
        }
    }

    private var title: String {
        approval.isHandOff && approval.shown == true && approval.asked != true ? "Sign in, then press Done" : approval.title
    }

    private var footnote: String {
        if approval.isHandOff { return "The agent waits \(remaining) more" }
        // No answer is not a "Don't allow": the program's next call asks again.
        return approval.isNewAgent ? "The program waits \(remaining) more" : "Declines automatically in \(remaining)"
    }

    private var symbol: String {
        if approval.isNewAgent { return "person.crop.circle.badge.questionmark" }
        if approval.isHandOff { return approval.asked == true ? "hand.point.up.left.fill" : "person.badge.key.fill" }
        if approval.isAppAccess { return "app.badge.checkmark" }
        if approval.kind == "step" { return "cursorarrow.click" }
        return switch approval.critical {
        case "money": "creditcard.fill"
        case "delete": "trash.fill"
        default: "exclamationmark.shield.fill"
        }
    }

    /// The tone in words, for VoiceOver; a calm card's title says it all.
    private var spokenTone: String? {
        switch approval.critical {
        case "money": "Critical, about money"
        case "delete": "Critical, deletes for good"
        case nil: approval.kind == "risky" ? "Caution" : nil
        default: "Critical"
        }
    }

    private var remaining: String {
        let s = max(0, Int(approval.expires - now.timeIntervalSince1970))
        return s >= 60 ? "\(s / 60) min" : "\(s) s"
    }
}
