// Exits 0 when the screen is locked, 1 when it isn't. Reads the session's own flag
// (CGSSessionScreenIsLocked, as the engine does): IOConsoleLocked stays false for a screen lock
// that follows display sleep or the screen saver.
import CoreGraphics
import Foundation

let d = CGSessionCopyCurrentDictionary() as? [String: Any] ?? [:]
let locked = (d["CGSSessionScreenIsLocked"] as? NSNumber)?.boolValue ?? false
print(locked ? "locked" : "unlocked")
exit(locked ? 0 : 1)
