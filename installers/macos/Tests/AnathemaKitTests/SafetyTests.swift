import XCTest
@testable import AnathemaKit

final class SafetyTests: XCTestCase {
    let stick = Drive(id: "disk4", model: "SanDisk Cruzer", size: 16_000_000_000, serial: "SN0C41", identity: "aa", confirm: "SanDisk Cruzer 0C41")

    func testNameIsModelOrIdWhenModelEmpty() {
        XCTAssertEqual(Safety.name(for: stick), "SanDisk Cruzer")
        XCTAssertEqual(Safety.name(for: Drive(id: "disk7", model: "  ", size: 1)), "disk7")
    }

    func testNameMatchForgivesCapitalsAndEndSpaces() {
        XCTAssertTrue(Safety.nameMatches(typed: "SanDisk Cruzer 0C41", drive: stick, attached: [stick]))
        XCTAssertTrue(Safety.nameMatches(typed: "  SanDisk Cruzer 0C41 \n", drive: stick, attached: [stick]))
        XCTAssertTrue(Safety.nameMatches(typed: "sandisk cruzer 0c41", drive: stick, attached: [stick]))
        XCTAssertFalse(Safety.nameMatches(typed: "SanDisk Cruzer", drive: stick, attached: [stick]), "the name alone")
        XCTAssertFalse(Safety.nameMatches(typed: "SanDisk  Cruzer 0C41", drive: stick, attached: [stick]))
        XCTAssertFalse(Safety.nameMatches(typed: "", drive: stick, attached: [stick]))
        // a helper that does not say what to type: nothing confirms
        XCTAssertFalse(Safety.nameMatches(typed: "", drive: Drive(id: "disk7", model: "", size: 1), attached: []))
    }

    func testOnlyOkDrivesAreListed() {
        let bad = Drive(id: "disk0", model: "Internal", size: 5, ok: false, why: "inside")
        let sys = Drive(id: "disk1", model: "Sys", size: 5, system: true)
        XCTAssertEqual(Safety.listed([bad, stick, sys]), [stick])
        let twin = Drive(id: "disk5", model: "Twin", size: 5, ok: false, why: "two", reason: "not-alone")
        XCTAssertEqual(Safety.listed([bad, stick, sys, twin]), [stick])
        XCTAssertEqual(Safety.alike([bad, stick, sys, twin]), [twin])
        let sectors = Drive(id: "disk6", model: "Big sectors", size: 5, ok: false, why: "sectors", reason: "sector-size")
        XCTAssertEqual(Safety.alike([twin, sectors, bad]), [sectors, twin])
        XCTAssertEqual(Safety.listed([stick, sectors]), [stick])
    }

    func testRecheck() {
        XCTAssertEqual(Safety.recheck(selected: stick, current: [stick]), .same)
        XCTAssertEqual(Safety.recheck(selected: stick, current: []), .changed)
        var other = stick; other.model = "Other"
        XCTAssertEqual(Safety.recheck(selected: stick, current: [other]), .changed)
        var bigger = stick; bigger.size += 1
        XCTAssertEqual(Safety.recheck(selected: stick, current: [bigger]), .changed)
        // another stick of the same make, and one plugged in that ends in the same characters
        var twin = stick; twin.identity = "bb"
        XCTAssertEqual(Safety.recheck(selected: stick, current: [twin]), .changed)
        var longer = stick; longer.confirm = "SanDisk Cruzer N0C41"
        XCTAssertEqual(Safety.recheck(selected: stick, current: [longer]), .changed)
        var notOk = stick; notOk.ok = false
        XCTAssertEqual(Safety.recheck(selected: stick, current: [notOk]), .changed)
    }

    func testFormatSize() {
        XCTAssertEqual(Safety.formatSize(31_900_000_000), "31.9 GB")
        XCTAssertEqual(Safety.formatSize(16_000_000_000), "16 GB")
        XCTAssertEqual(Safety.formatSize(500_000_000), "500 MB")
    }

    /// The table the Windows tests run too.
    func testTypedConfirmationCases() throws {
        struct Table: Decodable {
            struct Item: Decodable { var id, model, serial, confirm: String }
            struct Case: Decodable { var name: String; var drives: [Item]; var selected: Int; var typed, result: String }
            var cases: [Case]
        }
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let table = try JSONDecoder().decode(Table.self, from: Data(contentsOf: root.appendingPathComponent("apps/shared/confirm-cases.json")))
        XCTAssertGreaterThan(table.cases.count, 30)
        for c in table.cases {
            let drives = c.drives.map { Drive(id: $0.id, model: $0.model, size: 16_000_000_000, serial: $0.serial, confirm: $0.confirm) }
            let got = Safety.checkTyped(c.typed, drive: drives[c.selected], attached: drives)
            XCTAssertEqual(got.rawValue, c.result, c.name)
        }
    }
}
