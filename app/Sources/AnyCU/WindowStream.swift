import AVFoundation
import AppKit
import ScreenCaptureKit
import SwiftUI

/// A live ScreenCaptureKit stream of one window, rendered straight into an
/// `AVSampleBufferDisplayLayer` (no frame copies). Running a stream is also what
/// makes macOS show its screen-sharing indicator and "Stop Sharing" control.
final class WindowStream: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    let windowID: UInt32
    /// One layer for each view that shows the stream: a layer can be in one view only, and a view that lost
    /// its layer to another stayed empty (SwiftUI doesn't update it again).
    private let _layers = NSHashTable<AVSampleBufferDisplayLayer>.weakObjects()
    private var _last: CMSampleBuffer?
    private let lock = NSLock()
    private var _stream: SCStream?
    private var _running = false
    /// Goes up with every start, stop and new try: what an older one still has in flight then changes nothing.
    private var _attempt = 0
    /// Failures since `start`.
    private var _failures = 0
    private var config = SCStreamConfiguration()
    private let queue = DispatchQueue(label: "anycu.stream", qos: .userInteractive)
    private(set) var fps: Int
    /// Whether the stream should be capturing (set by start/stop, read anywhere).
    var running: Bool {
        lock.lock(); defer { lock.unlock() }
        return _running
    }
    var currentStream: SCStream? { stream }
    private var stream: SCStream? {
        lock.lock(); defer { lock.unlock() }
        return _stream
    }
    /// Called on the main thread when the user stops sharing from the menu bar.
    var onUserStop: (() -> Void)?

    init(windowID: UInt32, fps: Int) {
        self.windowID = windowID
        self.fps = max(1, fps)
        super.init()
    }

    /// A new layer for one view, starting with the last picture: a still window sends no new one.
    func makeLayer() -> AVSampleBufferDisplayLayer {
        let l = AVSampleBufferDisplayLayer()
        l.videoGravity = .resizeAspect
        l.backgroundColor = NSColor.clear.cgColor
        lock.lock(); defer { lock.unlock() }
        if let last = _last { l.sampleBufferRenderer.enqueue(last) }
        _layers.add(l)
        return l
    }

    func start() {
        lock.lock()
        guard !_running else { return lock.unlock() }
        _running = true
        _failures = 0
        _attempt += 1
        _last = nil  // the first frame of a new capture is always shown
        let attempt = _attempt
        lock.unlock()
        capture(attempt)
    }

    private func capture(_ attempt: Int, after pause: TimeInterval = 0) {
        Task { [weak self] in
            if pause > 0 { try? await Task.sleep(for: .seconds(pause)) }
            guard let self, self.isCurrent(attempt) else { return }
            do {
                self.setChildren(WindowGroups.children(of: self.windowID))
                let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
                // Not listed (yet): tried again like any other failure.
                guard let (filter, c) = self.setup(in: content) else { return self.failed(attempt) }
                let s = SCStream(filter: filter, configuration: c, delegate: self)
                try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: self.queue)
                guard self.isCurrent(attempt, adopting: s) else { return }
                self.config = c
                try await s.startCapture()
                // stop() may have run while capture was starting: don't leave it running.
                if self.isCurrent(attempt) {
                    self.startWatchingPopups()
                } else {
                    try? await s.stopCapture()
                }
            } catch {
                self.failed(attempt, error)
            }
        }
    }

    private func isCurrent(_ attempt: Int, adopting s: SCStream? = nil) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard _running, attempt == _attempt else { return false }
        if let s { _stream = s }
        return true
    }

    /// A capture that failed is tried again after a pause, a few times, until stop(). Then the next refresh starts it.
    private func failed(_ attempt: Int, _ error: Error? = nil) {
        lock.lock(); defer { lock.unlock() }
        guard _running, attempt == _attempt else { return }
        _stream = nil
        watch?.cancel(); watch = nil
        // Only the user changes a "no" to screen recording, and asking again could bring up macOS's alert again.
        let code = (error as NSError?)?.code
        let refused = code == SCStreamError.Code.userDeclined.rawValue || code == SCStreamError.Code.userStopped.rawValue
        guard !refused, let pause = LaunchRules.capturePause(failures: _failures) else {
            _running = false
            return
        }
        _failures += 1
        _attempt += 1
        capture(_attempt, after: pause)
    }

    // MARK: Pop-ups drawn as windows of their own

    /// Windows of the same app on top of this one (`WindowGroups.children`), drawn into the
    /// stream over it. With none, only this window is captured.
    private var _children: [UInt32] = []
    private var _hostFrame: CGRect = .zero
    private var watch: DispatchSourceTimer?

    private func setChildren(_ ids: [UInt32]) {
        lock.lock(); _children = ids; lock.unlock()
    }
    private var updating = false

    /// The filter and configuration for this window plus its pop-ups.
    private func setup(in content: SCShareableContent) -> (SCContentFilter, SCStreamConfiguration)? {
        guard let window = content.windows.first(where: { $0.windowID == windowID }) else { return nil }
        lock.lock(); let ids = _children; lock.unlock()
        let kids = ids.compactMap { id in content.windows.first { $0.windowID == id } }
        let center = CGPoint(x: window.frame.midX, y: window.frame.midY)
        let display = content.displays.first { $0.frame.contains(center) }
        let filter: SCContentFilter
        var source: CGRect?
        if !kids.isEmpty, let display {
            filter = SCContentFilter(display: display, including: [window] + kids)
            source = window.frame.offsetBy(dx: -display.frame.minX, dy: -display.frame.minY)
        } else {
            filter = SCContentFilter(desktopIndependentWindow: window)
        }
        lock.lock(); _hostFrame = window.frame; lock.unlock()
        let scale = CGFloat(filter.pointPixelScale)
        let c = SCStreamConfiguration()
        // Capture at about the size shown (the preview is at most ~360 pt across,
        // so 720 px covers a Retina screen): light on the CPU and GPU.
        let longest = max(window.frame.width, window.frame.height) * scale
        let fit = min(1, 720 / max(1, longest))
        c.width = max(2, Int(window.frame.width * scale * fit))
        c.height = max(2, Int(window.frame.height * scale * fit))
        if let source { c.sourceRect = source }
        c.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(fps))
        c.queueDepth = 4
        c.showsCursor = false
        c.pixelFormat = kCVPixelFormatType_32BGRA
        // A named space: the display's own comes as a 4 KB profile, which Core Animation reads and checks again
        // for every frame. P3 holds every colour of a Mac's own display.
        c.colorSpaceName = CGColorSpace.displayP3
        c.ignoreShadowsSingleWindow = true
        c.scalesToFit = true
        return (filter, c)
    }

    /// Checks a few times a second for pop-ups opening or closing on this window (and, while
    /// some are shown, for the window moving) and updates the stream to match.
    private func startWatchingPopups() {
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 0.3, repeating: 0.3)
        t.setEventHandler { [weak self] in self?.checkPopups() }
        lock.lock(); watch?.cancel(); watch = t; lock.unlock()
        t.resume()
    }

    private func checkPopups() {
        guard running, let stream, !updating else { return }
        let all = WindowGroups.onScreen()
        let kids = WindowGroups.children(of: windowID, in: all)
        let frame = all.first { $0.id == windowID }?.bounds
        lock.lock()
        let changed = kids != _children || (!kids.isEmpty && frame != nil && frame != _hostFrame)
        if changed { _children = kids }
        lock.unlock()
        guard changed else { return }
        updating = true
        Task { [weak self] in
            defer { self?.queue.async { self?.updating = false } }
            guard let self,
                  let content = try? await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true),
                  let (filter, c) = self.setup(in: content) else { return }
            self.config = c
            try? await stream.updateContentFilter(filter)
            try? await stream.updateConfiguration(c)
        }
    }

    func stop() {
        lock.lock()
        _running = false
        _attempt += 1
        watch?.cancel(); watch = nil
        let s = _stream, layers = _layers.allObjects
        _stream = nil
        lock.unlock()
        Task { try? await s?.stopCapture() }
        for l in layers { l.sampleBufferRenderer.flush(removingDisplayedImage: false, completionHandler: nil) }
    }

    func setFPS(_ fps: Int) {
        let fps = max(1, fps)
        guard fps != self.fps else { return }
        self.fps = fps
        guard let stream else { return }
        config.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(fps))
        stream.updateConfiguration(config) { _ in }
    }

    // MARK: SCStreamOutput

    func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sb.isValid else { return }
        // Read in place: a cast to a Swift array converts every value of every frame.
        if let arr = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: true), CFArrayGetCount(arr) > 0 {
            let info = unsafeBitCast(CFArrayGetValueAtIndex(arr, 0), to: NSMutableDictionary.self)
            // Only complete frames carry an image.
            if let raw = info[SCStreamFrameInfo.status.rawValue] as? Int, raw != SCFrameStatus.complete.rawValue { return }
            info[kCMSampleAttachmentKey_DisplayImmediately] = kCFBooleanTrue
        }
        lock.lock(); let last = _last, shown = _layers.allObjects; lock.unlock()
        // With the cursor's overlay in the filter, macOS sends full frames also while nothing in the window changes.
        // Comparing costs less than showing one again (2.4 against 3.6 % of a core, measured second by second).
        if let last, !shown.contains(where: { $0.sampleBufferRenderer.status == .failed }), Self.same(last, sb) { return }
        lock.lock(); _last = sb; let layers = _layers.allObjects; lock.unlock()
        for l in layers {
            let renderer = l.sampleBufferRenderer
            if renderer.status == .failed { renderer.flush() }
            renderer.enqueue(sb)
        }
    }

    /// Two frames with the same picture (it stops at the first row that differs).
    private static func same(_ a: CMSampleBuffer, _ b: CMSampleBuffer) -> Bool {
        guard let a = a.imageBuffer, let b = b.imageBuffer,
              CVPixelBufferGetWidth(a) == CVPixelBufferGetWidth(b), CVPixelBufferGetHeight(a) == CVPixelBufferGetHeight(b),
              CVPixelBufferLockBaseAddress(a, .readOnly) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(a, .readOnly) }
        guard CVPixelBufferLockBaseAddress(b, .readOnly) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(b, .readOnly) }
        guard let p = CVPixelBufferGetBaseAddress(a), let q = CVPixelBufferGetBaseAddress(b) else { return false }
        let (pr, qr, width) = (CVPixelBufferGetBytesPerRow(a), CVPixelBufferGetBytesPerRow(b), CVPixelBufferGetWidth(a) * 4)
        return (0..<CVPixelBufferGetHeight(a)).allSatisfy { memcmp(p + $0 * pr, q + $0 * qr, width) == 0 }
    }

    // MARK: SCStreamDelegate

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        lock.lock(); let current = stream === _stream, attempt = _attempt; lock.unlock()
        guard current else { return }  // one stopped earlier
        failed(attempt, error)
        // The user pressed "Stop Sharing" in the menu bar.
        if (error as NSError).code == SCStreamError.Code.userStopped.rawValue {
            DispatchQueue.main.async { self.onUserStop?() }
        }
    }
}

/// Keeps one stream per window id.
@MainActor
final class StreamHub {
    static let shared = StreamHub()
    private var streams: [UInt32: WindowStream] = [:]
    /// Windows whose sharing the user stopped from the menu bar, with the tasks shown in
    /// them then: not captured again for those tasks (a new task may capture it again).
    private var userStopped: [UInt32: Set<String>] = [:]

    func stream(for wid: UInt32, fps: Int) -> WindowStream {
        if let s = streams[wid] {
            s.setFPS(fps)
            if !s.running { s.start() }
            return s
        }
        let s = WindowStream(windowID: wid, fps: fps)
        s.onUserStop = { MainActor.assumeIsolated { StreamHub.shared.userStoppedSharing(wid) } }
        streams[wid] = s
        s.start()
        return s
    }

    /// "Stop Sharing" in the menu bar: stops every agent working in that window now (looked
    /// up when it happens, not when the stream started). The preview follows tasks, so the
    /// tasks shown in that window are stopped as tasks (an agent that connects for every call
    /// may have no connection, or one with no target yet); runs aimed at it are stopped too.
    /// The window is not captured again for those tasks.
    private func userStoppedSharing(_ wid: UInt32) {
        let core = Core.shared
        let preview = PreviewController.shared
        var tasks = Set<String>()
        for t in core.openTasks + preview.model.tasks where t.state != .done && preview.windowID(of: t) == wid {
            tasks.insert(t.id)
        }
        userStopped[wid, default: []].formUnion(tasks)
        for id in tasks {
            if let t = core.tasks.first(where: { $0.id == id }) { core.stopTask(t) }
        }
        for run in core.activeRuns where core.targets[run.id].map({ WindowGroups.host(of: $0.window_id) }) == wid {
            core.stop(run)
        }
        preview.refreshStreams()
    }

    /// Whether the user stopped sharing this window while this task was shown in it.
    func stoppedByUser(_ wid: UInt32, task: String) -> Bool {
        userStopped[wid]?.contains(task) == true
    }

    /// Forgets user stops for tasks no longer listed.
    func forgetUserStops(keeping tasks: Set<String>) {
        for (wid, ids) in userStopped {
            let left = ids.intersection(tasks)
            userStopped[wid] = left.isEmpty ? nil : left
        }
    }

    func setFPS(_ fps: Int) {
        streams.values.forEach { $0.setFPS(fps) }
    }

    /// The stream of a window, if one runs or keeps its last frame (never starts one).
    func existing(_ wid: UInt32) -> WindowStream? { streams[wid] }

    /// Captures only `capture`. Streams of windows in `freeze` stop capturing but keep their
    /// last frame (a task's end state); all others are removed.
    func retain(only capture: Set<UInt32>, freeze: Set<UInt32> = []) {
        for (wid, s) in streams where !capture.contains(wid) {
            if s.running { s.stop() }
            if !freeze.contains(wid) { streams.removeValue(forKey: wid) }
        }
    }

    func stopAll() { retain(only: []) }

    /// Test hook: delivers the error macOS sends when the user presses Stop
    /// Sharing to every live stream, through the real delegate method. Only
    /// installed by a dev build launched with ANYCU_DEV_HOOKS=1 (`Core.devHooks`).
    func simulateUserStop() {
        let err = NSError(domain: SCStreamErrorDomain, code: SCStreamError.Code.userStopped.rawValue)
        for s in streams.values {
            if let stream = s.currentStream {
                s.stream(stream, didStopWithError: err)
            }
        }
    }
    /// Streams capturing now (a kept last frame doesn't count).
    var count: Int { streams.values.filter(\.running).count }
}

/// Shows a stream in SwiftUI, in a layer of its own. Give it the stream as its `id`: another stream is another view.
struct StreamView: NSViewRepresentable {
    let stream: WindowStream

    func makeNSView(context: Context) -> NSView {
        let v = NSView()
        v.layer = stream.makeLayer()
        v.wantsLayer = true
        return v
    }

    func updateNSView(_ v: NSView, context: Context) {}
}
