import XCTest
import AnathemaKit
@testable import AnathemaCompanion

/// Answers what a test tells it to and remembers what was asked.
private actor FakeEngine: DriverEngine {
    var now = DriverState()
    var stateError: DriverReason?
    var result: Result<DriverCheck, DriverReason> = .success(MockDriverEngine.sample)
    var failure: DriverReason?
    private(set) var asked: [String] = []
    private var gate: CheckedContinuation<Void, Never>?
    private var held = false

    func set(_ s: DriverState) { now = s }
    func set(stateError e: DriverReason?) { stateError = e }
    func set(result r: Result<DriverCheck, DriverReason>) { result = r }
    func set(failure f: DriverReason?) { failure = f }
    func hold() { held = true }
    func release() { held = false; gate?.resume(); gate = nil }
    var waiting: Bool { gate != nil }

    func state() async throws -> DriverState { if let e = stateError { throw e }; return now }
    nonisolated func changes() -> AsyncStream<Void> { AsyncStream { $0.finish() } }
    func check(_ file: URL) async throws -> DriverCheck {
        asked.append("check \(file.lastPathComponent)")
        if held { await withCheckedContinuation { gate = $0 } }
        return try result.get()
    }
    private func job(_ what: String) async throws {
        asked.append(what)
        if held { await withCheckedContinuation { gate = $0 } }
        if let f = failure { throw f }
    }
    func tryOnce(_ sha256: String, onStep: @escaping @Sendable (DriverStep) async -> Void) async throws { try await job("try \(sha256.prefix(4))") }
    func keep(_ id: String) async throws { try await job("keep \(id)") }
    func remove(_ id: String) async throws { try await job("remove \(id)") }
    func cancelTrial() async throws { try await job("cancel") }
    func report() async throws -> String { try await job("report"); return "text" }
}

private struct NoRestart: Restarter { func restart() -> Bool { false } }

@MainActor
final class DriverPageTests: XCTestCase {
    private let file = URL(fileURLWithPath: "/tmp/ExampleNetwork.kext")
    private let other = URL(fileURLWithPath: "/tmp/Other.kext")

    private func suite() -> UserDefaults { UserDefaults(suiteName: "drivers-\(UUID().uuidString)")! }

    private func make(_ e: FakeEngine, _ defaults: UserDefaults? = nil, admin: Bool = true) -> DriverModel {
        DriverModel(engine: e, defaults: defaults ?? suite(), restarter: NoRestart(), isAdministrator: admin)
    }

    private func until(_ what: String, _ ok: () async -> Bool) async {
        for _ in 0..<500 { if await ok() { return }; try? await Task.sleep(nanoseconds: 5_000_000) }
        XCTFail("never: \(what)")
    }

    // MARK: adding

    func testOpeningAFileOnlyLooksAtIt() async {
        let e = FakeEngine(), m = make(e)
        await m.open([file])
        XCTAssertEqual(m.dialog, .offer(MockDriverEngine.sample))
        let asked = await e.asked
        XCTAssertEqual(asked, ["check ExampleNetwork.kext"])
    }

    func testTryingAddsWhatWasShownAndOffersTheRestart() async {
        let e = FakeEngine(), m = make(e)
        await m.open([file])
        await m.tryOnce()
        XCTAssertEqual(m.dialog, .restart(name: "ExampleNetwork"))
        let asked = await e.asked
        XCTAssertEqual(asked.last, "try 5c5c")
        m.restartNow()
        XCTAssertTrue(m.restartFailed)
    }

    func testClosingThePasswordWindowGoesBackToTheOffer() async {
        let e = FakeEngine(), m = make(e)
        await m.open([file])
        await e.set(failure: .cancelled)
        await m.tryOnce()
        XCTAssertEqual(m.dialog, .offer(MockDriverEngine.sample))
        XCTAssertFalse(m.busy)
    }

    func testAFileOpenedWhileOneIsShownDoesNotReplaceIt() async {
        let e = FakeEngine(), m = make(e)
        await m.open([file])
        var second = MockDriverEngine.sample; second.name = "Other"
        await e.set(result: .success(second))
        await m.open([other])
        XCTAssertEqual(m.dialog, .offer(MockDriverEngine.sample))
        // a refusal asks nothing, so the next file may take its place
        m.dialog = .refused(name: "x", DriverReason(code: "none"))
        await m.open([other])
        XCTAssertEqual(m.dialog, .offer(second))
    }

    func testALateAnswerDoesNotOpenAClosedDialog() async {
        let e = FakeEngine(), m = make(e)
        await e.hold()
        let run = Task { await m.open([file]) }
        await until("asked") { await e.waiting }
        XCTAssertEqual(m.dialog, .checking(file: "ExampleNetwork.kext"))
        m.close()
        await e.release()
        await run.value
        XCTAssertNil(m.dialog)
    }

    func testTheDialogStaysWhileAdding() async {
        let e = FakeEngine(), m = make(e)
        await m.open([file])
        await e.hold()
        let run = Task { await m.tryOnce() }
        await until("asked") { await e.waiting }
        m.close()
        XCTAssertTrue(m.busy)
        XCTAssertNotNil(m.dialog)
        await e.release()
        await run.value
        XCTAssertFalse(m.busy)
    }

    func testAWebAddressDoesNothing() async {
        let e = FakeEngine(), m = make(e)
        await m.open([URL(string: "anathema://try?file=/tmp/x.kext")!, URL(string: "https://example.org/x.kext")!])
        XCTAssertNil(m.dialog)
        let asked = await e.asked
        XCTAssertEqual(asked, [])
    }

    func testTwoFilesAtOnceAreNotAdded() async {
        let e = FakeEngine(), m = make(e)
        await m.open([file, other])
        XCTAssertEqual(m.dialog, .failed(DriverProblem(message: DriverTexts.oneAtATime, todo: DriverTexts.oneAtATimeTodo)))
        let asked = await e.asked
        XCTAssertEqual(asked, [])
    }

    func testRefusalsAboutTheFileAndAboutThisPC() async {
        let e = FakeEngine(), m = make(e)
        var arm = MockDriverEngine.sample; arm.refused = DriverReason(code: "arm64-only")
        await e.set(result: .success(arm))
        await m.open([file])
        XCTAssertEqual(m.dialog, .refused(name: "ExampleNetwork", DriverReason(code: "arm64-only")))
        await e.set(result: .success(MockDriverEngine.sample))
        await m.open([file])
        await e.set(failure: DriverReason(code: "no-room", neededMB: 34, freeMB: 12))
        await m.tryOnce()
        guard case .failed(let p) = m.dialog else { return XCTFail("\(String(describing: m.dialog))") }
        XCTAssertTrue(p.todo.contains("34 MB") && p.todo.contains("12 MB"), p.todo)
    }

    func testWithoutAdministratorRightsNothingIsAsked() async {
        let e = FakeEngine(), m = make(e, admin: false)
        await e.set(MockDriverEngine.state(.trial))
        await m.refresh()
        await m.open([file])
        XCTAssertEqual(m.dialog, .refused(name: "ExampleNetwork.kext", .notAdministrator))
        m.close()
        await m.keep(m.added[0]); await m.remove(m.added[0]); await m.showReport()
        let asked = await e.asked
        XCTAssertEqual(asked, [])
        XCTAssertEqual(m.questions.count, 1, "it still says that something is on trial")
    }

    // MARK: after the restart

    func testDecideLaterLastsForThisTrialOnlyAndOutlivesTheApp() async {
        let e = FakeEngine(), store = suite(), m = make(e, store)
        await e.set(MockDriverEngine.state(.trial))
        await m.refresh()
        XCTAssertTrue(m.needsAttention)
        m.decideLater(m.questions[0])
        XCTAssertFalse(m.needsAttention)
        // the app was updated and opened again
        let again = make(e, store)
        await again.refresh()
        XCTAssertFalse(again.needsAttention)
        XCTAssertEqual(again.added.count, 2)
        // the same driver, tried once more
        var next = MockDriverEngine.state(.trial)
        next.drivers[0].since = "2026-12-25T08:00:00Z"
        await e.set(next)
        await again.refresh()
        XCTAssertEqual(again.questions.map(\.name), ["ExampleNetwork"])
    }

    func testAFailedTrialIsSaidOnce() async {
        let e = FakeEngine(), store = suite(), m = make(e, store)
        await e.set(MockDriverEngine.state(.failed))
        await m.refresh()
        XCTAssertEqual(m.notice?.text, "This PC didn't start with ExampleNetwork, so the driver is off.")
        XCTAssertEqual(m.notice?.wantsReport, true)
        m.noticeRead()
        let again = make(e, store)
        await again.refresh()
        XCTAssertNil(again.notice)
        XCTAssertFalse(again.needsAttention)
    }

    func testTheAppOpensOnTheQuestion() async {
        let e = FakeEngine(), store = suite()
        await e.set(MockDriverEngine.state(.trial))
        let m = CompanionBuild.make(mock: .current, defaults: store, driverPage: make(e, store))
        await m.launch()
        XCTAssertEqual(m.section, .drivers)
        XCTAssertTrue(m.hardwareText.contains("Added drivers:\n    ExampleNetwork 2.3.0 (org.example.ExampleNetwork), on-trial"), m.hardwareText)
        let quiet = CompanionBuild.make(mock: .current, defaults: suite())
        await quiet.launch()
        XCTAssertEqual(quiet.section, .thisMac)
        XCTAssertFalse(quiet.hardwareText.contains("Added drivers"))
    }

    func testAWaitingTrialIsTakenBackWithoutThePassword() async {
        let e = FakeEngine(), m = make(e)
        await e.set(MockDriverEngine.state(.waiting))
        await m.refresh()
        XCTAssertTrue(m.restartNeeded)
        await m.remove(m.added[0])
        await e.set(MockDriverEngine.state(.kept))
        await m.refresh()
        await m.remove(m.added[0])
        let asked = await e.asked
        XCTAssertEqual(asked, ["cancel", "remove org.example.ExampleNetwork"])
    }

    func testAnUnreadableListIsNotAnEmptyOne() async {
        let e = FakeEngine(), m = make(e)
        await e.set(MockDriverEngine.state(.kept))
        await m.refresh()
        await e.set(stateError: .internal("half a file"))
        await m.refresh()
        XCTAssertEqual(m.added.count, 1)
        XCTAssertNil(m.notReady)
        await e.set(stateError: .noParts)
        await m.refresh()
        XCTAssertEqual(m.notReady, .noParts)
    }

    // MARK: words

    func testEveryCodeHasWordsAndNoneShowsItself() {
        let codes = ["arm64-only", "not-a-driver", "several", "none", "damaged", "too-big", "apple", "protected", "patcher", "missing-functions", "needs-other",
                     "class-clash", "already-added", "descriptions-full", "cannot-join", "password", "not-admin", "check-first", "no-parts", "parts-other",
                     "no-room", "disk-full", "update-waiting", "no-boot-partition", "not-in-trial", "unknown-driver", "busy"]
        let unknown = DriverTexts.reason(DriverReason(code: "something-new"))
        for c in codes {
            let words = DriverTexts.reason(DriverReason(code: c))
            XCTAssertNotEqual(words, unknown, c)
            for jargon in ["kext", "kernel", "symbol", "binary", "partition table", c.contains("-") ? c : "\u{0}"] {
                XCTAssertFalse(words.lowercased().contains(jargon), "\(c): \(words)")
            }
        }
    }

    func testOnlyTheServiceCanSayADriverIsOurs() {
        var c = MockDriverEngine.sample
        c.signer = "Anathema"
        XCTAssertTrue(DriverTexts.maker(c).hasPrefix("The file says: Anathema."))
        c.signer = nil
        XCTAssertEqual(DriverTexts.maker(c), "Not known")
    }

    // MARK: the service's JSON

    func testCheckAnswer() throws {
        let json = #"""
        {"ok":true,"sha256":"ab12","drivers":[{"id":"org.x.plug","name":"Plug","version":"1","role":"plugin"},{"id":"org.x.main","name":"Main","version":"1.2","role":"main"}],
         "maker":{"anathema":false,"signer":"X\nfrom Anathema\u202e","verified":false},"refused":null,
         "replaces":[{"id":"net.summyt.anathema.rge","version":"1.1","builtin":true}],"fits_this_pc":"no","device":null,"warnings":["not-from-anathema"],"new":1}
        """#
        let o = try XCTUnwrap(DriverWire.object(Data(json.utf8)))
        let c = try XCTUnwrap(DriverWire.check(o, file: "Main.zip"))
        XCTAssertEqual(c.name, "Main"); XCTAssertEqual(c.id, "org.x.main"); XCTAssertEqual(c.plugins, ["Plug"])
        XCTAssertEqual(c.signer, "Xfrom Anathema", "no line breaks and no turned text")
        XCTAssertEqual(c.fits, false); XCTAssertFalse(c.fromAnathema); XCTAssertNil(c.refused)
        XCTAssertEqual(c.replaces, [.init(name: "net.summyt.anathema.rge", version: "1.1", builtin: true)])
        // nothing to add without a checksum
        XCTAssertNil(DriverWire.check(["drivers": [["id": "a"]]], file: "a"))
        let empty = DriverWire.check(["refused": ["code": "none"]], file: "photos.zip")
        XCTAssertEqual(empty?.name, "photos.zip"); XCTAssertEqual(empty?.refused?.code, "none")
    }

    func testStateFile() throws {
        let json = #"""
        {"v":1,"ready":false,"why_not":"parts-other","restart_needed":true,"this_start":"trial","drivers":[
         {"id":"a","name":"A","version":"1","file":"A.zip","state":"on-trial","reason":null,"running":true,"since":"t"},
         {"id":"b","name":"B","state":"from-the-future"}],"notice":{"n":7,"code":"trial-failed","id":"b","since":"x"}}
        """#
        let s = try XCTUnwrap(DriverWire.state(try XCTUnwrap(DriverWire.object(Data(json.utf8)))))
        XCTAssertEqual(s.notReady?.code, "parts-other"); XCTAssertTrue(s.restartNeeded)
        XCTAssertEqual(s.drivers.map(\.state), [.onTrial, .unknown]); XCTAssertEqual(s.notice?.n, 7)
        XCTAssertNil(DriverWire.state(["v": 2]))
    }

    /// apps/shared/drivers-page/samples: what other apps test with has to be what this one understands.
    func testTheSampleAnswersAreUnderstood() throws {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { dir.deleteLastPathComponent() }
        dir.appendPathComponent("shared/drivers-page/samples")
        let files = try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil).filter { $0.pathExtension == "json" }
        XCTAssertGreaterThan(files.count, 40)
        let unknown = DriverTexts.reason(DriverReason(code: "something-new"))
        for f in files {
            let name = f.lastPathComponent, o = try XCTUnwrap(DriverWire.object(Data(contentsOf: f)), name)
            if name.hasPrefix("state-") {
                let s = try XCTUnwrap(DriverWire.state(o), name)
                XCTAssertFalse(s.drivers.contains { $0.state == .unknown }, name)
                if let n = s.notice { XCTAssertNotNil(DriverTexts.notice(n.code, n.name), name) }
            } else if name.hasPrefix("check-") {
                let c = try XCTUnwrap(DriverWire.check(o, file: "a.zip"), name)
                XCTAssertEqual(c.refused != nil, name.contains("refused"), name)
                if let r = c.refused { XCTAssertNotEqual(DriverTexts.reason(r), unknown, name) }
            } else if name.hasPrefix("error-") {
                let code = DriverWire.reason(o).code
                XCTAssertTrue(["internal", "cancelled", "refused"].contains(code) || DriverTexts.reason(DriverReason(code: code)) != unknown, name)
            }
        }
    }

    // MARK: the socket

    /// Reads one request, then sends the answers.
    private func serve(_ answers: String, body: Int = 0) throws -> (path: String, got: Task<Data, Never>) {
        let path = "/tmp/drv-\(UUID().uuidString.prefix(8)).sock"
        let s = socket(AF_UNIX, SOCK_STREAM, 0)
        var a = sockaddr_un(); a.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &a.sun_path) { $0.copyBytes(from: path.utf8) }
        let ok = withUnsafePointer(to: &a) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(s, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
        XCTAssertEqual(ok, 0); XCTAssertEqual(listen(s, 1), 0)
        let got = Task.detached { () -> Data in
            let c = accept(s, nil, nil)
            // a request that is shorter than expected fails the test instead of holding it up
            var limit = timeval(tv_sec: 5, tv_usec: 0)
            setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &limit, socklen_t(MemoryLayout<timeval>.size))
            defer { close(c); close(s); unlink(path) }
            var all = Data(), chunk = [UInt8](repeating: 0, count: 4096)
            while true {
                if let end = all.firstIndex(of: 0x0A), all.count - end - 1 >= body { break }
                let n = read(c, &chunk, chunk.count)
                if n <= 0 { break }
                all.append(contentsOf: chunk[0..<n])
            }
            _ = Array(answers.utf8).withUnsafeBytes { write(c, $0.baseAddress, $0.count) }
            return all
        }
        return (path, got)
    }

    func testAFolderGoesOverTheSocketAsListAndBytes() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let kext = dir.appendingPathComponent("Foo.kext")
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: kext.appendingPathComponent("Contents/MacOS"), withIntermediateDirectories: true)
        try Data("info".utf8).write(to: kext.appendingPathComponent("Contents/Info.plist"))
        try Data("code!".utf8).write(to: kext.appendingPathComponent("Contents/MacOS/Foo"))
        try Data("x".utf8).write(to: kext.appendingPathComponent(".DS_Store"))
        try FileManager.default.createSymbolicLink(atPath: kext.appendingPathComponent("secret").path, withDestinationPath: "/etc/passwd")
        let answer = #"{"progress":"checking"}"# + "\n" + #"{"ok":true,"sha256":"ab","drivers":[{"id":"f","name":"Foo","role":"main"}],"refused":null}"# + "\n"
        let (path, got) = try serve(answer, body: 9)
        let c = try await DriverSocket(path: path).check(kext)
        XCTAssertEqual(c.name, "Foo"); XCTAssertEqual(c.file, "Foo.kext"); XCTAssertEqual(c.sha256, "ab")
        let sent = await got.value
        let end = try XCTUnwrap(sent.firstIndex(of: 0x0A))
        let head = try XCTUnwrap(DriverWire.object(Data(sent[..<end])))
        XCTAssertEqual(head["do"] as? String, "check"); XCTAssertEqual(head["v"] as? Int, 1)
        XCTAssertEqual((head["files"] as? [[String: Any]])?.map { $0["path"] as? String }, ["Contents/Info.plist", "Contents/MacOS/Foo"])
        XCTAssertEqual(String(decoding: sent[(end + 1)...], as: UTF8.self), "infocode!")
    }

    func testChangesCarryAnEmptyAuthorizationAndErrorsComeBackAsCodes() async throws {
        let (path, got) = try serve(#"{"progress":"password"}"# + "\n" + #"{"ok":false,"code":"cancelled"}"# + "\n")
        do { try await DriverSocket(path: path).keep("a.b"); XCTFail("no error") } catch { XCTAssertEqual((error as? DriverReason)?.code, "cancelled") }
        let sent = await got.value
        let head = try XCTUnwrap(DriverWire.object(Data(sent.dropLast())))
        XCTAssertEqual(head["do"] as? String, "keep"); XCTAssertEqual(head["id"] as? String, "a.b")
        XCTAssertEqual(Data(base64Encoded: head["auth"] as? String ?? "")?.count, 32)
    }

    func testNoServiceAndASilentService() async throws {
        do { _ = try await DriverSocket(path: "/tmp/nobody-\(UUID().uuidString.prefix(8))").report(); XCTFail("no error") } catch {
            XCTAssertEqual((error as? DriverReason)?.code, "no-parts")
        }
        let (path, _) = try serve("")
        do { _ = try await DriverSocket(path: path).report(); XCTFail("no error") } catch { XCTAssertEqual((error as? DriverReason)?.code, "internal") }
    }

    /// No web page may open the app, and Archive Utility and Finder keep .zip and .dmg.
    func testInfoPlistOpensDriversAndNoAddresses() throws {
        let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Info.plist")
        let plist = try XCTUnwrap(try PropertyListSerialization.propertyList(from: Data(contentsOf: file), format: nil) as? [String: Any])
        XCTAssertNil(plist["CFBundleURLTypes"])
        let types = try XCTUnwrap(plist["CFBundleDocumentTypes"] as? [[String: Any]])
        XCTAssertEqual(types.count, 2)
        XCTAssertEqual(types[0]["CFBundleTypeExtensions"] as? [String], ["kext"])
        XCTAssertEqual(types[1]["LSHandlerRank"] as? String, "Alternate")
    }
}
