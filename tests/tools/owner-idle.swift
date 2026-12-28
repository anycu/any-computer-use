import CoreGraphics
// Seconds since the user last used a keyboard, mouse or trackpad: key presses, modifier
// changes, pointer moves, drags and scrolls in the HID system state. Background clicks that
// AnyCU posts (no pointer move) don't count; the overall idle counter does count them.
let types: [CGEventType] = [.keyDown, .flagsChanged, .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged, .scrollWheel]
let s = types.map { CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: $0) }.min() ?? 0
print(String(format: "%.1f", s))
