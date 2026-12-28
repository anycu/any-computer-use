import CoreGraphics
import Foundation

/// The decisions around updates, the app's place and the preview's capture, apart from the app so that `tests/app/launch_rules.swift`
/// can try them.
enum LaunchRules {
    // MARK: Updates

    /// What the file VERSION of the newest release says to the version that runs.
    enum Answer: Equatable { case newer(String), newest, unclear }

    static func answer(_ file: Data?, running: String) -> Answer {
        guard let file, file.count < 100, let text = String(data: file, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
              numbers(text) != nil else { return .unclear }
        return newer(text, than: running) ? .newer(text) : .newest
    }

    /// Part by part as numbers: 1.10 is newer than 1.9, 1.0 and 1.0.0 are the same. What is no version is never newer.
    static func newer(_ a: String, than b: String) -> Bool {
        guard var a = numbers(a), var b = numbers(b) else { return false }
        while a.count < b.count { a.append(0) }
        while b.count < a.count { b.append(0) }
        return b.lexicographicallyPrecedes(a)
    }

    private static func numbers(_ version: String) -> [Int]? {
        let parts = version.split(separator: ".", omittingEmptySubsequences: false)
        let all = parts.compactMap { $0.allSatisfy { ("0"..."9").contains($0) } ? Int($0) : nil }
        return all.count == parts.count ? all : nil
    }

    /// Once a day, and at once when the clock was set back.
    static func checkDue(last: Date?, now: Date) -> Bool {
        last.map { abs(now.timeIntervalSince($0)) >= 24 * 3600 } ?? true
    }

    /// Whether AnyCU may quit and open again now. A task that waits or is paused still counts, and so does
    /// a pause of everything or of one agent, even with nothing open: a new AnyCU starts without it.
    static func mayRelaunch(openTasks: Int, paused: Bool) -> Bool {
        openTasks == 0 && !paused
    }

    // MARK: The preview's capture

    /// How long to wait before a window's capture is tried again, by how often it failed before; nil: no more tries.
    static func capturePause(failures: Int) -> TimeInterval? {
        let pauses: [TimeInterval] = [0.5, 1, 2, 4, 8]
        return pauses.indices.contains(failures) ? pauses[failures] : nil
    }

    /// Which of an app's normal windows (front to back) the user is in. macOS gives apps thin ones of its own on the
    /// same level (a 33 pt menu bar strip, a 64 pt square at the text caret, the sharing badge): those are passed over.
    static func frontWindow(_ bounds: [CGRect]) -> Int? {
        bounds.firstIndex { min($0.width, $0.height) > 64 } ?? bounds.indices.first
    }

    /// The deck's cards, front first: what waits for an approval, then the one the user picked, what works, what has ended.
    /// (An approval may say "check the preview": the window in front must be the one of the agent that asks.)
    /// A pick counts only while its card is as it was then (`pickedDone`: it had ended): one made while a task worked is
    /// over when that task ends, so its end state doesn't cover an agent that works again.
    static func deckOrder<T>(_ tasks: [T], size: Int, asking: (T) -> Bool, done: (T) -> Bool, picked: (T) -> Bool, pickedDone: Bool) -> [T] {
        func rank(_ t: T) -> Int { asking(t) ? 0 : picked(t) && done(t) == pickedDone ? 1 : done(t) ? 3 : 2 }
        return Array((0...3).flatMap { r in tasks.filter { rank($0) == r } }.prefix(size))
    }

    /// How high the deck's panel is for a width of the preview. With an approval in front (`approval`: its card's height) as
    /// high as what it shows needs, and never lower than without. `open`: the height of an open deck's cards; nil: stacked.
    static func deckHeight(_ width: CGFloat, cards: Int = 0, open: CGFloat? = nil, live: Bool = true, approval: CGFloat? = nil) -> CGFloat {
        let least = width * 0.62 + 150
        guard let approval else { return least }
        // Stacked: the edges of the cards behind; the front card's padding, names and picture, the approval in the toolbar's place.
        let above = open.map { $0 + 8 } ?? CGFloat(min(cards - 1, 3)) * 7 + 8 + 19 + 6 + (live ? 170 + 6 : 0)
        // The panel's padding, header and the space under it; at the end the stacked card's padding and the panel's.
        return max(least, 12 + 20 + 8 + above + approval + (open == nil ? 8 : 0) + 12)
    }

    /// Where card `i` of `n` lies in an open deck of that size: two in one row (as high as it), three or four in
    /// two rows of two, a third alone in the middle of its row.
    static func deckCell(_ i: Int, of n: Int, in size: CGSize) -> CGRect {
        let gap: CGFloat = 8, w = (size.width - gap) / 2
        guard n > 2 else { return CGRect(x: CGFloat(i) * (w + gap), y: 0, width: w, height: size.height) }
        let h = (size.height - gap) / 2
        let x = n == 3 && i == 2 ? (size.width - w) / 2 : CGFloat(i % 2) * (w + gap)
        return CGRect(x: x, y: CGFloat(i / 2) * (h + gap), width: w, height: h)
    }

    /// Whether an approval's card takes an answer: not in its first moments at a place, so the second click of a
    /// double click never answers a card that came up under it.
    static func mayAnswer(placed: TimeInterval, now: TimeInterval, doubleClick: TimeInterval) -> Bool {
        now - placed >= max(0.5, doubleClick)
    }

    // MARK: Words

    /// A number with its noun: "0 agents", "1 agent", "2 agents".
    static func counted(_ n: some BinaryInteger, _ one: String) -> String {
        "\(Int(n).formatted()) \(one)\(n == 1 ? "" : "s")"
    }

    // MARK: The app's place

    enum Place { case applications, elsewhere, translocated }

    static func place(of app: String, home: String) -> Place {
        // macOS runs a downloaded app that nobody moved from a random read-only folder with this name in its path.
        if app.contains("/AppTranslocation/") { return .translocated }
        return app.hasPrefix("/Applications/") || app.hasPrefix(home + "/Applications/") ? .applications : .elsewhere
    }

    struct Failure: LocalizedError {
        let errorDescription: String?
    }

    /// Copies the app into `folder`, next to its place and without the quarantine mark: `swap` puts it there. A folder with
    /// another app named AnyCU.app is refused.
    static func copy(_ app: URL, into folder: URL) throws -> URL {
        let fm = FileManager.default
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        let place = folder.appendingPathComponent("AnyCU.app"), new = folder.appendingPathComponent(".AnyCU.app.new.\(getpid())")
        if fm.fileExists(atPath: place.path), !isAnyCU(place) { throw Failure(errorDescription: "\(place.path) is another app.") }
        do { try fm.copyItem(at: app, to: new) } catch {
            try? fm.removeItem(at: new)
            throw error
        }
        unquarantine(new)
        return new
    }

    /// Puts `new` in its place with two renames. An older copy is kept beside it and returned: programs may still run from it.
    static func swap(_ new: URL, to place: URL) throws -> URL? {
        let fm = FileManager.default, old = place.deletingLastPathComponent().appendingPathComponent(".AnyCU.app.old.\(getpid())")
        let there = fm.fileExists(atPath: place.path)
        if there { try fm.moveItem(at: place, to: old) }
        do { try fm.moveItem(at: new, to: place) } catch {
            if there { try? fm.moveItem(at: old, to: place) }
            throw error
        }
        return there ? old : nil
    }

    /// How many seconds the youngest program started from inside `app` (the app, an agent's bridge) still needs until its
    /// file may be moved or deleted: 30 from its start, as in install.sh (SETTLE says why). 0: none, or all are old enough.
    /// One that has ended counts by the time of `note`, which every program of AnyCU sets when it starts. `besides`: this
    /// program's own start says nothing about `app`; while the note is still that one, the time before it counts.
    static func unsettled(_ app: URL, note: URL = lastStart, besides own: OwnStart? = nil) -> TimeInterval {
        let now = Date()
        var noted = time(note)
        if let own, noted == own.noted { noted = own.before }
        // From the future: the clock was changed. It counts as now, once.
        if let noted, noted > now { try? FileManager.default.setAttributes([.modificationDate: now], ofItemAtPath: note.path) }
        let left = noted.map { max(0, 30 - max(0, now.timeIntervalSince($0))) } ?? 0
        var pids = [pid_t](repeating: 0, count: Int(proc_listallpids(nil, 0)) + 100)
        let n = proc_listallpids(&pids, Int32(pids.count * MemoryLayout<pid_t>.size))
        var path = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        return pids.prefix(Int(max(n, 0))).reduce(left) { left, pid in
            var info = proc_bsdinfo()
            let size = Int32(MemoryLayout<proc_bsdinfo>.size)
            guard proc_pidpath(pid, &path, UInt32(path.count)) > 0, String(cString: path).hasPrefix(app.path + "/"),
                  proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return left }
            return max(left, 30 - Date().timeIntervalSince1970 + TimeInterval(info.pbi_start_tvsec))
        }
    }

    /// The time of the note before this program wrote its own start, and the one it wrote.
    struct OwnStart { var before: Date?, noted: Date? }
    nonisolated(unsafe) private(set) static var own: OwnStart?

    /// First thing in `main`: `write` sets the note.
    static func noteOwnStart(_ write: () -> Void, note: URL = lastStart) {
        let before = time(note)
        write()
        let noted = time(note)
        own = OwnStart(before: before.map { min($0, noted ?? $0) }, noted: noted)  // (never from the future)
    }

    private static func time(_ note: URL) -> Date? {
        (try? FileManager.default.attributesOfItem(atPath: note.path))?[.modificationDate] as? Date
    }

    /// `anycu_protocol::STARTED`, in the folder macOS gives this user (`TMPDIR` may name another).
    private static let lastStart: URL = {
        var folder = [CChar](repeating: 0, count: Int(MAXPATHLEN))
        confstr(_CS_DARWIN_USER_TEMP_DIR, &folder, folder.count)
        return URL(fileURLWithPath: String(cString: folder)).appendingPathComponent("io.github.anycu.started")
    }()

    /// After this long with new starts again and again, a wait for `unsettled` is given up, as in install.sh.
    static let settleLimit: TimeInterval = 300

    /// A value from an app's Info.plist, read from the file: `Bundle` remembers what was there before.
    static func info(_ app: URL, _ key: String) -> String? {
        NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))?[key] as? String
    }

    private static func isAnyCU(_ app: URL) -> Bool {
        info(app, "CFBundleIdentifier")?.hasPrefix("io.github.anycu.") ?? false
    }

    private static func unquarantine(_ app: URL) {
        let inside = FileManager.default.enumerator(at: app, includingPropertiesForKeys: nil)?.compactMap { $0 as? URL } ?? []
        for url in [app] + inside { removexattr(url.path, "com.apple.quarantine", XATTR_NOFOLLOW) }
    }
}
