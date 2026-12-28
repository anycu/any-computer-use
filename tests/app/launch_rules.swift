// Tests of app/Sources/AnyCU/LaunchRules.swift (scripts/check.sh app). Files only in a temporary folder; nothing is opened.
import Foundation

@main
enum Tests {
    nonisolated(unsafe) static var failed = 0
    static func check(_ what: String, _ ok: Bool) {
        print(ok ? "PASS" : "FAIL", what)
        if !ok { failed += 1 }
    }

    static func main() throws {
        typealias R = LaunchRules
        check("newer: 1.9 to 1.10, a longer one, a new major", R.newer("1.10", than: "1.9") && R.newer("1.0.0.1", than: "1.0.0") && R.newer("2.0", than: "1.9.9"))
        check("not newer: the same, the same with zeros, an older one",
              !R.newer("1.2.3", than: "1.2.3") && !R.newer("1.2.0", than: "1.2") && !R.newer("1.9", than: "1.10") && !R.newer("1.2", than: "1.2.1"))
        let bad = ["", "v2.0", "2.0-beta", "2..0", ".2", "2.", "-2", "+2", "2 0", "٢.0", "99999999999999999999.0", "<html>"]
        check("no version is never newer, and nothing is newer than one", bad.allSatisfy { !R.newer($0, than: "1.0") && !R.newer("9.0", than: $0) })
        func answer(_ s: String) -> R.Answer { R.answer(Data(s.utf8), running: "1.0.0") }
        check("GitHub's answer, with its line break", answer("1.0.1\n") == .newer("1.0.1") && answer("1.0.0\n") == .newest && answer("0.9") == .newest)
        check("no answer, a web page, too long: unclear", R.answer(nil, running: "1.0.0") == .unclear && bad.allSatisfy { answer($0) == .unclear }
            && answer(String(repeating: "1.", count: 60) + "1") == .unclear)
        let now = Date()
        check("once a day, and after the clock was set back", R.checkDue(last: nil, now: now) && !R.checkDue(last: now - 23 * 3600, now: now)
            && R.checkDue(last: now - 24 * 3600, now: now) && R.checkDue(last: now + 48 * 3600, now: now))
        check("no agent: it may relaunch", R.mayRelaunch(openTasks: 0, paused: false))
        check("an open task, or a pause with no agent at all: it waits", !R.mayRelaunch(openTasks: 1, paused: false) && !R.mayRelaunch(openTasks: 0, paused: true))
        let pauses = (0..<20).map { R.capturePause(failures: $0) }, tries = pauses.compactMap { $0 }
        check("a failed capture: a few more tries, each after a longer pause, then none", (3...6).contains(tries.count) && tries[0] > 0
            && zip(tries, tries.dropFirst()).allSatisfy { $0 < $1 } && pauses.suffix(20 - tries.count).allSatisfy { $0 == nil })

        let calculator = CGRect(x: 600, y: 548, width: 230, height: 408), small = CGRect(x: 0, y: 0, width: 180, height: 90)
        let strip = CGRect(x: 0, y: 0, width: 1470, height: 33), caret = CGRect(x: 568, y: 585, width: 64, height: 64)
        check("the window in front: macOS's strips and markers are passed over, a small window is not",
              R.frontWindow([strip, caret, calculator]) == 2 && R.frontWindow([calculator, strip]) == 0 && R.frontWindow([caret, small, calculator]) == 1)
        check("only a thin window, or none", R.frontWindow([strip]) == 0 && R.frontWindow([]) == nil)

        let home = "/Users/someone"
        check("both Applications folders", R.place(of: "/Applications/AnyCU.app", home: home) == .applications
            && R.place(of: home + "/Applications/AnyCU.app", home: home) == .applications)
        check("Downloads, a disk image, another user's folder", ["/Users/someone/Downloads/AnyCU.app", "/Volumes/AnyCU/AnyCU.app",
            "/Users/other/Applications/AnyCU.app", "/ApplicationsOld/AnyCU.app"].allSatisfy { R.place(of: $0, home: home) == .elsewhere })
        check("translocated", R.place(of: "/private/var/folders/x/T/AppTranslocation/1-2/d/AnyCU.app", home: home) == .translocated)

        check("counts at 0, 1, 2 and with thousands", [0, 1, 2, 1000].map { R.counted($0, "agent") }
            == ["0 agents", "1 agent", "2 agents", "\(1000.formatted()) agents"])

        // The deck: "a" asks, "d" has ended; the user picked `picked`, `ended`: after its task's end.
        func deck(_ tasks: String, picked: Character? = nil, ended: Bool = false, size: Int = 4) -> String {
            String(R.deckOrder(Array(tasks), size: size, asking: { $0 == "a" }, done: { $0 == "d" }, picked: { $0 == picked }, pickedDone: ended))
        }
        check("an ended task goes behind the working one", deck("dw") == "wd" && deck("wd") == "wd")
        check("also when it was picked before its end", deck("dw", picked: "d") == "wd")
        check("a pick made after the end brings it to the front", deck("wd", picked: "d", ended: true) == "dw")
        check("no pick: what asks, what works, what has ended", deck("vdwa") == "avwd")
        check("a pick comes before what works", deck("vwd", picked: "w") == "wvd")
        check("what asks stays before any pick", deck("vwda", picked: "w") == "awvd" && deck("vwda", picked: "d", ended: true) == "advw")
        check("a picked card has a place even when they are many", deck("avwd", picked: "d", ended: true, size: 2) == "ad")
        check("ended ones are the first to go without a card", deck("dvw", size: 2) == "vw" && deck("d") == "d")

        func cells(_ n: Int) -> [CGRect] { (0..<n).map { R.deckCell($0, of: n, in: CGSize(width: 320, height: 296)) } }
        func at(_ x: CGFloat, _ y: CGFloat, _ h: CGFloat = 144) -> CGRect { CGRect(x: x, y: y, width: 156, height: h) }
        check("an open deck: two in a row, four in two rows, a third alone in the middle", cells(2) == [at(0, 0, 296), at(164, 0, 296)]
            && cells(3) == [at(0, 0), at(164, 0), at(82, 152)] && cells(4) == [at(0, 0), at(164, 0), at(0, 152), at(164, 152)])

        let base: CGFloat = 320 * 0.62 + 150
        check("the deck's panel: as high as what it shows with an approval, never lower than without", R.deckHeight(320) == base
            && R.deckHeight(320, cards: 4, approval: 100) == 40 + 21 + 209 + 100 + 8 + 12 && R.deckHeight(320, cards: 2, approval: 100) == 40 + 7 + 209 + 100 + 8 + 12
            && R.deckHeight(320, open: base - 52, approval: 100) == base + 108 && R.deckHeight(320, open: 200, approval: 100) == 360
            && R.deckHeight(320, open: 150, approval: 100) == base && R.deckHeight(320, cards: 2, live: false, approval: 100) == base)

        func answers(after: Double, doubleClick: Double) -> Bool { R.mayAnswer(placed: 100, now: 100 + after, doubleClick: doubleClick) }
        check("a card takes no answer for half a second", !answers(after: 0, doubleClick: 0.2) && !answers(after: 0.49, doubleClick: 0.2)
            && answers(after: 0.5, doubleClick: 0.2))
        check("or for the user's own double-click time when that is longer", !answers(after: 0.9, doubleClick: 1) && answers(after: 1, doubleClick: 1))
        check("nor before it is known when it was drawn", !R.mayAnswer(placed: .infinity, now: 100, doubleClick: 0.5))

        // This test itself started a moment ago.
        let own = Bundle.main.executableURL!.resolvingSymlinksInPath(), path = realpath(own.path, nil).map { String(cString: $0) } ?? own.path
        let note = FileManager.default.temporaryDirectory.appendingPathComponent("anycu-note-\(getpid())"), nowhere = URL(fileURLWithPath: "/nowhere/AnyCU.app")
        let young = R.unsettled(URL(fileURLWithPath: path).deletingLastPathComponent(), note: note)
        check("a program started a moment ago holds its folder for up to 30 s, and no other", young > 0 && young <= 30
            && R.unsettled(nowhere, note: note) == 0)
        func left(_ ago: TimeInterval) throws -> TimeInterval {
            try Data().write(to: note)
            try FileManager.default.setAttributes([.modificationDate: Date() - ago], ofItemAtPath: note.path)
            return R.unsettled(nowhere, note: note)
        }
        defer { try? FileManager.default.removeItem(at: note) }
        let five = try left(5), hour = try left(3600), future = try left(-3600), after = R.unsettled(nowhere, note: note)
        check("one that has ended counts by its note; one from the future counts as now", (24...25).contains(five) && hour == 0
            && future == 30 && after > 25 && after <= 30)
        func afterOwn(_ before: TimeInterval) throws -> TimeInterval {
            _ = try left(before)
            R.noteOwnStart({ _ = try? left(0) }, note: note)
            return R.unsettled(nowhere, note: note, besides: R.own)
        }
        let long = try afterOwn(3600), short = try afterOwn(10), ahead = try afterOwn(-3600), counted = R.unsettled(nowhere, note: note)
        _ = try left(1)  // another program
        let another = R.unsettled(nowhere, note: note, besides: R.own)
        check("this program's own start doesn't count for another copy, what was noted before or after it does", long == 0
            && (19...20).contains(short) && ahead > 25 && ahead <= 30 && counted > 25 && another > 25)

        let fm = FileManager.default
        let t = fm.temporaryDirectory.appendingPathComponent("anycu-place-\(getpid())")
        defer { try? fm.removeItem(at: t) }
        func app(_ path: String, _ version: String, _ id: String = "io.github.anycu.mac") throws -> URL {
            let a = t.appendingPathComponent(path)
            try fm.createDirectory(at: a.appendingPathComponent("Contents/MacOS"), withIntermediateDirectories: true)
            try (["CFBundleIdentifier": id, "CFBundleShortVersionString": version] as NSDictionary).write(to: a.appendingPathComponent("Contents/Info.plist"))
            try Data("x".utf8).write(to: a.appendingPathComponent("Contents/MacOS/AnyCU"))
            try fm.createSymbolicLink(atPath: a.path + "/Contents/link", withDestinationPath: "MacOS")
            return a
        }
        func marked(_ u: URL) -> Bool { getxattr(u.path, "com.apple.quarantine", nil, 0, 0, XATTR_NOFOLLOW) >= 0 }
        func version(_ folder: URL) -> String? { R.info(folder.appendingPathComponent("AnyCU.app"), "CFBundleShortVersionString") }
        func only(_ folder: URL) -> Bool { (try? fm.contentsOfDirectory(atPath: folder.path)) == ["AnyCU.app"] }

        // As AppPlace does it, less the wait and what may still run.
        @discardableResult func put(_ app: URL, _ folder: URL) throws -> URL {
            let place = folder.appendingPathComponent("AnyCU.app"), new = try R.copy(app, into: folder)
            defer { try? fm.removeItem(at: new) }
            if let old = try R.swap(new, to: place) { try fm.removeItem(at: old) }
            return place
        }
        let source = try app("Downloads/AnyCU 2.app", "2.0"), inside = source.appendingPathComponent("Contents/MacOS/AnyCU")
        for u in [source, inside] { setxattr(u.path, "com.apple.quarantine", "0083;0;Safari;", 14, 0, 0) }
        let apps = t.appendingPathComponent("Applications")
        let copy = try put(source, apps)
        check("a copy under the app's own name, in a folder made for it", version(apps) == "2.0" && only(apps))
        check("without the quarantine mark, which the original keeps",
              !marked(copy) && !marked(copy.appendingPathComponent("Contents/MacOS/AnyCU")) && marked(source) && marked(inside))
        check("links stay links", (try? fm.destinationOfSymbolicLink(atPath: copy.path + "/Contents/link")) == "MacOS")

        let newer = try R.copy(try app("newer/AnyCU.app", "3.0"), into: apps)
        check("a copy is only beside its place at first", version(apps) == "2.0" && R.info(newer, "CFBundleShortVersionString") == "3.0")
        let old = try R.swap(newer, to: copy)
        check("over an older copy, which is kept", version(apps) == "3.0" && old.flatMap { R.info($0, "CFBundleShortVersionString") } == "2.0")
        try fm.removeItem(at: old!)
        check("and nothing else is left", only(apps))
        check("a swap that fails puts the older copy back", (try? R.swap(t.appendingPathComponent("missing"), to: copy)) == nil && version(apps) == "3.0" && only(apps))

        let theirs = t.appendingPathComponent("theirs")
        _ = try app("theirs/AnyCU.app", "9", "com.example.other")
        check("another app of that name is refused and stays", (try? put(source, theirs)) == nil && version(theirs) == "9" && only(theirs))

        try fm.setAttributes([.posixPermissions: 0o500], ofItemAtPath: apps.path)
        check("a folder that can't be written: an error, the old copy stays", (try? put(source, apps)) == nil && version(apps) == "3.0")
        try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: apps.path)
        exit(failed == 0 ? 0 : 1)
    }
}
