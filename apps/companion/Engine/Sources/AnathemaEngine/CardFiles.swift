import Foundation
import SystemConfiguration

// Files a card's maker gives out and its driver can't do without (firmware). A PC that was set up without the internet
// can lack them. `anathema-driver firmware` finds out and downloads them as this person; the driver service puts them in
// place, after the password and only when they are on its own list (docs/driver-manager.md).

/// What this PC lacks.
public struct CardNeed: Decodable, Sendable, Equatable {
    public struct Maker: Decodable, Sendable, Equatable {
        /// The SHA-256 of the licence's text, which is how a person's yes is passed on.
        public var licence: String
        /// "Wi-Fi card", "Bluetooth adapter", "graphics card".
        public var parts: [String]
        public var bytes: Int64
        public init(licence: String, parts: [String], bytes: Int64) { self.licence = licence; self.parts = parts; self.bytes = bytes }
    }
    public var makers: [Maker]
    public init(makers: [Maker]) { self.makers = makers }
}

public struct CardLicence: Decodable, Sendable, Equatable, Identifiable {
    public var id: String { sha256 }
    public var sha256, text: String
    /// The site the files come from.
    public var from: String?
    public init(sha256: String, text: String, from: String?) { self.sha256 = sha256; self.text = text; self.from = from }
}

/// When the job that runs at login speaks of missing files, for somebody who never opens the app: once, and again only after nothing was
/// missing in between (another card was put in). Not without a connection, because the files come from the internet.
public struct CardNotice {
    let defaults: UserDefaults
    public init(_ defaults: UserDefaults) { self.defaults = defaults }

    /// Nil: nothing to say.
    public func due(_ need: CardNeed?) -> [String]? {
        guard let need else { defaults.removeObject(forKey: "toldCardFiles"); return nil }
        let parts = Set(need.makers.flatMap(\.parts)).sorted()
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

public enum CardAnswer: Sendable, Equatable {
    case nothing
    /// To be read and agreed to first.
    case licences([CardLicence])
    /// Everything that was agreed to is downloaded and checked.
    case ready([DriverService.File])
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

    /// Asks for the licences, or downloads what belongs to the accepted ones. `progress`: from 0 to 1.
    public func get(accepted: [String], call: DriverCall, progress: @escaping @Sendable (Double) -> Void) async throws -> CardAnswer {
        let said = Said()
        let code = try await run(accepted.isEmpty ? [] : ["--accept-licence", accepted.joined(separator: ",")], call) { line in
            said.took(line)
            if line.event == "progress", line.unit == "bytes", let done = line.done, let total = line.total, total > 0 { progress(min(1, done / total)) }
        }
        if call.wasCancelled { throw DriverFault("cancelled") }
        if let fault = said.fault { throw fault }
        if !said.files.isEmpty { return .ready(said.files) }
        if code == 3, !said.licences.isEmpty { return .licences(said.licences) }
        if code == 0 { return .nothing }
        throw DriverFault("internal", detail: "exit \(code)")
    }

    struct Line: Decodable {
        struct File: Decodable { var path: String; var size: Int }
        var event: String
        var makers: [CardNeed.Maker]?
        var sha256, text, from, unit, code: String?
        var done, total: Double?
        var neededMb, freeMb: Int?
        /// The names in "firmware-licence" are of no use here.
        var files: [File]?
        enum Key: String, CodingKey { case event, makers, sha256, text, from, unit, code, done, total, neededMb, freeMb, files }
        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: Key.self)
            event = try c.decode(String.self, forKey: .event)
            makers = try c.decodeIfPresent([CardNeed.Maker].self, forKey: .makers)
            sha256 = try? c.decode(String.self, forKey: .sha256); text = try? c.decode(String.self, forKey: .text)
            from = try? c.decode(String.self, forKey: .from); unit = try? c.decode(String.self, forKey: .unit)
            code = try? c.decode(String.self, forKey: .code)
            done = try? c.decode(Double.self, forKey: .done); total = try? c.decode(Double.self, forKey: .total)
            neededMb = try? c.decode(Int.self, forKey: .neededMb); freeMb = try? c.decode(Int.self, forKey: .freeMb)
            files = try? c.decode([File].self, forKey: .files)
        }
    }

    // both are filled on the one thread that reads, and read once it has ended
    private final class Need: @unchecked Sendable {
        var makers: [CardNeed.Maker] = []
        func set(_ m: [CardNeed.Maker]?) { makers = m ?? [] }
    }
    private final class Said: @unchecked Sendable {
        var licences: [CardLicence] = [], files: [DriverService.File] = [], fault: DriverFault?
        func took(_ l: Line) {
            switch l.event {
            case "firmware-licence":
                if let sha = l.sha256, let text = l.text { licences.append(CardLicence(sha256: sha, text: text, from: l.from)) }
            case "firmware-ready":
                files = (l.files ?? []).map { .init(path: ($0.path as NSString).lastPathComponent, size: $0.size, url: URL(filePath: $0.path)) }
            // comes with every unanswered licence, also when nobody was asked yet: the texts are the answer then
            case "error" where l.code == "licence": break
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
