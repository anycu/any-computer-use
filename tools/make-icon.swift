// Renders AnyCU's icon: the AnyCU Cursor with a dot above it, white on blue.
// Outputs design/icon/AppIcon.icns, PNGs, and layered SVGs for Icon Composer.
// Run from the repo root, together with the app's own geometry (one copy of the shape):
//   cat app/Sources/AnyCU/Brand.swift tools/make-icon.swift | swift -
import AppKit
import CoreGraphics

let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let out = root.appendingPathComponent("design/icon")

// Canvas 1024; macOS app-icon body is a ~824 rounded square with ~185 radius.
let S: CGFloat = 1024
let body = CGRect(x: 100, y: 100, width: 824, height: 824)
let radius: CGFloat = 185
let glyphHeight: CGFloat = 500

// The mark (BrandPath, from the app's Brand.swift), centred in the body.
func mark(height: CGFloat) -> (pointer: CGPath, dot: CGPath) {
    BrandPath.mark(in: CGRect(x: 0, y: (S - height) / 2, width: S, height: height))
}
let glyph = mark(height: glyphHeight).pointer, dot = mark(height: glyphHeight).dot

let blue1 = (0.357, 0.482, 1.0)    // #5B7BFF
let blue2 = (0.165, 0.247, 0.878)  // #2A3FE0

func render(size px: Int, body: CGRect = body, radius: CGFloat = radius, glyphHeight: CGFloat = glyphHeight) -> NSBitmapImageRep {
    let (glyph, dot) = mark(height: glyphHeight)
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let g = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.current = g
    let c = g.cgContext
    let k = CGFloat(px) / S
    c.scaleBy(x: k, y: k)
    // Flip to y-down to match the unit geometry.
    c.translateBy(x: 0, y: S)
    c.scaleBy(x: 1, y: -1)
    let cs = CGColorSpace(name: CGColorSpace.sRGB)!

    // Body: AnyCU blue, lighter at the top.
    let bodyPath = CGPath(roundedRect: body, cornerWidth: radius, cornerHeight: radius, transform: nil)
    c.saveGState()
    c.addPath(bodyPath)
    c.clip()
    let grad = CGGradient(colorsSpace: cs, colors: [
        CGColor(srgbRed: blue1.0, green: blue1.1, blue: blue1.2, alpha: 1),
        CGColor(srgbRed: blue2.0, green: blue2.1, blue: blue2.2, alpha: 1),
    ] as CFArray, locations: [0, 1])!
    c.drawLinearGradient(grad, start: CGPoint(x: S / 2, y: body.minY), end: CGPoint(x: S / 2, y: body.maxY), options: [])
    c.restoreGState()

    // The mark in white, with a soft shadow.
    c.setShadow(offset: CGSize(width: 0, height: 10), blur: 24, color: CGColor(gray: 0, alpha: 0.22))
    c.addPath(glyph)
    c.addPath(dot)
    c.setFillColor(CGColor(gray: 1, alpha: 1))
    c.fillPath()

    NSGraphicsContext.current = nil
    return rep
}

func png(_ rep: NSBitmapImageRep) -> Data { rep.representation(using: .png, properties: [:])! }

let fm = FileManager.default
try? fm.createDirectory(at: out, withIntermediateDirectories: true)
let iconset = out.appendingPathComponent("AppIcon.iconset")
try? fm.removeItem(at: iconset)
try fm.createDirectory(at: iconset, withIntermediateDirectories: true)
for base in [16, 32, 128, 256, 512] {
    try png(render(size: base)).write(to: iconset.appendingPathComponent("icon_\(base)x\(base).png"))
    try png(render(size: base * 2)).write(to: iconset.appendingPathComponent("icon_\(base)x\(base)@2x.png"))
}
try png(render(size: 1024)).write(to: out.appendingPathComponent("AppIcon-1024.png"))
let p = Process()
p.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
p.arguments = ["-c", "icns", iconset.path, "-o", out.appendingPathComponent("AppIcon.icns").path]
try p.run()
p.waitUntilExit()
try? fm.removeItem(at: iconset)

// The Chrome extension's icons. A toolbar icon fills its square (Chrome adds no margin), with a
// bigger mark so it reads at 16 px; the 128 one keeps Chrome's 96 px artwork in 16 px of margin.
let ext = root.appendingPathComponent("extension")
let full = CGRect(x: 0, y: 0, width: S, height: S)
for px in [16, 32, 48] {
    try png(render(size: px, body: full, radius: 230, glyphHeight: 680)).write(to: ext.appendingPathComponent("icon-\(px).png"))
}
try png(render(size: 128, body: full.insetBy(dx: 128, dy: 128), radius: 172, glyphHeight: 470))
    .write(to: ext.appendingPathComponent("icon-128.png"))

// Layered SVGs for Icon Composer (background, cursor, dot) on the 1024 grid.
func svg(_ inner: String) -> String {
    "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1024 1024\" width=\"1024\" height=\"1024\">\n\(inner)\n</svg>\n"
}
/// An SVG path for a CGPath (lines and curves as Core Graphics made them).
func d(_ path: CGPath) -> String {
    var out = ""
    path.applyWithBlock { e in
        let p = e.pointee.points
        func f(_ i: Int) -> String { String(format: "%.1f %.1f", p[i].x, p[i].y) }
        switch e.pointee.type {
        case .moveToPoint: out += "M\(f(0)) "
        case .addLineToPoint: out += "L\(f(0)) "
        case .addQuadCurveToPoint: out += "Q\(f(0)) \(f(1)) "
        case .addCurveToPoint: out += "C\(f(0)) \(f(1)) \(f(2)) "
        case .closeSubpath: out += "Z "
        @unknown default: break
        }
    }
    return out
}
try svg("""
<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#5B7BFF"/><stop offset="1" stop-color="#2A3FE0"/></linearGradient></defs>
<rect width="1024" height="1024" fill="url(#g)"/>
""").write(to: out.appendingPathComponent("layer-1-background.svg"), atomically: true, encoding: .utf8)
try svg("<path d=\"\(d(glyph))\" fill=\"#FFFFFF\"/>")
    .write(to: out.appendingPathComponent("layer-2-glyph.svg"), atomically: true, encoding: .utf8)
try svg("<path d=\"\(d(dot))\" fill=\"#FFFFFF\"/>")
    .write(to: out.appendingPathComponent("layer-3-dot.svg"), atomically: true, encoding: .utf8)
// Monochrome menu bar glyph (template).
try svg("<path d=\"\(d(glyph))\(d(dot))\" fill=\"#000\"/>")
    .write(to: out.appendingPathComponent("menubar-template.svg"), atomically: true, encoding: .utf8)
print("Wrote \(out.path)")
