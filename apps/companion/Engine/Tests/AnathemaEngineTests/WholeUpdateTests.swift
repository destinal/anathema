import CryptoKit
import XCTest
import AnathemaKit
@testable import AnathemaEngine

/// A made up helper: it takes the requests out of the folder and answers each kind with its list of statuses, the last one again and again.
private final class Helper: @unchecked Sendable {
    let root: URL
    var requests: [HelperRequest] = []
    /// What was in the staged folder when the helper was asked.
    var staged: [[String]] = []
    var answers: [HelperAction: [HelperStatus]] = [:]
    var begun: String?
    var free = 100_000_000_000
    /// What is free once the helper was asked.
    var freeThen: Int?
    var steps: [InstallStep] = []
    var time = Date(timeIntervalSince1970: 1_000_000)
    private var asked: [HelperAction: Int] = [:]
    private let lock = NSLock()

    init() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("whole-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root.appendingPathComponent("requests"), withIntermediateDirectories: true)
        for file in ["daemon.plist", "helper"] { try Data("x".utf8).write(to: root.appendingPathComponent(file)) }
    }
    deinit { try? FileManager.default.removeItem(at: root) }

    var paths: HelperPaths {
        HelperPaths(requests: root.appendingPathComponent("requests"), status: root.appendingPathComponent("status.json"),
                    installJSON: root.appendingPathComponent("install.json"), preinstalledDaemon: root.appendingPathComponent("daemon.plist"))
    }

    func take() {
        for name in (try? FileManager.default.contentsOfDirectory(atPath: paths.requests.path))?.sorted() ?? [] where name.hasSuffix(".json") {
            let file = paths.requests.appendingPathComponent(name)
            guard let request = try? JSONDecoder().decode(HelperRequest.self, from: Data(contentsOf: file)) else { continue }
            requests.append(request)
            if let dir = request.staged { staged.append((try? FileManager.default.contentsOfDirectory(atPath: dir))?.sorted() ?? []) }
            try? FileManager.default.removeItem(at: file)
        }
    }

    private func answer(_ action: HelperAction, _ at: Date) -> HelperStatus? {
        lock.withLock {
            take()
            free = freeThen ?? free
            guard let list = answers[action], !list.isEmpty else { return nil }
            let turn = asked[action, default: 0]
            asked[action] = turn + 1
            var status = list[min(turn, list.count - 1)]
            status.at = at.addingTimeInterval(1)
            return status
        }
    }

    func installer(_ feed: Feed) -> PCInstaller {
        let channel = HelperChannel(paths: paths, now: { [self] in time }, sleep: { [self] in time += $0 }) { [self] in answer($0, $1) }
        var installer = PCInstaller(updates: feed.updates, channel: channel, helper: root.appendingPathComponent("helper"),
                                    cache: root.appendingPathComponent("cache"))
        installer.olderDaemon = root.appendingPathComponent("older.plist")
        installer.freeSpace = { [self] _ in free }
        installer.begun = Begun(load: { [self] in begun }, save: { [self] in begun = $0 })
        return installer
    }

    func status(_ text: String) throws { try Data(text.utf8).write(to: paths.status) }
}

extension Feed {
    /// A release that replaces the whole system. Its kext collection is made on the PC, so the release doesn't hold it.
    func whole(_ version: String, prepare: String = #"{"download":12000000000,"room":30000000000,"minutes":40}"#) throws {
        let tag = "system-update-v\(version)"
        let bodies = ["parts.json": Data("parts \(version)".utf8), "kit.tar": Data("kit \(version)".utf8), "xkc.bin": Data("collection \(version)".utf8)]
        let list = [("parts.json", "system:parts.json", "system"), ("kit.tar", "system:kit.tar", "system"), ("xkc.bin", "esp:anathema/xkc.bin", "kexts")]
            .map { name, target, component in
                let hash = SHA256.hash(data: bodies[name]!).map { String(format: "%02x", $0) }.joined()
                return #"{"name":"\#(name)","target":"\#(target)","sha256":"\#(hash)","size":\#(bodies[name]!.count),"component":"\#(component)"}"#
            }
        let manifest = Data(#"{"format":1,"version":"\#(version)","released":"2026-12-24","notes":"A new system.","prepare":\#(prepare),"files":[\#(list.joined(separator: ","))]}"#.utf8)
        files["\(tag)/manifest.json"] = manifest
        files["\(tag)/manifest.json.sig"] = Data(try key.signature(for: manifest).base64EncodedString().utf8)
        for name in ["parts.json", "kit.tar"] { files["\(tag)/\(name)"] = bodies[name] }
        releases.append((tag, ["manifest.json", "manifest.json.sig", "parts.json", "kit.tar"]))
    }
}

final class WholeUpdateTests: XCTestCase {
    private let listed = ["manifest.json", "manifest.json.sig", "revoked.json", "revoked.json.sig"]

    func testTheOfferSaysWhatItTakes() async throws {
        let feed = Feed()
        try feed.whole("0.3.0")
        let offer = await feed.updates.check(app: "0.2.0", system: "0.2.0").system
        let ours = (offer?.bytes ?? 0) - 12_000_000_000
        XCTAssertGreaterThan(ours, 0)
        XCTAssertEqual(offer?.whole, WholeNeeds(minutes: 40, room: 30_250_000_000 + 2 * ours, fromApple: 12_000_000_000),
                       "our own files are on the drive twice before the helper looks")
        XCTAssertEqual(offer?.whole?.time, "about 40 minutes")
        XCTAssertGreaterThan(offer?.bytes ?? 0, 12_000_000_000, "what comes from Apple is downloaded too")
        feed.releases = []
        try feed.release("system-update-v0.3.1", version: "0.3.1")
        let small = await feed.updates.check(app: "0.2.0", system: "0.2.0").system
        XCTAssertNotNil(small)
        XCTAssertNil(small?.whole)
    }

    func testDurations() {
        let said = [1, 40, 41, 89, 90, 120, 121, 150, 180].map { WholeNeeds(minutes: $0).time }
        XCTAssertEqual(said, ["about 5 minutes", "about 40 minutes", "about 45 minutes", "about 90 minutes", "about 1½ hours", "about 2 hours",
                              "about 2½ hours", "about 2½ hours", "about 3 hours"])
        XCTAssertNil(WholeNeeds().time)
    }

    func testTooLittleRoomIsKnownBeforeItStarts() throws {
        let helper = try Helper(), installer = helper.installer(Feed())
        let offer = Newer(version: "0.3.0", page: URL(string: "https://github.com")!, notes: [], bytes: 1, whole: WholeNeeds(room: 30_000_000_000))
        XCTAssertNil(installer.roomToFree(for: offer))
        helper.free = 28_000_000_000
        XCTAssertEqual(installer.roomToFree(for: offer), 2_000_000_000)
        helper.begun = "0.3.0"
        XCTAssertNil(installer.roomToFree(for: offer), "the files that are there already count, and only the helper knows them")
        // the helper said what it takes
        let failed = #"{"state":"failed","action":"prepare","version":"0.3.0","message":"","progress":0,"at":"2026-12-31T00:00:00Z","room":4000000000}"#
        try helper.status(failed)
        XCTAssertNil(installer.roomToFree(for: offer))
        helper.free = 3_100_000_000
        XCTAssertEqual(installer.roomToFree(for: offer), 900_000_000)
        try helper.status(failed.replacingOccurrences(of: "0.3.0", with: "0.2.9"))
        XCTAssertNil(installer.roomToFree(for: offer), "said of another version")
    }

    /// Seen with 0.2.0: Update All was offered at 9.29 GB free, and half a minute later the helper wanted 9.11 of the 8.8 that were left.
    func testTheFirstLookCountsTheKitToo() {
        let need = WholeNeeds.room(9_109_530_346, with: 248_000_000)
        XCTAssertGreaterThan(need, 9_290_000_000)
        XCTAssertGreaterThanOrEqual(need - 540_000_000, 9_109_530_346, "what was on the drive by then")
        XCTAssertEqual(WholeNeeds.room(0, with: 248_000_000), 0, "not known")
    }

    func testRoomIsRoundedUp() {
        let said = [1, 99_999_999, 900_000_000, 1_000_000_001, 9_855_530_346, 12_000_000_000].map { WholeNeeds.shown($0) }
        XCTAssertEqual(said, [100_000_000, 100_000_000, 900_000_000, 1_100_000_000, 9_900_000_000, 12_000_000_000]
            .map { Int64($0).formatted(.byteCount(style: .file)) })
    }

    func testAFullDriveIsSaidEvenWhenTheHelperCannotAnswer() async throws {
        let feed = Feed(), helper = try Helper(), installer = helper.installer(feed)
        try feed.whole("0.3.0")
        var end = await installer.install(.system, installed: "0.2.0") { _ in }
        guard case .failed(let other) = end else { return XCTFail("\(end)") }
        XCTAssertFalse(other.message.contains("free space"), "the drive has room")
        helper.freeThen = 100_000_000
        end = await installer.install(.system, installed: "0.2.0") { _ in }
        guard case .failed(let why) = end else { return XCTFail("\(end)") }
        XCTAssertTrue(why.message.contains("There isn't enough free space on this PC"), why.message)
    }

    func testTheFilesAreMadeFirstAndPutInPlaceOnlyWhenAsked() async throws {
        let feed = Feed(), helper = try Helper(), installer = helper.installer(feed)
        try feed.whole("0.3.0")
        helper.answers[.prepare] = [HelperStatus(state: .working, action: .prepare, message: "Downloading macOS from Apple.", progress: 0.3),
                                    HelperStatus(state: .done, action: .prepare)]
        let made = await installer.install(.system, installed: "0.2.0") { helper.steps.append($0) }
        XCTAssertEqual(made, .ready)
        XCTAssertEqual(helper.requests.map(\.action), [.prepare], "nothing is put in place yet")
        XCTAssertEqual(helper.staged, [(listed + ["parts.json", "kit.tar"]).sorted()])
        XCTAssertTrue(helper.steps.contains(.making("Downloading macOS from Apple.", 0.3)))
        XCTAssertEqual(helper.begun, "0.3.0")

        helper.answers[.apply] = [HelperStatus(state: .done, action: .apply)]
        feed.asked = []
        try FileManager.default.removeItem(at: helper.root.appendingPathComponent("cache/system-0.3.0/kit.tar"))
        let end = await installer.finish("0.3.0", installed: "0.2.0") { _ in }
        XCTAssertEqual(end, .restart)
        XCTAssertEqual(helper.requests.map(\.action), [.prepare, .apply])
        XCTAssertEqual(helper.staged.last, (listed + ["parts.json"]).sorted(), "the kit has done its work")
        XCTAssertFalse(feed.asked.contains { $0.hasSuffix("parts.json") || $0.hasSuffix("kit.tar") }, "what is there isn't downloaded again")
        XCTAssertNil(helper.begun)
    }

    func testAnUpdateWithdrawnWhileItWasMadeIsNotPutInPlace() async throws {
        let feed = Feed(), helper = try Helper(), installer = helper.installer(feed)
        try feed.whole("0.3.0")
        helper.answers[.prepare] = [HelperStatus(state: .done, action: .prepare)]
        _ = await installer.install(.system, installed: "0.2.0") { _ in }
        feed.withdrawn.system = ["0.3.0"]
        let end = await installer.finish("0.3.0", installed: "0.2.0") { _ in }
        guard case .failed(let why) = end else { return XCTFail("\(end)") }
        XCTAssertEqual(why.message, RevocationError.withdrawn.plain)
        XCTAssertEqual(helper.requests.map(\.action), [.prepare])
    }

    func testStoppingKeepsWhatIsDoneAndContinuingAsksAgain() async throws {
        let feed = Feed(), helper = try Helper(), installer = helper.installer(feed)
        try feed.whole("0.3.0")
        XCTAssertTrue(installer.stopMaking())
        helper.take()
        XCTAssertEqual(helper.requests.map(\.action), [.stopPrepare])
        helper.answers[.prepare] = [HelperStatus(state: .done, action: .prepare, step: "stopped")]
        let end = await installer.install(.system, installed: "0.2.0") { _ in }
        XCTAssertEqual(end, .paused)
        XCTAssertEqual(helper.begun, "0.3.0")
        let again = await installer.install(.system, installed: "0.2.0") { _ in }
        XCTAssertEqual(again, .paused)
        XCTAssertEqual(helper.requests.last?.action, .prepare)
    }

    func testTheHelperRunningOutOfSpaceIsSaidInPlainWords() async throws {
        let feed = Feed(), helper = try Helper(), installer = helper.installer(feed)
        try feed.whole("0.3.0")
        helper.answers[.prepare] = [HelperStatus(state: .failed, action: .prepare, message: "write: No space left on device (os error 28)")]
        let end = await installer.install(.system, installed: "0.2.0") { _ in }
        guard case .failed(let why) = end else { return XCTFail("\(end)") }
        XCTAssertEqual(why.message, "There isn't enough free space on this PC for the update, so nothing was installed. Free up some space, then try again.")
        XCTAssertTrue(why.details.contains("os error 28"))
    }

    func testAnAppThatWasClosedFindsTheUpdateAgain() async throws {
        let helper = try Helper(), installer = helper.installer(Feed())
        func resumed() async -> InstallEnd? { await installer.resume("0.3.0") { helper.steps.append($0) } }
        var end = await resumed()
        XCTAssertNil(end, "never begun")
        helper.begun = "0.3.0"
        end = await resumed()
        XCTAssertEqual(end, .paused, "no word from the helper")
        try helper.status(#"{"state":"done","action":"prepare","version":"0.3.0","step":"stopped","at":"2026-12-27T00:00:00Z"}"#)
        end = await resumed()
        XCTAssertEqual(end, .paused)
        try helper.status(#"{"state":"done","action":"prepare","version":"0.3.0","at":"2026-12-27T00:00:00Z"}"#)
        end = await resumed()
        XCTAssertEqual(end, .ready)
        try helper.status(#"{"state":"done","action":"prepare","version":"0.2.9","at":"2026-12-27T00:00:00Z"}"#)
        end = await resumed()
        XCTAssertEqual(end, .paused, "another version was made")
        try helper.status(#"{"state":"done","action":"apply-app","version":"0.3.0","at":"2026-12-27T00:00:00Z"}"#)
        end = await resumed()
        XCTAssertEqual(end, .paused, "another job was done since")
        try helper.status(#"{"state":"failed","action":"prepare","version":"0.3.0","at":"2026-12-31T00:00:00Z","room":4000000000}"#)
        end = await resumed()
        XCTAssertEqual(end, .paused, "with enough room it goes on")
        helper.begun = "0.2.9"
        end = await resumed()
        XCTAssertNil(end)
        XCTAssertTrue(helper.steps.isEmpty)
        XCTAssertTrue(helper.requests.isEmpty, "looking asks nothing of the helper")
    }

    func testAHelperStillAtWorkIsFollowed() async throws {
        let helper = try Helper(), installer = helper.installer(Feed())
        helper.begun = "0.3.0"
        try helper.status(#"{"state":"working","action":"prepare","version":"0.3.0","message":"Making the system files.","progress":0.5,"at":"1970-01-12T13:46:00Z"}"#)
        helper.answers[.prepare] = [HelperStatus(state: .working, action: .prepare, message: "Making the system files.", progress: 0.6),
                                    HelperStatus(state: .done, action: .prepare)]
        let end = await installer.resume("0.3.0") { helper.steps.append($0) }
        XCTAssertEqual(end, .ready)
        XCTAssertEqual(helper.steps, [.making("Making the system files.", 0.5), .making("Making the system files.", 0.6)])
    }

    func testAGraphicsCardIsTriedAgainOnlyWhenTheHelperSaysSo() async throws {
        let helper = try Helper(), installer = helper.installer(Feed())
        helper.answers[.retryGraphics] = [HelperStatus(state: .failed, action: .retryGraphics), HelperStatus(state: .done, action: .retryGraphics)]
        let first = await installer.retryGraphics(), second = await installer.retryGraphics()
        XCTAssertFalse(first)
        XCTAssertTrue(second)
        XCTAssertEqual(helper.requests.map(\.action), [.retryGraphics, .retryGraphics])
    }

    func testAPCSwitchedOffInTheMiddleDoesNotWaitForever() async throws {
        let helper = try Helper(), installer = helper.installer(Feed())
        helper.begun = "0.3.0"
        try helper.status(#"{"state":"working","action":"prepare","version":"0.3.0","progress":0.5,"at":"1970-01-12T13:46:00Z"}"#)
        let before = helper.time
        let end = await installer.resume("0.3.0") { _ in }
        XCTAssertEqual(end, .paused)
        XCTAssertLessThan(helper.time.timeIntervalSince(before), 120)
    }
}
