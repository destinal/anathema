import CryptoKit
import XCTest
import AnathemaKit
@testable import AnathemaEngine

/// Releases made up and signed with a key made on the spot, served without a network.
final class Feed: @unchecked Sendable {
    let key = Curve25519.Signing.PrivateKey()
    var files: [String: Data] = [:]
    var releases: [(tag: String, names: [String])] = []
    var withdrawn: (app: [String], system: [String]) = ([], [])
    var listIsThere = true
    var asked: [String] = []
    private let lock = NSLock()

    func release(_ tag: String, version: String, kind: String? = nil, component: String = "kexts", notes: String = "Fixes.\nMore fixes.",
                 signedBy: Curve25519.Signing.PrivateKey? = nil) throws {
        let body = Data("payload of \(tag)".utf8)
        let hash = SHA256.hash(data: body).map { String(format: "%02x", $0) }.joined()
        let file = kind == "app" ? (name: "Anathema.app.tar", target: "app:Anathema.app", component: "app")
            : (name: "xkc.bin", target: "esp:anathema/xkc.bin", component: component)
        let manifest = Data("""
        {"format":1,\(kind.map { "\"kind\":\"\($0)\"," } ?? "")"version":"\(version)","released":"2026-12-24","notes":\(String(decoding: try JSONEncoder().encode(notes), as: UTF8.self)),
         "files":[{"name":"\(file.name)","target":"\(file.target)","sha256":"\(hash)","size":\(body.count),"component":"\(file.component)"}]}
        """.utf8)
        files["\(tag)/manifest.json"] = manifest
        files["\(tag)/manifest.json.sig"] = Data(try (signedBy ?? key).signature(for: manifest).base64EncodedString().utf8)
        files["\(tag)/\(file.name)"] = body
        releases.append((tag, ["manifest.json", "manifest.json.sig", file.name]))
    }

    private func json(_ tag: String, _ names: [String]) -> String {
        let assets = names.map { #"{"name":"\#($0)","browser_download_url":"https://github.com/x/y/releases/download/\#(tag)/\#($0)"}"# }.joined(separator: ",")
        return #"{"tag_name":"\#(tag)","draft":false,"prerelease":false,"html_url":"https://github.com/x/y/releases/tag/\#(tag)","body":"","assets":[\#(assets)]}"#
    }

    private func answer(_ url: URL) -> (Data, Int) {
        lock.withLock { asked.append(url.path) }
        let path = url.path
        if path.hasSuffix("/releases") { return (Data("[\(releases.map { json($0.tag, $0.names) }.joined(separator: ","))]".utf8), 200) }
        if path.hasSuffix("/releases/tags/revoked") {
            return listIsThere ? (Data(json("revoked", ["revoked.json", "revoked.json.sig"]).utf8), 200) : (Data(), 404)
        }
        let list = Data(#"{"format":1,"kind":"revoked","serial":1,"revoked":{"system":\#(withdrawn.system),"app":\#(withdrawn.app),"drivers":[]}}"#.utf8)
        if path.hasSuffix("/revoked/revoked.json") { return (list, 200) }
        if path.hasSuffix("/revoked/revoked.json.sig") { return (Data((try! key.signature(for: list)).base64EncodedString().utf8), 200) }
        return files.first { path.hasSuffix("/" + $0.key) }.map { ($0.value, 200) } ?? (Data(), 404)
    }

    var updates: PCUpdates {
        PCUpdates(transport: UpdateTransport { [self] request in answer(request.url!) },
                  downloads: DownloadTransport { [self] url in
                      let (data, status) = answer(url)
                      return (status, AsyncThrowingStream { $0.yield(data); $0.finish() })
                  },
                  key: key.publicKey.rawRepresentation, serials: SerialStore(load: { 0 }, save: { _ in }))
    }
}

final class UpdateTests: XCTestCase {
    func testSignedReleasesAreOfferedWithTheirSizeAndNotes() async throws {
        let feed = Feed()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app", notes: "A new app.")
        try feed.release("system-update-v0.3.1", version: "0.3.1", component: "kexts")
        let answer = await feed.updates.check(app: "0.1", system: "0.2.0")
        XCTAssertFalse(answer.failed)
        XCTAssertEqual(answer.app?.version, "0.3.0")
        XCTAssertEqual(answer.app?.notes, ["A new app."])
        XCTAssertEqual(answer.system?.version, "0.3.1")
        XCTAssertEqual(answer.system?.notes, ["Fixes.", "More fixes."])
        XCTAssertEqual([answer.system?.drivers, answer.system?.loader], [true, false])
        XCTAssertGreaterThan(answer.system?.bytes ?? 0, 0)
    }

    func testANewerReleaseWithoutAPackageIsSaid() async throws {
        let feed = Feed()
        feed.releases = [("installer-v0.2.0", ["Anathema-macos-0.2.0.zip"])]
        let answer = await feed.updates.check(app: "0.2.0", system: "0.1.4")
        XCTAssertEqual([answer.app == nil, answer.system == nil, answer.failed], [true, true, false])
        XCTAssertEqual(answer.newerOut?.version, "0.2.0")
        XCTAssertEqual(answer.newerOut?.page.lastPathComponent, "installer-v0.2.0")
        // the same release on a PC that has it, and a withdrawn one
        let same = await feed.updates.check(app: "0.2.0", system: "0.2.0")
        XCTAssertNil(same.newerOut)
        feed.withdrawn = ([], ["0.2.0"])
        let gone = await feed.updates.check(app: "0.2.0", system: "0.1.4")
        XCTAssertNil(gone.newerOut)
    }

    func testAReleaseWithAPackageIsOfferedNotOnlySaid() async throws {
        let feed = Feed()
        feed.releases = [("installer-v0.3.0", [])]
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        let answer = await feed.updates.check(app: "0.2.0", system: "0.2.0")
        XCTAssertEqual(answer.app?.version, "0.3.0")
        XCTAssertNil(answer.newerOut)
    }

    func testTheOldTagAndTheFirstBetasGetNoSystemUpdate() async throws {
        let feed = Feed()
        try feed.release("system-v0.3.1", version: "0.3.1")
        let none = await feed.updates.check(app: "0.3.0", system: "0.2.0")
        XCTAssertNil(none.system, "system-v is the old app's tag")
        try feed.release("system-update-v0.3.1", version: "0.3.1")
        for old in ["0.1.0", "0.1.1", "0.1.2"] {
            let answer = await feed.updates.check(app: "0.3.0", system: old)
            XCTAssertNil(answer.system, old)
            XCTAssertFalse(answer.failed)
        }
        let without = await feed.updates.check(app: "0.3.0", system: nil)
        XCTAssertNil(without.system)
    }

    func testNothingUnsignedOrWithdrawnIsOffered() async throws {
        let feed = Feed()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app", signedBy: Curve25519.Signing.PrivateKey())
        let unsigned = await feed.updates.check(app: "0.2.0", system: nil)
        XCTAssertNil(unsigned.app)
        XCTAssertFalse(unsigned.failed)
        XCTAssertEqual(unsigned.newerOut?.version, "0.3.0", "refused is not up to date")
        XCTAssertEqual(unsigned.newerOut?.refused, true)
        XCTAssertFalse(feed.asked.contains { $0.hasSuffix("Anathema.app.tar") }, "nothing of it is downloaded")
        // the same for the system
        feed.releases = []
        try feed.release("system-update-v0.3.1", version: "0.3.1", signedBy: Curve25519.Signing.PrivateKey())
        let system = await feed.updates.check(app: "0.2.0", system: "0.2.0")
        XCTAssertNil(system.system)
        XCTAssertEqual(system.newerOut?.version, "0.3.1")
        XCTAssertEqual(system.newerOut?.refused, true)
        // a signature that can't be fetched now says nothing about it
        feed.files["system-update-v0.3.1/manifest.json.sig"] = nil
        let cut = await feed.updates.check(app: "0.2.0", system: "0.2.0")
        XCTAssertTrue(cut.failed)
        XCTAssertNil(cut.newerOut)
        feed.releases = []
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        feed.withdrawn.app = ["0.3.0"]
        let withdrawn = await feed.updates.check(app: "0.2.0", system: nil)
        XCTAssertNil(withdrawn.app)
        XCTAssertNil(withdrawn.newerOut)
        XCTAssertFalse(withdrawn.failed)
    }

    func testWithoutTheListOfWithdrawnUpdatesNothingIsOffered() async throws {
        let feed = Feed()
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        feed.listIsThere = false
        let answer = await feed.updates.check(app: "0.2.0", system: nil)
        XCTAssertNil(answer.app)
        XCTAssertTrue(answer.failed)
    }

    func testNoNetworkIsSaidAsFailed() async {
        var updates = Feed().updates
        updates.transport = UpdateTransport { _ in throw URLError(.notConnectedToInternet) }
        let answer = await updates.check(app: "0.1", system: "0.2.0")
        XCTAssertTrue(answer.failed)
        XCTAssertNil(answer.app)
    }
}
