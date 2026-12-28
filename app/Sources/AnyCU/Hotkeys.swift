import Carbon.HIToolbox
import Foundation

/// Global shortcuts for Stop all, Pause all and Appshot, through Carbon hot keys (no
/// Accessibility or Input Monitoring needed).
@MainActor
final class Hotkeys {
    static let shared = Hotkeys()
    private var refs: [EventHotKeyRef] = []
    private var installed: [String] = []
    private var handler: EventHandlerRef?

    func install(stop: String, pause: String, appshot: String) {
        guard installed != [stop, pause, appshot] else { return }
        installed = [stop, pause, appshot]
        refs.forEach { UnregisterEventHotKey($0) }
        refs.removeAll()
        if handler == nil {
            var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
            InstallEventHandler(GetApplicationEventTarget(), { _, event, _ -> OSStatus in
                var id = EventHotKeyID()
                GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil,
                                  MemoryLayout<EventHotKeyID>.size, nil, &id)
                DispatchQueue.main.async {
                    switch id.id {
                    case 1: Core.shared.stopAll()
                    case 2: Core.shared.stage == .paused ? Core.shared.resumeAll() : Core.shared.pauseAll()
                    case 3: Core.shared.appshot()
                    default: break
                    }
                }
                return noErr
            }, 1, &spec, nil, &handler)
        }
        register(stop, id: 1)
        register(pause, id: 2)
        register(appshot, id: 3)
    }

    private func register(_ spec: String, id: UInt32) {
        guard let (key, mods) = Hotkeys.parse(spec) else { return }
        var ref: EventHotKeyRef?
        let hid = EventHotKeyID(signature: OSType(0x5553_4459), id: id) // 'USDY'
        if RegisterEventHotKey(key, mods, hid, GetApplicationEventTarget(), 0, &ref) == noErr, let ref {
            refs.append(ref)
        }
    }

    /// "ctrl+option+cmd+." → (keyCode, Carbon modifiers).
    nonisolated static func parse(_ spec: String) -> (UInt32, UInt32)? {
        var mods: UInt32 = 0
        var key: UInt32?
        for raw in spec.lowercased().split(separator: "+").map({ $0.trimmingCharacters(in: .whitespaces) }) where !raw.isEmpty {
            switch raw {
            case "cmd", "command": mods |= UInt32(cmdKey)
            case "ctrl", "control": mods |= UInt32(controlKey)
            case "opt", "option", "alt": mods |= UInt32(optionKey)
            case "shift": mods |= UInt32(shiftKey)
            default: key = keyCodes[raw]
            }
        }
        guard let key, mods != 0 else { return nil }
        return (key, mods)
    }

    /// Human-readable form, e.g. "⌃⌥⌘.".
    nonisolated static func display(_ spec: String) -> String {
        var out = ""
        let parts = spec.lowercased().split(separator: "+").map(String.init)
        if parts.contains("ctrl") || parts.contains("control") { out += "⌃" }
        if parts.contains("opt") || parts.contains("option") || parts.contains("alt") { out += "⌥" }
        if parts.contains("shift") { out += "⇧" }
        if parts.contains("cmd") || parts.contains("command") { out += "⌘" }
        if let k = parts.last, keyCodes[k] != nil { out += k.uppercased() }
        return out
    }

    /// The shortcut in words, for VoiceOver: "Control Option Command Period".
    nonisolated static func spoken(_ spec: String) -> String {
        let names: [Character: String] = ["⌃": "Control", "⌥": "Option", "⇧": "Shift", "⌘": "Command", ".": "Period", ",": "Comma",
                                          "/": "Slash", "\\": "Backslash", ";": "Semicolon", "'": "Apostrophe", "`": "Backtick",
                                          "-": "Minus", "=": "Equals", "[": "Left Bracket", "]": "Right Bracket"]
        let shown = display(spec)
        let modifiers = shown.prefix { "⌃⌥⇧⌘".contains($0) }
        let key = String(shown.dropFirst(modifiers.count))
        return (modifiers.compactMap { names[$0] } + [key.count == 1 ? names[key.first!] ?? key : key.capitalized]).joined(separator: " ")
    }

    nonisolated static let keyCodes: [String: UInt32] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12, "w": 13,
        "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25,
        "7": 26, "-": 27, "8": 28, "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38,
        "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43, "/": 44, "n": 45, "m": 46, ".": 47, "`": 50,
        "escape": 53, "esc": 53, "space": 49, "return": 36,
    ]
}
