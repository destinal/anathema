import AnathemaEngine
import AnathemaKit
import Foundation
import Testing

/// The driver service's answers, as samples. These tests say how the app reads them, not that anything was tried for real.
private let samples = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "Samples")
private func sample(_ name: String) throws -> Data { try Data(contentsOf: samples.appending(path: name)) }
private func names(_ prefix: String) throws -> [String] {
    try FileManager.default.contentsOfDirectory(atPath: samples.path).filter { $0.hasPrefix(prefix) }.sorted()
}

/// Stands in for the service: one connection, keeps what it was sent, answers with these bytes.
nonisolated private final class FakeService: @unchecked Sendable {
    /// `closes`: hangs up without a word. `silent`: never takes the connection. `refuses`: the socket is there, nobody listens.
    /// `holds`: says its answer and stays on the line until `letGo`.
    enum Health { case well, closes, silent, refuses, holds }
    private let held = DispatchSemaphore(value: 0)
    func letGo() { held.signal() }
    let path = "/tmp/anathema-test-\(UInt32.random(in: 0...UInt32.max)).sock"
    private let fd: Int32
    private let lock = NSLock()
    private var got = Data()
    var received: Data { lock.withLock { got } }
    private var state = Health.well
    var health: Health {
        get { lock.withLock { state } }
        set { lock.withLock { state = newValue } }
    }

    /// `expect` bytes are read after the first line before it answers. A nil answer waits for the other side to hang up.
    /// The question whether it is there is answered on its own connection and not kept.
    init(answer: Data?, expect: Int = 0, health: Health = .well) {
        state = health
        fd = socket(AF_UNIX, SOCK_STREAM, 0)
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let name = Array(path.utf8)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: name) }
        _ = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
        if health == .refuses { return }
        listen(fd, 8)
        if health == .silent { return }
        let server = fd
        Thread.detachNewThread { [self] in
            while true {
                let client = accept(server, nil, nil)
                guard client >= 0 else { return }
                let over = serve(client, answer: answer, expect: expect)
                close(client)
                if over { return }
            }
        }
    }

    /// True after the one request it is there for.
    private func serve(_ client: Int32, answer: Data?, expect: Int) -> Bool {
        var chunk = [UInt8](repeating: 0, count: 4096)
        var have = Data()
        func read() -> Bool {
            let n = recv(client, &chunk, chunk.count, 0)
            if n > 0 { have.append(contentsOf: chunk[0..<n]) }
            return n > 0
        }
        func say(_ data: Data) { _ = data.withUnsafeBytes { Darwin.send(client, $0.baseAddress, $0.count, 0) } }
        while !have.contains(0x0A), read() {}
        if health == .closes { return false }
        if String(decoding: have, as: UTF8.self).contains(#""do":"hello""#) {
            say(Data((#"{"v":1,"ok":false,"code":"bad-request","detail":"unknown request hello"}"# + "\n").utf8))
            return false
        }
        while true {
            lock.withLock { got = have }
            if let end = have.firstIndex(of: 0x0A), have.count - (end + 1) >= expect, answer != nil { break }
            if !read() { break }
        }
        if let answer { say(answer) }
        if health == .holds { held.wait() }
        return true
    }

    var service: DriverService { DriverService(socketPath: path, stateFile: URL(filePath: "/nowhere/state.json")) }
    deinit { close(fd); unlink(path) }
}

nonisolated private final class Steps: @unchecked Sendable {
    private let lock = NSLock()
    private var all: [String] = []
    func add(_ step: String) { lock.withLock { all.append(step) } }
    var seen: [String] { lock.withLock { all } }
}

@MainActor struct DriverServiceTests {
    private func source(_ service: DriverService = DriverService(socketPath: "/nowhere", stateFile: URL(filePath: "/nowhere/state.json"))) -> RealSource {
        let real = RealSource(defaults: UserDefaults(suiteName: "drivers-\(UUID().uuidString)")!, drivers: service) { _, _ in UpdateAnswer() }
        return real
    }

    @Test func everySampleIsCovered() throws {
        let all = try FileManager.default.contentsOfDirectory(atPath: samples.path)
        let covered = try names("state-") + names("check-") + names("error-") + ["report-ok.json", "try-ok.json", "try-whole-answer.jsonl"]
        #expect(all.count == 55 && Set(all) == Set(covered))
    }

    @Test func everyStateSample() throws {
        let real = source()
        let expected: [String: [AddedDriver.State]] = [
            "state-kept.json": [.kept], "state-none.json": [], "state-off-after-update.json": [.offAfterUpdate],
            "state-off-after-update-not-ready.json": [.offAfterUpdate], "state-off-bad-starts.json": [.leftOut],
            "state-on-trial-and-kept.json": [.trying, .kept], "state-on-trial.json": [.trying], "state-rejoined.json": [.kept],
            "state-removing.json": [.leaving], "state-set-aside.json": [.setAside], "state-set-aside-two.json": [.setAside, .setAside], "state-trial-failed.json": [.trialFailed], "state-trial-over.json": [.trialOver],
            "state-waiting.json": [.waiting],
        ]
        for name in try names("state-") {
            let state = try #require(DriverState.parse(sample(name)), "\(name)")
            var facts = PCFacts()
            real.apply(state, to: &facts)
            if let kinds = expected[name] { #expect(facts.addedDrivers.map(\.state) == kinds, "\(name)") }
            #expect((facts.driversNotReady == nil) == state.ready, "\(name)")
            for driver in facts.addedDrivers {
                #expect(!driver.about.isEmpty && !driver.about.contains("-"), "\(name): \(driver.about)")
                if driver.state.isOff { #expect(driver.about.hasPrefix("Off") || driver.about.hasPrefix("Left out"), "\(name)") }
                #expect(driver.file.madeBy == "The file says: Example Drivers", "\(name)")
            }
        }
    }

    @Test func aNoticeIsSaidOnce() throws {
        let real = source()
        let state = try #require(DriverState.parse(sample("state-rejoined.json")))
        var facts = PCFacts()
        real.apply(state, to: &facts)
        #expect(facts.driverNotice?.sentence == "The drivers you added are ready for the new version. They are back after a restart.")
        #expect(facts.addedDrivers.first?.about == "On from the next restart" && facts.driverRestartNeeded)
        let model = PCModel(source: real)
        model.facts = facts
        model.readDriverNotice()
        real.apply(state, to: &model.facts)
        #expect(model.facts.driverNotice == nil)
    }

    @Test func aDriverSetAsideIsSaidAndNoTrouble() throws {
        for (name, said) in [
            ("state-set-aside.json", "Anathema now comes with its own driver in place of ExampleNetwork, so the one you added is off."),
            ("state-set-aside-two.json", "Anathema now comes with its own drivers in place of ExampleNetwork and ExampleSound, so the ones you added are off."),
        ] {
            var facts = PCFacts()
            source().apply(try #require(DriverState.parse(sample(name))), to: &facts)
            #expect(facts.driverNotice?.sentence == said, "\(name): \(facts.driverNotice?.sentence ?? "nothing")")
            for driver in facts.addedDrivers {
                #expect(driver.state.isOff && !driver.state.isTrouble)
                #expect(driver.about == "Off, because Anathema now comes with its own driver for this.")
            }
        }
        #expect(DriverNotice(n: 1, code: "off-bad-starts", name: "A", more: ["B", "C"]).sentence == "This PC had trouble starting twice, so A, B, and C are off.")
        #expect(DriverNotice(n: 1, code: "off-after-update", name: "A", more: ["B"]).sentence == "The update turned off A and B, because they don't fit the new version.")
        #expect(DriverNotice(n: 1, code: "off-after-update", name: "A").sentence == "The update turned off A, because it doesn't fit the new version.")
        #expect(DriverNotice(n: 1, code: "off-after-update", name: "A", reason: "parts-other").sentence == "The update turned off A, because it came without the files for adding drivers.")
    }

    @Test func aTrialThatWorkedOrFailedIsListedAndNotInUse() throws {
        let real = source()
        for name in ["state-trial-over.json", "state-trial-failed.json", "state-off-after-update.json"] {
            let model = PCModel(source: real)
            real.apply(try #require(DriverState.parse(sample(name))), to: &model.facts)
            #expect(model.driverOnTrial == nil && model.addedDriversListed.count == 1 && model.addedDriversListed[0].state.isOff, "\(name)")
        }
    }

    /// Added to the next start is not the same as working: a driver that didn't load must not be shown as in use.
    @Test func aDriverThatDidNotStartIsNotShownAsInUse() throws {
        func facts(_ more: String, state: String = "kept", builtin: String = "") throws -> PCFacts {
            let json = """
            {"v":1,"ready":true,"restart_needed":false,"notice":null,
             "drivers":[{"id":"org.a","name":"Mine","version":"1","file":"a.zip","state":"\(state)","running":true,\(more)}],"builtin":[\(builtin)]}
            """
            var facts = PCFacts()
            source().apply(try #require(DriverState.parse(Data(json.utf8))), to: &facts)
            return facts
        }
        let dead = try #require(try facts(#""in_use":false,"device_has":null"#).addedDrivers.first)
        #expect(dead.unused && dead.about == "On, but not in use. It may not have started, or this PC has no part for it.")
        let other = try facts(#""in_use":false,"device_has":{"id":"net.re","name":"AnathemaRE"}"#, state: "on-trial",
                              builtin: #"{"id":"net.re","name":"AnathemaRE","version":"1","in_use":false,"replaced_by":"org.a"}"#)
        #expect(other.addedDrivers.first?.unusedWhy == "AnathemaRE runs the part instead.")
        #expect(other.builtInDrivers.first?.about == "Mine replaces it, but isn't in use")
        for working in [#""in_use":true,"device_has":{"id":"org.a","name":"Mine"}"#, #""in_use":null"#] {
            let driver = try #require(try facts(working).addedDrivers.first)
            #expect(!driver.unused && driver.about.hasPrefix("On since"), "\(working)")
        }
    }

    @Test func everyCheckSample() throws {
        for name in try names("check-") {
            let check = try #require(DriverCheck.parse(sample(name)), "\(name)")
            let file = RealSource.file(from: check, fileName: "Example.kext")
            // a file that could be added carries what `try` wants back. Some refused ones have none
            #expect(!file.usable || file.sha256.count == 64, "\(name)")
            #expect(!file.madeBy.hasPrefix("from") && !file.fromAnathema, "\(name)")
            if case .refused(let why) = file.verdict {
                #expect(name == "check-refused-\(why.code).json" && !file.usable)
                #expect(DriverRefusal.sentences[why.code] != nil, "\(name) has no sentence of ours")
            } else {
                #expect(!name.hasPrefix("check-refused-"), "\(name)")
            }
        }
        let builtin = RealSource.file(from: try #require(DriverCheck.parse(sample("check-replaces-builtin.json"))), fileName: "x.kext")
        #expect(builtin.replacesBuiltIn == "AnathemaRGE" && builtin.replaces == "Anathema's own AnathemaRGE 1.2")
        #expect(RealSource.file(from: try #require(DriverCheck.parse(sample("check-cannot-tell.json"))), fileName: "x.kext").verdict == .unknown)
        let missing = RealSource.file(from: try #require(DriverCheck.parse(sample("check-refused-missing-functions.json"))), fileName: "x.kext")
        guard case .refused(let why) = missing.verdict else { Issue.record("not refused"); return }
        #expect(why.sentence == "It doesn't fit this version of macOS: 23 things it needs are missing.")
    }

    @Test func everyErrorSample() throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let general = DriverTrouble.sentence("internal")
        for name in try names("error-") {
            let fault = try decoder.decode(DriverFault.self, from: sample(name))
            #expect(name == "error-\(fault.code).json")
            guard case .failed(_, let sentence, let details) = RealSource.failed(fault) else { Issue.record("\(name)"); continue }
            #expect(!sentence.isEmpty && !(fault.code.contains("-") && sentence.contains(fault.code)) && details.hasPrefix(fault.code), "\(name): \(sentence)")
            // only these have nothing more to say than the general sentence
            if !["internal", "cancelled"].contains(fault.code) { #expect(sentence != general, "\(name)") }
        }
        #expect(DriverTrouble.sentence("something-new") == general)
        #expect(DriverTrouble.sentence("no-room", neededMB: 34, freeMB: 12).contains("34 MB, and 12 MB"))
    }

    /// anathema-driver opens the app only when the key is there (mac.rs, notice).
    @Test func theInfoPlistSaysThereIsADriversPage() throws {
        let at = URL(filePath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appending(path: "Info.plist")
        let plist = try #require(NSDictionary(contentsOf: at))
        #expect((plist["AnathemaDriversPage"] as? Int == 1) == source().driversOffered)
    }

    /// The service asks after a login: the app it opens starts on the Drivers page, also when it is there first.
    @Test func theAppOpensOnTheDriversPageForAQuestion() async throws {
        let at = FileManager.default.temporaryDirectory.appending(path: "state-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: at) }
        func write(_ state: String, session: String) throws {
            try Data("""
            {"v":1,"ready":true,"restart_needed":false,"notice":null,"session":"\(session)",
             "drivers":[{"id":"org.a","name":"Mine","version":"1","file":"a.zip","state":"\(state)","running":true}]}
            """.utf8).write(to: at, options: .atomic)
        }
        let fake = FakeService(answer: nil)
        var service = fake.service
        service.stateFile = at
        try write("on-trial", session: DriverSystem.bootSession)
        let fresh = PCModel(source: source(service))
        (fresh.source as! RealSource).readDrivers(fresh)
        (fresh.source as! RealSource).openDriversIfAsked(fresh)
        #expect(fresh.page == .drivers)
        // the service has not looked at this start yet
        try write("waiting-for-restart", session: "the start before")
        let early = PCModel(source: source(service))
        let real = early.source as! RealSource
        real.readDrivers(early)
        real.openDriversIfAsked(early)
        #expect(early.page == .yourPC)
        try write("on-trial", session: DriverSystem.bootSession)
        await until("the question") { early.page == .drivers }
        #expect(early.driverOnTrial?.state == .trying)
    }

    @Test func tryGoesThroughTheSocketWithItsSteps() async throws {
        let fake = FakeService(answer: try sample("try-whole-answer.jsonl"))
        let steps = Steps()
        let answer = try await fake.service.ask(["do": "try", "sha256": "ab"]) { steps.add($0) }
        #expect(steps.seen == ["password", "building", "writing"])
        #expect(DriverState.parse(answer: answer)?.drivers.first?.state == "waiting-for-restart")
        #expect(DriverState.parse(answer: try sample("try-ok.json"))?.drivers.count == 1)
    }

    @Test func aSecondTrySaysWhichDriverItPushedOut() async throws {
        let answer = #"{"v":1,"ok":true,"replaced_waiting":"Older","state":{"v":1,"ready":true,"restart_needed":true,"drivers":[],"notice":null}}"#
        let fake = FakeService(answer: Data((answer + "\n").utf8))
        var service = fake.service
        service.stateFile = samples.appending(path: "state-none.json")
        let real = source(service)
        let model = PCModel(source: real)
        var file = DriverFile(name: "Newer", identifier: "org.newer", version: "1", fileName: "n.zip", maker: nil, bytes: 1, verdict: .unknown)
        file.sha256 = String(repeating: "a", count: 64)
        model.tryDriver(file)
        await until("the answer") { if case .ready = model.lookingAt { true } else { false } }
        guard case .ready(let added) = model.lookingAt else { return }
        #expect(added.pushedOut == "Older")
    }

    @Test func checkSendsTheBytesAndNeverAPath() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "check-\(UUID().uuidString)")
        let kext = folder.appending(path: "Example.kext")
        try FileManager.default.createDirectory(at: kext.appending(path: "Contents/MacOS"), withIntermediateDirectories: true)
        try Data("plist".utf8).write(to: kext.appending(path: "Contents/Info.plist"))
        try Data("program".utf8).write(to: kext.appending(path: "Contents/MacOS/Example"))
        try Data("x".utf8).write(to: kext.appending(path: "Contents/.DS_Store"))
        try FileManager.default.createSymbolicLink(at: kext.appending(path: "Contents/link"), withDestinationURL: URL(filePath: "/etc/hosts"))
        defer { try? FileManager.default.removeItem(at: folder) }

        let fake = FakeService(answer: try sample("check-fits.json") + Data("\n".utf8), expect: 12)
        let file = await source(fake.service).inspect(kext)
        #expect(file.usable && file.name == "ExampleNetwork")
        let sent = fake.received
        let end = try #require(sent.firstIndex(of: 0x0A))
        let line = String(decoding: sent[..<end], as: UTF8.self)
        #expect(!line.contains(folder.lastPathComponent) && !line.contains("DS_Store") && !line.contains("link"))
        #expect(line.contains(#""do":"check""#) && line.contains(#""v":1"#) && line.contains("Contents"))
        #expect(String(decoding: sent[(end + 1)...], as: UTF8.self) == "plistprogram")
    }

    @Test func everyRequestWithBytesListsThem() async throws {
        let at = FileManager.default.temporaryDirectory.appending(path: "card-\(UUID().uuidString).ucode")
        try Data("bytes".utf8).write(to: at)
        defer { try? FileManager.default.removeItem(at: at) }
        let fake = FakeService(answer: Data(#"{"v":1,"ok":true}"#.utf8) + Data("\n".utf8), expect: 5)
        _ = try await fake.service.ask(["do": "firmware"], files: [.init(path: "card.ucode", size: 5, url: at)])
        let end = try #require(fake.received.firstIndex(of: 0x0A))
        let line = String(decoding: fake.received[..<end], as: UTF8.self)
        #expect(line.contains(#""files":[{"path":"card.ucode","size":5}]"#))
    }

    @Test func aClosedLineAndACancel() async throws {
        let closed = FakeService(answer: Data(#"{"progress":"checking"}"#.utf8))
        await #expect(throws: DriverFault.self) { _ = try await closed.service.ask(["do": "state"]) }
        let silent = FakeService(answer: nil)
        let call = DriverCall()
        let asking = Task { () -> String in
            do { _ = try await silent.service.ask(["do": "state"], call: call); return "answered" }
            catch { return (error as? DriverFault)?.code ?? "other" }
        }
        try await Task.sleep(for: .milliseconds(300))
        call.cancel()
        #expect(await asking.value == "cancelled")
    }

    /// The service's whole answer about a file it can't unpack: nothing but the reason.
    @Test func aFileThatCannotBeUnpackedSaysWhy() async throws {
        let zip = FileManager.default.temporaryDirectory.appending(path: "\(UUID().uuidString).zip")
        try Data("no zip".utf8).write(to: zip)
        defer { try? FileManager.default.removeItem(at: zip) }
        for code in ["damaged", "several", "none", "not-a-driver", "too-big"] {
            let answer = #"{"v":1,"ok":true,"sha256":null,"drivers":[],"refused":{"code":"\#(code)","count":1,"names":["a reason"]}}"#
            let fake = FakeService(answer: Data((answer + "\n").utf8), expect: 6)
            let file = await source(fake.service).inspect(zip)
            guard case .refused(let why) = file.verdict else { Issue.record("\(code): not refused"); continue }
            #expect(why.code == code && why.sentence == DriverRefusal.sentences[code] && !file.usable)
            #expect(file.name == zip.lastPathComponent)
        }
        // one that isn't refused has to say everything
        #expect(DriverCheck.parse(Data(#"{"v":1,"ok":true,"sha256":null,"drivers":[],"refused":null}"#.utf8)) == nil)
    }

    @Test func keepAndRemoveSayHowFarTheyAre() async throws {
        let file = DriverFile(name: "Mine", identifier: "org.mine", version: "1", fileName: "m.zip", maker: nil, bytes: 1, verdict: .unknown)
        let kept = AddedDriver(file: file, state: .kept, added: .now)
        let fake = FakeService(answer: Data((#"{"progress":"building"}"# + "\n").utf8), health: .holds)
        let model = PCModel(source: source(fake.service))
        model.removeDriver(kept)
        #expect(model.changingDriver == DriverChange(id: kept.id, step: "One moment."))
        await until("the step") { model.changingDriver?.step.hasPrefix("Putting your other drivers together") == true }
        // a second click changes nothing while it runs
        model.keepDriver(AddedDriver(file: DriverFile(name: "Other", identifier: "org.other", version: "1", fileName: "", maker: nil, bytes: 1, verdict: .unknown), state: .trying, added: .now))
        model.useAllDrivers()
        #expect(model.changingDriver?.id == kept.id)
        fake.letGo()
        await until("the end") { model.changingDriver == nil }
        #expect(model.facts.driverProblem != nil)
        #expect(RealSource.changeStep("writing") == RealSource.step("writing"))
    }

    @Test func tryingAgainWaitsAndSaysHowFarItIs() async throws {
        let file = DriverFile(name: "Mine", identifier: "org.mine", version: "1", fileName: "m.zip", maker: nil, bytes: 1, verdict: .unknown)
        let kept = AddedDriver(file: file, state: .kept, added: .now)
        let fake = FakeService(answer: Data((#"{"progress":"building"}"# + "\n").utf8), health: .holds)
        let model = PCModel(source: source(fake.service))
        model.facts.administrator = true
        model.facts.turnedOffDrivers = ["AMD Radeon Graphics"]
        // not while a driver is kept or removed
        model.changingDriver = DriverChange(id: kept.id, step: "One moment.")
        model.retryDrivers()
        #expect(model.changingDriver?.id == kept.id)
        model.changingDriver = nil
        model.retryDrivers()
        #expect(model.changingDriver == DriverChange(id: DriverChange.retry, step: "One moment."))
        await until("the step") { model.changingDriver?.step == RealSource.step("building") }
        // and nothing else while it runs
        model.removeDriver(kept)
        model.retryDrivers()
        #expect(model.changingDriver?.id == DriverChange.retry)
        fake.letGo()
        await until("the end") { model.changingDriver == nil }
    }

    @Test func aFileThatIsNoDriverIsNotSent() async throws {
        let text = FileManager.default.temporaryDirectory.appending(path: "\(UUID().uuidString).txt")
        try Data("hello".utf8).write(to: text)
        defer { try? FileManager.default.removeItem(at: text) }
        let file = await source().inspect(text)
        guard case .refused(let why) = file.verdict else { Issue.record("not refused"); return }
        #expect(why.code == "not-a-driver")
    }

    @Test func addingIsOfferedOnlyWithTheService() throws {
        let without = PCModel(source: source())
        #expect(without.can(.driversPage) && without.allPages.contains(.drivers))
        #expect(!without.can(.addDrivers) && !without.can(.tryListed))
        #expect(without.found("Add a driver").isEmpty && without.found("Remove a driver").isEmpty)
        without.look(at: URL(filePath: "/tmp/x.kext"))
        #expect(without.lookingAt == nil)
        let fake = FakeService(answer: nil)
        let with = PCModel(source: source(fake.service))
        #expect(with.can(.addDrivers) && with.can(.tryListed))
    }

    private func offering(_ service: DriverService, release: DriverRelease?) -> PCModel {
        // with a state file the page asks the fake service nothing of its own
        var service = service
        service.stateFile = samples.appending(path: "state-none.json")
        let real = source(service)
        real.serviceGrace = .zero
        real.getDrivers = { release }
        real.hardware = {
            var pc = PCHardware()
            pc.pci = [.init(vendor: "14e4", device: "4359"), .init(vendor: "10ec", device: "8125")]
            return pc
        }
        real.downloadDriver = { driver, _, folder in
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let at = folder.appending(path: driver.file)
            try Data("bytes".utf8).write(to: at)
            return [.init(path: driver.file, size: 5, url: at)]
        }
        return PCModel(source: real)
    }

    private var released: DriverRelease {
        func driver(_ name: String, _ device: String, _ level: ListedDriver.Level = .approved) -> ListedDriver {
            ListedDriver(file: "\(name).kext.tar", name: name, version: "1.0", level: level, match: DriverMatch(pci: [.init(vendor: "14e4", device: device)]))
        }
        return DriverRelease(version: "1.0.0", drivers: [driver("Wireless", "4359"), driver("Unfinished", "4359", .test), driver("Elsewhere", "0000")])
    }

    @Test func onlyWhatFitsThisPCIsOffered() async {
        let model = offering(FakeService(answer: nil).service, release: released)
        await model.openDrivers()
        model.situation = .fine
        model.hardware = [Part.wifi("Broadcom", .notYet).with(id: "pci:14e4:4359")]
        #expect(!model.facts.driverListFailed)
        #expect(model.needs(withTest: false).first?.drivers.map(\.driver.name) == ["Wireless"])
        #expect(model.needs(withTest: true).first?.drivers.map(\.driver.name) == ["Wireless", "Unfinished"])
        #expect(model.testDriversForThisPC == 1 && model.otherOffers(withTest: true).isEmpty)
        // a part that works, or none of those shown: still offered
        model.hardware = []
        #expect(model.otherOffers(withTest: false).map(\.driver.name) == ["Wireless"])
    }

    /// A row under "Parts That Need a Driver" says its chip, and a chip macOS already uses doesn't sit there.
    @Test func aDriverForAWorkingChipIsNotListedAsNeeded() async {
        let model = offering(FakeService(answer: nil).service, release: released)
        await model.openDrivers()
        model.situation = .fine
        model.hardware = []
        #expect(model.looseOffers(withTest: false).map(\.chips) == ["14e4:4359"])
        #expect(model.spareOffers(withTest: false).isEmpty)
        // a second chip of a kind has no row of its own
        model.facts.chipsInUse = ["pci:14e4:4359"]
        #expect(model.looseOffers(withTest: false).isEmpty)
        #expect(model.spareOffers(withTest: false).map(\.driver.name) == ["Wireless"])
        model.facts.chipsInUse = []
        model.hardware = [Part.wifi("Broadcom", .works).with(id: "pci:14e4:4359")]
        #expect(model.needs(withTest: false).isEmpty && model.looseOffers(withTest: false).isEmpty)
        #expect(model.spareOffers(withTest: false).map(\.driver.name) == ["Wireless"])
    }

    /// The app can be updated before the system is. Its driver manager can add nothing to an older one.
    @Test func anOlderSystemIsOfferedNothingAndToldSo() async {
        for (system, fine) in [("0.1.5", false), ("0.1", false), ("0.2", true), ("0.2.0", true), ("0.3.1", true)] {
            let model = offering(FakeService(answer: nil).service, release: released)
            model.facts.system = system
            await model.openDrivers()
            #expect((model.facts.driversNotReady == nil) == fine, "\(system)")
            #expect(model.canAddDrivers == (fine && model.facts.administrator), "\(system)")
            if !fine {
                #expect(model.facts.driversNotReady == "Anathema has to be updated first. Then drivers can be added to this PC.")
                model.look(at: model.offers(withTest: false)[0])
                #expect(model.lookingAt == nil)
            }
        }
    }

    @Test func checkNowFindsTheDrivers() async {
        let model = offering(FakeService(answer: nil).service, release: released)
        model.checkAgain()
        await until("the offers") { model.facts.driverOffers != nil }
        #expect(model.offers(withTest: false).map(\.driver.name) == ["Wireless"] && model.can(.tryListed))
    }

    @Test func withoutATrustedListNothingIsOffered() async {
        let model = offering(FakeService(answer: nil).service, release: nil)
        #expect(model.facts.driverOffers == nil && !model.facts.driverListFailed)
        await model.openDrivers()
        #expect(model.facts.driverListFailed && model.facts.driverOffers == nil && model.offers(withTest: true).isEmpty)
    }

    private func looked(at answer: String, expect: Int) async -> (DriverFile?, FakeService) {
        let fake = FakeService(answer: Data((answer + "\n").utf8), expect: expect)
        let model = offering(fake.service, release: released)
        await model.openDrivers()
        model.facts.administrator = true
        model.facts.driversNotReadyCode = nil
        model.look(at: model.offers(withTest: false)[0])
        await until("the answer") { if case .found = model.lookingAt { true } else { false } }
        guard case .found(let file) = model.lookingAt else { return (nil, fake) }
        return (file, fake)
    }

    @Test func aChosenOfferGoesToTheServiceWhichSaysItIsOurs() async throws {
        let answer = String(decoding: try sample("check-fits.json"), as: UTF8.self).replacingOccurrences(of: #""anathema": false"#, with: #""anathema": true"#)
        #expect(answer.contains(#""anathema": true"#))
        let (file, fake) = await looked(at: answer, expect: 5)
        #expect(file?.fromAnathema == true && file?.usable == true && file?.listed?.name == "Wireless")
        #expect(String(decoding: fake.received, as: UTF8.self).contains(#""do":"check-listed""#))
    }

    /// The release's rules put it on the page, so they say that it fits, also when the file says no such thing.
    @Test func forAListedDriverTheReleaseSaysWhetherItFits() async throws {
        let answer = String(decoding: try sample("check-cannot-tell.json"), as: UTF8.self).replacingOccurrences(of: #""anathema": false"#, with: #""anathema": true"#)
        let wifi = Part.wifi("Broadcom BCM4360", .notYet).with(id: "pci:14e4:4359")
        for (hardware, expected) in [([wifi], DriverFile.Verdict.fits("Broadcom BCM4360")), ([], .forThisPC)] {
            let fake = FakeService(answer: Data((answer + "\n").utf8), expect: 5)
            let model = offering(fake.service, release: released)
            await model.openDrivers()
            model.facts.administrator = true
            model.situation = .fine
            model.hardware = hardware
            model.look(at: model.offers(withTest: false)[0])
            await until("the answer") { if case .found = model.lookingAt { true } else { false } }
            guard case .found(let file) = model.lookingAt else { return }
            #expect(file.usable && file.verdict == expected, "\(file.verdict)")
        }
    }

    @Test func theServicesWordIsTheOnlyOneThatCounts() async throws {
        let (file, _) = await looked(at: String(decoding: try sample("check-fits.json"), as: UTF8.self), expect: 5)
        #expect(file?.usable == false && file?.fromAnathema == false)
    }

    @Test func aDamagedDownloadDoesNotBlameTheInternet() async {
        let damaged = "The file from Anathema is damaged. Try again later."
        let network = "It couldn't be downloaded. Check your internet connection and try again."
        for (thrown, sentence) in [(DriverFault("damaged-download") as any Error, damaged), (URLError(.notConnectedToInternet), network)] {
            let model = offering(FakeService(answer: nil).service, release: released)
            (model.source as! RealSource).downloadDriver = { _, _, _ in throw thrown }
            await model.openDrivers()
            guard let offer = model.offers(withTest: false).first else { Issue.record("no offer"); return }
            let file = await model.source.inspect(offer)
            guard case .refused(let why) = file.verdict else { Issue.record("not refused"); return }
            #expect(why.sentence == sentence)
        }
    }

    private let silentSentence = "The driver service isn't answering. Restarting your PC may help."

    @Test func aServiceThatDoesNotAnswerIsSaidAndNothingIsOfferedToTry() async {
        for health in [FakeService.Health.refuses, .closes, .silent] {
            let fake = FakeService(answer: nil, health: health)
            var service = fake.service
            service.patience = .milliseconds(300)
            let model = offering(service, release: released)
            await model.openDrivers()
            model.facts.administrator = true
            #expect(model.facts.driversNotReady == silentSentence, "\(health)")
            #expect(!model.canAddDrivers && !model.facts.noDriverService, "\(health)")
            #expect(model.facts.driverOffers != nil && !model.offersTestSwitch, "\(health)")
            withExtendedLifetime(fake) {}
        }
        // one that answers, and then none at all: each says what it did before
        let fake = FakeService(answer: nil)
        let well = offering(fake.service, release: released)
        await well.openDrivers()
        #expect(well.facts.driversNotReady == nil && well.offersTestSwitch)
        let none = offering(DriverService(socketPath: "/nowhere", stateFile: URL(filePath: "/nowhere/state.json")), release: released)
        await none.openDrivers()
        #expect(none.facts.noDriverService && none.facts.driversNotReady == nil)
        #expect(none.facts.driverOffers != nil && !none.offersTestSwitch)
    }

    @Test func aServiceThatComesUpLaterIsNotCalledSilent() async {
        let looks = Steps()
        let late: @Sendable () async -> Bool = { looks.add("look"); return looks.seen.count == 3 }
        #expect(await answersWithin(.seconds(5), every: .milliseconds(10), late))
        #expect(looks.seen.count == 3)
        #expect(await !answersWithin(.milliseconds(50), every: .milliseconds(10)) { false })
    }

    /// It can stop answering while the page is open.
    @Test func theServiceIsAskedAgainBeforeATry() async {
        let fake = FakeService(answer: nil)
        let model = offering(fake.service, release: released)
        let real = model.source as! RealSource
        let downloaded = Steps()
        real.downloadDriver = { driver, _, _ in downloaded.add(driver.name); return [] }
        await model.openDrivers()
        model.facts.administrator = true
        #expect(model.facts.driversNotReady == nil)
        fake.health = .closes
        model.look(at: model.offers(withTest: false)[0])
        await until("the answer") { if case .found = model.lookingAt { true } else { false } }
        guard case .found(let file) = model.lookingAt, case .refused(let why) = file.verdict else { Issue.record("not refused"); return }
        #expect(why.sentence == silentSentence && downloaded.seen.isEmpty)
        #expect(model.facts.driversNotReady == silentSentence)

        model.facts.driverServiceSilent = false
        var checked = DriverFile(name: "Mine", identifier: "org.mine", version: "1", fileName: "m.zip", maker: nil, bytes: 1, verdict: .unknown)
        checked.sha256 = String(repeating: "a", count: 64)
        model.lookingAt = nil
        model.tryDriver(checked)
        await until("the answer") { if case .failed = model.lookingAt { true } else { false } }
        guard case .failed(_, let sentence, _) = model.lookingAt else { return }
        #expect(sentence == silentSentence && model.facts.driversNotReady == silentSentence)
    }

    @Test func anOlderServiceSaysAnathemaHasToBeUpdated() async {
        let (file, _) = await looked(at: #"{"v":1,"ok":false,"code":"bad-request","detail":"unknown request check-listed"}"#, expect: 0)
        guard case .refused(let why) = file?.verdict else { Issue.record("not refused"); return }
        #expect(why.sentence == "Anathema has to be updated first. Then this driver can be tried.")
    }
}
