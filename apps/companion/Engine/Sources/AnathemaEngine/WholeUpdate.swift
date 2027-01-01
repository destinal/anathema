import AnathemaKit
import Foundation

// An update of the whole system. This PC makes the new files itself while somebody uses it, which can be stopped and continued.
// Only then the files change places, right before a restart.

/// Which whole update was begun, kept where the app finds it again.
struct Begun: Sendable {
    var load: @Sendable () -> String?
    var save: @Sendable (String?) -> Void

    static let nowhere = Begun(load: { nil }, save: { _ in })
    static func defaults(_ d: UserDefaults) -> Begun {
        nonisolated(unsafe) let d = d
        return Begun(load: { d.string(forKey: "startedWholeUpdate") }, save: { d.set($0, forKey: "startedWholeUpdate") })
    }
}

/// What an update of the whole system takes, said before it starts.
public struct WholeNeeds: Sendable, Equatable {
    /// Nil when it wasn't measured.
    public var minutes: Int?
    public var room: Int64
    /// What comes from Apple, not from us.
    public var fromApple: Int64
    public init(minutes: Int? = nil, room: Int64 = 0, fromApple: Int64 = 0) {
        self.minutes = minutes; self.room = room; self.fromApple = fromApple
    }

    /// The manifest says what making the files takes. Our own files are on the drive twice by then, the download and what the
    /// helper unpacks, and the system goes on writing meanwhile. Without them the helper refused what the app had just offered.
    static func room(_ making: Int, with download: Int64) -> Int64 {
        making > 0 ? Int64(making) + 2 * max(0, download) + 250_000_000 : 0
    }

    /// Room to free or to have, rounded up to a tenth of a gigabyte: who makes exactly that much has enough.
    public static func shown(_ room: Int64) -> String {
        let tenth: Int64 = 100_000_000
        return ((max(0, room) + tenth - 1) / tenth * tenth).formatted(.byteCount(style: .file))
    }

    /// "about 40 minutes", "about 2 hours". Nil when it isn't known.
    public var time: String? {
        guard let minutes else { return nil }
        if minutes < 90 { return "about \(max(5, Int((Double(minutes) / 5).rounded(.up)) * 5)) minutes" }
        let halves = Int((Double(minutes) / 30).rounded(.up))
        return "about \(halves / 2)\(halves % 2 == 1 ? "½" : "") hours"
    }
}

extension PCInstaller {
    /// How much has to be freed before a whole update can start or go on. Nil: enough, or not known. Of one that is partly done the
    /// files that are there count, and only the helper knows them: it says the number when it ends for lack of room.
    public func roomToFree(for update: Newer) -> Int64? {
        guard let whole = update.whole else { return nil }
        let need = begun.load() == update.version ? prepared(update.version)?.room ?? 0 : whole.room
        guard let free, free < need else { return nil }
        return need - free
    }

    var free: Int64? { freeSpace(FileManager.default.homeDirectoryForCurrentUser).map { Int64($0) } }

    /// What the helper said last, when that was about making `version`.
    private func prepared(_ version: String) -> HelperStatus? {
        guard let data = try? Data(contentsOf: channel.paths.status), let status = HelperStatus.parse(data), status.action == .prepare,
              status.version == version else { return nil }
        return status
    }

    /// Has the helper make the new files, with the update's own files staged.
    func make(_ staged: StagedUpdate, progress: @escaping @Sendable (InstallStep) async -> Void) async throws -> InstallEnd {
        begun.save(staged.manifest.version)
        await progress(.making("", 0))
        let (_, at) = try channel.write(HelperRequest(action: .prepare, staged: staged.dir.path))
        return try await follow(since: at, timeout: HelperChannel.timeout, progress: progress)
    }

    private func follow(since: Date, timeout: TimeInterval,
                        progress: @escaping @Sendable (InstallStep) async -> Void) async throws -> InstallEnd {
        Self.made(try await channel.wait(for: .prepare, since: since, timeout: timeout) { status in
            if status.state == .working { await progress(.making(status.message, status.progress)) }
        })
    }

    private static func made(_ end: HelperStatus) -> InstallEnd {
        guard end.state == .done else { return .failed(problem(end)) }
        return end.step == "stopped" ? .paused : .ready
    }

    /// Asks the helper to stop making files. It does so at the next good moment, and `install` or `resume` then ends as paused.
    /// False: the helper can't be asked, and the work goes on.
    public func stopMaking() -> Bool { (try? channel.write(HelperRequest(action: .stopPrepare))) != nil }

    /// The last step of a whole update: the files change places. The PC has to restart right after `.restart`: until it does, old
    /// and new programs are mixed.
    public func finish(_ version: String, installed: String,
                       progress: @escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd {
        guard ready else { return .failed(InstallProblem(Self.cannotStart, details: "the update helper is not installed")) }
        let old = PCUpdates.three(installed)
        let checker = updates.checker(PCUpdates.system, installed: old)
        do {
            await progress(.checking)
            guard case .available(let found) = await checker.outcome(useCache: false), found.version == version else {
                // says so itself when it was withdrawn
                _ = try await checker.clearance(for: version)
                return .failed(InstallProblem(Self.gone, details: "no release \(PCUpdates.system.tagPrefix)\(version)"))
            }
            let assets = found.assets ?? []
            let manifest = try await stager.loadManifest(assets: assets, expectedVersion: version, installed: old).manifest
            // what is there from before is used again; the kit has done its work
            let staged = try await stager.stage(
                assets: assets, expectedVersion: version, installed: old, into: folder(.system, version),
                only: Set(manifest.served.map(\.name)).subtracting([SystemUpdate.kitTar]), keep: true
            ) { await Self.show($0, progress) }
            // fetched now, not when the update was offered: it may have been withdrawn since
            try await checker.clearance(for: version).write(into: staged.dir)
            let end = try await hand(HelperRequest(action: .apply, staged: staged.dir.path), progress: progress)
            if end == .restart { begun.save(nil) }
            return end
        } catch {
            return .failed(Self.problem(error))
        }
    }

    /// The helper goes on while the app is closed. When the app opens again, this says how far it is and follows it.
    /// Nil when `version`, the one that is offered, was never begun.
    public func resume(_ version: String, progress: @escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd? {
        guard ready, begun.load() == version else { return nil }
        guard let data = try? Data(contentsOf: channel.paths.status), let status = HelperStatus.parse(data), status.action == .prepare,
              status.version == version || status.state == .working else {
            // another job has been done since, or this one never began
            return .paused
        }
        switch status.state {
        // that is not what stops it for good: with enough room it goes on
        case .failed where status.room != nil: return .paused
        case .working:
            await progress(.making(status.message, status.progress))
            // no sign of life: the PC was switched off in the middle
            return (try? await follow(since: status.at ?? .distantPast, timeout: 90, progress: progress)) ?? .paused
        case .done, .failed: return Self.made(status)
        default: return .paused
        }
    }
}

extension PCInstaller {
    /// Lets a graphics card that was switched off be tried again at the next start. False: it couldn't be set up.
    public func retryGraphics() async -> Bool {
        guard ready, let at = try? channel.write(HelperRequest(action: .retryGraphics)).at else { return false }
        return (try? await channel.wait(for: .retryGraphics, since: at) { _ in })?.state == .done
    }
}
