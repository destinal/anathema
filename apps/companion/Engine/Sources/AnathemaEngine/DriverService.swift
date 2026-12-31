import Foundation

// The client of the driver service: its socket and its state file, interface version 1 (docs/driver-manager.md).
// The service does the work and asks for the password. This side sends bytes and reads answers.

/// Text out of a driver file or an answer, safe to show: one line, no control or direction characters, not endless.
private func shown(_ text: String) -> String {
    String(String.UnicodeScalarView(text.unicodeScalars.filter {
        ![.control, .format, .lineSeparator, .paragraphSeparator].contains($0.properties.generalCategory)
    }).prefix(200))
}

public struct DriverMaker: Decodable, Sendable, Equatable {
    public var anathema: Bool
    /// What the file says about itself. Nobody has checked it.
    public var signer: String?
}

public struct DriverRefused: Decodable, Sendable, Equatable {
    public var code: String
    public var count: Int?
    public var names: [String]?
}

public struct DriverState: Decodable, Sendable, Equatable {
    public struct Added: Decodable, Sendable, Equatable {
        public var id, name, version, file: String
        public var maker: DriverMaker?
        public var replacesBuiltin: Bool?
        public var state: String
        public var reason: String?
        public var running: Bool
        public var since: String?
        /// Whether a part of this PC is using it. Nil when that isn't known.
        public var inUse: Bool?
        /// Who runs the part in this start: this driver, or the one it was to stand in for.
        public var deviceHas: Holder?
    }
    public struct Holder: Decodable, Sendable, Equatable { public var id, name: String }
    public struct BuiltIn: Decodable, Sendable, Equatable {
        public var id, name, version: String
        public var inUse: Bool?
        public var replacedBy: String?
    }
    public struct Notice: Decodable, Sendable, Equatable {
        public var n: Int
        public var code: String
        public var id, name: String?
        /// The names of the others the same happened to. Absent when there are none.
        public var more: [String]?
    }
    /// What this start does without, because starts before it went wrong.
    public struct LeftOut: Decodable, Sendable, Equatable {
        /// `once`, `stay` (until somebody turns them on), `panics`, `was`, or `twice` (only those in `off` are out).
        public var why: String
        public var drivers: [String]
        /// Those that macOS stopped with twice in a row: out until somebody turns them on.
        public var off: [String]?
        /// The names of the drivers a person added.
        public var added: [String]?
        public var new: Bool?
        /// They were turned on again, from the next restart.
        public var back: Bool?
        /// The last start was a good one, but its boot partition was mounted and could not be written: why, in a word.
        public var untold: String?
    }
    /// A new driver of Anathema that is out of the collection because the starts it was tried in failed.
    public struct TurnedOff: Decodable, Sendable, Equatable { public var id, name: String }
    public var v: Int
    public var ready: Bool
    public var whyNot: String?
    public var restartNeeded: Bool
    public var thisStart: String?
    public var drivers: [Added]
    public var notice: Notice?
    /// The start the service wrote this in.
    public var session: String?
    public var builtin: [BuiltIn]?
    public var leftOut: LeftOut?
    /// Drivers of Anathema that are turned off because the last starts failed.
    public var turnedOff: [TurnedOff]?
    /// One more start with them is set up.
    public var retryWaits: Bool?

    /// The state inside the answer to `try`, `keep`, `remove` or `cancel`.
    public static func parse(answer: Data) -> DriverState? {
        guard let said = try? JSONSerialization.jsonObject(with: answer) as? [String: Any], let state = said["state"] as? [String: Any],
              let data = try? JSONSerialization.data(withJSONObject: state) else { return nil }
        return parse(data)
    }

    /// The driver that waited to be tried and that the answer to `try` says was pushed out, if one was.
    public static func replacedWaiting(answer: Data) -> String? {
        let said = try? JSONSerialization.jsonObject(with: answer) as? [String: Any]
        return (said?["replaced_waiting"] as? String).map(shown)
    }

    /// Nil for anything but a whole answer of version 1.
    public static func parse(_ data: Data) -> DriverState? {
        guard var state = try? DriverService.decoder.decode(DriverState.self, from: data), state.v == 1 else { return nil }
        state.drivers = state.drivers.map {
            var d = $0; d.name = shown(d.name); d.version = shown(d.version); d.file = shown(d.file)
            let signer = d.maker?.signer.map(shown)
            d.maker?.signer = signer
            let holder = d.deviceHas.map { Holder(id: $0.id, name: shown($0.name)) }
            d.deviceHas = holder
            return d
        }
        state.builtin = state.builtin?.map { var b = $0; b.name = shown(b.name); b.version = shown(b.version); return b }
        let noticed = state.notice?.name.map(shown)
        state.notice?.name = noticed
        state.turnedOff = state.turnedOff?.map { var l = $0; l.name = shown(l.name); return l }
        let others = state.notice?.more?.map(shown)
        state.notice?.more = others
        let sitting = state.leftOut?.added?.map(shown)
        state.leftOut?.added = sitting
        return state
    }
}

public struct DriverCheck: Decodable, Sendable, Equatable {
    public struct Kext: Decodable, Sendable, Equatable { public var id, name, version, role: String }
    public struct Replaced: Decodable, Sendable, Equatable {
        public var id, name, version: String
        public var builtin: Bool
    }
    public var sha256: String
    public var drivers: [Kext]
    public var maker: DriverMaker
    public var refused: DriverRefused?
    public var replaces: [Replaced]
    public var fitsThisPc: String
    public var device: String?
    public var warnings: [String]
    public var size: Int64?

    private enum CodingKeys: String, CodingKey { case sha256, drivers, maker, refused, replaces, fitsThisPc, device, warnings, size }

    /// Of a file that could not even be unpacked the service says only why. Every other answer has to be whole.
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let refused = try c.decodeIfPresent(DriverRefused.self, forKey: .refused)
        self.refused = refused
        func value<T: Decodable>(_ key: CodingKeys, unread: T) throws -> T {
            refused == nil ? try c.decode(T.self, forKey: key) : try c.decodeIfPresent(T.self, forKey: key) ?? unread
        }
        sha256 = try value(.sha256, unread: "")
        drivers = try value(.drivers, unread: [])
        maker = try value(.maker, unread: DriverMaker(anathema: false, signer: nil))
        replaces = try value(.replaces, unread: [])
        fitsThisPc = try value(.fitsThisPc, unread: "unknown")
        warnings = try value(.warnings, unread: [])
        device = try c.decodeIfPresent(String.self, forKey: .device)
        size = try c.decodeIfPresent(Int64.self, forKey: .size)
    }

    public static func parse(_ data: Data) -> DriverCheck? {
        guard var check = try? DriverService.decoder.decode(DriverCheck.self, from: data) else { return nil }
        check.drivers = check.drivers.map { var k = $0; k.name = shown(k.name); k.version = shown(k.version); k.id = shown(k.id); return k }
        check.replaces = check.replaces.map { var r = $0; r.name = shown(r.name); r.version = shown(r.version); return r }
        let signer = check.maker.signer.map(shown)
        check.maker.signer = signer
        check.device = check.device.map(shown)
        let names = check.refused?.names?.map(shown)
        check.refused?.names = names
        return check
    }
}

/// Why the service didn't do it.
public struct DriverFault: Error, Decodable, Sendable, Equatable {
    public var code: String
    public var detail: String?
    public var names: [String]?
    public var count: Int?
    public var neededMb: Int?
    public var freeMb: Int?
    /// With the code "refused": the reason about the file.
    public var refused: DriverRefused?

    public init(_ code: String, detail: String? = nil) { self.code = code; self.detail = detail }
}

/// One request that is under way, so that it can be given up. Closing cancels looking and the password window.
public final class DriverCall: @unchecked Sendable {
    private let lock = NSLock()
    private var socket: Int32 = -1
    private var cancelled = false
    private var stop: (() -> Void)?

    public init() {}
    func took(_ fd: Int32) -> Bool { lock.withLock { socket = fd; return !cancelled } }
    /// A program instead of a connection. False when it was given up before.
    func began(_ stop: @escaping () -> Void) -> Bool {
        lock.withLock { if cancelled { stop() } else { self.stop = stop }; return !cancelled }
    }
    func done() { lock.withLock { socket = -1; stop = nil } }
    public func cancel() {
        lock.withLock {
            cancelled = true
            if socket >= 0 { shutdown(socket, SHUT_RDWR) }
            stop?(); stop = nil
        }
    }
    var wasCancelled: Bool { lock.withLock { cancelled } }
}

public struct DriverService: Sendable {
    public var socketPath: String
    public var stateFile: URL
    /// How long the service has to say anything at all, for `answers`.
    public var patience: Duration = .seconds(5)

    public init(socketPath: String = "/var/run/net.summyt.anathema.driver.sock",
                stateFile: URL = URL(filePath: "/Library/Anathema/Drivers/state.json")) {
        self.socketPath = socketPath; self.stateFile = stateFile
    }

    static var decoder: JSONDecoder {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }

    /// Whether this PC has the service at all.
    public var isThere: Bool {
        var info = stat()
        return stat(socketPath, &info) == 0 && info.st_mode & S_IFMT == S_IFSOCK
    }

    /// The state file. Nil when there is none or it can't be read, which is not the same as an empty one.
    public func state() -> DriverState? {
        guard let data = try? Data(contentsOf: stateFile), data.count < 1 << 20 else { return nil }
        return DriverState.parse(data)
    }

    /// Whether something answers behind the socket. It is asked for something it turns down at once, so nothing is read for
    /// it and no other request is waited for. Refused, closed without a word and silence all mean no.
    public func answers() async -> Bool {
        let call = DriverCall(), limit = patience
        let tired = Task { try await Task.sleep(for: limit); call.cancel() }
        defer { tired.cancel() }
        do {
            _ = try await ask(["do": "hello"], call: call)
            return true
        } catch {
            // the codes of this side for a connection that came to nothing; any other one is the service's answer
            return (error as? DriverFault).map { !["internal", "cancelled"].contains($0.code) } ?? false
        }
    }

    public struct File: Sendable, Equatable {
        public var path: String
        public var size: Int
        public var url: URL
        public init(path: String, size: Int, url: URL) { self.path = path; self.size = size; self.url = url }
    }

    static let mostBytes = 256 << 20
    static let mostFiles = 4000

    /// What is sent for a file a person chose: a .kext is a folder of files, a .zip or .dmg goes as it is.
    /// The service gets bytes, never a path of this PC.
    public static func files(of url: URL) throws -> [File] {
        let fm = FileManager.default
        var folder: ObjCBool = false
        guard fm.fileExists(atPath: url.path, isDirectory: &folder) else { throw DriverFault("damaged") }
        var files: [File] = []
        var total = 0
        func add(_ path: String, _ at: URL) throws {
            let attributes = try fm.attributesOfItem(atPath: at.path)
            guard attributes[.type] as? FileAttributeType == .typeRegular else { return }
            let size = (attributes[.size] as? NSNumber)?.intValue ?? 0
            total += size
            files.append(File(path: path, size: size, url: at))
            if total > mostBytes || files.count > mostFiles { throw DriverFault("too-big") }
        }
        if folder.boolValue {
            guard url.pathExtension.lowercased() == "kext" else { throw DriverFault("not-a-driver") }
            guard let inside = fm.enumerator(atPath: url.path) else { throw DriverFault("damaged") }
            // relative paths from the enumerator: /var and /private/var can't come apart this way
            while let path = inside.nextObject() as? String {
                if (path as NSString).lastPathComponent != ".DS_Store" { try add(path, url.appendingPathComponent(path)) }
            }
            files.sort { $0.path < $1.path }
        } else {
            guard ["zip", "dmg"].contains(url.pathExtension.lowercased()) else { throw DriverFault("not-a-driver") }
            try add(url.lastPathComponent, url.resolvingSymlinksInPath())
        }
        guard !files.isEmpty else { throw DriverFault("none") }
        return files
    }

    /// One connection, one request. Returns the last line when it says ok, and throws the fault otherwise.
    /// It waits on a thread of its own: the password window may stay open for a long time.
    public func ask(_ request: [String: any Sendable], files: [File] = [], call: DriverCall = DriverCall(),
                    progress: @escaping @Sendable (String) -> Void = { _ in }) async throws -> Data {
        // the bytes that follow are cut up by this list, so it is made in the same place that sends them
        var request = request.merging(["v": 1]) { a, _ in a }
        if !files.isEmpty { request["files"] = files.map { ["path": $0.path, "size": $0.size] as [String: any Sendable] } }
        var line = try JSONSerialization.data(withJSONObject: request, options: [.sortedKeys])
        line.append(0x0A)
        let path = socketPath, first = line
        return try await withCheckedThrowingContinuation { continuation in
            Thread.detachNewThread {
                continuation.resume(with: Result { try Self.talk(path, first, files, call, progress) })
            }
        }
    }

    private static func talk(_ path: String, _ line: Data, _ files: [File], _ call: DriverCall,
                             _ progress: (String) -> Void) throws -> Data {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw DriverFault("internal", detail: "socket \(errno)") }
        defer { call.done(); close(fd) }
        var on: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let name = Array(path.utf8)
        guard name.count < MemoryLayout.size(ofValue: address.sun_path) else { throw DriverFault("internal", detail: "socket path") }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: name) }
        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard connected == 0 else { throw DriverFault("internal", detail: "connect \(errno)") }
        guard call.took(fd) else { throw DriverFault("cancelled") }

        func send(_ data: Data) -> Bool {
            data.withUnsafeBytes { bytes in
                var sent = 0
                while sent < bytes.count {
                    let n = Darwin.send(fd, bytes.baseAddress! + sent, bytes.count - sent, 0)
                    if n <= 0 { return false }
                    sent += n
                }
                return true
            }
        }
        // the service may refuse before it has all bytes: then writing fails and its answer is still there to read
        var writing = send(line)
        for file in files where writing {
            guard let handle = try? FileHandle(forReadingFrom: file.url) else { throw DriverFault("damaged") }
            defer { try? handle.close() }
            var left = file.size
            while writing, left > 0 {
                guard let chunk = try? handle.read(upToCount: min(left, 1 << 16)), !chunk.isEmpty else { throw DriverFault("damaged") }
                left -= chunk.count
                writing = send(chunk)
            }
        }

        struct Line: Decodable { var progress: String?; var ok: Bool?; var v: Int? }
        var buffer = Data()
        var chunk = [UInt8](repeating: 0, count: 1 << 16)
        while true {
            while let end = buffer.firstIndex(of: 0x0A) {
                let answer = Data(buffer[buffer.startIndex..<end])
                buffer.removeSubrange(buffer.startIndex...end)
                guard let said = try? JSONDecoder().decode(Line.self, from: answer) else { throw DriverFault("internal", detail: "answer") }
                if let ok = said.ok {
                    guard said.v == 1 else { throw DriverFault("internal", detail: "version") }
                    if ok { return answer }
                    throw (try? decoder.decode(DriverFault.self, from: answer)) ?? DriverFault("internal", detail: "answer")
                }
                if let step = said.progress { progress(step) }
            }
            let n = recv(fd, &chunk, chunk.count, 0)
            if n <= 0 || buffer.count > 1 << 22 { break }
            buffer.append(contentsOf: chunk[0..<n])
        }
        throw DriverFault(call.wasCancelled ? "cancelled" : "internal", detail: "closed")
    }
}
