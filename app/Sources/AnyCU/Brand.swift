import AppKit

// No SwiftUI and nothing else of the app in this file: tools/make-icon.swift is run with it.

/// The AnyCU Cursor and the mark made from it: the cursor pointing down with a dot above it.
enum BrandPath {
    static let phi: CGFloat = 1.618034
    /// Turn that stands the cursor's left edge upright, like the system arrow's.
    static let tilt: CGFloat = -.pi / 6

    /// Every measure of the cursor and the mark is the cursor's length divided by a power of φ:
    /// φ³ (the notch's curve, the mark's dot), φ⁴ (the corners, the notch's depth, the mark's gap)
    /// and φ⁵ (the white edge).
    static let third: CGFloat = 1 / (phi * phi * phi), fourth: CGFloat = third / phi, fifth: CGFloat = fourth / phi

    /// The AnyCU Cursor, one unit long: a rounded pointer with a notch in its back. Its tip
    /// is 60° (an equilateral triangle's), so tilted by `tilt` its left edge stands upright and
    /// pointing down it is symmetric. Tip at the origin pointing up (y down); `cursor(tip:length:)`
    /// gives it tilted.
    static let unit: CGPath = {
        let half: CGFloat = .pi / 6
        let pts = [CGPoint.zero, CGPoint(x: tan(half), y: 1), CGPoint(x: 0, y: 1 - fourth), CGPoint(x: -tan(half), y: 1)]
        let radii: [CGFloat] = [fourth, fourth, third, fourth]
        let p = CGMutablePath()
        p.move(to: CGPoint(x: pts[3].x / 2, y: pts[3].y / 2))
        for i in 0..<4 { p.addArc(tangent1End: pts[i], tangent2End: pts[(i + 1) % 4], radius: radii[i]) }
        p.closeSubpath()
        return p
    }()

    /// The cursor as it is shown: tip at `tip`, left edge upright, `length` points long.
    static func cursor(tip: CGPoint, length: CGFloat) -> CGPath {
        var t = CGAffineTransform(translationX: tip.x, y: tip.y).rotated(by: tilt).scaledBy(x: length, y: length)
        return unit.copy(using: &t) ?? unit
    }

    /// The mark fitted into `rect` (y down): the cursor pointing straight down, and above
    /// its notched back a dot 1/φ³ of the cursor's length across with a gap of 1/φ of the
    /// dot, so dot and gap together are 1/φ² of the cursor.
    static func mark(in rect: CGRect) -> (pointer: CGPath, dot: CGPath) {
        var down = CGAffineTransform(rotationAngle: .pi)
        let c = unit.copy(using: &down) ?? unit, b = c.boundingBoxOfPath
        let d = third, gap = fourth
        let dot = CGRect(x: -d / 2, y: b.minY - gap - d, width: d, height: d)
        let all = b.union(dot)
        let s = min(rect.width / all.width, rect.height / all.height)
        var t = CGAffineTransform(translationX: rect.midX - all.midX * s, y: rect.midY - all.midY * s).scaledBy(x: s, y: s)
        return (c.copy(using: &t) ?? c, CGPath(ellipseIn: dot, transform: &t))
    }

    /// Template image for the menu bar (black on clear; macOS tints it).
    static func templateImage(size: CGFloat = 18, badge: Bool = false, paused: Bool = false, update: Bool = false) -> NSImage {
        let img = NSImage(size: NSSize(width: size, height: size), flipped: true) { r in
            guard let ctx = NSGraphicsContext.current?.cgContext else { return false }
            let m = mark(in: r.insetBy(dx: size * 0.12, dy: size * 0.06))
            ctx.setFillColor(NSColor.black.cgColor)
            ctx.addPath(m.pointer)
            ctx.addPath(m.dot)
            ctx.fillPath()
            if badge || paused {
                let d = size * 0.34
                let rect = CGRect(x: r.maxX - d, y: r.maxY - d, width: d, height: d)
                if paused {
                    let w = d * 0.28
                    ctx.fill(CGRect(x: rect.minX + d * 0.15, y: rect.minY, width: w, height: d))
                    ctx.fill(CGRect(x: rect.maxX - d * 0.15 - w, y: rect.minY, width: w, height: d))
                } else {
                    ctx.fillEllipse(in: rect)
                }
            }
            if update {  // a small dot in the free corner at the top right
                let d = size * 0.24
                ctx.fillEllipse(in: CGRect(x: r.maxX - d, y: r.minY, width: d, height: d))
            }
            return true
        }
        img.isTemplate = true
        return img
    }
}
