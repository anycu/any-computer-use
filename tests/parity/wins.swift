// Lists an app's normal windows: "<id>\t<owner pid>\t<title>" per line (CGWindowList, no Accessibility).
import CoreGraphics

let owner = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "Finder"
let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
for w in all where (w[kCGWindowOwnerName as String] as? String) == owner
    && (w[kCGWindowLayer as String] as? Int) == 0 {
    let b = w[kCGWindowBounds as String] as? [String: Double] ?? [:]
    if (b["Width"] ?? 0) < 60 || (b["Height"] ?? 0) < 60 { continue }
    let id = w[kCGWindowNumber as String] as? Int ?? 0
    let pid = w[kCGWindowOwnerPID as String] as? Int ?? 0
    let title = (w[kCGWindowName as String] as? String) ?? ""
    print("\(id)\t\(pid)\t\(title)")
}
