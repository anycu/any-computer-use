// A throwaway app that holds the keyboard during tests: it comes to the front, shows one
// window, and writes every key it receives to a log file. The release test for the
// background-keys incident (keys meant for a background app reaching the app the user has in
// front) runs with this in front, so a leaked key lands here, is counted, and can't reach any
// real app.
//
//   swiftc -O tests/tools/keyholder.swift -o keyholder
//   keyholder <log file>          # runs until terminated; one line per key: "<ms> <keyCode> <chars>"
//   keyholder <log file> fullscreen   # its window then goes full screen, on a desktop of its own; ends after two minutes
//
// The first line it writes is "ready <pid>" once its window is key; "fullscreen" once it is full screen.
//
// In both modes it also writes its own state to "<log file>.state", sampled every 20 ms, one line whenever it
// changes: "<ms since 1970> active=<true|false> onActiveSpace=<true|false> key=<true|false>".
import AppKit

final class KeyView: NSView {
    var log: FileHandle!
    override var acceptsFirstResponder: Bool { true }
    func write(_ s: String) {
        log.write((s + "\n").data(using: .utf8)!)
    }
    override func keyDown(with e: NSEvent) {
        let chars = (e.charactersIgnoringModifiers ?? "").unicodeScalars.map { String($0.value, radix: 16) }.joined(separator: ",")
        write("\(Int(Date().timeIntervalSince1970 * 1000)) \(e.keyCode) \(chars) flags=\(e.modifierFlags.rawValue)")
    }
    // Key equivalents (⌘ combos) arrive here first.
    override func performKeyEquivalent(with e: NSEvent) -> Bool {
        write("\(Int(Date().timeIntervalSince1970 * 1000)) \(e.keyCode) equivalent flags=\(e.modifierFlags.rawValue)")
        return true
    }
    override func draw(_ dirtyRect: NSRect) {
        NSColor.windowBackgroundColor.setFill()
        dirtyRect.fill()
        let text = "AnyCU test in progress.\nThis window holds the keyboard so no test key can reach your apps.\nIt closes by itself."
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 14),
            .foregroundColor: NSColor.labelColor,
        ]
        text.draw(in: bounds.insetBy(dx: 20, dy: 20), withAttributes: attrs)
    }
}

final class Delegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    var window: NSWindow!
    let view = KeyView()
    var states: FileHandle!
    var lastState = ""
    // What the person at this window would notice: is this app active, is its window on the desktop that shows.
    func sample() {
        let now = "active=\(NSApp.isActive) onActiveSpace=\(window.isOnActiveSpace) key=\(window.isKeyWindow)"
        guard now != lastState else { return }
        lastState = now
        states.write("\(Int(Date().timeIntervalSince1970 * 1000)) \(now)\n".data(using: .utf8)!)
    }
    func applicationDidFinishLaunching(_ n: Notification) {
        let path = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "/tmp/keyholder.log"
        FileManager.default.createFile(atPath: path, contents: nil)
        view.log = FileHandle(forWritingAtPath: path)
        window = NSWindow(contentRect: NSRect(x: 80, y: 80, width: 520, height: 130),
                          styleMask: [.titled], backing: .buffered, defer: false)
        window.title = "AnyCU key holder"
        window.contentView = view
        window.level = .floating
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(view)
        NSApp.activate(ignoringOtherApps: true)
        FileManager.default.createFile(atPath: path + ".state", contents: nil)
        states = FileHandle(forWritingAtPath: path + ".state")
        Timer.scheduledTimer(withTimeInterval: 0.02, repeats: true) { _ in self.sample() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) {
            self.view.write("ready \(ProcessInfo.processInfo.processIdentifier)")
            guard CommandLine.arguments.dropFirst(2).first == "fullscreen" else { return }
            self.window.delegate = self
            self.window.level = .normal
            self.window.styleMask.insert(.resizable)
            self.window.collectionBehavior = .fullScreenPrimary
            self.window.toggleFullScreen(nil)
            // A test that died must not leave the screen covered.
            DispatchQueue.main.asyncAfter(deadline: .now() + 120) { NSApp.terminate(nil) }
        }
    }
    func windowDidEnterFullScreen(_ n: Notification) {
        view.write("fullscreen")
    }
}

let app = NSApplication.shared
let delegate = Delegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
