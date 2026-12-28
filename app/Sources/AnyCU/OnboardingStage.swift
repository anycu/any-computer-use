import AppKit
import SwiftUI

/// The onboarding's right side: a small desktop on which scenes built from the app's own pieces play.
struct StageView: View {
    static let size = CGSize(width: 508, height: 536)
    let model: OnboardingModel
    /// Which scene of the playlist shows, and how many have been shown (a new number starts a scene anew).
    @State var index = 0
    @State private var plays = 0
    @State private var hovering = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let list = model.playlist
        let scene = list[min(index, list.count - 1)]
        ZStack(alignment: .topLeading) {
            StageWallpaper()
            if model.step == .task, let task = model.firstTask {
                StageLive(task: task, title: model.liveTitle, aspect: model.liveAspect)
            } else {
                Group {
                    if reduceMotion || model.frozen {
                        StageScene(scene: scene, t: scene.kind.poster)
                    } else {
                        ScenePlayer(scene: scene, running: model.visible && !hovering) {
                            show((index + 1) % list.count)
                        }
                    }
                }
                .id(plays)
                .transition(.opacity)
                .accessibilitySortPriority(1)  // before the dots
                if list.count > 1 { dots(list, current: scene) }
            }
        }
        .frame(width: Self.size.width, height: Self.size.height)
        .clipShape(.rect(cornerRadius: 22, style: .continuous))
        .accessibilityElement(children: .contain)
        .onHover { hovering = $0 }
        .onChange(of: model.playlistKey) { show(0) }
    }

    private func show(_ i: Int) {
        withAnimation(.easeInOut(duration: 0.3)) {
            index = i
            plays += 1
        }
    }

    private func dots(_ list: [SceneItem], current: SceneItem) -> some View {
        HStack(spacing: 0) {
            ForEach(Array(list.enumerated()), id: \.offset) { i, s in
                Button { show(i) } label: {
                    Circle().fill(.white.opacity(s == current ? 1 : 0.35)).frame(width: 6, height: 6)
                        .frame(width: 14, height: 24).contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Show “\(s.kind.title)”")
                .accessibilityAddTraits(s == current ? .isSelected : [])
            }
        }
        .padding(.trailing, 18).padding(.bottom, 18)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
    }
}

/// The AnyCU wallpaper: Ink with a soft Blue light from the top, in light and dark alike.
struct StageWallpaper: View {
    var body: some View {
        LinearGradient(colors: [Theme.hex(0x0A0C14), Theme.hex(0x141A33)], startPoint: .top, endPoint: .bottom)
            .overlay {
                RadialGradient(colors: [Theme.blue.opacity(0.35), Theme.blue.opacity(0)], center: .top, startRadius: 0, endRadius: 420)
            }
    }
}

/// One scene at second `t` with its caption. VoiceOver reads the caption only.
struct StageScene: View {
    let scene: SceneItem
    let t: Double

    var body: some View {
        ZStack(alignment: .topLeading) {
            SceneView(scene: scene, t: t)
            StageCaption(title: scene.kind.title, line: scene.line)
        }
        .frame(width: StageView.size.width, height: StageView.size.height, alignment: .topLeading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(scene.kind.title). \(scene.line)")
        .accessibilityAddTraits(.isImage)
    }
}

struct StageCaption: View {
    let title: String
    let line: String

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).font(.system(size: 15, weight: .semibold)).foregroundStyle(.white)
            // Two lines of room always, so the title keeps its place from scene to scene.
            Text(line).font(.system(size: 13)).foregroundStyle(.white.opacity(0.7))
                .lineLimit(2, reservesSpace: true)
        }
        .frame(width: 390, alignment: .leading)
        .padding(.leading, 24).padding(.bottom, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
    }
}

/// Plays one scene once, from its own clock: a scene that fades out keeps its last picture.
private struct ScenePlayer: View {
    /// As it was when the scene started: agents ticked meanwhile come with the next start.
    @State private var scene: SceneItem
    let running: Bool
    let ended: () -> Void
    @State private var elapsed = 0.0
    @State private var since: Date?

    init(scene: SceneItem, running: Bool, ended: @escaping () -> Void) {
        _scene = State(initialValue: scene)
        self.running = running
        self.ended = ended
    }

    var body: some View {
        TimelineView(.animation(paused: !running)) { ctx in
            let t = elapsed + (since.map { max(0, ctx.date.timeIntervalSince($0)) } ?? 0)
            StageScene(scene: scene, t: min(t, scene.kind.length))
        }
        .onChange(of: running, initial: true) {
            if running {
                since = Date()
            } else if let s = since {
                elapsed += Date().timeIntervalSince(s)
                since = nil
            }
        }
        .task(id: running) {
            guard running else { return }
            try? await Task.sleep(for: .seconds(max(0, scene.kind.length - elapsed)))
            if !Task.isCancelled { ended() }
        }
    }
}

/// The user's first task, live: the same picture as the floating preview.
private struct StageLive: View {
    let task: TaskInfo
    let title: String
    let aspect: CGFloat

    var body: some View {
        ZStack {
            LiveWindow(task: task)
                .clipShape(.rect(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.white.opacity(0.12), lineWidth: 0.5))
                .aspectRatio(aspect, contentMode: .fit)
                .shadow(color: .black.opacity(0.35), radius: 18, y: 8)
                .padding([.horizontal, .top], 24).padding(.bottom, 104)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            StageCaption(title: title,
                         line: Self.line)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(title) \(Self.line)")
        .accessibilityAddTraits(.isImage)
    }

    private static let line = "The same preview floats on your screen whenever an agent works."
}

// MARK: - The scene kit

/// How far a beat that starts at `start` and lasts `length` seconds is at `t`: 0 to 1, eased in and out.
func beat(_ t: Double, _ start: Double, _ length: Double) -> Double {
    UnitCurve.easeInOut.value(at: min(max((t - start) / length, 0), 1))
}

func mix(_ a: Double, _ b: Double, _ p: Double) -> Double { a + (b - a) * p }

/// Where a cursor is over time: it leaves along a gentle arc, slows into its target and presses.
/// A cursor presses a named button near its lower right, so the name can be read while it rests there.
struct CursorTrack {
    struct Move { let at: Double, length: Double, to: CGPoint }
    let start: CGPoint
    var moves: [Move] = []
    var presses: [Double] = []
    /// Pressed all the while: a drag.
    var held: ClosedRange<Double>?

    private static let curve = UnitCurve.bezier(startControlPoint: UnitPoint(x: 0.35, y: 0), endControlPoint: UnitPoint(x: 0.2, y: 1))

    func point(_ t: Double) -> CGPoint {
        var from = start
        for m in moves {
            if t <= m.at { return from }
            if t < m.at + m.length {
                return Self.arc(from, m.to, Self.curve.value(at: (t - m.at) / m.length))
            }
            from = m.to
        }
        return from
    }

    /// A quadratic curve whose control point sits 12 % of the distance off the straight line.
    static func arc(_ a: CGPoint, _ b: CGPoint, _ p: Double) -> CGPoint {
        let dx = b.x - a.x, dy = b.y - a.y
        let c = CGPoint(x: (a.x + b.x) / 2 + dy * 0.12, y: (a.y + b.y) / 2 - dx * 0.12)
        let q = 1 - p
        return CGPoint(x: q * q * a.x + 2 * q * p * c.x + p * p * b.x, y: q * q * a.y + 2 * q * p * c.y + p * p * b.y)
    }

    /// Pressed to 0.92 for 90 ms, with 30 ms on each side.
    func scale(_ t: Double) -> Double {
        if let held, held.contains(t) { return 1 - 0.08 * min(1, (t - held.lowerBound) / 0.03, (held.upperBound - t) / 0.03) }
        guard let x = presses.map({ t - $0 }).first(where: { $0 > 0 && $0 < 0.15 }) else { return 1 }
        return 1 - 0.08 * min(1, x / 0.03, (0.15 - x) / 0.03)
    }

    /// The ring of a press: 0 to 1 over 300 ms.
    func ring(_ t: Double) -> Double? {
        presses.map { (t - $0) / 0.3 }.first { $0 > 0 && $0 < 1 }
    }
}

/// A cursor on its track, its tip at the track's point. `tip` is where the tip is in `content`.
struct ScenePointer<Content: View>: View {
    let track: CursorTrack
    let t: Double
    let color: Color
    let tip: CGPoint
    @ViewBuilder let content: Content

    var body: some View {
        let p = track.point(t)
        ZStack(alignment: .topLeading) {
            if let r = track.ring(t) {
                let out = UnitCurve.easeOut.value(at: r)
                Circle().strokeBorder(color, lineWidth: 2).frame(width: 28 * out, height: 28 * out)
                    .opacity(1 - r).position(p)
            }
            content
                // A zero-size box at the tip, so the press scales about it.
                .offset(x: -tip.x, y: -tip.y)
                .frame(width: 0, height: 0, alignment: .topLeading)
                .scaleEffect(track.scale(t))
                .offset(x: p.x, y: p.y)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// An agent's cursor in a scene: the app's own.
struct ScenePointerAgent: View {
    let name: String
    let track: CursorTrack
    let t: Double
    var paused = false
    /// A tab's picture shows the agent's cursor without its name.
    var named = true

    var body: some View {
        let color = Theme.agentColor(name)
        ScenePointer(track: track, t: t, color: color, tip: CGPoint(x: AgentCursor.pad, y: AgentCursor.pad)) {
            AgentCursor(name: name, color: color, named: named, paused: paused)
        }
    }
}

/// The user's cursor in a scene: the standard macOS arrow.
struct ScenePointerUser: View {
    let track: CursorTrack
    let t: Double

    var body: some View {
        ScenePointer(track: track, t: t, color: .white, tip: NSCursor.arrow.hotSpot) {
            Image(nsImage: NSCursor.arrow.image).fixedSize()
        }
    }
}

/// A plain window: coloured dots when it is the user's, in front; grey when an agent works in it in the back.
struct MockWindow<Content: View>: View {
    static var bar: CGFloat { 28 }
    let title: String
    var front = false
    let rect: CGRect
    @ViewBuilder let content: Content

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                Text(title).font(.system(size: 11, weight: .semibold)).foregroundStyle(front ? .primary : .secondary)
                HStack(spacing: 6) {
                    ForEach([0xFF5F57, 0xFEBC2E, 0x28C840] as [UInt32], id: \.self) { c in
                        Circle().fill(front ? AnyShapeStyle(Theme.hex(c)) : AnyShapeStyle(.tertiary)).frame(width: 9, height: 9)
                    }
                    Spacer()
                }
                .padding(.leading, 11)
            }
            .frame(height: Self.bar)
            // An overlay: content taller than the window is cut at its bottom, never pushes the title out.
            Color.clear.overlay(alignment: .topLeading) { content }
        }
        .frame(width: rect.width, height: rect.height)
        .background(Color(nsColor: .textBackgroundColor))
        .clipShape(.rect(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(.primary.opacity(0.14), lineWidth: 0.5))
        .compositingGroup()
        .shadow(color: .black.opacity(front ? 0.4 : 0.25), radius: front ? 16 : 9, y: front ? 8 : 4)
        .offset(x: rect.minX, y: rect.minY)
    }
}

/// A quiet line of text.
struct Bar: View {
    var width: CGFloat?
    var height: CGFloat = 7
    var body: some View {
        Capsule().fill(.quaternary).frame(width: width, height: height)
    }
}
