import CryptoKit
import XCTest
import AnathemaKit
@testable import AnathemaEngine

final class DriverReleaseTests: XCTestCase {
    private let driver = Data("a driver's tar".utf8)

    /// A drivers release as `drivers-update.sh` makes it.
    private func release(_ feed: Feed, version: String = "1.0.0", signedBy: Curve25519.Signing.PrivateKey? = nil) throws {
        let hash = SHA256.hash(data: driver).map { String(format: "%02x", $0) }.joined()
        func entry(_ name: String, _ extra: String) -> String {
            """
            {"name":"\(name).kext.tar","target":"esp:anathema/drivers/\(name).kext.tar","component":"kexts","sha256":"\(hash)","size":\(driver.count),
             "match":{"pci":[{"vendor":"14e4","device":"4359"}]}\(extra)}
            """
        }
        let manifest = Data("""
        {"format":1,"kind":"drivers","version":"\(version)","files":[\(entry("Net", #","level":"approved","title":"My Network","version":"2.1","about":"Wired.""#)),\(entry("Raw", ""))]}
        """.utf8)
        let tag = "drivers-v\(version)"
        feed.files["\(tag)/manifest.json"] = manifest
        feed.files["\(tag)/manifest.json.sig"] = Data(try (signedBy ?? feed.key).signature(for: manifest).base64EncodedString().utf8)
        feed.files["\(tag)/Net.kext.tar"] = driver
        feed.files["\(tag)/Raw.kext.tar"] = driver
        feed.releases.append((tag, ["manifest.json", "manifest.json.sig", "Net.kext.tar", "Raw.kext.tar"]))
    }

    func testTheSignedReleaseSaysWhatThereIsAndOnlyTheChosenDriverIsDownloaded() async throws {
        let feed = Feed()
        try release(feed)
        let drivers = PCDrivers(updates: feed.updates)
        let found = await drivers.newest()
        let listed = try XCTUnwrap(found)
        XCTAssertEqual(listed.drivers.map(\.name), ["My Network", "Raw"])
        XCTAssertEqual(listed.drivers.map(\.version), ["2.1", "1.0.0"])
        XCTAssertEqual(listed.drivers.map(\.level), [.approved, .test], "what doesn't say it is approved is a test")
        XCTAssertFalse(feed.asked.contains { $0.hasSuffix(".kext.tar") }, "nothing is downloaded to look")
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("release-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let files = try await drivers.download(listed.drivers[0], of: listed, into: folder)
        XCTAssertEqual(files.map(\.path), ["manifest.json", "manifest.json.sig", "revoked.json", "revoked.json.sig", "Net.kext.tar"])
        XCTAssertEqual(try Data(contentsOf: files[4].url), driver)
        XCTAssertFalse(feed.asked.contains { $0.hasSuffix("Raw.kext.tar") })
    }

    func testWithoutAListThatCanBeTrustedThereIsNone() async throws {
        let wrongKey = Feed()
        try release(wrongKey, signedBy: Curve25519.Signing.PrivateKey())
        let unsigned = await PCDrivers(updates: wrongKey.updates).newest()
        XCTAssertNil(unsigned)
        let noList = Feed()
        try release(noList)
        noList.listIsThere = false
        let unchecked = await PCDrivers(updates: noList.updates).newest()
        XCTAssertNil(unchecked, "the list of withdrawn updates is missing")
        var offline = Feed().updates
        offline.transport = UpdateTransport { _ in throw URLError(.notConnectedToInternet) }
        let unreachable = await PCDrivers(updates: offline).newest()
        XCTAssertNil(unreachable)
    }

    func testNoDriversReleaseYetIsAnEmptyListAndNoFailure() async throws {
        let feed = Feed()
        let nothing = await PCDrivers(updates: feed.updates).newest()
        XCTAssertEqual(nothing?.drivers, [])
        try feed.release("app-v0.3.0", version: "0.3.0", kind: "app")
        let others = await PCDrivers(updates: feed.updates).newest()
        XCTAssertEqual(others?.drivers, [], "releases, none of them drivers")
    }

    func testAWrongDownloadIsNotHandedOn() async throws {
        let feed = Feed()
        try release(feed)
        let drivers = PCDrivers(updates: feed.updates)
        let found = await drivers.newest()
        let listed = try XCTUnwrap(found)
        feed.files["drivers-v1.0.0/Net.kext.tar"] = Data("A driver's tar".utf8)
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("release-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        do {
            _ = try await drivers.download(listed.drivers[0], of: listed, into: folder)
            XCTFail("another content than the signed one")
        } catch {}
    }

    /// The file arrived, and it isn't what was signed: not the connection's fault. A connection that fails stays one.
    func testADamagedDownloadIsToldApartFromNoNetwork() async throws {
        let feed = Feed()
        try release(feed)
        let drivers = PCDrivers(updates: feed.updates)
        let found = await drivers.newest()
        let listed = try XCTUnwrap(found)
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("release-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        func code(_ from: PCDrivers) async -> String? {
            do { _ = try await from.download(listed.drivers[0], of: listed, into: folder); return nil }
            catch { return (error as? DriverFault)?.code ?? "not the file" }
        }
        let good = feed.files
        // one byte changed, too short, too long, another signature
        for (name, bytes) in [("Net.kext.tar", Data("A driver's tar".utf8)), ("Net.kext.tar", Data("a driver".utf8)),
                              ("Net.kext.tar", driver + Data("x".utf8)), ("manifest.json.sig", Data("AAAA".utf8))] {
            feed.files = good
            feed.files["drivers-v1.0.0/\(name)"] = bytes
            let said = await code(drivers)
            XCTAssertEqual(said, "damaged-download", "\(name), \(bytes.count) bytes")
        }
        feed.files = good
        var offline = feed.updates
        offline.downloads = DownloadTransport { _ in throw URLError(.notConnectedToInternet) }
        let unreachable = await code(PCDrivers(updates: offline))
        XCTAssertEqual(unreachable, "not the file")
    }

    func testMatchRules() {
        var pc = PCHardware()
        pc.pci = [.init(vendor: "10ec", device: "8125", subsystem: "1043:87d7")]
        pc.usb = [.init(vendor: "0bda", product: "8153")]
        pc.acpi = ["PNP0C50"]
        pc.cpuVendor = "GenuineIntel"
        pc.cpuFeatures = ["avx2", "sse4.2"]
        pc.build = "26C62"
        func parts(_ match: DriverMatch, builds: [String]? = nil) -> Set<String>? {
            pc.parts(for: ListedDriver(file: "a.kext.tar", name: "a", version: "1", match: match, builds: builds))
        }
        XCTAssertEqual(parts(DriverMatch(pci: [.init(vendor: "10ec", device: "8125")])), ["pci:10ec:8125"])
        XCTAssertEqual(parts(DriverMatch(pci: [.init(vendor: "10ec", device: "8125", subsystem: "1043:87d7")])), ["pci:10ec:8125"])
        XCTAssertEqual(parts(DriverMatch(acpi: ["PNP0C50"], usb: [.init(vendor: "0bda", product: "8153")])), ["usb:0bda:8153"])
        XCTAssertEqual(parts(DriverMatch(cpu: .init(vendor: "GenuineIntel", features: ["avx2"]))), [])
        XCTAssertNil(parts(DriverMatch(pci: [.init(vendor: "10ec", device: "8168")])))
        XCTAssertNil(parts(DriverMatch(pci: [.init(vendor: "10ec", device: "8125", subsystem: "1043:0000")])))
        XCTAssertNil(parts(DriverMatch(pci: [.init(vendor: "10ec", device: "8125")], usb: [.init(vendor: "0bda", product: "1")])))
        XCTAssertNil(parts(DriverMatch(cpu: .init(vendor: "AuthenticAMD"))))
        XCTAssertNil(parts(DriverMatch(cpu: .init(features: ["avx512f"]))))
        XCTAssertNil(parts(DriverMatch()))
        XCTAssertNil(parts(DriverMatch(acpi: ["PNP0C50"]), builds: ["27A1"]))
        XCTAssertEqual(parts(DriverMatch(acpi: ["PNP0C50"]), builds: ["26C62"]), [])
    }
}
