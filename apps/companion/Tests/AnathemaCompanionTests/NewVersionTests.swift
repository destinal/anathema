import Foundation
import XCTest
@testable import AnathemaKit
@testable import AnathemaCompanion

/// What the Updates screen says about a new version of the app before and after the click.
extension AppUpdateTests {
    func testANewAppIsMarkedAndTheScreenDoesNotSayUpToDate() async {
        let r = rig()
        r.model.update = .upToDate
        XCTAssertFalse(r.model.somethingNew); XCTAssertFalse(r.model.appLeads)
        await r.model.checkForAppUpdate(manual: false)
        XCTAssertEqual(r.model.appOffer?.version, "0.2.0")
        XCTAssertTrue(r.model.somethingNew)
        XCTAssertTrue(r.model.appLeads, "the headline would still be \"You are up to date.\"")
        let current = rig(app: "0.2.0")
        current.model.update = .upToDate
        await current.model.checkForAppUpdate(manual: false)
        XCTAssertFalse(current.model.somethingNew); XCTAssertFalse(current.model.appLeads)
    }

    func testSomeoneWhoIsNoAdministratorIsToldBeforeTheDownload() async throws {
        let r = rig()
        let fm = FileManager.default
        try fm.createDirectory(at: r.requests, withIntermediateDirectories: true)
        XCTAssertFalse(r.model.needsAdmin)
        try fm.setAttributes([.posixPermissions: 0o500], ofItemAtPath: r.requests.path)
        defer { try? fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: r.requests.path) }
        await r.model.checkForAppUpdate(manual: false)
        XCTAssertTrue(r.model.needsAdmin)
        await r.model.installAppUpdate()
        XCTAssertEqual(r.release.hits.all, [], "it downloads for somebody who can't install it")
        XCTAssertEqual(r.model.appInstall, .idle)
    }

    func testAFullDriveIsNamedBeforeTheAppIsDownloaded() async {
        let r = rig()
        r.model.services?.stager.freeSpace = { _ in 50_000_000 }
        await r.model.checkForAppUpdate(manual: false)
        await r.model.installAppUpdate()
        guard case .failed(let f) = r.model.appInstall else { return XCTFail("\(r.model.appInstall)") }
        XCTAssertEqual(f.message, "There is not enough free space on this Mac for the update.")
        XCTAssertTrue(f.todo.contains("Free up at least"), f.todo)
        XCTAssertFalse(r.release.hits.all.contains("Anathema.app.tar"))
        XCTAssertEqual(r.requestFiles().count, 0)
    }

    func testTheHelperRunningOutOfSpaceIsNamedToo() async {
        let r = rig(script: { at, _ in
            HelperStatus(state: .failed, action: .applyApp, message: "The app in this update could not be unpacked: No space left on device (os error 28).", at: at)
        })
        await r.model.checkForAppUpdate(manual: false)
        await r.model.installAppUpdate()
        guard case .failed(let f) = r.model.appInstall else { return XCTFail("\(r.model.appInstall)") }
        XCTAssertEqual(f.message, "There is not enough free space on this Mac for the update.")
    }

    func testAFailedWriteKnowsAFullDrive() {
        XCTAssertEqual(StageError.write(POSIXError(.ENOSPC)), .full(needs: nil))
        XCTAssertEqual(StageError.write(CocoaError(.fileWriteOutOfSpace)), .full(needs: nil))
        XCTAssertEqual(StageError.write(NSError(domain: NSCocoaErrorDomain, code: 512, userInfo: [NSUnderlyingErrorKey: POSIXError(.ENOSPC)])), .full(needs: nil))
        if case .disk = StageError.write(CocoaError(.fileWriteNoPermission)) {} else { XCTFail("a full drive is claimed for something else") }
    }
}
