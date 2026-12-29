import AnathemaEngine
import Foundation
import Testing

@MainActor struct DriverTests {
    let fits = DemoSource.driverFiles[0]

    @Test func oneStartThenKept() {
        let pc = Demo()
        pc.tryDriver(fits)
        #expect(pc.driverOnTrial?.state == .waiting && pc.notices.contains { $0.title == "Restart for a Driver" })
        pc.restartForDrivers()
        #expect(pc.driverOnTrial?.state == .trying && pc.notices.contains { $0.title == "Keep the New Driver?" })
        pc.keepDriver(pc.driverOnTrial!)
        pc.restartForDrivers()
        #expect(pc.facts.addedDrivers.map(\.state) == [.kept] && pc.driverOnTrial == nil)
    }
    @Test func notKeptIsGoneAfterTheNextStart() {
        let pc = Demo()
        pc.tryDriver(fits); pc.restartForDrivers(); pc.restartForDrivers()
        #expect(pc.facts.addedDrivers.isEmpty && !pc.driversWaitForRestart)
    }
    @Test func removing() {
        let pc = Demo()
        pc.tryDriver(fits)
        pc.removeDriver(pc.facts.addedDrivers[0])
        #expect(pc.facts.addedDrivers.isEmpty)
        pc.tryDriver(fits); pc.restartForDrivers(); pc.keepDriver(pc.facts.addedDrivers[0])
        pc.removeDriver(pc.facts.addedDrivers[0])
        #expect(pc.facts.addedDrivers[0].state == .leaving && pc.driversWaitForRestart)
        pc.restartForDrivers()
        #expect(pc.facts.addedDrivers.isEmpty)
    }
    @Test func aBadStartLeavesItOutAndItCanBeRemoved() {
        let pc = Demo()
        pc.tryDriver(fits); pc.driverStartedBadly()
        #expect(pc.facts.addedDrivers[0].state == .leftOut && pc.driverOnTrial == nil)
        pc.removeDriver(pc.facts.addedDrivers[0])
        #expect(pc.facts.addedDrivers.isEmpty)
    }
    @Test func onlyOneAtATimeAndNoRefusedOne() {
        let pc = Demo()
        for file in DemoSource.driverFiles where !file.usable { pc.tryDriver(file) }
        #expect(pc.facts.addedDrivers.isEmpty)
        pc.tryDriver(fits); pc.tryDriver(DemoSource.driverFiles[1])
        #expect(pc.facts.addedDrivers.count == 1)
    }
    @Test func openingAFile() async throws {
        let pc = Demo()
        for file in DemoSource.driverFiles {
            // while one is asked about, another doesn't take its place: close the sheet first
            pc.lookingAt = nil
            pc.look(at: URL(filePath: "/tmp/\(file.fileName)"))
            #expect(pc.page == .drivers && pc.lookingAt?.isReading == true)
            while pc.lookingAt?.isReading == true { try await Task.sleep(for: .milliseconds(20)) }
            #expect(pc.lookingAt == .found(file))
        }
        pc.lookingAt = .found(fits)
        pc.look(at: URL(filePath: "/tmp/other.kext"))
        #expect(pc.lookingAt == .found(fits), "not swapped under the question")
        // closed while it was read: it stays closed
        pc.lookingAt = nil
        pc.look(at: URL(filePath: "/tmp/x")); pc.lookingAt = nil
        try await Task.sleep(for: .seconds(1))
        #expect(pc.lookingAt == nil)
    }
    @Test func refusals() {
        #expect(Set(DriverRefusal.sentences.values).count == DriverRefusal.sentences.count)
        #expect(DriverRefusal(code: "new", said: "Built for macOS 28.").sentence == "Built for macOS 28.")
        #expect(!DriverRefusal(code: "new").sentence.isEmpty)
    }
    @Test func theListIsComparedWithTheParts() throws {
        let pc = Demo()
        func names(_ test: Bool) -> [String: [String]] { Dictionary(uniqueKeysWithValues: pc.needs(withTest: test).map { ($0.part.name, $0.drivers.map(\.driver.name)) }) }
        #expect(names(false) == ["Wi-Fi": ["Broadcom Wi-Fi"], "Graphics": []])
        #expect(names(true) == ["Wi-Fi": ["Broadcom Wi-Fi"], "Graphics": ["Intel Graphics"]])
        #expect(pc.needs(withTest: false).first?.part.name == "Wi-Fi" && pc.testDriversForThisPC == 1)
        // another card in the same PC gets nothing meant for this one
        pc.hardware = pc.hardware.map { $0.name == "Wi-Fi" ? $0.with(id: "pci:10ec:c821") : $0 }
        #expect(names(false)["Wi-Fi"] == [] && names(true)["Wi-Fi"] == [])
        pc.facts.driverOffers?.append(DriverOffer(driver: ListedDriver(file: "Realtek.kext.tar", name: "Realtek Wi-Fi", version: "0.1", level: .test), parts: ["pci:10ec:c821"]))
        #expect(names(false)["Wi-Fi"] == [] && names(true)["Wi-Fi"] == ["Realtek Wi-Fi"])
        // no list, no offers, and the parts are still named
        pc.facts.driverOffers = nil
        #expect(names(true) == ["Wi-Fi": [], "Graphics": []])
    }
    @Test func aPartWithAnAddedDriverNeedsNone() {
        let pc = Demo()
        func open() -> [String] { pc.needs(withTest: true).map(\.part.name).sorted() }
        #expect(open() == ["Graphics", "Wi-Fi"])
        pc.tryDriver(fits)
        #expect(open() == ["Graphics"] && pc.addedDriversListed.isEmpty)
        pc.restartForDrivers(); pc.keepDriver(pc.driverOnTrial!)
        #expect(open() == ["Graphics"] && pc.addedDriversListed.count == 1)
        pc.removeDriver(pc.facts.addedDrivers[0])
        #expect(open() == ["Graphics", "Wi-Fi"])
        // left out: the part needs one again
        pc.restartForDrivers(); pc.tryDriver(fits); pc.driverStartedBadly()
        #expect(open() == ["Graphics", "Wi-Fi"] && pc.addedDriversListed.count == 1)
    }
    @Test func oneThatIsAddedIsNotOfferedAgain() async {
        let pc = Demo(), offer = pc.needs(withTest: false)[0].drivers[0]
        pc.look(at: offer)
        await until("the sheet") { if case .found = pc.lookingAt { true } else { false } }
        guard case .found(let file) = pc.lookingAt else { return }
        #expect(file.listed == offer.driver && file.fromAnathema && pc.part(for: file)?.name == "Wi-Fi")
        pc.tryDriver(file)
        #expect(!pc.offers(withTest: true).contains { $0.id == offer.id })
    }
    @Test func addingIsLeftOutWhenTheSourceCant() {
        // the page is there to read; adding takes the driver service, which this Mac hasn't
        let source = RealSource()
        source.driversOffered = true
        let real = PCModel(source: source)
        #expect(real.allPages.contains(.drivers) && !real.can(.addDrivers) && !real.can(.tryListed))
    }
}
