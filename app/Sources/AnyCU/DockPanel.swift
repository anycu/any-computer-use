import AppKit
import ApplicationServices
import CAnyCU
import SwiftUI

/// Timings of the agent cursor's flight between the Dock tile and its window.
enum DockMotion {
    /// The cursor's flight out of the tile or back into it (timing `CursorMotion.timing`).
    static let cursor = 0.5
    /// How far the arc bends toward the screen's middle, as a share of the distance.
    static let bend = 0.12
}

/// The Dock icon is the agent cursor's home: the pointer drawn in it flies out to an agent's window
/// when the agent starts and back when it is done, and the tile shows a crater in its place while
/// it is out. A click on the icon sends the cursors home (hidden) or out again.
@MainActor
final class DockPanel: NSObject {
    static let shared = DockPanel()

    private var flight: NSWindow?
    /// The app in front before the Dock click brought AnyCU forward.
    private var previous: NSRunningApplication?

    func install() {
        let me = ProcessInfo.processInfo.processIdentifier
        if let f = NSWorkspace.shared.frontmostApplication, f.processIdentifier != me { previous = f }
        NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
        ) { n in
            guard let app = n.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
                  app.processIdentifier != me else { return }
            MainActor.assumeIsolated { DockPanel.shared.previous = app }
        }
    }

    /// A click on the Dock icon: the cursors go home and stay hidden, or come out again. With no
    /// agent at work (and nothing hidden) there is nothing to dock: Settings opens.
    func toggle() {
        let o = OverlayController.shared
        guard cursorDocks, o.docked || o.hasCursors else { return WindowOpener.shared.open("settings") }
        o.docked.toggle()
        o.update()
        // The click brought AnyCU forward: the front goes back to the app that had it.
        if NSApp.isActive, !NSApp.windows.contains(where: { $0.isVisible && $0.canBecomeMain }),
           let prev = previous, !prev.isTerminated {
            NSApp.yieldActivation(to: prev)
            prev.activate()
        }
    }

    // MARK: - The cursor's home

    /// Some agent's cursor is out (an overlay is open), as `OverlayController` last said.
    private var cursorsOut = false
    /// Cursors flying home: the tile keeps its crater until they are in.
    private var homing = 0
    /// The colour of the agent whose cursor came home last (white again after a restart).
    private var lastColor: CGColor?
    /// What the tile shows now (nil colour and no crater: the system's own icon).
    private var tileCrater = false
    private var tileColor: CGColor?

    private var settings: Settings.General? { Core.shared.settings?.general }
    /// The cursor docks in the icon: AnyCU is in the Dock (never a test instance) and the setting is on.
    private var cursorDocks: Bool { Core.shared.inDock && (settings?.dock_cursor ?? true) }
    /// The colour of the pointer in the icon.
    private var dockedColor: CGColor {
        (settings?.dock_cursor_keeps_color ?? false) ? lastColor ?? .white : .white
    }

    /// Redraws the Dock tile when what it shows changes: the icon with a crater while a cursor
    /// is out, else the real icon (or our copy of it with the pointer in the last agent's colour).
    func showTile(out: Bool? = nil) {
        if let out { cursorsOut = out }
        let crater = cursorDocks && (cursorsOut || homing > 0)
        let color = cursorDocks && !crater && dockedColor != .white ? dockedColor : nil
        guard crater != tileCrater || color != tileColor else { return }
        tileCrater = crater
        tileColor = color
        let dock = NSApp.dockTile
        let image = crater || color != nil ? Self.icon(crater: crater, color: color) : nil
        dock.contentView = image.map { NSImageView(image: $0) }
        dock.display()
        Self.dumpTile(image)
    }

    /// The tile goes back to the system's icon (quit).
    func resetTile() {
        NSApp.dockTile.contentView = nil
        NSApp.dockTile.display()
    }

    /// The icon as tools/make-icon.swift draws it: a 1024 canvas, the mark 500 high in its middle (y down).
    private static let canvas: CGFloat = 1024
    private static let pointer = BrandPath.mark(in: CGRect(x: 0, y: (canvas - 500) / 2, width: canvas, height: 500)).pointer
    /// The icon body's gradient, as make-icon draws it (#5B7BFF at the body's top, #2A3FE0 at its bottom).
    private static let body = (top: CGColor(srgbRed: 0.357, green: 0.482, blue: 1.0, alpha: 1),
                               bottom: CGColor(srgbRed: 0.165, green: 0.247, blue: 0.878, alpha: 1), minY: 100.0, maxY: 924.0)

    /// The real icon with its pointer painted over: a pressed-in hollow, or the pointer in `color`.
    private static func icon(crater: Bool, color: CGColor?) -> NSImage {
        let app = NSApp.applicationIconImage!
        return NSImage(size: app.size, flipped: true) { r in
            app.draw(in: r, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
            guard let c = NSGraphicsContext.current?.cgContext else { return false }
            c.scaleBy(x: r.width / canvas, y: r.height / canvas)
            // Shadows are set in device space: this many device units to one canvas unit.
            let k = abs(c.convertToDeviceSpace(CGSize(width: 1, height: 0)).width)
            let big = CGRect(x: 0, y: 0, width: canvas, height: canvas)
            // The white pointer and its soft shadow go under the body's own gradient.
            let grad = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: [body.top, body.bottom] as CFArray, locations: [0, 1])!
            for area in [pointer, pointer.copy(strokingWithWidth: 80, lineCap: .round, lineJoin: .round, miterLimit: 1)] {
                c.saveGState()
                c.addPath(area)
                c.clip()
                c.drawLinearGradient(grad, start: CGPoint(x: 0, y: body.minY), end: CGPoint(x: 0, y: body.maxY), options: [])
                c.restoreGState()
            }
            if let color {
                // As make-icon: the pointer with a soft shadow below it.
                c.setShadow(offset: CGSize(width: 0, height: -10 * k), blur: 24 * k, color: CGColor(gray: 0, alpha: 0.22))
                c.addPath(pointer)
                c.setFillColor(color)
                c.fillPath()
                return true
            }
            guard crater else { return true }
            // The hollow: darker than the tile, in shadow under its upper edge, lit along its lower edge.
            c.addPath(pointer)
            c.clip()
            c.setFillColor(CGColor(gray: 0, alpha: 0.24))
            c.fill(big)
            for (dy, blur, shade) in [(-16.0, 22.0, CGColor(gray: 0, alpha: 0.55)), (8, 6, CGColor(gray: 1, alpha: 0.35))] {
                c.saveGState()
                // The outside of the shape, cast into it: a shadow along the edge it is offset from.
                c.setShadow(offset: CGSize(width: 0, height: dy * k), blur: blur * k, color: shade)
                c.setFillColor(.black)
                c.addRect(big.insetBy(dx: -200, dy: -200))
                c.addPath(pointer)
                c.fillPath(using: .evenOdd)
                c.restoreGState()
            }
            return true
        }
    }

    /// A dev build started with ANYCU_DEV_TILE_DUMP=<folder> writes each tile it draws there
    /// (the Dock tile can't be read back, and the Dock may be hidden).
    private static let tileDump: String? = us_is_dev() ? ProcessInfo.processInfo.environment["ANYCU_DEV_TILE_DUMP"] : nil
    private static var dumped = 0
    private static func dumpTile(_ image: NSImage?) {
        guard let dir = tileDump else { return }
        let img = image ?? NSApp.applicationIconImage!
        let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 256, pixelsHigh: 256, bitsPerSample: 8, samplesPerPixel: 4,
                                   hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        img.draw(in: CGRect(x: 0, y: 0, width: 256, height: 256))
        NSGraphicsContext.restoreGraphicsState()
        dumped += 1
        let name = image == nil ? "system" : DockPanel.shared.tileCrater ? "crater" : "colour"
        try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: dir).appendingPathComponent("tile-\(dumped)-\(name).png"))
    }

    /// A cursor's look and place in a flight (screen points; turn and colour as the layer has them).
    private struct Pose {
        var tip: CGPoint, turn: CGFloat, scale: CGFloat, fill: CGColor, stroke: CGFloat, opacity: Float
    }

    /// The pointer as the tile shows it: pointing down, white (or the docked colour), its own size.
    /// Nil when the tile isn't found. A hidden Dock's tile is clamped into the screen, so the cursor
    /// rises from the screen's edge.
    private func tilePose() -> (Pose, NSScreen)? {
        guard let t = Self.tileFrame(), let screen = Self.screen(for: t) else { return nil }
        // The icon is the tile's width, square, at its top (the rest is the running-app dot's room).
        let sq = Self.clamp(CGRect(x: t.minX, y: t.maxY - t.width, width: t.width, height: t.width), into: screen.frame)
        let k = sq.width / Self.canvas
        // The pointer is the unit cursor turned over, scaled `s`; its tip, rounded off, is the
        // unit's origin, just past the path's bottom.
        let b = Self.pointer.boundingBoxOfPath, u = BrandPath.unit.boundingBoxOfPath
        let s = b.height / u.height
        let tip = CGPoint(x: b.midX, y: b.maxY + u.minY * s)
        let pose = Pose(tip: CGPoint(x: sq.minX + tip.x * k, y: sq.maxY - tip.y * k), turn: .pi,
                        scale: s * k / AgentCursor.length, fill: dockedColor, stroke: 0, opacity: 1)
        return (pose, screen)
    }

    private var flies: Bool { cursorDocks && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }

    /// Sends a cursor out of the tile to `point` (screen), turning upright into the agent's colour.
    /// Nil when it doesn't fly (then the cursor simply appears); else the flying layer, and
    /// `landed` runs when it arrives, in the turn the layer is taken away.
    func cursorOut(to point: CGPoint, scale: CGFloat = 1, agent: String, landed: @escaping @MainActor () -> Void) -> CAShapeLayer? {
        guard flies, let tile = tilePose() else { return nil }
        let (from, screen) = tile
        let l = makeCursor()
        let to = Pose(tip: point, turn: -BrandPath.tilt, scale: scale, fill: NSColor(Theme.agentColor(agent)).cgColor,
                      stroke: AgentCursor.edge, opacity: CursorMotion.opacity)
        fly(l, from, to, on: screen) {
            Self.drop(l)
            landed()
        }
        return l
    }

    /// Sends a cursor home: the one still flying out (`flight`), or the one drawn on the window.
    func cursorHome(_ flight: CAShapeLayer?, from shown: (tip: CGPoint, turn: CGFloat, opacity: Float)?, scale: CGFloat = 1, agent: String) {
        guard flies, let tile = tilePose(), flight?.presentation() != nil || (flight == nil && shown != nil) else {
            flight.map(Self.drop)
            return
        }
        let (to, screen) = tile
        let color = NSColor(Theme.agentColor(agent)).cgColor
        let l: CAShapeLayer, from: Pose
        if let flight, let p = flight.presentation() {
            l = flight
            from = Pose(tip: flying(p.position), turn: p.value(forKeyPath: "transform.rotation.z") as? CGFloat ?? .pi,
                        scale: p.value(forKeyPath: "transform.scale") as? CGFloat ?? 1, fill: p.fillColor ?? color,
                        stroke: p.lineWidth, opacity: p.opacity)
        } else if let shown {
            l = makeCursor()
            from = Pose(tip: shown.tip, turn: -BrandPath.tilt + shown.turn, scale: scale, fill: color, stroke: AgentCursor.edge, opacity: shown.opacity)
        } else {
            return
        }
        lastColor = color
        var home = to
        home.fill = dockedColor
        homing += 1
        showTile()
        fly(l, from, home, on: screen) {
            self.homing -= 1
            self.showTile()
            Self.drop(l)
        }
    }

    /// A screen point of a layer in the flight window.
    private func flying(_ p: CGPoint) -> CGPoint {
        let o = flight?.frame.origin ?? .zero
        return CGPoint(x: p.x + o.x, y: p.y + o.y)
    }

    /// The agent cursor's shape, its tip at the origin pointing up, `AgentCursor.length` long (as `CursorView`).
    private func makeCursor() -> CAShapeLayer {
        var t = CGAffineTransform(scaleX: AgentCursor.length, y: -AgentCursor.length)
        let path = BrandPath.unit.copy(using: &t)!
        let b = path.boundingBoxOfPath
        let l = CAShapeLayer()
        l.path = path
        l.bounds = b
        l.anchorPoint = CGPoint(x: -b.minX / b.width, y: -b.minY / b.height)
        l.strokeColor = .white
        l.lineJoin = .round
        l.shadowColor = .black
        l.shadowRadius = 2
        l.shadowOffset = CGSize(width: 0, height: -1)
        l.shadowPath = path
        return l
    }

    static func drop(_ l: CAShapeLayer) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        l.name = nil
        l.removeFromSuperlayer()
        CATransaction.commit()
        if let w = DockPanel.shared.flight, w.contentView?.layer?.sublayers?.isEmpty ?? true { w.orderOut(nil) }
    }

    /// Moves a cursor along a gentle arc from one pose to the other. A later flight of the same
    /// layer takes over from it (`done` of the earlier one doesn't run).
    private func fly(_ l: CAShapeLayer, _ a: Pose, _ b: Pose, on screen: NSScreen, done: @escaping @MainActor () -> Void) {
        let w = flight ?? makeFlight()
        flight = w
        // shortcut: one screen's window, so a flight to a window on another display is cut at its edge; span the screens if that matters.
        if w.frame != screen.frame { w.setFrame(screen.frame, display: false) }
        let o = screen.frame.origin
        let p0 = CGPoint(x: a.tip.x - o.x, y: a.tip.y - o.y), p3 = CGPoint(x: b.tip.x - o.x, y: b.tip.y - o.y)
        let token = UUID().uuidString
        l.removeAllAnimations()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        CATransaction.setCompletionBlock { MainActor.assumeIsolated { if l.name == token { done() } } }
        l.name = token
        l.contentsScale = screen.backingScaleFactor
        if l.superlayer == nil { w.contentView?.layer?.addSublayer(l) }
        l.position = p3
        l.transform = CATransform3DScale(CATransform3DMakeRotation(b.turn, 0, 0, 1), b.scale, b.scale, 1)
        l.fillColor = b.fill
        l.lineWidth = b.stroke
        l.opacity = b.opacity
        l.shadowOpacity = Float(b.stroke / AgentCursor.edge) * 0.3
        let move = CAKeyframeAnimation(keyPath: "position")
        move.path = Self.arc(p0, p3, toward: CGPoint(x: screen.frame.width / 2, y: screen.frame.height / 2))
        var parts: [CAAnimation] = [move]
        for (key, from, to) in [("transform.rotation.z", a.turn, b.turn), ("transform.scale", a.scale, b.scale),
                                ("lineWidth", a.stroke, b.stroke), ("opacity", CGFloat(a.opacity), CGFloat(b.opacity)),
                                ("shadowOpacity", a.stroke / AgentCursor.edge * 0.3, b.stroke / AgentCursor.edge * 0.3)] {
            let x = CABasicAnimation(keyPath: key)
            x.fromValue = from
            x.toValue = to
            parts.append(x)
        }
        let fill = CABasicAnimation(keyPath: "fillColor")
        fill.fromValue = a.fill
        fill.toValue = b.fill
        parts.append(fill)
        let g = CAAnimationGroup()
        g.animations = parts
        g.duration = DockMotion.cursor
        g.timingFunction = CursorMotion.timing
        l.add(g, forKey: "fly")
        w.orderFrontRegardless()
        CATransaction.commit()
    }

    /// A cubic Bézier from p0 to p3 whose middle bends toward `mid` by `DockMotion.bend` of the distance.
    nonisolated static func arc(_ p0: CGPoint, _ p3: CGPoint, toward mid: CGPoint) -> CGPath {
        let d = CGVector(dx: p3.x - p0.x, dy: p3.y - p0.y)
        let len = max(hypot(d.dx, d.dy), 1)
        var n = CGVector(dx: -d.dy / len, dy: d.dx / len)
        let half = CGPoint(x: (p0.x + p3.x) / 2, y: (p0.y + p3.y) / 2)
        if n.dx * (mid.x - half.x) + n.dy * (mid.y - half.y) < 0 { n = CGVector(dx: -n.dx, dy: -n.dy) }
        let off = len * DockMotion.bend
        let path = CGMutablePath()
        path.move(to: p0)
        path.addCurve(to: p3,
                      control1: CGPoint(x: p0.x + d.dx / 3 + n.dx * off, y: p0.y + d.dy / 3 + n.dy * off),
                      control2: CGPoint(x: p0.x + d.dx * 2 / 3 + n.dx * off, y: p0.y + d.dy * 2 / 3 + n.dy * off))
        return path
    }

    /// Our Dock tile's frame (Cocoa screen coordinates), asked of the Dock through Accessibility.
    /// Nil without Accessibility or when the Dock doesn't answer within 0.2 s.
    static func tileFrame() -> CGRect? {
        guard let dock = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.dock").first
        else { return nil }
        let app = AXUIElementCreateApplication(dock.processIdentifier)
        AXUIElementSetMessagingTimeout(app, 0.2)
        func attr(_ e: AXUIElement, _ name: String) -> CFTypeRef? {
            var v: CFTypeRef?
            return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
        }
        func children(_ e: AXUIElement) -> [AXUIElement] { attr(e, kAXChildrenAttribute) as? [AXUIElement] ?? [] }
        let items = children(app).flatMap(children).filter {
            attr($0, kAXSubroleAttribute) as? String == "AXApplicationDockItem"
        }
        let me = Bundle.main.bundleURL.standardizedFileURL
        let item = items.first { (attr($0, kAXURLAttribute) as? URL)?.standardizedFileURL == me }
            ?? items.first { attr($0, kAXTitleAttribute) as? String == "AnyCU" }
        guard let item, let pv = attr(item, kAXPositionAttribute), let sv = attr(item, kAXSizeAttribute) else { return nil }
        var pos = CGPoint.zero, size = CGSize.zero
        guard AXValueGetValue(pv as! AXValue, .cgPoint, &pos), AXValueGetValue(sv as! AXValue, .cgSize, &size),
              size.width > 0 else { return nil }
        // Accessibility measures from the top of the main display, Cocoa from its bottom.
        let top = NSScreen.screens[0].frame.maxY
        return CGRect(x: pos.x, y: top - pos.y - size.height, width: size.width, height: size.height)
    }

    /// The screen the tile is on, or nearest to (a hidden Dock sits just past the edge).
    static func screen(for r: CGRect) -> NSScreen? {
        let c = CGPoint(x: r.midX, y: r.midY)
        func gap(_ s: NSScreen) -> CGFloat {
            let f = s.frame
            return hypot(max(f.minX - c.x, 0, c.x - f.maxX), max(f.minY - c.y, 0, c.y - f.maxY))
        }
        return NSScreen.screens.min { gap($0) < gap($1) }
    }

    nonisolated static func clamp(_ r: CGRect, into f: CGRect) -> CGRect {
        CGRect(x: min(max(r.minX, f.minX), f.maxX - r.width), y: min(max(r.minY, f.minY), f.maxY - r.height),
               width: r.width, height: r.height)
    }

    private func makeFlight() -> NSWindow {
        let w = NSWindow(contentRect: .zero, styleMask: [.borderless], backing: .buffered, defer: false)
        w.level = .popUpMenu
        w.ignoresMouseEvents = true
        w.isOpaque = false
        w.backgroundColor = .clear
        w.hasShadow = false
        w.isReleasedWhenClosed = false
        w.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        let v = NSView()
        v.wantsLayer = true
        w.contentView = v
        return w
    }

}
