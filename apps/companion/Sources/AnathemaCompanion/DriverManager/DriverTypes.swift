import Foundation

/// An answer of the driver service: a code and its facts. The words for each code are in `DriverTexts`.
struct DriverReason: Equatable, Sendable, Error {
    var code: String
    var count: Int?
    var names: [String] = []
    var neededMB: Int?
    var freeMB: Int?
    /// For Details and the report, not for people.
    var detail: String?

    static let cancelled = DriverReason(code: "cancelled")
    static let notAdministrator = DriverReason(code: "not-admin")
    static let noParts = DriverReason(code: "no-parts")
    static func `internal`(_ detail: String) -> DriverReason { DriverReason(code: "internal", detail: detail) }
}

/// What the service says about a driver file.
struct DriverCheck: Equatable, Sendable {
    struct Replaced: Equatable, Sendable {
        var name: String
        var version: String?
        /// One that came with Anathema.
        var builtin: Bool
    }

    /// Covers every file of the driver. Trying it names this, so exactly the driver that was shown is added.
    var sha256: String
    var id: String
    var name: String
    var version: String?
    /// What the user chose: "AnathemaRGE.kext", "driver.zip".
    var file: String
    /// Other drivers inside this one.
    var plugins: [String] = []
    /// Signed with the project's key. Nothing else counts as ours.
    var fromAnathema = false
    /// What the file says about its maker. Nobody checked it.
    var signer: String?
    /// Nil: can't be told.
    var fits: Bool?
    var device: String?
    var replaces: [Replaced] = []
    var warnings: Set<String> = []
    var refused: DriverReason?
}

struct AddedDriver: Equatable, Identifiable, Sendable {
    enum State: String, Sendable {
        case waiting = "waiting-for-restart"
        case onTrial = "on-trial"
        case trialOver = "trial-over"
        case trialFailed = "trial-failed"
        case kept
        case offAfterUpdate = "off-after-update"
        case offBadStarts = "off-bad-starts"
        case removing
        /// Something a newer service says.
        case unknown

        var isOff: Bool {
            switch self {
            case .trialOver, .trialFailed, .offAfterUpdate, .offBadStarts, .unknown: return true
            default: return false
            }
        }
    }

    var id: String
    var name: String
    var version: String?
    var file: String
    var state: State
    var reason: DriverReason?
    var running = false
    /// Tells one trial from the next, so putting off one question doesn't answer a later one.
    var since: String = ""
}

/// The newest thing that happened without the user doing it. `n` only grows, so each is said once.
struct DriverNotice: Equatable, Sendable {
    var n: Int
    var code: String
    var id: String?
    var name: String?
}

struct DriverState: Equatable, Sendable {
    /// Why nothing can be added on this installation, if so.
    var notReady: DriverReason?
    var restartNeeded = false
    var drivers: [AddedDriver] = []
    var notice: DriverNotice?
}

/// What the service is doing with a request.
enum DriverStep: String, Sendable { case receiving, checking, password, building, writing }

/// The service, behind a protocol so tests and mock mode fake it. Every call throws a `DriverReason`.
protocol DriverEngine: Sendable {
    /// Needs no password and no administrator.
    func state() async throws -> DriverState
    /// A value each time the state may have changed.
    func changes() -> AsyncStream<Void>
    /// Looks at a file and changes nothing.
    func check(_ file: URL) async throws -> DriverCheck
    /// Adds it for one start. macOS asks for the password.
    func tryOnce(_ sha256: String, onStep: @escaping @Sendable (DriverStep) async -> Void) async throws
    func keep(_ id: String) async throws
    func remove(_ id: String) async throws
    /// Takes back a trial that waits for the restart. No password: nothing has started yet.
    func cancelTrial() async throws
    func report() async throws -> String
}
