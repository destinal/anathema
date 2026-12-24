import Foundation

/// `--mock` and `--mock-drivers=...`: the service, pretended. Trying, keeping and removing change the list like the real one.
enum MockDriverVariant: String, CaseIterable {
    case none, waiting, trial, failed, kept, off, rejoined
    case old = "too-old"
}

actor MockDriverEngine: DriverEngine {
    private var now: DriverState
    private let old: Bool
    private var last: DriverCheck?
    private let pause: Duration

    init(_ variant: MockDriverVariant = .none, pause: Duration = .milliseconds(700)) {
        now = Self.state(variant); old = variant == .old; self.pause = pause
    }

    static func driver(_ state: AddedDriver.State, name: String = "ExampleNetwork", running: Bool = false, reason: String? = nil) -> AddedDriver {
        AddedDriver(id: "org.example.\(name)", name: name, version: "2.3.0", file: "\(name).kext", state: state,
                    reason: reason.map { DriverReason(code: $0) }, running: running, since: "2026-12-24T13:59:00Z")
    }

    static func state(_ variant: MockDriverVariant) -> DriverState {
        switch variant {
        case .none, .old: return DriverState()
        case .waiting: return DriverState(restartNeeded: true, drivers: [driver(.waiting)])
        case .trial: return DriverState(drivers: [driver(.onTrial, running: true), driver(.kept, name: "ExampleSound", running: true)])
        case .failed:
            return DriverState(drivers: [driver(.trialFailed)], notice: DriverNotice(n: 1, code: "trial-failed", id: "org.example.ExampleNetwork", name: "ExampleNetwork"))
        case .kept: return DriverState(drivers: [driver(.kept, running: true)])
        case .off:
            return DriverState(drivers: [driver(.offAfterUpdate, reason: "missing-functions"), driver(.trialOver, name: "ExampleSound")],
                               notice: DriverNotice(n: 2, code: "off-after-update", id: "org.example.ExampleNetwork", name: "ExampleNetwork"))
        case .rejoined: return DriverState(restartNeeded: true, drivers: [driver(.kept)], notice: DriverNotice(n: 3, code: "rejoined"))
        }
    }

    static let sample = DriverCheck(sha256: String(repeating: "5c", count: 32), id: "org.example.ExampleNetwork", name: "ExampleNetwork", version: "2.3.0",
                                    file: "ExampleNetwork.zip", signer: "Example Drivers", fits: true, device: "Realtek RTL8125 network",
                                    replaces: [.init(name: "AnathemaRGE", version: "1.2", builtin: true)], warnings: ["not-from-anathema", "replaces-builtin"])

    static let report = """
    Anathema 0.1.3, macOS 27.3 (26C62)
    Driver: ExampleNetwork 2.3.0 (org.example.ExampleNetwork)
    SHA-256: 5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c
    Check: can be added
    Trial start: did not reach macOS
    Device: 10ec:8125

    Last lines of that start:
    [    0.291442]: ExampleNetwork: start
    [    0.291880]: ExampleNetwork: waiting for the card
    """

    func state() async throws -> DriverState {
        if old { throw DriverReason.noParts }
        return now
    }

    nonisolated func changes() -> AsyncStream<Void> { AsyncStream { $0.finish() } }

    /// The name decides the answer, so every dialog can be reached by hand: "arm64-only.kext" is refused as that.
    func check(_ file: URL) async throws -> DriverCheck {
        try await Task.sleep(for: pause)
        let name = file.deletingPathExtension().lastPathComponent
        var c = Self.sample
        c.file = file.lastPathComponent; c.name = name; c.id = "org.example.\(name)"
        if DriverTexts.isAboutTheFile(name) { c.refused = DriverReason(code: name, count: 3, names: ["_one", "_two"]) }
        last = c
        return c
    }

    func tryOnce(_ sha256: String, onStep: @escaping @Sendable (DriverStep) async -> Void) async throws {
        for step in [DriverStep.password, .building, .writing] {
            await onStep(step)
            try await Task.sleep(for: pause)
        }
        var d = Self.driver(.waiting, name: last?.name ?? "ExampleNetwork")
        d.file = last?.file ?? d.file
        now.drivers.removeAll { $0.state == .waiting || $0.id == d.id }
        now.drivers.append(d)
        now.restartNeeded = true
    }

    func keep(_ id: String) async throws {
        try await Task.sleep(for: pause)
        for i in now.drivers.indices where now.drivers[i].id == id { now.drivers[i].state = .kept }
    }

    func remove(_ id: String) async throws {
        try await Task.sleep(for: pause)
        for i in now.drivers.indices where now.drivers[i].id == id && now.drivers[i].running { now.drivers[i].state = .removing; now.restartNeeded = true }
        now.drivers.removeAll { $0.id == id && !$0.running }
    }

    func cancelTrial() async throws {
        now.drivers.removeAll { $0.state == .waiting }
        now.restartNeeded = false
    }

    func report() async throws -> String { Self.report }
}
