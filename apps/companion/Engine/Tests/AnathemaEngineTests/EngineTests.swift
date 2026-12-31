import XCTest
@testable import AnathemaEngine

final class PrivacyTests: XCTestCase {
    /// Made-up values of every kind that must never be copied, put where a name could slip in.
    func testTheCopiedReportHoldsNoNamesSerialNumbersNetworkNamesOrPasswords() {
        let me = Scrubber(users: ["jdoe", "Jane Quimby"], computers: ["Janes-Mac-Pro"], serials: ["C02ZX9ABCDEF"], networks: ["Doe Family 5G"])
        let summary = """
        Janes-Mac-Pro, Intel Core i5, 16 GB memory
        Sound, Jane Quimby's speakers: Works
        Drive of jdoe, serial number: WD-WCC4E1234567
        Wi-Fi: joining "Doe Family 5G"
        password: hunter2-secret
        """
        let details = "at /Users/jdoe/Desktop, C02ZX9ABCDEF, a4:83:e7:12:9b:0c, 192.168.1.42, bob@example.com"
        let out = PCReport.full(summary: summary, details: details, scrubber: me)
        for secret in ["jdoe", "Jane", "Quimby", "Janes-Mac-Pro", "C02ZX9ABCDEF", "WD-WCC4E1234567", "Doe Family", "hunter2",
                       "/Users/", "a4:83:e7", "192.168.1.42", "bob@example.com"] {
            XCTAssertNil(out.range(of: secret, options: .caseInsensitive), "\(secret) is still in:\n\(out)")
        }
        XCTAssertTrue(out.contains("Intel Core i5, 16 GB memory"))
    }
}

final class IssueTests: XCTestCase {
    private func body(_ url: URL) -> String {
        URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "body" }?.value ?? ""
    }

    func testACrashReportsNameLosesTheComputersNameAndKeepsTheNumber() {
        let me = Scrubber(users: ["jdoe", "Jane Quimby"], computers: ["Janes-Mac-Pro"], serials: ["C02ZX9ABCDEF"], networks: ["Doe Family 5G"])
        XCTAssertEqual(me.cleanName("Kernel_2026-12-09-224012_Janes-Mac-Pro.panic"), "Kernel_2026-12-09-224012.panic")
        XCTAssertEqual(me.cleanName("Finder-2026-12-10-091500.Other-PC.ips"), "Finder-2026-12-10-091500.ips")
        XCTAssertEqual(me.cleanName("Finder-2026-12-10-091500.ips"), "Finder-2026-12-10-091500.ips")
        // two crashes in one second
        XCTAssertEqual(me.cleanName("Weather-2026-12-10-091500.000.ips"), "Weather-2026-12-10-091500.000.ips")
        XCTAssertEqual(me.cleanName("Weather-2026-12-10-091500.0002.ips"), "Weather-2026-12-10-091500.0002.ips")
    }

    func testTheReportIsInTheAddressAsItWasShown() throws {
        let text = "sound & more + less\nline two"
        let issue = try XCTUnwrap(PCReport.issue(text))
        XCTAssertTrue(issue.whole)
        XCTAssertEqual(issue.url.host, "github.com")
        XCTAssertTrue(issue.url.path.hasSuffix("/issues/new"))
        XCTAssertEqual(body(issue.url), text)
        XCTAssertFalse(issue.url.absoluteString.contains("+"))
    }

    func testATooLongReportIsNotCutAndTheIssueIsEmpty() throws {
        // short enough in letters, too long once encoded
        for text in [String(repeating: "x", count: 50_000), String(repeating: "\n", count: 3_000)] {
            let issue = try XCTUnwrap(PCReport.issue(text))
            XCTAssertFalse(issue.whole)
            XCTAssertEqual(body(issue.url), "")
            XCTAssertLessThan(issue.url.absoluteString.count, 200)
        }
    }

    func testNothingPrivateReachesTheAddress() throws {
        let me = Scrubber(users: ["jdoe", "Jane Quimby"], computers: ["Janes-Mac-Pro"], serials: ["C02ZX9ABCDEF"], networks: ["Doe Family 5G"])
        let typed = "It broke on Janes-Mac-Pro. jdoe's Wi-Fi \"Doe Family 5G\", password: hunter2-secret, C02ZX9ABCDEF, bob@example.com"
        let issue = try XCTUnwrap(PCReport.issue(PCReport.full(summary: typed, details: "/Users/jdoe/x 192.168.1.42", scrubber: me)))
        for secret in ["jdoe", "Janes-Mac-Pro", "Doe Family", "hunter2", "C02ZX9ABCDEF", "bob@example.com", "/Users/", "192.168.1.42"] {
            XCTAssertNil(body(issue.url).range(of: secret, options: .caseInsensitive), "\(secret): \(body(issue.url))")
        }
    }
}

final class ReadingTests: XCTestCase {
    private func part(_ kind: PartKindName, _ state: WorkState, _ name: String) -> Part {
        Part(kind: kind, bus: "PCI", id: "1234:5678", subsystem: nil, classCode: nil, name: name, drivers: [], state: state)
    }

    func testOnlyPartsThatAreThereAreListedAndTheWorkingChipSpeaks() {
        let parts = PCEngine.parts(from: [part(.wired, .unsupported, "Second port"), part(.wired, .working, "Intel I217-LM"),
                                          part(.graphics, .unaccelerated, "Radeon RX 580")])
        XCTAssertEqual(parts, [ReadPart(.graphics, "Radeon RX 580", .partly, hardware: "pci:1234:5678"), ReadPart(.cable, "Intel I217-LM", .works, hardware: "pci:1234:5678")])
    }

    func testEveryWorkingChipCountsAsInUseAlsoOneWithoutARow() {
        var second = part(.wired, .working, "Second port")
        second.id = "10ec:8125"
        var slow = part(.graphics, .unaccelerated, "Radeon RX 580")
        slow.id = "1002:67df"
        XCTAssertEqual(PCEngine.chipsInUse([part(.wired, .working, "Intel I217-LM"), second, slow]), ["pci:1234:5678", "pci:10ec:8125"])
    }

    func testThePCsNameLeavesOutWhatMakersNeverFilledIn() {
        XCTAssertEqual(PCEngine.productName(("Dell Inc.", "OptiPlex 9020")), "Dell OptiPlex 9020")
        XCTAssertEqual(PCEngine.productName(("LENOVO", "LENOVO ThinkCentre")), "LENOVO ThinkCentre")
        XCTAssertNil(PCEngine.productName(("System manufacturer", "System Product Name")))
        XCTAssertNil(PCEngine.productName(("QEMU", "Standard PC (Q35 + ICH9, 2009)")))
        XCTAssertNil(PCEngine.productName((nil, nil)))
    }

    func testSMBIOSNameAndChassis() {
        func entry(_ kind: UInt8, _ formatted: [UInt8], _ strings: [String]) -> [UInt8] {
            [kind, UInt8(4 + formatted.count), 0, 0] + formatted + strings.flatMap { Array($0.utf8) + [0] } + [0]
        }
        let table = entry(1, [1, 2, 0, 3], ["Dell Inc.", "OptiPlex 9020", "SERIAL"]) + entry(3, [1, 0x83, 0, 0], ["Dell"])
        let names = SMBIOSNames.parse(Data(table))
        XCTAssertEqual([names.system.maker, names.system.product], ["Dell Inc.", "OptiPlex 9020"])
        XCTAssertEqual(names.chassis, 3)
        XCTAssertNil(SMBIOSNames.parse(Data([1, 200])).chassis)
    }

    func testOtherSystemsNeedTheirStartPartitionOnTheSameDrive() {
        let windows = ["EFI", "Microsoft Reserved", "Microsoft Basic Data"]
        XCTAssertEqual(Systems.found(on: [windows]), ["Windows"])
        XCTAssertEqual(Systems.found(on: [["Microsoft Reserved", "Microsoft Basic Data"]]), [], "a data drive is not a system")
        XCTAssertEqual(Systems.found(on: [["EFI", "Microsoft Basic Data"]]), [], "a shared data partition is not Windows")
        XCTAssertEqual(Systems.found(on: [["EFI", "0FC63DAF-8483-4772-8E79-3D69D8477DE4"], windows]), ["Windows", "Linux"])
        XCTAssertEqual(Systems.found(on: [["EFI", "7C3457EF-0000-11AA-AA11-00306543ECAC"]]), [])
    }

    /// Runs on whatever Mac the tests run on: the real reads give real values.
    func testReadingThisMac() {
        let r = PCEngine.read(appVersion: "0")
        XCTAssertNotNil(r.processor)
        XCTAssertGreaterThan(r.memoryTotal, 1 << 30)
        XCTAssertGreaterThan(r.memoryUsed ?? 0, 0)
        XCTAssertGreaterThan(r.drive ?? 0, 30_000_000_000)
        XCTAssertNotNil(r.macOS)
        XCTAssertTrue(r.details.hasPrefix("Anathema hardware report"))
    }
}
