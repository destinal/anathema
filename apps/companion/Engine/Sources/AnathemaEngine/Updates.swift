import Foundation
import AnathemaKit

/// One newer version, as its signed manifest describes it.
public struct Newer: Sendable, Equatable {
    public var version: String
    /// The release's own page, where it can be had by hand.
    public var page: URL
    public var notes: [String]
    public var bytes: Int64
    /// Which parts of the system it brings. Empty for the app.
    public var loader = false
    public var drivers = false
    /// The macOS version it brings, when it brings one.
    public var macOS: String?
    /// Set for an update of the whole system: this PC makes the new files first, and that takes this much.
    public var whole: WholeNeeds?

    public init(version: String, page: URL, notes: [String], bytes: Int64, loader: Bool = false, drivers: Bool = false, macOS: String? = nil,
                whole: WholeNeeds? = nil) {
        self.version = version; self.page = page; self.notes = notes; self.bytes = bytes
        self.loader = loader; self.drivers = drivers; self.macOS = macOS; self.whole = whole
    }
}

/// A newer version that is published, but with nothing this app can install.
public struct NewerOut: Sendable, Equatable {
    public var version: String
    public var page: URL
    /// It has a package, but nothing proves that the project made it.
    public var refused: Bool
    public init(version: String, page: URL, refused: Bool = false) { self.version = version; self.page = page; self.refused = refused }
}

public struct UpdateAnswer: Sendable, Equatable {
    public var app: Newer?
    public var system: Newer?
    /// Something could not be asked. What was found is still given.
    public var failed = false
    /// The installed system was asked about and answered. False where this app has no way to know.
    public var systemChecked = false
    /// Set only when there is nothing to install.
    public var newerOut: NewerOut?
    public init(app: Newer? = nil, system: Newer? = nil, failed: Bool = false, systemChecked: Bool = false, newerOut: NewerOut? = nil) {
        self.app = app; self.system = system; self.failed = failed; self.systemChecked = systemChecked; self.newerOut = newerOut
    }
}

/// Looking for updates. It downloads lists and signed manifests and changes nothing.
public struct PCUpdates: Sendable {
    var transport: UpdateTransport
    var downloads: DownloadTransport
    var key: Data
    var serials: SerialStore
    var feed: URL

    /// GitHub, or the test feed named by the `UpdateFeedURL` default. Trust comes from the signature either way.
    public init(defaults: UserDefaults = .standard) {
        self.init(transport: .network, downloads: .network, key: SystemUpdate.projectKey,
                  serials: .defaults(defaults), feed: SystemUpdate.feedURL(defaults: defaults))
    }

    init(transport: UpdateTransport, downloads: DownloadTransport, key: Data, serials: SerialStore, feed: URL = UpdateLogic.releasesURL) {
        self.transport = transport; self.downloads = downloads; self.key = key; self.serials = serials; self.feed = feed
    }

    /// Installs of these versions have no updater for system files that would be safe to offer anything to.
    static let noSystemUpdates: Set<String> = ["0.1.0", "0.1.1", "0.1.2"]
    /// Under a tag of its own, so that the old app, which reads "system-v", never sees one.
    static let system = UpdateFlavor(tagPrefix: "system-update-v", assetStem: "Anathema-system", manifestName: nil, channel: .system)

    /// `app` is this app's version, `system` the installed system's as install.json has it, nil without Anathema.
    /// The app is asked about first: a new app may be what knows how to install the rest.
    /// The version of the system on this PC, without reading anything else about it.
    public static var installedSystem: String? { InstallInfo.load(from: HelperPaths.system.installJSON).map { InstallInfo.shown($0.system) } }

    public func check(app: String, system: String?) async -> UpdateAnswer {
        var answer = UpdateAnswer()
        let mine = Self.three(app)
        var refused: NewerOut?
        (answer.app, answer.failed, refused) = await newer(.app, than: mine, kind: SystemUpdate.appKind)
        if let system, !Self.noSystemUpdates.contains(system) {
            let (found, failed, no) = await newer(Self.system, than: Self.three(system), kind: nil)
            refused = refused ?? no
            answer.system = found
            answer.systemChecked = !failed
            answer.failed = answer.failed || failed
        }
        guard answer.app == nil, answer.system == nil, !answer.failed else { return answer }
        if let refused { answer.newerOut = refused; return answer }
        do { answer.newerOut = try await newerOut(app: mine, system: system) } catch { answer.failed = true }
        return answer
    }

    /// A release without a package must not read as "up to date". An installer and a system update are held against
    /// the installed system, which can be older than the app.
    private func newerOut(app: String, system: String?) async throws -> NewerOut? {
        guard let mine = SemVer(app) else { return nil }
        let installed = system.flatMap { SemVer(Self.three($0)) } ?? mine
        let found = try await checker(.app, installed: app).newerListed([(.app, mine), (Self.system, installed), (.installer, installed)])
        return found.map { NewerOut(version: $0.version.string, page: $0.page) }
    }

    /// "0.1" is 0.1.0.
    static func three(_ version: String) -> String {
        let parts = version.split(separator: ".")
        return (parts + Array(repeating: "0", count: max(0, 3 - parts.count))).joined(separator: ".")
    }

    func checker(_ flavor: UpdateFlavor, installed: String) -> UpdateChecker {
        UpdateChecker(appVersion: installed, bundle: BundleInfo(installer: installed), transport: transport, cacheFile: nil,
                      flavor: flavor, feedURL: feed, key: key, serials: serials)
    }

    private func newer(_ flavor: UpdateFlavor, than installed: String, kind: String?) async -> (Newer?, failed: Bool, refused: NewerOut?) {
        switch await checker(flavor, installed: installed).outcome(useCache: false) {
        case .upToDate: return (nil, false, nil)
        case .failed: return (nil, true, nil)
        case .available(let found):
            // a version without a good signature is never offered; that it is out may be said
            let manifest: UpdateManifest
            do {
                manifest = try await UpdateStager(transport: downloads, key: key)
                    .loadManifest(assets: found.assets ?? [], expectedVersion: found.version, installed: installed, kind: kind).manifest
            } catch StageError.signature {
                return (nil, false, NewerOut(version: found.version, page: found.page, refused: true))
            } catch StageError.network, StageError.http {
                return (nil, true, nil)
            } catch { return (nil, false, nil) }
            var newer = Newer(version: found.version, page: found.page,
                              notes: manifest.notes.split(whereSeparator: \.isNewline).map(String.init), bytes: Int64(manifest.totalSize))
            newer.loader = manifest.files.contains { $0.component == "loader" }
            newer.drivers = manifest.files.contains { $0.component == "kexts" }
            newer.macOS = manifest.macos?.version
            if manifest.whole {
                let needs = manifest.prepare
                let fromApple = Int64(needs?.download ?? 0)
                newer.whole = WholeNeeds(minutes: needs?.minutes, room: WholeNeeds.room(needs?.room ?? 0, with: newer.bytes - fromApple),
                                         fromApple: fromApple)
            }
            return (newer, false, nil)
        }
    }
}
