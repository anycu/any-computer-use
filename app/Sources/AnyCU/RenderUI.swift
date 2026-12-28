import AppKit
import CAnyCU
import SwiftUI

/// `AnyCU --render-ui <folder>` (dev builds only): draws the onboarding, the cards and Settings to PNG files through a window that is
/// never shown, in light and in dark, and what VoiceOver reads of each to text files, and exits. It fills the views with samples: no agent, no permission
/// and none of the user's settings are read or changed.
@MainActor
enum RenderUI {
    /// SwiftUI draws controls as inactive unless their window is in front: this one says it is, unshown.
    private final class Window: NSWindow {
        override var isKeyWindow: Bool { true }
        override var isMainWindow: Bool { true }
    }

    static func run(_ folder: String?) -> Int32 {
        guard us_is_dev() else { return fail("--render-ui is only in dev builds.") }
        guard let folder, let out = temporary(folder) else { return fail("--render-ui needs a folder in the system's temporary directory.") }
        // The guide's texts come from the core: it runs on a throwaway state folder (short: a socket's path has a limit).
        let state = FileManager.default.temporaryDirectory.appendingPathComponent("anycu-ui-\(getpid())").path
        defer { try? FileManager.default.removeItem(atPath: state) }
        setenv("ANYCU_DIR", state, 1)
        setenv("ANYCU_SOCKET", state + "/s", 1)
        do { try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true) } catch { return fail("\(error.localizedDescription)") }
        guard us_start(state, state + "/s", nil, nil) else { return fail("The core did not start.") }
        PanelGlass.flat = true
        // SwiftUI builds what VoiceOver reads only once VoiceOver is there: this process is told it is (no other is).
        NSApp.accessibilitySetValue(true, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
        Core.shared.permissions = Permissions(accessibility: true, control: .all, screen_recording: true)

        for (name, look) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            for (state, model) in OnboardingSamples.all {
                // What VoiceOver reads doesn't depend on the look: written once.
                save(WelcomeView(model: model), WelcomeView.size, look, out, "\(name)-\(model.step.rawValue)-\(state)",
                     spoken: name == "light" ? "voiceover-\(model.step.rawValue)-\(state)" : nil)
            }
            for panel in OnboardingSamples.panels {
                save(panel.view, NSHostingView(rootView: panel.view).fittingSize, look, out, "\(name)-panel-\(panel.name)",
                     spoken: name == "light" ? "voiceover-panel-\(panel.name)" : nil)
            }
            RenderCards.draw(name) { save($0, $1, look, out, $2, spoken: name == "light" ? $2.replacingOccurrences(of: "light-", with: "voiceover-") : nil) }
            RenderDeck.draw(name) { save($0, $1, look, out, $2, spoken: name == "light" ? $2.replacingOccurrences(of: "light-", with: "voiceover-") : nil) }
            for (i, kind) in SceneKind.allCases.enumerated() {
                for t in kind.moments {
                    let scene = ZStack { StageWallpaper(); StageScene(scene: SceneItem(kind), t: t) }
                        .clipShape(.rect(cornerRadius: 22, style: .continuous))
                    save(scene, StageView.size, look, out, "\(name)-scene-\(i + 1)-at-\(t)")
                }
            }
            for n in 1...2 {
                var few = SceneItem(.anyAgent)
                few.agents = Array(few.agents.prefix(n))
                for t in [few.kind.poster, 7.0] {
                    let scene = ZStack { StageWallpaper(); StageScene(scene: few, t: t) }.clipShape(.rect(cornerRadius: 22, style: .continuous))
                    save(scene, StageView.size, look, out, "\(name)-scene-4-with-\(n)-at-\(t)")
                }
            }
            // Every agent AnyCU knows (`colors.rs`): its cursor on a window, its name, its chip.
            let known = ["Claude", "Codex", "Grok Build", "T3 Code", "OpenCode", "Antigravity", "Gemini CLI", "Zed", "VS Code", "Devin", "Muse Code",
                         "Kiro", "Amp", "Factory Droid", "Warp", "Cline", "Goose"]
            let colors = LazyVGrid(columns: Array(repeating: GridItem(.fixed(220), alignment: .leading), count: 3), alignment: .leading, spacing: 14) {
                ForEach(known, id: \.self) { agent in
                    HStack(alignment: .top) {
                        AgentCursor(name: agent, color: Theme.agentColor(agent), named: true).frame(width: 120, height: 44, alignment: .topLeading)
                        AgentChip(name: agent, state: .active)
                    }
                }
            }.padding(24).background(Color(nsColor: .windowBackgroundColor))
            save(colors, NSHostingView(rootView: colors).fittingSize, look, out, "\(name)-agent-colours")
            // The updates' rows, which a dev build's own panes leave out, and the About panel's lines.
            let checked = Date()
            for (file, state) in [("newest", Updates.State.none), ("found", .found("1.0.1")), ("waiting", .waiting("1.0.1")), ("downloading", .downloading("1.0.1"))] {
                save(Form { UpdateSettings(state: state, checked: checked) }.formStyle(.grouped), CGSize(width: 620, height: 190), look, out, "\(name)-updates-\(file)")
            }
            save(Text(AttributedString(About.credits)).multilineTextAlignment(.center).padding(), CGSize(width: 300, height: 140), look, out, "\(name)-about")
            for (file, alert) in [("question", Updates.questionAlert("1.0.1", have: "1.0.0")),
                                  ("failure", Updates.failureAlert("The download does not match its checksum. It was deleted and nothing was installed.", folder: "/Applications"))] {
                alert.window.appearance = NSAppearance(named: look)
                alert.layout()
                guard let view = alert.window.contentView else { continue }
                pending.append { draw(view, in: alert.window, view.bounds.size, out.appendingPathComponent("\(name)-update-\(file).png")) }
            }
        }
        for (name, look) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            RenderSettings.draw(name) { view, size, file, first in
                save(view, size, look, out, file, spoken: name == "light" ? file.replacingOccurrences(of: "light-", with: "voiceover-") : nil, tall: true, first: first)
            }
        }
        reduceMotion(out)
        // Everything settles at once (spinners, first layout), then each is drawn.
        RunLoop.main.run(until: Date().addingTimeInterval(1))
        guard pending.allSatisfy({ $0() }) else { return fail("A picture could not be drawn or written.") }
        print("Rendered to \(out.path)")
        return 0
    }

    private static func fail(_ why: String) -> Int32 {
        FileHandle.standardError.write(Data((why + "\n").utf8))
        return 2
    }

    /// `path` as a real path, only when it is under a temporary directory (links followed).
    private static func temporary(_ path: String) -> URL? {
        let url = URL(fileURLWithPath: path).standardizedFileURL
        var there = url, rest: [String] = []
        while !FileManager.default.fileExists(atPath: there.path), there.path != "/" {
            rest.insert(there.lastPathComponent, at: 0)
            there.deleteLastPathComponent()
        }
        guard let base = real(there.path) else { return nil }
        let full = rest.reduce(URL(fileURLWithPath: base)) { $0.appendingPathComponent($1) }
        let roots = [NSTemporaryDirectory(), "/tmp"].compactMap(real)
        return roots.contains { full.path.hasPrefix($0 + "/") } ? full : nil
    }

    private static func real(_ path: String) -> String? {
        guard let p = realpath(path, nil) else { return nil }
        defer { free(p) }
        return String(cString: p)
    }

    /// With Reduce Motion on: a playing stage stands at its poster, a dot shows the next scene, and a step
    /// changes by a cross-fade only (drawn in its middle).
    private static func reduceMotion(_ out: URL) {
        func sample(_ step: OnboardingModel.Step) -> OnboardingModel {
            let m = OnboardingSamples.make(step)
            m.frozen = false
            m.visible = true
            return m
        }
        let tabs = sample(.permissions)
        tabs.control = .all
        tabs.recording = true
        for (name, model) in [("welcome", sample(.welcome)), ("extension", tabs), ("done", sample(.done))] {
            for i in model.playlist.indices {
                save(StageView(model: model, index: i).environment(\._accessibilityReduceMotion, true),
                     StageView.size, .aqua, out, "reduce-motion-\(name)-dot-\(i + 1)")
            }
        }
        let changing = sample(.welcome)
        save(WelcomeView(model: changing).environment(\._accessibilityReduceMotion, true), WelcomeView.size, .aqua, out, "reduce-motion-step-change") {
            changing.step = .permissions
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        }
    }

    private static var pending: [() -> Bool] = []

    private static func save(_ view: some View, _ size: CGSize, _ look: NSAppearance.Name, _ out: URL, _ name: String,
                             spoken: String? = nil, tall: Bool = false, first: @escaping () -> Void = {}) {
        let w = Window(contentRect: CGRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: true)
        w.isReleasedWhenClosed = false
        w.appearance = NSAppearance(named: look)
        let host = NSHostingView(rootView: view)
        host.safeAreaRegions = []
        host.sizingOptions = []
        host.frame = CGRect(origin: .zero, size: size)
        w.contentView = host
        host.layoutSubtreeIfNeeded()
        pending.append {
            first()
            var size = size
            if tall {
                RunLoop.main.run(until: Date().addingTimeInterval(0.1))
                size.height = max(size.height, contentHeight(host) ?? 0)
                w.setContentSize(size)
                host.frame.size = size
                // A switch that `first` changed slides for a moment: draw it when it has arrived.
                RunLoop.main.run(until: Date().addingTimeInterval(0.5))
            }
            if let spoken {
                let text = read(host).joined(separator: "\n") + "\n"
                guard (try? text.write(to: out.appendingPathComponent(spoken + ".txt"), atomically: true, encoding: .utf8)) != nil else { return false }
            }
            return draw(host, in: w, size, out.appendingPathComponent(name + ".png"))
        }
    }

    /// The height of all the rows in the first list that scrolls.
    private static func contentHeight(_ view: NSView) -> CGFloat? {
        if let s = view as? NSScrollView { return s.documentView?.frame.height }
        return view.subviews.lazy.compactMap(contentHeight).first
    }

    /// What VoiceOver would read under `element`, in its order: role, label, value. Asked by selector: SwiftUI's
    /// nodes answer these without declaring `NSAccessibilityProtocol`.
    private static func read(_ element: Any, _ depth: Int = 0) -> [String] {
        guard let e = element as? NSObject else { return [] }
        func ask(_ key: String) -> Any? { e.responds(to: Selector(key)) ? e.value(forKey: key) : nil }
        var lines: [String] = [], inner = depth
        if ask("isAccessibilityElement") as? Bool == true {
            let words = ["accessibilityLabel", "accessibilityTitle", "accessibilityValue"]
                .compactMap(ask)
                .compactMap { $0 as? String ?? ($0 as? NSNumber)?.stringValue }.filter { !$0.isEmpty }
            let off = ask("isAccessibilityEnabled") as? Bool == false ? "  (disabled)" : ""
            lines.append(String(repeating: "  ", count: depth) + "\(ask("accessibilityRole") ?? "?"): \(words.joined(separator: " | "))\(off)")
            inner += 1
        }
        return lines + (ask("accessibilityChildren") as? [Any] ?? []).flatMap { read($0, inner) }
    }

    private static func draw(_ host: NSView, in w: NSWindow, _ size: CGSize, _ file: URL) -> Bool {
        guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width * 2), pixelsHigh: Int(size.height * 2),
                                         bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                         colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { return false }
        rep.size = size
        w.effectiveAppearance.performAsCurrentDrawingAppearance {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
            NSColor.windowBackgroundColor.setFill()
            CGRect(origin: .zero, size: size).fill()
            NSGraphicsContext.restoreGraphicsState()
            host.cacheDisplay(in: host.bounds, to: rep)
        }
        return (try? rep.representation(using: .png, properties: [:])?.write(to: file)) != nil
    }
}

private extension SceneKind {
    /// The start, the poster, and two more of its key beats.
    var moments: [Double] {
        switch self {
        case .background: [0.5, 2.8, 5.72, poster]
        case .inCharge: [0.5, poster, 4.5, 6.4]
        case .seeEverything: [0.5, 1.6, 3.0, poster]
        case .anyAgent: [0.5, 2.8, poster, 7.0]
        case .tabs: [0.5, 2.0, poster, 7.0]
        case .menuBar: [0.5, poster, 3.65, 6.05]
        case .signIn: [0.5, poster, 6.05, 9.5]
        case .offLimits: [0.5, 2.5, poster, 7.5]
        }
    }
}
