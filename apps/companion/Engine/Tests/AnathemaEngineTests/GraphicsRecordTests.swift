import XCTest
@testable import AnathemaEngine

final class GraphicsRecordTests: XCTestCase {
    /// What the driver writes: 512 bytes, padded with newlines.
    private func record(_ state: String, hung: Int = 0, more: String = "", first: String = "nvclean-accel 1") throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("accel-\(UUID().uuidString)")
        addTeardownBlock { try? FileManager.default.removeItem(at: url) }
        let text = "\(first)\nbuild 0123456789ab\nstate \(state)\nbad 1\nhung \(hung)\nlate 0\n\(more)why no picture came from the card\n"
        try Data(text.padding(toLength: 512, withPad: "\n", startingAt: 0).utf8).write(to: url)
        return url
    }

    private func changed(_ url: URL, _ date: Date) throws {
        try FileManager.default.setAttributes([.modificationDate: date], ofItemAtPath: url.path)
    }

    func testOnlyStatesTheUserWouldNoticeAreTold() throws {
        for s in ["new", "trying", "good", "ended", "lost", "", "rubbish"] { XCTAssertNil(GraphicsRecord(contentsOf: try record(s)), s) }
        for s in ["failed", "rest", "gone", "off"] { XCTAssertEqual(GraphicsRecord(contentsOf: try record(s))?.state.rawValue, s) }
        XCTAssertNil(GraphicsRecord(contentsOf: try record("off", first: "nvclean-accel 2")))
        XCTAssertNil(GraphicsRecord(contentsOf: URL(fileURLWithPath: "/nonexistent/accel")))
    }

    func testEveryDriversRecordIsRead() throws {
        XCTAssertEqual(GraphicsRecord.files.map(\.path), ["/private/var/db/nvclean.accel", "/private/var/db/anathema-hsw.accel", "/private/var/db/anathema-bdw.accel"])
        let intel = try record("off", first: "anathema-hsw-accel 1"), nvidia = try record("failed"), missing = URL(fileURLWithPath: "/nonexistent/accel")
        XCTAssertEqual(GraphicsRecord(contentsOf: intel)?.builtIn, true)
        XCTAssertEqual(GraphicsRecord(contentsOf: try record("off", first: "anathema-bdw-accel 1"))?.builtIn, true)
        XCTAssertTrue(try XCTUnwrap(GraphicsRecord(contentsOf: intel)).message.contains("logged out"))
        XCTAssertEqual(GraphicsRecord(contentsOf: nvidia)?.builtIn, false)
        // the one that stays off has a button, whichever is newer
        try changed(nvidia, Date(timeIntervalSinceNow: 60))
        XCTAssertEqual(GraphicsRecord.worst(of: [nvidia, intel])?.state, .off)
        XCTAssertEqual(GraphicsRecord.worst(of: [missing, nvidia])?.state, .failed)
        XCTAssertNil(GraphicsRecord.worst(of: [missing]))
    }

    func testToldOncePerChangeAndAsLongAsItStaysOff() throws {
        let defaults = UserDefaults(suiteName: "graphics-\(UUID().uuidString)")!
        let rest = try record("rest")
        XCTAssertEqual(GraphicsRecord.toShow(of: [rest], defaults: defaults)?.state, .rest)
        XCTAssertNil(GraphicsRecord.toShow(of: [rest], defaults: defaults))
        try changed(rest, Date(timeIntervalSinceNow: 60))
        XCTAssertNotNil(GraphicsRecord.toShow(of: [rest], defaults: defaults))
        let off = try record("off")
        for _ in 0..<2 { XCTAssertEqual(GraphicsRecord.toShow(of: [off], defaults: defaults)?.state, .off) }
    }

    func testWhyItIsOff() throws {
        XCTAssertFalse(try XCTUnwrap(GraphicsRecord(contentsOf: try record("off"))).leftAlone)
        XCTAssertTrue(try XCTUnwrap(GraphicsRecord(contentsOf: try record("off", hung: 2))).leftAlone)
        XCTAssertFalse(try XCTUnwrap(GraphicsRecord(contentsOf: try record("failed", hung: 1))).leftAlone)
        // off because it was lost: only the person turns it on again, so nothing may promise that an update does
        let lost = try XCTUnwrap(GraphicsRecord(contentsOf: try record("off", more: "lostoff 1\n")))
        XCTAssertTrue(lost.stopped && lost.message.contains("Try Again"))
        XCTAssertFalse(lost.hint.contains("update"))
    }

    func testTheWordsAreForPeople() {
        for s in [GraphicsRecord.State.failed, .rest, .gone, .off] { for builtIn in [false, true] {
            let r = GraphicsRecord(state: s, changed: .distantPast, builtIn: builtIn), m = r.message
            // nobody can check the power cable of the graphics in a processor
            if builtIn { for t in [m, r.hint, r.ready] { XCTAssertFalse(t.contains("card"), t) } }
            for word in ["NVClean", "Metal", "Vulkan", "WindowServer", "GPU", "acceleration", "kext", "This Mac"] { XCTAssertFalse(m.contains(word), "\(s): \(word)") }
        } }
    }
}
