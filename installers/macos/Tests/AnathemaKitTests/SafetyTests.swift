import XCTest
@testable import AnathemaKit

final class SafetyTests: XCTestCase {
    let stick = Drive(id: "disk4", model: "SanDisk Cruzer", size: 16_000_000_000)

    func testNameIsModelOrIdWhenModelEmpty() {
        XCTAssertEqual(Safety.confirmationName(for: stick), "SanDisk Cruzer")
        XCTAssertEqual(Safety.confirmationName(for: Drive(id: "disk7", model: "  ", size: 1)), "disk7")
    }

    func testNameMatchIsExactAndCaseSensitive() {
        XCTAssertTrue(Safety.nameMatches(typed: "SanDisk Cruzer", drive: stick))
        XCTAssertTrue(Safety.nameMatches(typed: "  SanDisk Cruzer \n", drive: stick))
        XCTAssertFalse(Safety.nameMatches(typed: "sandisk cruzer", drive: stick))
        XCTAssertFalse(Safety.nameMatches(typed: "SanDisk", drive: stick))
        XCTAssertFalse(Safety.nameMatches(typed: "SanDisk  Cruzer", drive: stick))
        XCTAssertFalse(Safety.nameMatches(typed: "", drive: stick))
        XCTAssertTrue(Safety.nameMatches(typed: "disk7", drive: Drive(id: "disk7", model: "", size: 1)))
    }

    func testOnlyOkDrivesAreListed() {
        let bad = Drive(id: "disk0", model: "Internal", size: 5, ok: false, why: "inside")
        let sys = Drive(id: "disk1", model: "Sys", size: 5, system: true)
        XCTAssertEqual(Safety.listed([bad, stick, sys]), [stick])
    }

    func testRecheck() {
        XCTAssertEqual(Safety.recheck(selected: stick, current: [stick]), .same)
        XCTAssertEqual(Safety.recheck(selected: stick, current: []), .changed)
        var other = stick; other.model = "Other"
        XCTAssertEqual(Safety.recheck(selected: stick, current: [other]), .changed)
        var bigger = stick; bigger.size += 1
        XCTAssertEqual(Safety.recheck(selected: stick, current: [bigger]), .changed)
        var notOk = stick; notOk.ok = false
        XCTAssertEqual(Safety.recheck(selected: stick, current: [notOk]), .changed)
    }

    func testFormatSize() {
        XCTAssertEqual(Safety.formatSize(31_900_000_000), "31.9 GB")
        XCTAssertEqual(Safety.formatSize(16_000_000_000), "16 GB")
        XCTAssertEqual(Safety.formatSize(500_000_000), "500 MB")
    }
}
