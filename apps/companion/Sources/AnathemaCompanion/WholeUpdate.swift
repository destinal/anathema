import Foundation
import AnathemaKit

/// An update of the whole system: this Mac makes the new files itself while it is used, which can be stopped and continued,
/// and only then the files change places, right before a restart.
extension CompanionModel {
    /// The offered update, when it replaces the whole system.
    var wholeOffer: UpdateManifest? {
        guard case .available(let u) = update, let m = manifest, m.version == u.version, m.whole else { return nil }
        return m
    }

    /// The app and its helper come first: only they know how to install what the system update holds.
    var appFirst: Bool { wholeOffer != nil && (appOffer != nil || appInstall != .idle) }

    /// How much has to be freed before a whole update can start. nil: enough, not known, or partly done already, when the
    /// files that are there count and only the helper knows them.
    var roomToFree: Int? {
        _ = roomLookedAt
        guard let m = wholeOffer, let need = m.prepare?.room, prefs.startedWhole != m.version,
              let free = services?.stager.freeSpace(home), free < need else { return nil }
        return need - free
    }

    /// Has the helper make the new files. Called with the update's own files staged.
    func prepareWhole(_ services: UpdateServices, staged: URL, version: String) async throws {
        prefs.startedWhole = version
        install = .makingFiles(message: "", progress: 0)
        let (_, at) = try services.channel.write(HelperRequest(action: .prepare, staged: staged.path))
        try await followWhole(services, since: at, version: version)
    }

    private func followWhole(_ services: UpdateServices, since: Date, version: String, timeout: TimeInterval = HelperChannel.timeout) async throws {
        stopping = false
        defer { stopping = false }
        let end = try await services.channel.wait(for: .prepare, since: since, timeout: timeout) { [self] s in
            await wholeProgress(s)
        }
        install = Self.whole(end, version: version)
    }

    private func wholeProgress(_ s: HelperStatus) {
        if s.state == .working { install = .makingFiles(message: s.message, progress: s.progress) }
    }

    private static func whole(_ s: HelperStatus, version: String) -> InstallPhase {
        guard s.state == .done else { return .failed(helperFailure(s, retry: .prepare)) }
        return s.step == "stopped" ? .paused(version: version) : .ready(version: version)
    }

    func stopPreparing() {
        guard case .makingFiles = install, !stopping, let services else { return }
        do {
            _ = try services.channel.write(HelperRequest(action: .stopPrepare))
            stopping = true
        } catch { /* the button stays, and the work goes on */ }
    }

    /// The last step: the files change places and the Mac restarts at once. Until it does, old and new programs are mixed.
    func finishWhole() async {
        guard let services, case .ready(let version) = install, case .available(let u) = update, u.version == version, !needsAdmin else { return }
        restartFailed = false
        notice = nil
        do {
            install = .verifying
            // a check in between may not have been able to read it
            if wholeOffer == nil {
                manifest = try await services.stager.loadManifest(assets: u.assets ?? [], expectedVersion: version, installed: info.install?.system).manifest
            }
            // what is there from before is used again; the kit has done its work
            let staged = try await services.stager.stage(assets: u.assets ?? [], expectedVersion: version, installed: info.install?.system,
                                                         into: wholeFolder(services, version), only: Set(wholeOffer?.served.map(\.name) ?? []).subtracting([SystemUpdate.kitTar]),
                                                         keep: true) { [self] p in await stageProgress(p) }
            // fetched now, not when the update was offered: it may have been withdrawn since
            try await clearance(checker, for: version).write(into: staged.dir)
            install = .installing(step: nil, progress: 0)
            let (_, at) = try services.channel.write(HelperRequest(action: .apply, staged: staged.dir.path))
            let end = try await services.channel.wait(for: .apply, since: at) { [self] s in await helperProgress(s, action: .apply) }
            guard end.state == .done else { install = .failed(Self.helperFailure(end, retry: .prepare)); return }
            prefs.startedWhole = nil
            install = .installed(version: version)
            restartNow()
        } catch is CancellationError {
            install = .idle
        } catch {
            if error as? RevocationError == .withdrawn { update = .unchecked; manifest = nil }
            install = .failed(Self.failure(error, retry: .prepare))
        }
    }

    func wholeFolder(_ services: UpdateServices, _ version: String) -> URL {
        services.cacheRoot.appendingPathComponent(version, isDirectory: true)
    }

    /// The helper goes on while this app is closed. When it opens again it shows how far that is.
    func resumeWhole() async {
        guard let services, install == .idle, let version = wholeOffer?.version, prefs.startedWhole == version, !busy else { return }
        guard let data = try? Data(contentsOf: services.channel.paths.status), let s = HelperStatus.parse(data), s.action == .prepare,
              s.version == version || s.state == .working else {
            // another job has been done since, or this one never began
            install = .paused(version: version)
            return
        }
        switch s.state {
        case .working:
            install = .makingFiles(message: s.message, progress: s.progress)
            // no sign of life: the Mac was switched off in the middle
            do { try await followWhole(services, since: s.at ?? .distantPast, version: version, timeout: 90) } catch { install = .paused(version: version) }
        case .done: install = Self.whole(s, version: version)
        case .failed: install = Self.whole(s, version: version)
        default: install = .paused(version: version)
        }
    }
}

extension UpdateText {
    /// "about 40 minutes", "about 2 hours"
    static func duration(_ minutes: Int) -> String {
        if minutes < 90 { return "about \(max(5, Int((Double(minutes) / 5).rounded(.up)) * 5)) minutes" }
        let halves = Int((Double(minutes) / 30).rounded(.up))
        return "about \(halves / 2)\(halves % 2 == 1 ? "½" : "") hours"
    }
}
