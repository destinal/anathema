import AnathemaKit
import XCTest
@testable import AnathemaEngine

private final class Calls: @unchecked Sendable {
    private var list: [String] = []
    private let lock = NSLock()
    func add(_ call: String) { lock.withLock { list.append(call) } }
    var all: [String] { lock.withLock { list } }
}

@MainActor
final class DailyCheckTests: XCTestCase {
    /// One person on one PC: an answer that can change, a clock that can be moved, the messages shown.
    @MainActor final class Desk {
        let defaults = UserDefaults(suiteName: "daily-\(UUID().uuidString)")!
        var notes: UpdateNotes { UpdateNotes(defaults) }
        var now = Date(timeIntervalSince1970: 1_800_000_000)
        var asked = 0, works = true, down = false
        var shown: [[String]] = []

        func check(app: String? = nil, system: String? = nil) async {
            func newer(_ v: String) -> Newer { Newer(version: v, page: URL(string: "https://github.com")!, notes: [], bytes: 1) }
            let answer = down ? UpdateAnswer(failed: true) : UpdateAnswer(app: app.map(newer), system: system.map(newer), systemChecked: true)
            var check = DailyCheck(defaults: defaults, ask: { [self] in asked += 1; return answer }, show: { [self] in shown.append($0); return works })
            check.now = { [self] in now }
            await check.run()
        }
    }

    func testOneLookADayAndOneMessageAVersion() async {
        let d = Desk()
        await d.check()
        XCTAssertEqual(d.shown, [])
        XCTAssertEqual(d.asked, 1)
        d.now += 23 * 3600
        await d.check(app: "0.2.0")
        XCTAssertEqual(d.asked, 1, "asked twice in one day")
        d.now += 3600
        await d.check(app: "0.2.0", system: "0.2.0")
        XCTAssertEqual(d.shown, [["0.2.0"]], "one version, one message")
        for _ in 0..<3 { d.now += 86_400; await d.check(app: "0.2.0", system: "0.2.0") }
        XCTAssertEqual(d.shown, [["0.2.0"]], "the same version came up again")
        d.now += 86_400
        await d.check(app: "0.3.0", system: "0.2.0")
        XCTAssertEqual(d.shown, [["0.2.0"], ["0.3.0"]])
    }

    func testEitherSwitchStopsEveryRequest() async {
        for key in ["checkForUpdates", "tellAboutUpdates"] {
            let d = Desk()
            d.defaults.set(false, forKey: key)
            for _ in 0..<5 { await d.check(app: "0.2.0"); d.now += 86_400 }
            XCTAssertEqual(d.asked, 0, key)
            XCTAssertEqual(d.shown, [], key)
        }
    }

    /// launchd starts it every two hours. The app asks this before it touches the screen, so it must agree with what the check does.
    func testMostStartsHaveNothingToDo() async {
        let d = Desk()
        XCTAssertTrue(d.notes.wantsLook(at: d.now))
        await d.check()
        for _ in 0..<11 { d.now += 7200; XCTAssertFalse(d.notes.wantsLook(at: d.now)) }
        d.now += 7200
        XCTAssertTrue(d.notes.wantsLook(at: d.now))
        d.defaults.set(false, forKey: "tellAboutUpdates")
        XCTAssertFalse(d.notes.wantsLook(at: d.now))
    }

    func testAFailedLookIsTriedAgainAfterSixHoursNotAtEveryStart() async {
        let d = Desk()
        d.down = true
        await d.check()
        XCTAssertNil(d.notes.lastChecked, "the page must not say it was checked")
        d.now += 5 * 3600
        await d.check()
        XCTAssertEqual(d.asked, 1)
        d.now += 3600
        d.down = false
        await d.check(app: "0.2.0")
        XCTAssertEqual(d.shown, [["0.2.0"]])
        XCTAssertEqual(d.notes.lastChecked, d.now)
    }

    func testAMessageThatCouldNotBeShownComesAnotherDay() async {
        let d = Desk()
        d.works = false
        await d.check(app: "0.2.0")
        d.works = true
        for _ in 0..<2 { d.now += 86_400; await d.check(app: "0.2.0") }
        XCTAssertEqual(d.shown.count, 2)
    }

    func testAClockThatWasAheadDoesNotStopTheLooks() async {
        let d = Desk()
        d.notes.looked(at: d.now + 400 * 86_400, failed: false)
        await d.check()
        XCTAssertEqual(d.asked, 1)
    }

    func testWhatWasSeenInTheAppIsNotToldAgain() async {
        let d = Desk()
        d.notes.tell(["app-0.2.0"])
        await d.check(app: "0.2.0")
        XCTAssertEqual(d.shown, [])
        XCTAssertEqual(d.asked, 1)
        d.now += 3600
        XCTAssertFalse(d.notes.isDue(at: d.now))
    }

    // MARK: the launchd job

    private func job(_ calls: Calls) -> CheckJob {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("job-\(UUID().uuidString)")
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        return CheckJob(folder: dir.appendingPathComponent("LaunchAgents"), preinstalled: dir.appendingPathComponent("system.plist"),
                        load: { calls.add("load \($0["Label"] ?? "")") }, unload: { calls.add("unload \($0)") })
    }

    func testTheSwitchPutsTheJobInAndTakesItAway() throws {
        let calls = Calls(), j = job(calls)
        j.set(on: true)
        XCTAssertEqual(calls.all, ["load net.summyt.anathema.update-check"])
        let p = try XCTUnwrap(PropertyListSerialization.propertyList(from: Data(contentsOf: j.file), format: nil) as? [String: Any])
        XCTAssertEqual(p["ProgramArguments"] as? [String], ["/Applications/Anathema.app/Contents/MacOS/Anathema", "--check-updates"])
        XCTAssertNil(p["KeepAlive"], "nothing may stay running")
        j.set(on: true)
        XCTAssertEqual(calls.all.count, 1, "loaded again though nothing changed")
        j.set(on: false)
        XCTAssertFalse(FileManager.default.fileExists(atPath: j.file.path))
        XCTAssertEqual(calls.all.last, "unload net.summyt.anathema.update-check")
        j.set(on: false)
        XCTAssertEqual(calls.all.count, 2)
    }

    func testAnOldJobIsReplacedAndAPreinstalledOneIsEnough() throws {
        let calls = Calls(), j = job(calls)
        try FileManager.default.createDirectory(at: j.folder, withIntermediateDirectories: true)
        try Data("old".utf8).write(to: j.file)
        j.set(on: true)
        XCTAssertEqual(calls.all.count, 2)
        try Data("x".utf8).write(to: j.preinstalled)
        j.set(on: true)
        XCTAssertFalse(FileManager.default.fileExists(atPath: j.file.path), "two jobs would ask twice")
    }

    /// "Update All" goes on after the app's part: once, and only soon after the press.
    func testUpdateAllGoesOnOnce() {
        let notes = UpdateNotes(UserDefaults(suiteName: "goes-\(UUID().uuidString)")!), now = Date(timeIntervalSince1970: 1_800_000_000)
        XCTAssertFalse(notes.goesOn(at: now))
        notes.goOn(at: now)
        XCTAssertTrue(notes.goesOn(at: now.addingTimeInterval(60)))
        XCTAssertFalse(notes.goesOn(at: now.addingTimeInterval(61)))
        for late in [700.0, -5] {
            notes.goOn(at: now)
            XCTAssertFalse(notes.goesOn(at: now.addingTimeInterval(late)))
            XCTAssertFalse(notes.goesOn(at: now.addingTimeInterval(60)))
        }
    }
}

final class CardNoticeTests: XCTestCase {
    func testItSpeaksOnceUntilNothingWasMissing() {
        let name = "cards-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: name)!
        defer { defaults.removePersistentDomain(forName: name) }
        let notice = CardNotice(defaults)
        func need(_ parts: String...) -> CardNeed { CardNeed(makers: parts.map { .init(parts: [$0], bytes: 1) }) }
        XCTAssertNil(notice.due(nil))
        XCTAssertEqual(notice.due(need("graphics card")), ["graphics card"])
        XCTAssertEqual(notice.due(need("graphics card")), ["graphics card"], "a message that couldn't be shown is tried again")
        notice.told(["graphics card"])
        XCTAssertNil(notice.due(need("graphics card")))
        XCTAssertEqual(notice.due(need("Wi-Fi card", "graphics card")), ["Wi-Fi card", "graphics card"], "another card")
        XCTAssertNil(notice.due(nil))
        XCTAssertEqual(notice.due(need("graphics card")), ["graphics card"], "a card that was put in later")
        // offline: only a card whose files are on this PC already is worth a message
        XCTAssertNil(notice.due(need("graphics card"), online: false))
        XCTAssertEqual(notice.due(CardNeed(makers: [.init(parts: ["Wi-Fi card"], bytes: 0), .init(parts: ["graphics card"], bytes: 1)]), online: false), ["Wi-Fi card"])
    }
}
