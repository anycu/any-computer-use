import AppKit
import SwiftUI

/// Takes the user through installing AnyCU's Chrome extension: opens Chrome's Extensions page and keeps a small
/// panel beside Chrome's window until the extension connects. There is no store page to install it from.
@MainActor
@Observable
final class ExtensionGuide {
    static let shared = ExtensionGuide()
    static let folder = Bundle.main.bundleURL.appendingPathComponent("Contents/Resources/chrome-extension")
    private static let chromeID = "com.google.Chrome"
    static var chrome: URL? { NSWorkspace.shared.urlForApplication(withBundleIdentifier: chromeID) }

    private(set) var running = false
    private(set) var connected = false
    /// The Finder may be in front: the folder can be dragged from there too. Chrome's window often fills the screen.
    @ObservationIgnored private let panel = SidePanel(beside: chromeID, also: ["com.apple.finder"], inside: true)

    func start() {
        PermissionHelper.shared.stop()
        stop()
        running = true
        connected = false
        openPage()
        panel.show(Live(), gone: { self.stop() }) { self.check() }
    }

    func stop() {
        panel.close()
        running = false
    }

    /// Opened as an address with Chrome as the app: given as a launch argument, Chrome refuses it.
    func openPage() {
        guard let chrome = Self.chrome, let page = URL(string: "chrome://extensions") else { return }
        NSWorkspace.shared.open([page], withApplicationAt: chrome, configuration: NSWorkspace.OpenConfiguration())
    }

    func showFolder() { NSWorkspace.shared.activateFileViewerSelecting([Self.folder]) }

    private func check() -> Bool {
        Core.shared.refreshPermissions()  // the state also says whether the extension is connected
        if Core.shared.chromeExtension, !connected {
            connected = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                guard self.running, self.connected else { return }
                self.stop()
                self.panel.comeBack()
            }
        }
        return connected
    }

    private struct Live: View {
        var body: some View { ExtensionPanelView(connected: ExtensionGuide.shared.connected) }
    }
}

/// The panel beside Chrome: two things to do there, and whether it worked.
struct ExtensionPanelView: View {
    let connected: Bool
    private var guide: ExtensionGuide { .shared }

    var body: some View {
        GuidePanel(title: "Add AnyCU to Chrome", done: false, close: guide.stop) {
            GuideLine(number: 1, spoken: "Turn on Developer mode, at the top right.") {
                Text("Turn on")
                Chip(text: "Developer mode")
                Text("at the top right")
            }
            GuideLine(number: 2, spoken: "Drag the AnyCU extension onto the page.") { Text("Drag this onto the page") }
            FolderTile().padding(.leading, 20)
            HStack(spacing: 6) {
                if connected {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).accessibilityHidden(true)
                    Text("Connected")
                } else {
                    ProgressView().controlSize(.small).accessibilityHidden(true)
                    Text("Waiting for the extension…").foregroundStyle(.secondary)
                }
            }
            .frame(height: 18)
            VStack(alignment: .leading, spacing: 5) {
                Button("Open the Extensions page again") { guide.openPage() }
                Button("Show the folder in Finder") { guide.showFolder() }
            }
            .buttonStyle(.link).font(.callout)
        }
    }
}

/// The extension's folder, to drag into Chrome as from the Finder.
private struct FolderTile: View {
    var body: some View {
        HStack(spacing: 8) {
            Image(nsImage: NSWorkspace.shared.icon(for: .folder)).resizable().frame(width: 32, height: 32)
            Text("AnyCU extension").fontWeight(.medium)
            Spacer(minLength: 12)
            Image(systemName: "line.3.horizontal").foregroundStyle(.tertiary)
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .frame(width: 230)
        .background(.quaternary.opacity(0.6), in: .rect(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
            .strokeBorder(.tertiary, style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
        .overlay { FolderDrag(folder: ExtensionGuide.folder) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("AnyCU extension, a folder to drag onto Chrome's Extensions page")
    }
}

/// Starts the drag in AppKit: Chrome takes a folder only with its file address on the pasteboard, as the Finder writes it.
private struct FolderDrag: NSViewRepresentable {
    let folder: URL
    func makeNSView(context: Context) -> Source { Source(folder) }
    func updateNSView(_ v: Source, context: Context) {}

    final class Source: NSView, NSDraggingSource {
        private let folder: URL
        init(_ folder: URL) {
            self.folder = folder
            super.init(frame: .zero)
        }
        @available(*, unavailable) required init?(coder: NSCoder) { nil }

        // The panel is never in front: the first press must already drag.
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }
        override func mouseDown(with event: NSEvent) {}

        override func mouseDragged(with event: NSEvent) {
            let item = NSDraggingItem(pasteboardWriter: folder as NSURL)
            let at = convert(event.locationInWindow, from: nil)
            item.setDraggingFrame(CGRect(x: at.x - 24, y: at.y - 24, width: 48, height: 48),
                                  contents: NSWorkspace.shared.icon(for: .folder))
            beginDraggingSession(with: [item], event: event, source: self)
        }

        func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation { .copy }
    }
}
