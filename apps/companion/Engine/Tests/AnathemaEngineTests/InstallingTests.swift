import CryptoKit
import XCTest
import AnathemaKit
@testable import AnathemaEngine

/// What the app asks the root helper to do, against a made up helper that answers in status.json.
final class InstallingTests: XCTestCase {
    private final class Box: @unchecked Sendable {
        var requests: [HelperRequest] = []
        var staged: [String] = []
        var steps: [InstallStep] = []
    }

    private var root: URL!
    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("installing-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root.appendingPathComponent("requests"), withIntermediateDirectories: true)
        try Data("plist".utf8).write(to: root.appendingPathComponent("daemon.plist"))
        try Data("helper".utf8).write(to: root.appendingPathComponent("helper"))
    }
    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    private var paths: HelperPaths {
        HelperPaths(requests: root.appendingPathComponent("requests"), status: root.appendingPathComponent("status.json"),
                    installJSON: root.appendingPathComponent("install.json"), preinstalledDaemon: root.appendingPathComponent("daemon.plist"))
    }

    private func installer(_ feed: Feed, _ box: Box, answer: HelperState, message: String = "") -> PCInstaller {
        let requests = paths.requests
        let channel = HelperChannel(paths: paths, sleep: { _ in }) { action, at in
            for name in (try? FileManager.default.contentsOfDirectory(atPath: requests.path)) ?? [] where name.hasSuffix(".json") {
                let file = requests.appendingPathComponent(name)
                guard let request = try? JSONDecoder().decode(HelperRequest.self, from: Data(contentsOf: file)) else { continue }
                box.requests.append(request)
                if let dir = request.staged { box.staged = (try? FileManager.default.contentsOfDirectory(atPath: dir))?.sorted() ?? [] }
                try? FileManager.default.removeItem(at: file)
            }
            return HelperStatus(state: answer, action: action, message: message, at: at.addingTimeInterval(1))
        }
        var installer = PCInstaller(updates: feed.updates, channel: channel, helper: root.appendingPathComponent("helper"),
                                    cache: root.appendingPathComponent("cache"))
        installer.olderDaemon = root.appendingPathComponent("older.plist")
        return installer
    }

    func testAnAppUpdateIsStagedWithTheWithdrawnListAndHandedOver() async throws {
        let feed = Feed(), box = Box()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        let end = await installer(feed, box, answer: .relaunch).install(.app, installed: "0.2.0") { box.steps.append($0) }
        XCTAssertEqual(end, .relaunch)
        XCTAssertEqual(box.requests.map(\.action), [.applyApp])
        XCTAssertEqual(box.staged, ["Anathema.app.tar", "manifest.json", "manifest.json.sig", "revoked.json", "revoked.json.sig"])
        XCTAssertTrue(box.steps.contains { if case .downloading = $0 { true } else { false } })
    }

    func testASystemUpdateEndsInARestart() async throws {
        let feed = Feed(), box = Box()
        try feed.release("system-update-v0.3.1", version: "0.3.1")
        let end = await installer(feed, box, answer: .done).install(.system, installed: "0.2.0") { _ in }
        XCTAssertEqual(end, .restart)
        XCTAssertEqual(box.requests.map(\.action), [.apply])
    }

    func testAWithdrawnUpdateIsNeverHandedOver() async throws {
        let feed = Feed(), box = Box()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        feed.withdrawn.app = ["0.3.0"]
        let end = await installer(feed, box, answer: .relaunch).install(.app, installed: "0.2.0") { _ in }
        guard case .failed = end else { return XCTFail("\(end)") }
        XCTAssertTrue(box.requests.isEmpty)
    }

    func testTheHelpersOwnReasonIsShownAndNothingElseIsClaimed() async throws {
        let feed = Feed(), box = Box()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        let end = await installer(feed, box, answer: .failed, message: "There is not enough room.").install(.app, installed: "0.2.0") { _ in }
        XCTAssertEqual(end, .failed(InstallProblem("There is not enough room.", details: "state: failed\nThere is not enough room.")))
    }

    func testUndoAsksForARollbackAndARestart() async {
        let box = Box()
        let end = await installer(Feed(), box, answer: .rolledBack).undo { _ in }
        XCTAssertEqual(end, .restart)
        XCTAssertEqual(box.requests.map(\.action), [.rollback])
    }

    func testWithoutTheHelperNothingIsOfferedOrAsked() async throws {
        let feed = Feed(), box = Box()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        var none = installer(feed, box, answer: .relaunch)
        XCTAssertTrue(none.ready)
        none.helper = root.appendingPathComponent("not-there")
        XCTAssertFalse(none.ready)
        let end = await none.install(.app, installed: "0.2.0") { _ in }
        guard case .failed = end else { return XCTFail("\(end)") }
        XCTAssertTrue(box.requests.isEmpty)
    }

    func testTheHelpersJobIsFoundInEitherPlace() throws {
        let installer = installer(Feed(), Box(), answer: .idle)
        try FileManager.default.moveItem(at: paths.preinstalledDaemon, to: installer.olderDaemon)
        XCTAssertTrue(installer.ready, "installed by 0.1.3 or before")
        try FileManager.default.removeItem(at: installer.olderDaemon)
        XCTAssertFalse(installer.ready)
    }

    func testSomeoneWhoIsNoAdministratorIsToldBefore() throws {
        try XCTSkipIf(getuid() == 0, "root may write anywhere")
        let installer = installer(Feed(), Box(), answer: .idle)
        XCTAssertFalse(installer.needsAdministrator)
        let fm = FileManager.default
        try fm.setAttributes([.posixPermissions: 0o555], ofItemAtPath: paths.requests.path)
        XCTAssertTrue(installer.needsAdministrator)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: paths.requests.path)
        try fm.removeItem(at: paths.requests)
        XCTAssertFalse(installer.needsAdministrator, "a missing folder is another problem")
    }

    func testAFullDriveIsNamedWithWhatItTakes() async throws {
        let feed = Feed(), box = Box()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        var full = installer(feed, box, answer: .relaunch)
        full.freeSpace = { _ in 1000 }
        let end = await full.install(.app, installed: "0.2.0") { _ in }
        guard case .failed(let why) = end else { return XCTFail("\(end)") }
        XCTAssertTrue(why.message.hasPrefix("There isn't enough free space on this PC for the update, so nothing was installed. Free up at least 50"), why.message)
        XCTAssertTrue(box.requests.isEmpty)
        let helper = await installer(feed, box, answer: .failed, message: "No space left on device (os error 28)").install(.app, installed: "0.2.0") { _ in }
        guard case .failed(let why) = helper else { return XCTFail("\(helper)") }
        XCTAssertTrue(why.message.hasPrefix("There isn't enough free space"), why.message)
    }

    func testAStartThatWentBackByItselfIsExplained() throws {
        let installer = installer(Feed(), Box(), answer: .idle)
        let boot = Date(timeIntervalSince1970: 1_000_000), at = "2026-12-27T00:00:00Z"
        func said(_ state: String, _ action: String, _ message: String) throws -> LastResult? {
            try Data(#"{"state":"\#(state)","action":"\#(action)","version":"0.3.1","message":"\#(message)","at":"\#(at)"}"#.utf8).write(to: paths.status)
            return installer.lastResult(since: boot)
        }
        let loader = "Update 0.3.1 did not start, so Anathema went back to 0.3.0."
        XCTAssertEqual(try said("rolled-back", "rollback", loader), .note(loader, id: at), "not \"Restart to finish\"")
        try Data(#"{"format":1,"system":"0.3.0","components":{}}"#.utf8).write(to: paths.installJSON)
        XCTAssertEqual(try said("rolled-back", "rollback", loader),
                       .note("The last update did not start, so Anathema went back to version 0.3.0. Your files were not touched.", id: at))
        for text in ["Anathema started without the new drivers.", "Installing the update was interrupted, so nothing was changed. You can install it again."] {
            XCTAssertEqual(try said("rolled-back", "rollback", text), .note(text, id: at))
        }
        let unfinished = "Your disk is almost full, so update 0.3.1 is not finished yet."
        XCTAssertEqual(try said("failed", "apply", unfinished), .note(unfinished, id: at))
        XCTAssertTrue(installer.waitsForRoom)
        _ = try said("failed", "apply", "The files could not be copied.")
        XCTAssertFalse(installer.waitsForRoom)
        XCTAssertNil(try said("failed", "apply", "The files could not be copied."), "that was said when it was clicked")
        XCTAssertEqual(try said("failed", "apply-app", ""), .note("The app was not updated.", id: at))
        XCTAssertEqual(try said("rolled-back", "rollback", "Went back to version 0.3.0. Restart to use it."), .restartWaiting)
        XCTAssertNil(try said("done", "prepare", ""))
    }

    func testWhatHappenedWhileNobodyWasLooking() throws {
        let installer = installer(Feed(), Box(), answer: .idle)
        let boot = Date(timeIntervalSince1970: 1_000_000)
        func status(_ text: String) throws { try Data(text.utf8).write(to: paths.status) }
        XCTAssertNil(installer.lastResult(since: boot))
        try status(#"{"state":"done","action":"apply","version":"0.3.1","message":"","at":"2026-12-27T00:00:00Z"}"#)
        XCTAssertEqual(installer.lastResult(since: boot), .restartWaiting)
        XCTAssertNil(installer.lastResult(since: .distantFuture), "it has restarted since")
        try status(#"{"state":"failed","action":"apply-app","version":"0.3.1","message":"The new version of the app did not start, so the previous one was put back.","at":"2026-12-27T00:00:00Z"}"#)
        XCTAssertEqual(installer.lastResult(since: boot),
                       .note("The new version of the app did not start, so the previous one was put back.", id: "2026-12-27T00:00:00Z"))
    }

    func testUndoIsOfferedOnlyWhenAnEarlierSystemIsKept() throws {
        let installer = installer(Feed(), Box(), answer: .idle)
        XCTAssertNil(installer.earlier)
        try Data(#"{"format":1,"system":"0.3.1","components":{},"previous":{"system":"0.3.0","components":{}}}"#.utf8).write(to: paths.installJSON)
        XCTAssertEqual(installer.earlier, "0.3.0")
        XCTAssertFalse(installer.earlierHasOwnPasswords)
        try Data(#"{"format":1,"system":"0.3.1","components":{},"previous":{"system":"0.3.0","components":{},"keychain":true}}"#.utf8).write(to: paths.installJSON)
        XCTAssertTrue(installer.earlierHasOwnPasswords)
    }
}
