import AppKit
import SwiftUI

/// AnyCU's visual tokens. Windows and controls use plain macOS colours; the only
/// colours of our own are the brand blue (icon, mark) and one colour for each agent.
enum Theme {
    /// AnyCU blue.
    static let blue = hex(0x3D5AFE)

    static func hex(_ v: UInt32) -> Color {
        Color(.sRGB, red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255, blue: Double(v & 0xFF) / 255)
    }

    /// "#RRGGBB" as a colour (nil for anything else), and a colour as "#RRGGBB".
    static func hex(_ s: String) -> Color? {
        guard s.count == 7, s.hasPrefix("#"), let v = UInt32(s.dropFirst(), radix: 16) else { return nil }
        return hex(v)
    }

    static func hex(_ c: Color) -> String {
        let n = NSColor(c).usingColorSpace(.sRGB) ?? .white
        return String(format: "#%02X%02X%02X", Int((n.redComponent * 255).rounded()), Int((n.greenComponent * 255).rounded()),
                      Int((n.blueComponent * 255).rounded()))
    }

    /// The agents' colours as the core gave them (`colors.rs` assigns and keeps them), by name.
    @MainActor private static var agentColors: [String: Color] = [:]

    /// Takes in the colours sent with the runs, the tasks and the list of agents.
    @MainActor static func learn(_ agents: [(name: String, color: String?)]) {
        for a in agents { if let c = a.color.flatMap({ hex($0) }) { agentColors[a.name] = c } }
    }

    /// The colour of an agent's cursor and chip.
    @MainActor static func agentColor(_ name: String) -> Color {
        if let c = agentColors[name] { return c }
        // In no list yet (the onboarding's samples): ask the core.
        learn([(name, Core.run(["cmd": "agent_color", "agent": name])["color"] as? String)])
        return agentColors[name] ?? blue
    }

    static func stateColor(_ s: RunState) -> Color {
        switch s {
        case .active: .green
        case .paused: .orange
        case .waiting: .yellow
        case .stopped: .secondary
        }
    }

    static func stateLabel(_ r: RunInfo) -> String {
        switch r.state {
        case .active: "Working"
        case .paused: "Paused"
        case .waiting: "Waiting"
        case .stopped: "Stopped"
        }
    }
}

struct BrandMark: View {
    var size: CGFloat = 20
    var body: some View {
        Canvas { ctx, sz in
            let m = BrandPath.mark(in: CGRect(origin: .zero, size: sz))
            ctx.fill(Path(m.pointer), with: .color(Theme.blue))
            ctx.fill(Path(m.dot), with: .color(Theme.blue))
        }
        .frame(width: size, height: size)
        .accessibilityLabel("AnyCU")
    }
}

/// The app's own icon for a bundle id, cached.
@MainActor
enum AppIcons {
    private static var cache: [String: NSImage] = [:]

    static func icon(_ bundle: String?) -> NSImage {
        guard let bundle, !bundle.isEmpty else { return NSImage(systemSymbolName: "app", accessibilityDescription: nil)! }
        if let i = cache[bundle] { return i }
        let img: NSImage
        if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) {
            img = NSWorkspace.shared.icon(forFile: url.path)
        } else {
            img = NSImage(systemSymbolName: "app.dashed", accessibilityDescription: nil)!
        }
        cache[bundle] = img
        return img
    }
}

func relativeTime(_ ts: Double) -> String {
    let f = RelativeDateTimeFormatter()
    f.unitsStyle = .short
    return f.localizedString(for: Date(timeIntervalSince1970: ts), relativeTo: Date())
}

/// Liquid Glass, and what the offscreen renderer draws instead: AppKit leaves glass (and what lies on it) out of
/// a view drawn to a picture.
enum PanelGlass {
    /// Set once by `RenderUI`, before any view exists.
    nonisolated(unsafe) static var flat = false
}

extension View {
    @ViewBuilder func panelGlass(_ glass: Glass = .regular, tint: Color? = nil, in shape: some Shape) -> some View {
        if PanelGlass.flat {
            background { shape.fill(.background).overlay(shape.fill(tint ?? .primary.opacity(0.06))) }
        } else {
            glassEffect(tint.map { glass.tint($0) } ?? glass, in: shape)
        }
    }

    /// The system's glass buttons.
    @ViewBuilder func glassButton(prominent: Bool = false) -> some View {
        switch (PanelGlass.flat, prominent) {
        case (true, true): buttonStyle(FlatProminent())
        case (true, false): buttonStyle(.bordered).buttonBorderShape(.capsule)
        case (false, true): buttonStyle(.glassProminent)
        case (false, false): buttonStyle(.glass)
        }
    }
}

/// The renderer's stand-in for `.glassProminent`: the system's own draws grey in a window that isn't in front.
private struct FlatProminent: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.foregroundStyle(enabled ? AnyShapeStyle(.white) : AnyShapeStyle(.tertiary))
            .padding(.horizontal, 16).frame(height: 28)
            .background(enabled ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.quaternary), in: .capsule)
    }
}

/// Glass pill buttons for the floating panels. The system glass styles draw
/// their labels dimmed when the window isn't key, and the preview panel never
/// becomes key (it must not take focus), so this style sets its own colours.
/// Each fills the width it is given, so two in a row are equally wide.
struct PanelButtonStyle: ButtonStyle {
    /// The "no", the "yes" in its card's colour, and a third answer below them.
    enum Kind { case normal, prominent, quiet }
    var kind: Kind = .normal
    var tint: Color = Theme.blue
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let quiet = kind == .quiet
        let fg: Color = switch kind {
        // (White on orange can't be read.)
        case .prominent: tint == .orange ? .black.opacity(0.85) : .white
        case .normal, .quiet: .primary
        }
        configuration.label
            .font(.system(size: quiet ? 11 : 13, weight: quiet ? .medium : .semibold))
            .lineLimit(1).minimumScaleFactor(0.7)
            .foregroundStyle(fg)
            .padding(.horizontal, 4)
            .frame(maxWidth: .infinity).frame(height: quiet ? 24 : 30)
            .background {
                switch kind {
                case .prominent: Capsule().fill(tint)
                case .normal: Capsule().fill(.primary.opacity(0.14))
                case .quiet: EmptyView()
                }
            }
            .panelGlass(kind == .prominent ? .clear.interactive() : .regular.interactive(), in: .capsule)
            .contentShape(.capsule)
            .opacity(enabled ? (configuration.isPressed ? 0.75 : 1) : 0.45)
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

extension ButtonStyle where Self == PanelButtonStyle {
    static var panel: PanelButtonStyle { PanelButtonStyle() }
    static func panel(_ kind: PanelButtonStyle.Kind, tint: Color = Theme.blue) -> PanelButtonStyle {
        PanelButtonStyle(kind: kind, tint: tint)
    }
}
