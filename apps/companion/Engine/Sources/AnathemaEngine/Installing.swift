import AnathemaKit
import Foundation

// Installing what was found. Nothing on this PC is written by the app itself: it downloads and checks, then asks the root
// helper (anathema-update-helper in summythq/anathema), which checks everything again and does the work.

public enum InstallStep: Sendable, Equatable {
    /// 0 to 1.
    case downloading(Double)
    case checking
    /// An update of the whole system: this PC makes the new files, which takes long and can be stopped. The helper says what it is at.
    case making(String, Double)
    case installing(Double)
}

public struct InstallProblem: Sendable, Equatable {
    /// What to tell the person, and what somebody who helps them needs.
    public var message, details: String
    public init(_ message: String, details: String) { self.message = message; self.details = details }
}

public enum InstallEnd: Sendable, Equatable {
    /// The new app is in place: open it and quit.
    case relaunch
    /// Done once this PC has restarted.
    case restart
    /// An update of the whole system is made. `finish` puts it in place, and this PC restarts right after.
    case ready
    /// Stopped on the way. What is done so far is kept, and `install` goes on from there.
    case paused
    case failed(InstallProblem)
}

/// What the helper finished while nobody was looking.
public enum LastResult: Sendable, Equatable {
    case restartWaiting
    case note(String, id: String)
}

public enum InstallTarget: Sendable, Equatable { case app, system }

public struct PCInstaller: Sendable {
    var updates: PCUpdates
    var channel: HelperChannel
    /// The helper launchd runs. Every Anathema installation puts it there, with its launch daemon.
    var helper: URL
    var cache: URL
    /// Where installations up to 0.1.3 have the launch daemon until the helper moves it.
    var olderDaemon = URL(fileURLWithPath: "/Library/LaunchDaemons/net.summyt.anathema.updater.plist")
    var freeSpace: @Sendable (URL) -> Int? = UpdateStager.freeSpace
    /// The whole update that was begun, so that it goes on after the app was closed.
    var begun = Begun.nowhere

    public init(defaults: UserDefaults = .standard) {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first ?? FileManager.default.temporaryDirectory
        self.init(updates: PCUpdates(defaults: defaults), channel: HelperChannel(), helper: HelperPaths.system.installedHelper,
                  cache: caches.appendingPathComponent("Anathema/updates", isDirectory: true))
        begun = .defaults(defaults)
    }

    init(updates: PCUpdates, channel: HelperChannel, helper: URL, cache: URL) {
        self.updates = updates; self.channel = channel; self.helper = helper; self.cache = cache
    }

    /// Whether this PC can install anything.
    public var ready: Bool {
        let there = { (file: URL) in FileManager.default.fileExists(atPath: file.path) }
        return (there(channel.paths.preinstalledDaemon) || there(olderDaemon)) && there(helper)
    }

    /// Only administrators can ask the helper for something, because only they can write into its folder. Anybody else is told
    /// before the download. A missing folder is another problem, which the install itself reports.
    public var needsAdministrator: Bool {
        let folder = channel.paths.requests.path
        return FileManager.default.fileExists(atPath: folder) && !FileManager.default.isWritableFile(atPath: folder)
    }

    static let cannotStart = "Anathema couldn't start the update. Restart this PC and try again."
    static let gone = "The update couldn't be found any more. Check your internet connection and try again."

    var stager: UpdateStager { UpdateStager(transport: updates.downloads, key: updates.key, freeSpace: freeSpace) }

    /// `installed` is the app's version for the app, and the installed system's as install.json has it for the system.
    public func install(_ target: InstallTarget, installed: String,
                        progress: @escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd {
        guard ready else { return .failed(InstallProblem(Self.cannotStart, details: "the update helper is not installed")) }
        let app = target == .app
        let flavor = app ? UpdateFlavor.app : PCUpdates.system
        let version = PCUpdates.three(installed)
        let checker = updates.checker(flavor, installed: version)
        guard case .available(let found) = await checker.outcome(useCache: false) else {
            return .failed(InstallProblem(Self.gone, details: "no newer release with the tag \(flavor.tagPrefix)"))
        }
        do {
            await progress(.checking)
            // what an earlier try left of a system update is used again
            let staged = try await stager.stage(
                assets: found.assets ?? [], expectedVersion: found.version, installed: version,
                kind: app ? SystemUpdate.appKind : nil, into: folder(target, found.version), keep: !app
            ) { await Self.show($0, progress) }
            // fetched now, not when the update was offered: it may have been withdrawn since
            try await checker.clearance(for: found.version).write(into: staged.dir)
            if staged.manifest.whole { return try await make(staged, progress: progress) }
            return try await hand(HelperRequest(action: app ? .applyApp : .apply, staged: staged.dir.path), progress: progress)
        } catch let e as HelperError {
            // on a full drive neither side can write to the other. Under a gigabyte is not enough for any update of the system
            if !app, let free, free < 1_000_000_000 { return .failed(Self.full(needs: nil, details: "\(e), \(free) bytes free")) }
            return .failed(Self.problem(e))
        } catch {
            return .failed(Self.problem(error))
        }
    }

    /// Puts the system that was there before the last update back. The loader and the helper do it.
    public func undo(progress: @escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd {
        guard ready else { return .failed(InstallProblem(Self.cannotStart, details: "the update helper is not installed")) }
        do { return try await hand(HelperRequest(action: .rollback), progress: progress) }
        catch { return .failed(Self.problem(error)) }
    }

    func folder(_ target: InstallTarget, _ version: String) -> URL {
        cache.appendingPathComponent("\(target == .app ? "app" : "system")-\(version)", isDirectory: true)
    }

    static func show(_ step: StageProgress, _ progress: @Sendable (InstallStep) async -> Void) async {
        switch step {
        case .downloading(let done, let total): await progress(.downloading(total > 0 ? Double(done) / Double(total) : 0))
        case .verifyingManifest, .verifyingFiles: await progress(.checking)
        }
    }

    func hand(_ request: HelperRequest, progress: @escaping @Sendable (InstallStep) async -> Void) async throws -> InstallEnd {
        await progress(.installing(0))
        let (_, at) = try channel.write(request)
        let end = try await channel.wait(for: request.action, since: at) { status in
            if status.state == .working { await progress(.installing(status.progress)) }
        }
        switch (request.action, end.state) {
        case (.applyApp, .relaunch), (.applyApp, .done): return .relaunch
        case (.apply, .done), (.rollback, .done), (.rollback, .rolledBack): return .restart
        default: return .failed(Self.problem(end))
        }
    }

    static func problem(_ end: HelperStatus) -> InstallProblem {
        let details = ["state: \(end.state.rawValue)", end.step.map { "step: \($0)" } ?? "", end.message].filter { !$0.isEmpty }
            .joined(separator: "\n")
        // the system's own words for a full drive, as the helper passes them on
        if end.message.contains("os error 28") || end.message.contains("No space left") { return full(needs: nil, details: details) }
        // the helper's own words are plain ones, so they lead when there are any
        return InstallProblem(end.message.isEmpty ? "The update couldn't be installed. Try again." : end.message, details: details)
    }

    private static func full(needs: Int?, details: String) -> InstallProblem {
        let room = needs.map { "at least \(Int64($0).formatted(.byteCount(style: .file)))" } ?? "some space"
        return InstallProblem("There isn't enough free space on this PC for the update, so nothing was installed. Free up \(room), then try again.",
                              details: details)
    }

    static func problem(_ error: Error) -> InstallProblem {
        switch error {
        case let e as RevocationError: InstallProblem(e.plain, details: e.technical)
        case StageError.full(let needs): full(needs: needs, details: StageError.full(needs: needs).technical)
        case let e as StageError: InstallProblem(e.plain, details: e.technical)
        case HelperError.timedOut: InstallProblem(cannotStart, details: "no result after ten minutes")
        case HelperError.cannotWriteRequest(let why): InstallProblem(cannotStart, details: why)
        default: InstallProblem("The update couldn't be installed. Try again.", details: error.localizedDescription)
        }
    }

    /// An update stopped halfway for lack of room: the helper goes on with it at a later restart. Until then the system is
    /// still the earlier one, so nothing may call this PC up to date.
    public var waitsForRoom: Bool {
        guard let data = try? Data(contentsOf: channel.paths.status), let status = HelperStatus.parse(data) else { return false }
        return status.state == .failed && status.action == .apply && status.message.contains("is not finished yet")
    }

    public func lastResult(since boot: Date) -> LastResult? {
        guard let data = try? Data(contentsOf: channel.paths.status), let status = HelperStatus.parse(data), let at = status.at else { return nil }
        let id = RFC3339.string(at), said = status.message
        switch (status.state, status.action) {
        case (.failed, .applyApp): return .note(said.isEmpty ? "The app was not updated." : said, id: id)
        // found at a start, not after a click
        case (.failed, .apply) where said.contains("is not finished yet"): return .note(said, id: id)
        // The loader or the helper put the earlier system back by itself. Going back because somebody asked is "rolled-back" too.
        case (.rolledBack, _) where said.contains("did not start"):
            let version = InstallInfo.load(from: channel.paths.installJSON).map { InstallInfo.shown($0.system) }
            return .note(version.map { "The last update did not start, so Anathema went back to version \($0). Your files were not touched." } ?? said,
                         id: id)
        // a start without the new drivers, a damaged startup file, an update that was cut off: the helper says which
        case (.rolledBack, _) where !said.isEmpty && !said.hasPrefix("Went back to"): return .note(said, id: id)
        case (.done, .apply), (.rolledBack, .rollback): return at > boot ? .restartWaiting : nil
        default: return nil
        }
    }

    /// The system version "Go Back" would return to. Nil when the helper keeps none.
    public var earlier: String? { InstallInfo.load(from: channel.paths.installJSON)?.previous?.system }

    /// Going back puts the passwords from before the update back too: those saved since are missing then. Only an update of the
    /// whole system does that.
    public var earlierHasOwnPasswords: Bool { InstallInfo.load(from: channel.paths.installJSON)?.previous?.keychain == true }
}
