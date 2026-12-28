import AppKit

/// The standard About panel: icon, name and version from the app, and these lines.
@MainActor
enum About {
    static func show() {
        NSApp.activate()
        // The copyright line would say the author and the licence a second time.
        NSApp.orderFrontStandardAboutPanel(options: [.credits: credits, NSApplication.AboutPanelOptionKey(rawValue: "Copyright"): ""])
    }

    static var credits: NSAttributedString {
        let centred = NSMutableParagraphStyle()
        centred.alignment = .center
        centred.paragraphSpacing = 4
        let text = NSMutableAttributedString()
        func add(_ s: String, _ link: URL? = nil) {
            var look: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize), .foregroundColor: NSColor.labelColor, .paragraphStyle: centred]
            look[.link] = link
            text.append(NSAttributedString(string: s, attributes: look))
        }
        add("Computer use for any agent.\nMade by ")
        add("Vansh", URL(string: "https://github.com/vanzsh"))
        add("\nMIT License\n")
        add("Acknowledgements", Bundle.main.url(forResource: "THIRD_PARTY_NOTICES", withExtension: "md"))
        add("  ·  ")
        add("Project page", URL(string: Links.repo))
        return text
    }
}
