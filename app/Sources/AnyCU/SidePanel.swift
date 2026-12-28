import AppKit
import SwiftUI

/// A guide's small floating panel: it stays beside another app's window while the user follows its steps there
/// (`PermissionHelper`, `ExtensionGuide`). It takes no focus.
@MainActor
final class SidePanel {
    /// The app the user works in, and others that may be in front meanwhile.
    private let app: String
    private let also: Set<String>
    /// For a window that may fill the screen: when no place beside it is free, the panel goes into its lower right corner.
    private let inside: Bool
    private var panel: NSPanel?
    private var timer: Timer?
    private var started = Date()
    private var ticks = 0
    /// The window the user came from.
    private weak var origin: NSWindow?

    init(beside app: String, also: Set<String> = [], inside: Bool = false) {
        self.app = app
        self.also = also
        self.inside = inside
    }

    /// Shows `view` until `close`. `check` is asked once a second whether the guide is done; `gone` is called when
    /// the user quit the app, or left the guide open for long.
    func show(_ view: some View, gone: @escaping () -> Void, check: @escaping () -> Bool) {
        close()
        started = Date()
        ticks = 0
        origin = NSApp.keyWindow
        panel = Self.make(view)
        var done = false
        timer = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.ticks += 1
                if self.ticks % 5 == 0 { done = check() }
                let running = !NSRunningApplication.runningApplications(withBundleIdentifier: self.app).isEmpty
                let age = Date().timeIntervalSince(self.started)
                // The app may take a moment to open.
                if !done, (!running && age > 20) || age > 1800 { return gone() }
                self.place()
            }
        }
    }

    func close() {
        timer?.invalidate()
        timer = nil
        panel?.close()
        panel = nil
    }

    /// Back to AnyCU, and to the window the user came from unless they closed it meanwhile.
    func comeBack() {
        let window = origin.flatMap { $0.isVisible ? $0 : nil }
        NSApp.activate()
        window?.makeKeyAndOrderFront(nil)
    }

    static func make(_ view: some View) -> NSPanel {
        let host = NSHostingView(rootView: view)
        let w = NSPanel(contentRect: CGRect(origin: .zero, size: host.fittingSize),
                        styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        w.contentView = host
        w.title = "Guide"
        w.isOpaque = false
        w.backgroundColor = .clear
        w.hasShadow = true
        w.level = .floating
        w.hidesOnDeactivate = false
        w.isReleasedWhenClosed = false
        w.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        return w
    }

    /// Beside the app's window, or hidden when that isn't what the user looks at.
    private func place() {
        guard let panel else { return }
        let front = NSWorkspace.shared.frontmostApplication
        let elsewhere = front.map {
            $0.activationPolicy == .regular && $0.bundleIdentifier != app && !also.contains($0.bundleIdentifier ?? "") && $0 != .current
        } ?? false
        guard !elsewhere, let (window, others) = windows(),
              let screen = NSScreen.screens.first(where: { $0.frame.contains(CGPoint(x: window.midX, y: window.midY)) }),
              let at = Self.spot(beside: window, avoiding: others, size: panel.frame.size, in: screen.visibleFrame)
                ?? (inside ? Self.corner(of: window, size: panel.frame.size, in: screen.visibleFrame) : nil) else {
            panel.orderOut(nil)
            return
        }
        if panel.frame.origin != at { panel.setFrameOrigin(at) }
        if !panel.isVisible { panel.orderFrontRegardless() }
    }

    /// The app's window (its largest; with `inside`, the one in front), and everything the panel must not cover:
    /// its sheets and macOS's dialogs. From the window server's list, which needs no permission. AppKit coordinates.
    private func windows() -> (CGRect, [CGRect])? {
        let pids = Set(NSRunningApplication.runningApplications(withBundleIdentifier: app).map(\.processIdentifier))
        guard !pids.isEmpty, let top = NSScreen.screens.first?.frame.maxY,
              let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
        else { return nil }
        let dialogs: Set = ["SecurityAgent", "coreautha", "LocalAuthenticationRemoteService", "UserNotificationCenter",
                            "universalAccessAuthWarn"]
        var main: CGRect?
        var others: [CGRect] = []
        for w in list {
            guard let bounds = w[kCGWindowBounds as String] as? NSDictionary,
                  let r = CGRect(dictionaryRepresentation: bounds), r.width > 1, r.height > 1,
                  let pid = w[kCGWindowOwnerPID as String] as? pid_t else { continue }
            let frame = CGRect(x: r.minX, y: top - r.maxY, width: r.width, height: r.height)
            let layer = w[kCGWindowLayer as String] as? Int
            if pids.contains(pid) {
                if inside {
                    // The list goes front to back; a browser's bubbles are small windows of their own.
                    if main == nil, layer == 0, frame.width > 300, frame.height > 200 { main = frame }
                    continue
                }
                others.append(frame)
                if layer == 0, frame.width * frame.height > (main.map { $0.width * $0.height } ?? 0) { main = frame }
            } else if dialogs.contains(w[kCGWindowOwnerName as String] as? String ?? "")
                        || layer == Int(CGWindowLevelForKey(.modalPanelWindow)) {
                others.append(frame)
            }
        }
        return main.map { ($0, others) }
    }

    /// Where a panel of `size` fits: right of `window`, left of it, below or above; `nil` when
    /// every place would leave the screen or cover something in `others`.
    nonisolated static func spot(beside window: CGRect, avoiding others: [CGRect], size: CGSize, in screen: CGRect) -> CGPoint? {
        let gap: CGFloat = 12
        let y = min(max(window.maxY - size.height, screen.minY), screen.maxY - size.height)
        let x = min(max(window.minX, screen.minX), screen.maxX - size.width)
        return [
            CGPoint(x: window.maxX + gap, y: y),
            CGPoint(x: window.minX - gap - size.width, y: y),
            CGPoint(x: x, y: window.minY - gap - size.height),
            CGPoint(x: x, y: window.maxY + gap),
        ].first { p in
            let r = CGRect(origin: p, size: size)
            return screen.contains(r) && !window.intersects(r) && !others.contains { $0.intersects(r) }
        }
    }

    /// The lower right corner of the part of `window` that is on `screen`.
    nonisolated static func corner(of window: CGRect, size: CGSize, in screen: CGRect) -> CGPoint {
        let part = window.intersection(screen)
        return CGPoint(x: max(part.maxX - size.width - 20, screen.minX), y: part.minY + 20)
    }
}

// MARK: - What a guide's panel is made of

/// The panel's look: a title, a close button, and the lines.
struct GuidePanel<Content: View>: View {
    let title: String
    let done: Bool
    let close: () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                if done { Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).accessibilityHidden(true) }
                Text(title).font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
                Button(action: close) { Image(systemName: "xmark") }
                    .buttonStyle(.borderless).accessibilityLabel("Close")
            }
            content
        }
        .padding(16)
        .fixedSize()
        .background(.regularMaterial, in: .rect(cornerRadius: 18, style: .continuous))
    }
}

/// One step: its number and what to do, on one line, read as one sentence.
struct GuideLine<Content: View>: View {
    let number: Int
    let spoken: String
    @ViewBuilder let content: Content

    var body: some View {
        HStack(spacing: 6) {
            Text("\(number).").monospacedDigit().foregroundStyle(.secondary)
            content
        }
        .lineLimit(1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(number). \(spoken)")
        .accessibilityAddTraits(.isStaticText)
    }
}

/// The name of a control to click, drawn as a button.
struct Chip: View {
    let text: String
    var body: some View {
        Text(text).font(.callout).padding(.horizontal, 8).padding(.vertical, 2).background(.quaternary, in: .capsule)
    }
}
