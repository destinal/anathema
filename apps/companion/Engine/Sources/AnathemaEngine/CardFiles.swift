import Foundation
import SystemConfiguration

// Files a card's maker gives out and its driver can't do without (firmware). They come with Anathema and are kept on this PC; only what
// isn't there is downloaded. `anathema-driver firmware` finds out what a card lacks and gets it as this person; the driver
// service puts it in place, after the password and only when it is on its own list (docs/driver-manager.md).

/// What this PC lacks.
public struct CardNeed: Decodable, Sendable, Equatable {
    public struct Maker: Decodable, Sendable, Equatable {
        /// "Wi-Fi card", "Bluetooth adapter", "graphics card".
        public var parts: [String]
        /// What has to be downloaded. 0: the files are on this PC already.
        public var bytes: Int64
        public var isHere: Bool { bytes == 0 }
        public init(parts: [String], bytes: Int64) { self.parts = parts; self.bytes = bytes }
    }
    public var makers: [Maker]
    public init(makers: [Maker]) { self.makers = makers }
}

/// What one click adds.
public struct CardPlan: Sendable, Equatable {
    public var now: [CardNeed.Maker]
    /// Has to be downloaded, and this PC isn't online.
    public var waiting: [CardNeed.Maker]
    /// For `anathema-driver firmware`.
    public var arguments: [String]

    public init(_ makers: [CardNeed.Maker], online: Bool) {
        now = makers.filter { online || $0.isHere }
        waiting = makers.filter { !online && !$0.isHere }
        arguments = online ? [] : ["--offline"]
    }
}

/// When the job that runs at login speaks of missing files, for somebody who never opens the app: once, and again only after nothing was
/// missing in between (another card was put in). Without a connection only of cards whose files are on this PC already.
public struct CardNotice {
    let defaults: UserDefaults
    public init(_ defaults: UserDefaults) { self.defaults = defaults }

    /// Nil: nothing to say.
    public func due(_ need: CardNeed?, online: Bool = true) -> [String]? {
        guard let need else { defaults.removeObject(forKey: "toldCardFiles"); return nil }
        let parts = Set(CardPlan(need.makers, online: online).now.flatMap(\.parts)).sorted()
        return parts.isEmpty || parts == defaults.stringArray(forKey: "toldCardFiles") ? nil : parts
    }
    public func told(_ parts: [String]) { defaults.set(parts, forKey: "toldCardFiles") }

    /// A way out of this PC, of any kind. Nothing is sent.
    public static var online: Bool {
        var any = sockaddr_in(), flags = SCNetworkReachabilityFlags()
        any.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        any.sin_family = sa_family_t(AF_INET)
        let way = withUnsafePointer(to: &any) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { SCNetworkReachabilityCreateWithAddress(nil, $0) } }
        guard let way, SCNetworkReachabilityGetFlags(way, &flags) else { return false }
        return flags.contains(.reachable) && !flags.contains(.connectionRequired)
    }
}

public struct CardProgram: Sendable {
    public var program: String
    /// `--pci` and `--usb` with this PC's cards.
    public var cards: [String]

    public init(program: String = "/Library/Anathema/anathema-driver", cards: [String]? = nil) {
        self.program = program
        self.cards = cards ?? Self.cards(pci: RealHardwareProbe.devices("IOPCIDevice"), usb: RealHardwareProbe.devices("IOUSBHostDevice"))
    }

    static func cards(pci: [RegNode], usb: [RegNode]) -> [String] {
        func id(_ v: UInt32, _ d: UInt32) -> String { String(format: "%04x:%04x", v & 0xffff, d & 0xffff) }
        let cards = pci.compactMap { n in n.vendor.flatMap { v in n.device.map { id(v, $0) } } }
        let plugs = usb.compactMap { n -> String? in
            guard let v = n.usbVendor, let d = n.usbProduct else { return nil }
            let bluetooth = n.usbClass == 0xe0 || n.descendants.contains { $0.interfaceClass == 0xe0 }
            return id(UInt32(truncatingIfNeeded: v), UInt32(truncatingIfNeeded: d)) + (bluetooth ? ":bt" : "")
        }
        return ["--pci", Set(cards).sorted().joined(separator: ","), "--usb", Set(plugs).sorted().joined(separator: ",")]
    }

    /// Without the network. Nil when nothing is missing, or when this Anathema can't tell.
    public func needs() async -> CardNeed? {
        let need = Need()
        _ = try? await run(["--needed"], DriverCall()) { if $0.event == "firmware-needed" { need.set($0.makers) } }
        return need.makers.isEmpty ? nil : CardNeed(makers: need.makers)
    }

    /// Gets the files of a plan and checks them; none when nothing is missing any more. `progress`: from 0 to 1.
    public func get(_ plan: CardPlan, call: DriverCall, progress: @escaping @Sendable (Double) -> Void) async throws -> [DriverService.File] {
        let said = Said()
        let code = try await run(plan.arguments, call) { line in
            said.took(line)
            if line.event == "progress", line.unit == "bytes", let done = line.done, let total = line.total, total > 0 { progress(min(1, done / total)) }
        }
        if call.wasCancelled { throw DriverFault("cancelled") }
        if let fault = said.fault { throw fault }
        guard code == 0 else { throw DriverFault("internal", detail: "exit \(code)") }
        return said.files
    }

    struct Line: Decodable {
        struct File: Decodable { var path: String; var size: Int }
        var event: String
        var makers: [CardNeed.Maker]?
        var unit, code: String?
        var done, total: Double?
        var neededMb, freeMb: Int?
        var files: [File]?
    }

    // both are filled on the one thread that reads, and read once it has ended
    private final class Need: @unchecked Sendable {
        var makers: [CardNeed.Maker] = []
        func set(_ m: [CardNeed.Maker]?) { makers = m ?? [] }
    }
    private final class Said: @unchecked Sendable {
        var files: [DriverService.File] = [], fault: DriverFault?
        func took(_ l: Line) {
            switch l.event {
            case "firmware-ready":
                files = (l.files ?? []).map { .init(path: ($0.path as NSString).lastPathComponent, size: $0.size, url: URL(filePath: $0.path)) }
            case "error":
                var f = DriverFault(l.code ?? "internal"); f.neededMb = l.neededMb; f.freeMb = l.freeMb
                fault = f
            default: break
            }
        }
    }

    private func run(_ more: [String], _ call: DriverCall, _ line: @escaping @Sendable (Line) -> Void) async throws -> Int32 {
        let process = Process(), out = Pipe()
        process.executableURL = URL(filePath: program)
        process.arguments = ["firmware"] + cards + more
        process.standardOutput = out
        process.standardError = FileHandle.nullDevice
        process.standardInput = FileHandle.nullDevice
        nonisolated(unsafe) let started = process
        let reading = out.fileHandleForReading
        return try await withCheckedThrowingContinuation { continuation in
            Thread.detachNewThread {
                do { try started.run() } catch { return continuation.resume(throwing: DriverFault("internal", detail: "start")) }
                guard call.began({ started.terminate() }) else { started.waitUntilExit(); return continuation.resume(throwing: DriverFault("cancelled")) }
                let decoder = DriverService.decoder
                var buffer = Data()
                while case let chunk = reading.availableData, !chunk.isEmpty {
                    buffer.append(chunk)
                    while let end = buffer.firstIndex(of: 0x0A) {
                        if let l = try? decoder.decode(Line.self, from: Data(buffer[buffer.startIndex..<end])) { line(l) }
                        buffer.removeSubrange(buffer.startIndex...end)
                    }
                }
                started.waitUntilExit()
                call.done()
                continuation.resume(returning: started.terminationStatus)
            }
        }
    }

    /// Whether this PC has a way to the internet at all: known at once, where a download takes a minute to give up.
    public static var online: Bool {
        guard let to = SCNetworkReachabilityCreateWithName(nil, "gitlab.com") else { return true }
        var flags = SCNetworkReachabilityFlags()
        return !SCNetworkReachabilityGetFlags(to, &flags) || flags.contains(.reachable) && !flags.contains(.connectionRequired)
    }
}
