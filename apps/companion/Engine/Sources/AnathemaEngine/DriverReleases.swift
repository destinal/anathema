import Foundation
import IOKit
import AnathemaKit

// The drivers of the newest signed release (`drivers-vX.Y.Z`): which there are, which fit this PC, and the download of a
// chosen one. Nothing here is what makes a driver count as ours: the driver service checks all of it again.

public struct ListedDriver: Sendable, Equatable, Identifiable {
    public enum Level: String, Sendable { case approved, test }
    /// "Net.kext.tar"
    public var file: String
    public var name, version, about: String
    public var level: Level
    public var bytes: Int
    public var match: DriverMatch
    /// The macOS builds it is for. Nil when the release doesn't say.
    public var builds: [String]?
    public var id: String { file }

    public init(file: String, name: String, version: String, about: String = "", level: Level = .approved, bytes: Int = 0,
                match: DriverMatch = DriverMatch(), builds: [String]? = nil) {
        self.file = file; self.name = name; self.version = version; self.about = about; self.level = level
        self.bytes = bytes; self.match = match; self.builds = builds
    }
}

public struct DriverRelease: Sendable, Equatable {
    public var version: String
    public var drivers: [ListedDriver]
    var assets: [ReleaseAsset]
    /// The list of withdrawn updates this release was checked against, with its signature.
    var cleared: SignedRevocations?

    public init(version: String, drivers: [ListedDriver]) {
        self.version = version; self.drivers = drivers; assets = []
    }
}

public struct PCDrivers: Sendable {
    var updates: PCUpdates

    /// GitHub, or the test feed named by the `UpdateFeedURL` default.
    public init(defaults: UserDefaults = .standard) { updates = PCUpdates(defaults: defaults) }
    init(updates: PCUpdates) { self.updates = updates }

    private var stager: UpdateStager { UpdateStager(transport: updates.downloads, key: updates.key) }

    /// A release without drivers when the feed answered and has none. Nil when there is no list that can be trusted:
    /// the feed unreachable, a bad signature, or the list of withdrawn updates missing.
    public func newest() async -> DriverRelease? {
        let checker = updates.checker(.drivers, installed: "0.0.0")
        let outcome = await checker.outcome(useCache: false)
        if outcome == .upToDate { return DriverRelease(version: "", drivers: []) }
        guard case .available(let found) = outcome, let assets = found.assets,
              let manifest = try? await stager.loadManifest(assets: assets, expectedVersion: found.version, installed: nil,
                                                            kind: SystemUpdate.driversKind).manifest,
              let cleared = try? await checker.clearance(for: found.version) else { return nil }
        var release = DriverRelease(version: found.version, drivers: manifest.files.compactMap { file in
            file.match.map { match in
                // what doesn't say it is approved is a test
                ListedDriver(file: file.name, name: file.title ?? String(file.name.dropLast(".kext.tar".count)), version: file.version ?? found.version,
                             about: file.about ?? "", level: file.level.flatMap(ListedDriver.Level.init) ?? .test, bytes: file.size,
                             match: match, builds: file.macos)
            }
        })
        release.assets = assets
        release.cleared = cleared
        return release
    }

    /// Downloads this one driver into the new folder `dir`. Returns what the driver service is sent. What arrived and
    /// isn't what was signed is a `DriverFault` "damaged-download": nothing is wrong with the connection then.
    public func download(_ driver: ListedDriver, of release: DriverRelease, into dir: URL) async throws -> [DriverService.File] {
        do {
            _ = try await stager.stage(assets: release.assets, expectedVersion: release.version, installed: nil, kind: SystemUpdate.driversKind,
                                       into: dir, only: [driver.file]) { _ in }
        } catch let error as StageError {
            switch error {
            case .signature, .manifest, .versionMismatch, .hashMismatch, .sizeMismatch, .tooLarge:
                throw DriverFault("damaged-download", detail: error.technical)
            default: throw error
            }
        }
        try release.cleared?.write(into: dir)
        return try [SystemUpdate.manifestName, SystemUpdate.signatureName, RevocationList.listName, RevocationList.signatureName, driver.file].map { name in
            let url = dir.appendingPathComponent(name)
            let size = try FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int ?? 0
            return DriverService.File(path: name, size: size, url: url)
        }
    }
}

/// What a release's match rules are compared with, as the driver service does it (crates/anathema-driver/src/listed.rs).
public struct PCHardware: Sendable, Equatable {
    public struct PCI: Sendable, Equatable {
        public var vendor, device: String
        /// "vvvv:dddd"
        public var subsystem: String?
        public init(vendor: String, device: String, subsystem: String? = nil) { self.vendor = vendor; self.device = device; self.subsystem = subsystem }
    }
    public var pci: [PCI] = []
    public var usb: [DriverMatch.USB] = []
    public var acpi: Set<String> = []
    public var cpuVendor = ""
    public var cpuFeatures: Set<String> = []
    /// "26C62"
    public var build = ""

    public init() {}

    /// Nil when the driver isn't for this PC. Otherwise the parts it is for, as "pci:14e4:4359" or "usb:0bda:8179";
    /// none when it goes by the processor or a part of the board.
    public func parts(for driver: ListedDriver) -> Set<String>? {
        if let builds = driver.builds, !builds.contains(build) { return nil }
        let m = driver.match
        var found: Set<String> = []
        if !m.pci.isEmpty {
            let hits = pci.filter { part in m.pci.contains { $0.vendor == part.vendor && $0.device == part.device && ($0.subsystem == nil || $0.subsystem == part.subsystem) } }
            if hits.isEmpty { return nil }
            found.formUnion(hits.map { "pci:\($0.vendor):\($0.device)" })
        }
        if !m.usb.isEmpty {
            let hits = usb.filter(m.usb.contains)
            if hits.isEmpty { return nil }
            found.formUnion(hits.map { "usb:\($0.vendor):\($0.product)" })
        }
        if !m.acpi.isEmpty, acpi.isDisjoint(with: m.acpi) { return nil }
        if let cpu = m.cpu {
            if let vendor = cpu.vendor, vendor != cpuVendor { return nil }
            if !cpuFeatures.isSuperset(of: cpu.features) { return nil }
        }
        // rules of nothing fit nothing
        return m == DriverMatch() ? nil : found
    }

    public static func read() -> PCHardware {
        func hex(_ n: UInt32) -> String { String(format: "%04x", n & 0xffff) }
        var h = PCHardware()
        h.pci = RealHardwareProbe.devices("IOPCIDevice").compactMap { node in
            guard let vendor = node.vendor, let device = node.device else { return nil }
            let subsystem = node.subVendor.flatMap { v in node.subDevice.map { "\(hex(v)):\(hex($0))" } }
            return PCI(vendor: hex(vendor), device: hex(device), subsystem: subsystem)
        }
        h.usb = RealHardwareProbe.devices("IOUSBHostDevice").compactMap { node in
            guard let vendor = node.usbVendor, let product = node.usbProduct else { return nil }
            return DriverMatch.USB(vendor: hex(UInt32(vendor)), product: hex(UInt32(product)))
        }
        h.acpi = acpiNames()
        h.cpuVendor = Native.sysctlString("machdep.cpu.vendor") ?? ""
        let features = ["machdep.cpu.features", "machdep.cpu.leaf7_features", "machdep.cpu.extfeatures"]
        h.cpuFeatures = Set(features.flatMap { (Native.sysctlString($0) ?? "").lowercased().split(separator: " ").map(String.init) })
        h.build = Native.sysctlString("kern.osversion") ?? ""
        return h
    }

    private static func acpiNames() -> Set<String> {
        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOACPIPlatformDevice"), &iterator) == KERN_SUCCESS else { return [] }
        defer { IOObjectRelease(iterator) }
        var out: Set<String> = []
        var entry = IOIteratorNext(iterator)
        while entry != 0 {
            for key in ["name", "compatible"] {
                let value = IORegistryEntryCreateCFProperty(entry, key as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
                if let data = value as? Data { out.formUnion(data.split(separator: 0).map { String(decoding: $0, as: UTF8.self) }) }
            }
            IOObjectRelease(entry)
            entry = IOIteratorNext(iterator)
        }
        return out
    }
}
