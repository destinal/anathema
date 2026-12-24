import Foundation
import Observation

/// The one dialog of the Drivers page. While it asks something no other file is taken, so it can't change under a click.
enum DriverDialog: Equatable, Sendable {
    case checking(file: String)
    case offer(DriverCheck)
    case adding(DriverCheck, DriverStep?)
    /// It is in place and starts with the next restart.
    case restart(name: String)
    case refused(name: String, DriverReason)
    case failed(DriverProblem)
    case report(String)

    /// Closing it now would leave the user without the answer.
    var busy: Bool { if case .adding = self { return true } else { return false } }

    /// A new file may take its place: nothing is being asked.
    var givesWay: Bool {
        switch self {
        case .refused, .failed: return true
        default: return false
        }
    }
}

struct DriverProblem: Equatable, Sendable {
    var message: String
    var todo: String
    var details: [String] = []
}

/// The Drivers page. What is added is always read from the service's list, so an update of the app forgets nothing.
@Observable @MainActor
final class DriverModel {
    /// Nil until it was read.
    private(set) var state: DriverState?
    /// Why this installation can't add drivers.
    private(set) var notReady: DriverReason?
    var dialog: DriverDialog?
    /// The driver being kept or removed.
    private(set) var working: AddedDriver.ID?
    var problem: DriverProblem?
    var restartFailed = false
    let isAdministrator: Bool

    @ObservationIgnored private let engine: any DriverEngine
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let restarter: any Restarter
    @ObservationIgnored private var checking: Task<Void, Never>?
    /// The trials whose question was put off, and the last notice read. Both outlive the app, not the trial.
    private var putOffTrials: Set<String>
    private var lastNotice: Int

    static let putOffKey = "driverTrialsPutOff"
    static let noticeKey = "driverNoticeRead"

    init(engine: any DriverEngine, defaults: UserDefaults, restarter: any Restarter, isAdministrator: Bool = DriverModel.userIsAdministrator()) {
        self.engine = engine; self.defaults = defaults; self.restarter = restarter; self.isAdministrator = isAdministrator
        putOffTrials = Set(defaults.stringArray(forKey: Self.putOffKey) ?? [])
        lastNotice = defaults.integer(forKey: Self.noticeKey)
    }

    var busy: Bool { working != nil || dialog?.busy == true }
    var added: [AddedDriver] { state?.drivers ?? [] }
    var restartNeeded: Bool { state?.restartNeeded == true || added.contains { $0.state == .waiting } }

    // MARK: what is added

    func refresh() async {
        do {
            let new = try await engine.state()
            if new != state { state = new }
            notReady = new.notReady
        } catch let r as DriverReason where r.code == "no-parts" {
            state = DriverState(); notReady = r
        } catch {
            // the last list stays: an unreadable file is not an empty one
            if state == nil { state = DriverState(); notReady = error as? DriverReason ?? .internal(error.localizedDescription) }
        }
    }

    /// Follows the list for as long as the caller lives.
    func follow() async {
        for await _ in engine.changes() { await refresh() }
    }

    /// On trial in this start and not put off.
    var questions: [AddedDriver] { added.filter { $0.state == .onTrial && !putOffTrials.contains(Self.mark($0)) } }

    /// What happened without the user, until it was read.
    var notice: (text: String, wantsReport: Bool)? {
        guard let n = state?.notice, n.n > lastNotice else { return nil }
        let name = n.name ?? added.first { $0.id == n.id }?.name ?? n.id
        return DriverTexts.notice(n.code, name).map { ($0, n.code == "trial-failed" || n.code == "off-bad-starts") }
    }

    /// The app opens on this page while there is something to say.
    var needsAttention: Bool { !questions.isEmpty || notice != nil }

    private static func mark(_ d: AddedDriver) -> String { "\(d.id) \(d.since)" }

    func decideLater(_ driver: AddedDriver) {
        putOffTrials.insert(Self.mark(driver))
        let live = Set(added.map(Self.mark))
        defaults.set(putOffTrials.filter(live.contains).sorted(), forKey: Self.putOffKey)
    }

    func noticeRead() {
        guard let n = state?.notice?.n, n > lastNotice else { return }
        lastNotice = n
        defaults.set(n, forKey: Self.noticeKey)
    }

    // MARK: adding

    /// A file from a double click, a drag or the file dialog. It is only looked at: adding takes a click and a password.
    func open(_ urls: [URL]) async {
        let files = urls.filter(\.isFileURL)
        guard !files.isEmpty, !busy, dialog == nil || dialog?.givesWay == true else { return }
        problem = nil; restartFailed = false
        let name = files[0].lastPathComponent
        guard isAdministrator else {
            dialog = .refused(name: name, .notAdministrator)
            return
        }
        guard files.count == 1 else {
            dialog = .failed(DriverProblem(message: DriverTexts.oneAtATime, todo: DriverTexts.oneAtATimeTodo))
            return
        }
        dialog = .checking(file: name)
        let engine = engine
        let task = Task { [self] in
            let next: DriverDialog
            do {
                let check = try await engine.check(files[0])
                next = check.refused.map { .refused(name: check.name, $0) } ?? .offer(check)
            } catch {
                next = Self.dialog(for: error, name: name, what: DriverTexts.couldNotCheck)
            }
            if !Task.isCancelled { dialog = next }
        }
        checking = task
        await task.value
    }

    func tryOnce() async {
        guard case .offer(let check) = dialog, !busy else { return }
        dialog = .adding(check, nil)
        do {
            try await engine.tryOnce(check.sha256) { [self] step in await show(step, for: check) }
            restartFailed = false
            dialog = .restart(name: check.name)
        } catch let r as DriverReason where r.code == "cancelled" {
            dialog = .offer(check)
        } catch {
            dialog = Self.dialog(for: error, name: check.name, what: DriverTexts.couldNotAdd)
        }
        await refresh()
    }

    private func show(_ step: DriverStep, for check: DriverCheck) {
        if case .adding = dialog { dialog = .adding(check, step) }
    }

    /// Don't add, Later, Close and Escape. Not possible halfway through adding.
    func close() {
        guard dialog?.busy != true else { return }
        checking?.cancel()
        checking = nil
        dialog = nil
    }

    func restartNow() { restartFailed = !restarter.restart() }

    // MARK: keeping, removing, reporting

    func keep(_ driver: AddedDriver) async { await change(driver, DriverTexts.couldNotKeep) { try await $0.keep(driver.id) } }

    func remove(_ driver: AddedDriver) async {
        await change(driver, DriverTexts.couldNotRemove) {
            if driver.state == .waiting { try await $0.cancelTrial() } else { try await $0.remove(driver.id) }
        }
    }

    private func change(_ driver: AddedDriver, _ what: String, _ job: (any DriverEngine) async throws -> Void) async {
        guard isAdministrator, !busy, dialog == nil else { return }
        problem = nil; restartFailed = false
        working = driver.id
        do { try await job(engine) } catch let r as DriverReason where r.code == "cancelled" {
        } catch {
            problem = Self.problem(error, what)
        }
        working = nil
        await refresh()
    }

    /// Shows the report first. Saving it is a second click.
    func showReport() async {
        guard isAdministrator, !busy, dialog == nil else { return }
        problem = nil
        do {
            let text = try await engine.report()
            if dialog == nil { dialog = .report(text) }
        } catch {
            problem = Self.problem(error, DriverTexts.couldNotReport)
        }
    }

    /// About the driver itself: it can't be added. About anything else: this didn't work, and what to do.
    private static func dialog(for error: Error, name: String, what: String) -> DriverDialog {
        if let r = error as? DriverReason, DriverTexts.isAboutTheFile(r.code) { return .refused(name: name, r) }
        return .failed(problem(error, what))
    }

    private static func problem(_ error: Error, _ what: String) -> DriverProblem {
        let r = error as? DriverReason ?? .internal(error.localizedDescription)
        return DriverProblem(message: what, todo: DriverTexts.reason(r), details: DriverTexts.technical(r))
    }

    /// Group 80. Only decides which buttons there are: the service looks for itself.
    nonisolated static func userIsAdministrator() -> Bool {
        var groups = [gid_t](repeating: 0, count: Int(NGROUPS_MAX) + 1)
        let n = getgroups(Int32(groups.count), &groups)
        return n > 0 && groups.prefix(Int(n)).contains(80)
    }
}
