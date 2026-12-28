// Gives a virtual Mac a screen of 1920×1080, until it is thrown away.
import CoreGraphics

let screen = CGMainDisplayID()
let modes = CGDisplayCopyAllDisplayModes(screen, nil) as! [CGDisplayMode]
print(Set(modes.map { "\($0.width)×\($0.height)" }).sorted())
guard let mode = modes.first(where: { $0.width == 1920 && $0.height == 1080 }) else { fatalError("no 1920×1080") }
var change: CGDisplayConfigRef?
CGBeginDisplayConfiguration(&change)
CGConfigureDisplayWithDisplayMode(change, screen, mode, nil)
print("set:", CGCompleteDisplayConfiguration(change, .permanently) == .success)
