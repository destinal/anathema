import Foundation
import Security

/// The files of one driver as the service wants them: a list, then the bytes.
struct DriverPayload: Sendable {
    struct Entry: Equatable, Sendable { var path: String; var size: Int; var url: URL }
    static let maxBytes = 256 << 20
    static let maxFiles = 4000

    var name: String
    var entries: [Entry]

    /// The app reads the file, not the service: this user may read it, and macOS gave the app the permission for it.
    init(_ file: URL) throws {
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .isDirectoryKey, .isSymbolicLinkKey, .fileSizeKey]
        name = file.lastPathComponent
        entries = []
        let top = try file.resourceValues(forKeys: keys)
        if top.isDirectory != true {
            guard top.isRegularFile == true else { throw DriverReason(code: "damaged", detail: "not a regular file") }
            entries = [Entry(path: name, size: top.fileSize ?? 0, url: file)]
        } else {
            guard file.pathExtension.lowercased() == "kext" else { throw DriverReason(code: "none") }
            guard let all = FileManager.default.enumerator(atPath: file.path) else { throw DriverReason(code: "damaged", detail: "cannot be read") }
            for case let path as String in all where (path as NSString).lastPathComponent != ".DS_Store" {
                let url = file.appendingPathComponent(path)
                // links are left out: what they point at is not part of the driver
                let v = try url.resourceValues(forKeys: keys)
                guard v.isRegularFile == true, v.isSymbolicLink != true else { continue }
                entries.append(Entry(path: path, size: v.fileSize ?? 0, url: url))
                if entries.count > Self.maxFiles { throw DriverReason(code: "too-big") }
            }
            if entries.isEmpty { throw DriverReason(code: "damaged", detail: "an empty folder") }
            entries.sort { $0.path < $1.path }
        }
        if entries.reduce(0, { $0 + $1.size }) > Self.maxBytes { throw DriverReason(code: "too-big") }
    }
}

/// Talks to the service on its socket: one connection, one request, lines of JSON back, the last one with "ok".
struct DriverSocket: DriverEngine {
    var path = "/var/run/net.summyt.anathema.driver.sock"
    var stateFile = URL(fileURLWithPath: "/Library/Anathema/Drivers/state.json")

    // MARK: what the page asks

    func state() async throws -> DriverState {
        let file = stateFile
        guard FileManager.default.fileExists(atPath: file.path) else { throw DriverReason.noParts }
        guard let o = DriverWire.object(try Data(contentsOf: file)), let s = DriverWire.state(o) else {
            throw DriverReason.internal("state.json cannot be read")
        }
        return s
    }

    /// The file is replaced whole, so the folder is what changes.
    func changes() -> AsyncStream<Void> {
        let folder = stateFile.deletingLastPathComponent().path
        return AsyncStream { c in
            let fd = Darwin.open(folder, O_EVTONLY)
            guard fd >= 0 else { c.finish(); return }
            let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: .write, queue: .global())
            source.setEventHandler { c.yield() }
            source.setCancelHandler { Darwin.close(fd) }
            c.onTermination = { _ in source.cancel() }
            source.resume()
        }
    }

    func check(_ file: URL) async throws -> DriverCheck {
        let answer = try await ask { try DriverPayload(file) } request: { payload in
            ["do": "check", "name": payload?.name ?? "", "files": (payload?.entries ?? []).map { ["path": $0.path, "size": $0.size] }]
        }
        guard let c = DriverWire.check(answer.object, file: file.lastPathComponent) else { throw DriverReason.internal("the check gave no name") }
        return c
    }

    func tryOnce(_ sha256: String, onStep: @escaping @Sendable (DriverStep) async -> Void) async throws {
        try await withPassword(["do": "try", "sha256": sha256], onStep: onStep)
    }
    func keep(_ id: String) async throws { try await withPassword(["do": "keep", "id": id]) }
    func remove(_ id: String) async throws { try await withPassword(["do": "remove", "id": id]) }
    func cancelTrial() async throws { _ = try await ask { _ in ["do": "cancel"] } }

    func report() async throws -> String {
        guard let text = try await ask(request: { _ in ["do": "report"] }).object["text"] as? String else { throw DriverReason.internal("no text") }
        return text
    }

    /// The service opens the password sheet itself. It gets an empty authorization that only says whose screen to use: one that
    /// already holds the right is refused, so no other program can have asked for the password under another text.
    private func withPassword(_ request: [String: String], onStep: @escaping @Sendable (DriverStep) async -> Void = { _ in }) async throws {
        var ref: AuthorizationRef?
        var form = AuthorizationExternalForm()
        guard AuthorizationCreate(nil, nil, [], &ref) == errAuthorizationSuccess, let ref else { throw DriverReason.internal("AuthorizationCreate") }
        // kept until the answer is there
        defer { AuthorizationFree(ref, []) }
        guard AuthorizationMakeExternalForm(ref, &form) == errAuthorizationSuccess else { throw DriverReason.internal("AuthorizationMakeExternalForm") }
        let auth = withUnsafeBytes(of: &form) { Data($0) }.base64EncodedString()
        _ = try await ask(onStep: onStep) { _ in request.merging(["auth": auth]) { $1 } }
    }

    // MARK: one connection

    struct Answer: @unchecked Sendable { var object: DriverWire.Object }

    /// The socket calls wait, so they get a thread of their own. Cancelling closes the connection, which takes the request back.
    private func ask(payload: (@Sendable () throws -> DriverPayload)? = nil, onStep: @escaping @Sendable (DriverStep) async -> Void = { _ in },
                     request: @escaping @Sendable (DriverPayload?) -> [String: Any]) async throws -> Answer {
        let line = Line(path: path)
        let (steps, tell) = AsyncStream<DriverStep>.makeStream()
        let telling = Task { for await s in steps { await onStep(s) } }
        defer { tell.finish(); telling.cancel() }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { done in
                DispatchQueue.global(qos: .userInitiated).async {
                    done.resume(with: Result {
                        let files = try payload?()
                        var body = request(files)
                        body["v"] = 1
                        return try line.exchange(body, files: files?.entries ?? []) { tell.yield($0) }
                    })
                }
            }
        } onCancel: { line.cancel() }
    }

    private func ask(_ payload: @escaping @Sendable () throws -> DriverPayload,
                     request: @escaping @Sendable (DriverPayload?) -> [String: Any]) async throws -> Answer {
        try await ask(payload: payload, request: request)
    }

    /// The connection itself. The lock is only about `cancel` coming from another thread.
    private final class Line: @unchecked Sendable {
        private let path: String
        private let lock = NSLock()
        private var fd: Int32 = -1
        private var cancelled = false

        init(path: String) { self.path = path }

        func cancel() {
            lock.withLock {
                cancelled = true
                if fd >= 0 { shutdown(fd, SHUT_RDWR) }
            }
        }

        func exchange(_ body: [String: Any], files: [DriverPayload.Entry], onStep: (DriverStep) -> Void) throws -> Answer {
            try open()
            defer { lock.withLock { Darwin.close(fd); fd = -1 } }
            var head = try JSONSerialization.data(withJSONObject: body, options: [.sortedKeys, .withoutEscapingSlashes])
            head.append(0x0A)
            // a refusal can come before everything is sent, so a broken pipe still reads the answer
            if send(head) { for f in files { if try !send(f) { break } } }
            var rest = Data()
            var chunk = [UInt8](repeating: 0, count: 65_536)
            while true {
                let n = read(fd, &chunk, chunk.count)
                if n < 0 && errno == EINTR { continue }
                guard n > 0 else { throw lock.withLock({ cancelled }) ? .cancelled : DriverReason.internal("the connection was closed without an answer") }
                rest.append(contentsOf: chunk[0..<n])
                guard rest.count < 4 << 20 else { throw DriverReason.internal("the answer is too long") }
                while let end = rest.firstIndex(of: 0x0A) {
                    let object = DriverWire.object(rest[rest.startIndex..<end])
                    rest = Data(rest[rest.index(after: end)...])
                    guard let object else { throw DriverReason.internal("the answer is not JSON") }
                    if let ok = object["ok"] as? Bool {
                        guard ok else { throw (object["refused"] as? DriverWire.Object).map(DriverWire.reason) ?? DriverWire.reason(object) }
                        return Answer(object: object)
                    }
                    if let step = (object["progress"] as? String).flatMap(DriverStep.init) { onStep(step) }
                }
            }
        }

        private func open() throws {
            let s = socket(AF_UNIX, SOCK_STREAM, 0)
            guard s >= 0 else { throw DriverReason.internal("socket: errno \(errno)") }
            var on: Int32 = 1
            setsockopt(s, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
            var address = sockaddr_un()
            address.sun_family = sa_family_t(AF_UNIX)
            let room = MemoryLayout.size(ofValue: address.sun_path)
            guard path.utf8.count < room else { Darwin.close(s); throw DriverReason.internal("socket path") }
            withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path.utf8) }
            let ok = withUnsafePointer(to: &address) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(s, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
            }
            guard ok == 0 else {
                let why = errno
                Darwin.close(s)
                // no service: an installation from before it
                throw why == ENOENT ? DriverReason.noParts : DriverReason.internal("connect: errno \(why)")
            }
            let gone = lock.withLock { fd = s; return cancelled }
            if gone { shutdown(s, SHUT_RDWR) }
        }

        /// False when the other side has closed.
        private func send(_ data: Data) -> Bool {
            data.withUnsafeBytes { raw in
                var at = 0
                while at < raw.count {
                    let n = write(fd, raw.baseAddress! + at, raw.count - at)
                    if n < 0 && errno == EINTR { continue }
                    guard n > 0 else { return false }
                    at += n
                }
                return true
            }
        }

        private func send(_ file: DriverPayload.Entry) throws -> Bool {
            let handle = try FileHandle(forReadingFrom: file.url)
            defer { try? handle.close() }
            var left = file.size
            while left > 0 {
                guard let data = try handle.read(upToCount: min(left, 1 << 20)), !data.isEmpty else {
                    throw DriverReason.internal("a file changed while it was read")
                }
                left -= data.count
                if !send(data) { return false }
            }
            return true
        }
    }
}
