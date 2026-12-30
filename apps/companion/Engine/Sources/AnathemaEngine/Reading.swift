import CoreAudio
import CoreGraphics
import Foundation
import IOKit
import Metal
import SystemConfiguration
import AnathemaKit

/// What the engine can tell about this PC, read without changing anything. A value that can't be read is nil or
/// missing, never guessed.
public struct PCReading: Sendable, Equatable {
    public var name: String?
    /// SMBIOS type 3.
    public var chassis: Int?
    public var processor: String?
    public var memoryTotal: Int64 = 0
    public var memoryUsed: Int64?
    public var drive: Int64?
    public var parts: [ReadPart] = []
    /// Every chip that works, as "pci:14e4:4359", also one that has no row of its own in `parts`.
    public var chipsInUse: Set<String> = []
    public var macOS: String?
    /// The installed system, as people are told it. Nil on a Mac without Anathema.
    public var anathema: String?
    /// The same as install.json has it, for comparing with releases.
    public var system: String?
    public var loader: String?
    public var drivers: String?
    public var otherSystems: [String] = []
    /// The hardware report's text, already cleaned.
    public var details = ""

    public init() {}
}

public struct ReadPart: Sendable, Equatable {
    public enum Kind: Sendable { case graphics, wifi, cable, sound, usb }
    public enum State: Int, Sendable { case works, partly, notYet }
    public var kind: Kind
    public var model: String
    public var state: State
    /// "pci:14e4:4359" or "usb:0bda:8179", to find drivers for it. Nil for a chip that has neither.
    public var hardware: String?
    public init(_ kind: Kind, _ model: String, _ state: State, hardware: String? = nil) {
        self.kind = kind; self.model = model; self.state = state; self.hardware = hardware
    }
}

public struct ReadDrive: Sendable, Equatable {
    /// The BSD name, "disk4".
    public var id: String
    public var name: String
    public var bytes: Int64
    /// The names of its mounted volumes. Empty when none is mounted: what is on it is then not known.
    public var volumes: [String]
    public init(id: String, name: String, bytes: Int64, volumes: [String]) {
        self.id = id; self.name = name; self.bytes = bytes; self.volumes = volumes
    }
}

public enum PCEngine {
    /// `appVersion` is this app's own.
    public static func read(appVersion: String) -> PCReading {
        let info = RealSystemInfo().read()
        let probe = RealHardwareProbe()
        let snapshot = probe.snapshot(info: info, appVersion: appVersion)
        var r = PCReading()
        let table = smbiosTable()
        r.name = productName(SMBIOSNames.parse(table).system) ?? macModel()
        r.chassis = SMBIOSNames.parse(table).chassis
        r.processor = snapshot.processor == SystemInfo.unknown ? nil : snapshot.processor
        r.memoryTotal = snapshot.memory
        r.memoryUsed = memoryUsed()
        r.drive = startDriveSize()
        r.parts = parts(from: Parts.all(snapshot))
        fillFromMac(&r.parts)
        r.chipsInUse = chipsInUse(Parts.all(snapshot))
        r.macOS = info.macOSVersion == SystemInfo.unknown ? nil : info.macOSVersion
        r.anathema = info.install.map { InstallInfo.shown($0.system) }
        r.system = info.install?.system
        r.loader = info.install?.components["loader"]
        r.drivers = info.install?.components["kexts"].map { InstallInfo.shown($0) }
        r.otherSystems = Systems.found(on: internalDisks())
        r.details = HardwareReport.text(snapshot, scrubber: probe.identity())
        return r
    }

    // MARK: parts

    static func chipsInUse(_ all: [Part]) -> Set<String> {
        Set(all.filter { $0.state == .working }.map(hardwareID))
    }

    private static func hardwareID(_ part: Part) -> String { "\(part.bus.lowercased()):\(part.id)" }

    /// One row per kind the app shows. Of several chips the one that works best speaks for the kind.
    static func parts(from all: [Part]) -> [ReadPart] {
        func best(_ kind: PartKindName, _ as_: ReadPart.Kind) -> ReadPart? {
            all.filter { $0.kind == kind }.map { part in
                let state: ReadPart.State = switch part.state {
                case .working: .works
                case .unaccelerated: .partly
                case .unsupported: .notYet
                }
                return ReadPart(as_, part.bus == "USB" ? "USB adapter" : part.name, state, hardware: hardwareID(part))
            }.min { $0.state.rawValue < $1.state.rawValue }
        }
        return [best(.graphics, .graphics), best(.wifi, .wifi), best(.wired, .cable), best(.sound, .sound),
                best(.usbController, .usb)].compactMap { $0 }
    }

    /// A Mac's own chips are not PCI devices. Only what macOS itself names is added, and only what is in use.
    static func fillFromMac(_ parts: inout [ReadPart]) {
        guard isAppleSilicon else { return }
        func missing(_ kind: ReadPart.Kind) -> Bool { !parts.contains { $0.kind == kind } }
        if missing(.graphics), let gpu = MTLCopyAllDevices().first?.name { parts.append(ReadPart(.graphics, gpu, .works)) }
        for interface in SCNetworkInterfaceCopyAll() as? [SCNetworkInterface] ?? [] {
            let type = SCNetworkInterfaceGetInterfaceType(interface) as String?
            if type == kSCNetworkInterfaceTypeIEEE80211 as String, missing(.wifi) { parts.append(ReadPart(.wifi, "Built-in Wi-Fi", .works)) }
        }
        if missing(.sound), let sound = builtInOutput() { parts.append(ReadPart(.sound, sound, .works)) }
    }

    static var isAppleSilicon: Bool { Native.sysctlInt64("hw.optional.arm64") == 1 || Native.sysctlString("hw.machine") == "arm64" }

    /// Built-in outputs only: the name of a headset or a speaker may carry its owner's name.
    static func builtInOutput() -> String? {
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDevices, mScope: kAudioObjectPropertyScopeGlobal,
                                                 mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        let system = AudioObjectID(kAudioObjectSystemObject)
        guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr, size > 0 else { return nil }
        var ids = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
        guard AudioObjectGetPropertyData(system, &address, 0, nil, &size, &ids) == noErr else { return nil }
        for id in ids {
            var transport: UInt32 = 0
            var four = UInt32(MemoryLayout<UInt32>.size)
            var a = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyTransportType, mScope: kAudioObjectPropertyScopeGlobal,
                                               mElement: kAudioObjectPropertyElementMain)
            guard AudioObjectGetPropertyData(id, &a, 0, nil, &four, &transport) == noErr, transport == kAudioDeviceTransportTypeBuiltIn else { continue }
            var streams: UInt32 = 0
            var s = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyStreams, mScope: kAudioObjectPropertyScopeOutput,
                                               mElement: kAudioObjectPropertyElementMain)
            guard AudioObjectGetPropertyDataSize(id, &s, 0, nil, &streams) == noErr, streams > 0 else { continue }
            var name: Unmanaged<CFString>?
            var pointer = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
            var n = AudioObjectPropertyAddress(mSelector: kAudioObjectPropertyName, mScope: kAudioObjectPropertyScopeGlobal,
                                               mElement: kAudioObjectPropertyElementMain)
            guard AudioObjectGetPropertyData(id, &n, 0, nil, &pointer, &name) == noErr, let text = name?.takeRetainedValue() else { continue }
            return text as String
        }
        return nil
    }

    // MARK: the PC's name and kind

    static func smbiosTable() -> Data {
        let entry = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSMBIOS"))
        guard entry != 0 else { return Data() }
        defer { IOObjectRelease(entry) }
        return IORegistryEntryCreateCFProperty(entry, "SMBIOS" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? Data ?? Data()
    }

    static func macModel() -> String? {
        let entry = IORegistryEntryFromPath(kIOMainPortDefault, "IODeviceTree:/product")
        guard entry != 0 else { return nil }
        defer { IOObjectRelease(entry) }
        return HardwareParsing.text(IORegistryEntryCreateCFProperty(entry, "product-name" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue())
    }

    /// Board makers leave these in when they fill nothing in.
    static let filler = ["to be filled", "system product name", "system manufacturer", "default string", "o.e.m", "not applicable",
                         "not specified", "system version", "standard pc"]

    static func productName(_ system: (maker: String?, product: String?)) -> String? {
        func real(_ s: String?) -> String? {
            guard let s, !s.isEmpty, !filler.contains(where: { s.lowercased().contains($0) }) else { return nil }
            return s
        }
        guard let product = real(system.product) else { return nil }
        guard var maker = real(system.maker) else { return product }
        for tail in [" Inc.", " Inc", " Computer Corporation", " Corporation", " Co., Ltd.", ", Inc.", " Technology"] {
            maker = maker.replacingOccurrences(of: tail, with: "")
        }
        return product.lowercased().hasPrefix(maker.lowercased()) ? product : "\(maker) \(product)"
    }

    // MARK: memory and drives

    static func memoryUsed() -> Int64? {
        var stats = vm_statistics64()
        var count = mach_msg_type_number_t(MemoryLayout<vm_statistics64>.size / MemoryLayout<integer_t>.size)
        let result = withUnsafeMutablePointer(to: &stats) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { host_statistics64(mach_host_self(), HOST_VM_INFO64, $0, &count) }
        }
        guard result == KERN_SUCCESS, let page = Native.sysctlInt64("hw.pagesize") else { return nil }
        return (Int64(stats.active_count) + Int64(stats.wire_count) + Int64(stats.compressor_page_count)) * page
    }

    private static func property(_ entry: io_registry_entry_t, _ key: String) -> Any? {
        IORegistryEntryCreateCFProperty(entry, key as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
    }

    private static func inherited(_ entry: io_registry_entry_t, _ key: String) -> Any? {
        IORegistryEntrySearchCFProperty(entry, kIOServicePlane, key as CFString, kCFAllocatorDefault,
                                        IOOptionBits(kIORegistryIterateRecursively | kIORegistryIterateParents))
    }

    /// The physical drive macOS starts from: up from the volume to the last whole disk.
    static func startDriveSize() -> Int64? {
        var fs = statfs()
        guard statfs("/", &fs) == 0 else { return nil }
        let device = withUnsafeBytes(of: fs.f_mntfromname) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        let bsd = device.replacingOccurrences(of: "/dev/", with: "")
        guard let match = IOBSDNameMatching(kIOMainPortDefault, 0, bsd) else { return nil }
        var entry = IOServiceGetMatchingService(kIOMainPortDefault, match)
        var size: Int64?
        while entry != 0 {
            if IOObjectConformsTo(entry, "IOMedia") != 0, property(entry, "Whole") as? Bool == true {
                size = (property(entry, "Size") as? NSNumber)?.int64Value
            }
            var parent: io_registry_entry_t = 0
            let up = IORegistryEntryGetParentEntry(entry, kIOServicePlane, &parent)
            IOObjectRelease(entry)
            entry = up == KERN_SUCCESS ? parent : 0
        }
        return size
    }

    private static func media(_ body: (io_registry_entry_t, String) -> Void) {
        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOMedia"), &iterator) == KERN_SUCCESS else { return }
        defer { IOObjectRelease(iterator) }
        var entry = IOIteratorNext(iterator)
        while entry != 0 {
            if let bsd = property(entry, "BSD Name") as? String { body(entry, bsd) }
            IOObjectRelease(entry)
            entry = IOIteratorNext(iterator)
        }
    }

    private static func location(_ entry: io_registry_entry_t) -> (interconnect: String?, location: String?) {
        let p = inherited(entry, "Protocol Characteristics") as? [String: Any]
        return (p?["Physical Interconnect"] as? String, p?["Physical Interconnect Location"] as? String)
    }

    /// The partition types of each drive inside the PC.
    static func internalDisks() -> [[String]] {
        var disks: [String: [String]] = [:]
        media { entry, bsd in
            guard property(entry, "Whole") as? Bool != true, location(entry).location == "Internal",
                  let type = property(entry, "Content") as? String else { return }
            let whole = "disk" + bsd.dropFirst(4).prefix { $0.isNumber }
            disks[whole, default: []].append(type.uppercased())
        }
        return Array(disks.values)
    }

    /// USB drives, for the list only. The drives inside the PC never get here.
    public static func usbDrives() -> [ReadDrive] {
        var drives: [ReadDrive] = []
        media { entry, bsd in
            guard property(entry, "Whole") as? Bool == true, location(entry).interconnect == "USB",
                  let size = (property(entry, "Size") as? NSNumber)?.int64Value, size > 0 else { return }
            var buffer = [CChar](repeating: 0, count: 128)
            IORegistryEntryGetName(entry, &buffer)
            var name = String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
            if name.hasSuffix(" Media") { name = String(name.dropLast(6)) }
            drives.append(ReadDrive(id: bsd, name: name.isEmpty ? "USB drive" : name, bytes: size, volumes: volumes(on: bsd)))
        }
        return drives.sorted { $0.id < $1.id }
    }

    static func volumes(on disk: String) -> [String] {
        let urls = FileManager.default.mountedVolumeURLs(includingResourceValuesForKeys: [.volumeNameKey], options: [.skipHiddenVolumes]) ?? []
        return urls.compactMap { url in
            var fs = statfs()
            guard statfs(url.path, &fs) == 0 else { return nil }
            let device = withUnsafeBytes(of: fs.f_mntfromname) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
            guard device == "/dev/\(disk)" || device.hasPrefix("/dev/\(disk)s") else { return nil }
            return try? url.resourceValues(forKeys: [.volumeNameKey]).volumeName
        }
    }
}

/// Which other systems the drives inside the PC hold, going by their partition types.
public enum Systems {
    static let esp = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"
    static let microsoftReserved = "E3C9E316-0B5C-4DB8-817D-F92DF00215AE"
    static let windowsData = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"
    static let linux: Set<String> = ["0FC63DAF-8483-4772-8E79-3D69D8477DE4", "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709"]

    /// macOS names the types it knows ("EFI", "Microsoft Basic Data") and gives the id of the others.
    static func same(_ type: String) -> String {
        switch type.uppercased() {
        case "EFI": return esp
        case "MICROSOFT RESERVED": return microsoftReserved
        case "MICROSOFT BASIC DATA", "WINDOWS_NTFS": return windowsData
        case "LINUX FILESYSTEM", "LINUX": return "0FC63DAF-8483-4772-8E79-3D69D8477DE4"
        default: return type.uppercased()
        }
    }

    /// A system needs its start partition on the same drive: a data drive Windows once touched has none.
    public static func found(on disks: [[String]]) -> [String] {
        var windows = false, penguin = false
        for disk in disks {
            let types = Set(disk.map(same))
            guard types.contains(esp) else { continue }
            if types.contains(microsoftReserved) && types.contains(windowsData) { windows = true }
            if !types.isDisjoint(with: linux) { penguin = true }
        }
        return (windows ? ["Windows"] : []) + (penguin ? ["Linux"] : [])
    }
}

/// The two SMBIOS strings and the one number the engine's own parser leaves out.
public struct SMBIOSNames {
    public var system: (maker: String?, product: String?) = (nil, nil)
    public var chassis: Int?

    public static func parse(_ data: Data) -> SMBIOSNames {
        let t = [UInt8](data)
        var out = SMBIOSNames()
        var at = 0
        while at + 4 <= t.count {
            let kind = t[at], len = Int(t[at + 1])
            guard len >= 4, at + len <= t.count else { break }
            var end = at + len
            while end + 1 < t.count, !(t[end] == 0 && t[end + 1] == 0) { end += 1 }
            let strings = t[(at + len)..<min(end, t.count)].split(separator: 0, omittingEmptySubsequences: false)
                .map { String(decoding: $0, as: UTF8.self).trimmingCharacters(in: .whitespaces) }
            func s(_ offset: Int) -> String? {
                guard offset < len else { return nil }
                let n = Int(t[at + offset])
                return n >= 1 && n <= strings.count && !strings[n - 1].isEmpty ? strings[n - 1] : nil
            }
            if kind == 1 { out.system = (s(4), s(5)) }
            // the top bit says whether the case has a lock
            if kind == 3, len > 5 { out.chassis = Int(t[at + 5] & 0x7f) }
            if kind == 127 { break }
            at = end + 2
        }
        return out
    }
}
