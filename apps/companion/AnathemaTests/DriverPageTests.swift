import AnathemaEngine
import Foundation
import Testing

/// What the Drivers page says on a PC that can't add drivers.
@Suite struct DriverPageTests {
    private func source(_ service: DriverService) -> RealSource {
        let real = RealSource(defaults: UserDefaults(suiteName: "page-\(UUID().uuidString)")!, drivers: service) { _, _ in UpdateAnswer() }
        return real
    }

    /// Installing over an installation erases it, so nothing may say that files stay, and no number may go out of date.
    @Test func noSentenceSendsAnybodyIntoLosingTheirFiles() {
        for code in ["no-parts", "parts-other", "no-boot-partition", "anything-else"] {
            let said = DriverTrouble.sentence(code)
            #expect(!said.contains("files stay") && !said.contains("0.1") && !said.contains("system update"), "\(said)")
        }
        #expect(DriverTrouble.sentence("no-parts").contains("erases"))
    }

    /// Adding drivers isn't offered yet, but a start without some of them is said on every PC, with the way back.
    @Test func aStartWithoutSomeDriversIsSaidWhileThePageIsOff() throws {
        func state(_ out: String) throws -> DriverState {
            try #require(DriverState.parse(Data(#"{"v":1,"ready":true,"restart_needed":true,"drivers":[],"notice":null,"left_out":\#(out)}"#.utf8)))
        }
        let real = source(DriverService(socketPath: "/nowhere", stateFile: URL(filePath: "/nowhere/state.json")))
        real.driversOffered = false
        var facts = PCFacts()
        real.apply(try state(#"{"why":"once","drivers":["graphics","Wi-Fi"],"added":["My\u202EDriver"],"new":true}"#), to: &facts)
        let once = try #require(facts.driversLeftOut)
        #expect(!once.stay && once.about.contains("graphics and Wi-Fi") && once.about.contains("which you added") && once.about.contains("The next restart uses them again"))
        #expect(!once.about.contains("\u{202E}") && !facts.driverRestartNeeded)
        real.apply(try state(#"{"why":"stay","drivers":["graphics"],"new":false}"#), to: &facts)
        #expect(facts.driversLeftOut?.stay == true && facts.driversLeftOut?.about.contains("until you turn them on") == true)
        real.apply(try state(#"{"why":"stay","drivers":["graphics"],"back":true}"#), to: &facts)
        #expect(facts.driversLeftOut?.about == "Restart, and all drivers are used again.")
        real.apply(try state(#"{"why":"twice","drivers":["sound"],"off":["sound"],"new":true}"#), to: &facts)
        #expect(facts.driversLeftOut?.stay == true && facts.driversLeftOut?.title == "Some drivers are off")
        #expect(facts.driversLeftOut?.about.contains("the drivers for sound are the likely cause") == true)
        real.apply(try state(#"{"why":"once","drivers":["graphics","sound"],"off":["sound"],"new":true}"#), to: &facts)
        #expect(facts.driversLeftOut?.about.contains("leaves out the drivers for graphics. The next restart uses them again") == true)
        #expect(facts.driversLeftOut?.about.hasSuffix("The drivers for sound stay off until you turn them on.") == true && facts.driversLeftOut?.stay == true)
        real.apply(try state(#"{"why":"was","drivers":[],"new":true}"#), to: &facts)
        #expect(facts.driversLeftOut?.title == "All drivers are in use again" && facts.driversLeftOut?.stay == false)
        real.apply(try state("null"), to: &facts)
        #expect(facts.driversLeftOut == nil)
    }

    /// An update without the matching files: going back is said only where it is offered.
    @Test func whereGoingBackHelpsItIsSaid() {
        var facts = PCFacts()
        facts.driversNotReadyCode = "parts-other"
        #expect(facts.driversNotReady?.contains("Report") == true && facts.driversNotReady?.contains("Go Back") == false)
        facts.earlier = "0.1.4"
        #expect(facts.driversNotReady?.contains("open General, then Software Update, and choose Go Back") == true)
    }

    @Test func aPCWithoutTheServiceIsToldSo() {
        let model = PCModel(source: source(DriverService(socketPath: "/nowhere", stateFile: URL(filePath: "/nowhere/state.json"))))
        (model.source as! RealSource).readDrivers(model)
        #expect(model.facts.noDriverService && !model.can(.addDrivers))
        model.look(at: URL(filePath: "/tmp/Something.kext"))
        #expect(model.notAdded?.why == "This PC can't add drivers.")
    }

    /// A state file that isn't there yet says nothing about the installation. The service is asked instead.
    @Test func withoutAStateFileNothingIsGuessed() async throws {
        let path = "/tmp/anathema-page-\(UInt32.random(in: 0...UInt32.max)).sock"
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        defer { close(fd); unlink(path) }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: Array(path.utf8)) }
        _ = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
        listen(fd, 1)
        let answer = Data(#"{"v":1,"ok":true,"state":{"v":1,"ready":false,"why_not":"no-boot-partition","restart_needed":false,"drivers":[],"notice":null}}"#.utf8) + Data([0x0A])
        // every request gets it, also the question whether the service is there
        Thread.detachNewThread {
            while true {
                let client = accept(fd, nil, nil)
                guard client >= 0 else { return }
                var chunk = [UInt8](repeating: 0, count: 4096)
                _ = recv(client, &chunk, chunk.count, 0)
                _ = answer.withUnsafeBytes { send(client, $0.baseAddress, $0.count, 0) }
                close(client)
            }
        }
        let real = source(DriverService(socketPath: path, stateFile: URL(filePath: "/nowhere/state.json")))
        real.getDrivers = { nil }
        let model = PCModel(source: real)
        real.readDrivers(model)
        #expect(model.facts.driversNotReady == nil, "not known yet")
        await real.openDrivers(model, again: false)
        #expect(model.facts.driversNotReady == DriverTrouble.sentence("no-boot-partition"))
    }

    /// A network port whose driver this start does without isn't "Works", even when macOS shows an interface for it.
    @Test func aPortWhoseDriverIsLeftOutIsNotSaidToWork() throws {
        let model = PCModel(source: source(DriverService(socketPath: "/nowhere", stateFile: URL(filePath: "/nowhere/state.json"))))
        func shown(_ hardware: String, _ works: Works, _ out: DriversLeftOut?) throws -> Part {
            model.facts.hardware = [Part.cable("Network chip", works, problem: nil).with(id: hardware)]
            model.facts.driversLeftOut = out
            return try #require(model.parts.first)
        }
        let all = ["Realtek Ethernet", "Intel gigabit Ethernet", "Aquantia Ethernet", "Intel graphics"]
        let once = DriversLeftOut(why: "once", drivers: all)
        for (hardware, works) in [("pci:8086:10d3", Works.works), ("pci:10ec:8168", .notYet)] {
            let part = try shown(hardware, works, once)
            #expect(part.works == .off && part.problem?.contains("Restart your PC") == true, "\(hardware)")
        }
        #expect(try shown("pci:8086:10d3", .works, DriversLeftOut(why: "stay", drivers: all)).problem?.contains("Turn On") == true)
        // as before: nothing left out, the note is over, another maker's driver, Apple's own driver, no chip id
        #expect(try shown("pci:8086:10d3", .works, nil).works == .works)
        #expect(try shown("pci:8086:10d3", .works, DriversLeftOut(why: "was", drivers: all)).works == .works)
        #expect(try shown("pci:8086:10d3", .works, DriversLeftOut(why: "once", drivers: ["Realtek Ethernet", "Intel graphics"])).works == .works)
        #expect(try shown("pci:1d6a:07b1", .works, once).works == .works)
        #expect(try shown("usb:0bda:8153", .works, once).works == .works)
        model.facts.hardware = []
        #expect(model.parts.isEmpty)
    }
}
