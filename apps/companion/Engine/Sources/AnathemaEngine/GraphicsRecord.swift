import Foundation

/// What a graphics driver wrote down about drawing the desktop on the card (NVClean, src/kext/accelstate.h; AnathemaHSW keeps the same). It switches
/// to basic graphics by itself when the card does not work out, and this is where the user hears of it.
public struct GraphicsRecord: Equatable, Sendable {
    public enum State: String, Sendable { case failed, rest, gone, off }
    public let state: State
    public let changed: Date
    /// The card itself did not finish starting, so it is not even asked for a picture any more.
    let leftAlone: Bool
    /// Off because it stopped responding under the desktop: only the user turns it on again.
    let stopped: Bool
    /// The graphics in the processor (AnathemaHSW, AnathemaBDW), not a card: nothing to plug in, and the PC is not restarted when they stop, the user is logged out.
    public let builtIn: Bool

    /// One for each driver that keeps such a record.
    public static let files = ["nvclean", "anathema-hsw", "anathema-bdw"].map { URL(fileURLWithPath: "/private/var/db/\($0).accel") }

    /// The one to tell the user about: a card that stays off before one that is tried again, then the latest.
    public static func worst(of urls: [URL] = files) -> GraphicsRecord? {
        urls.compactMap { GraphicsRecord(contentsOf: $0) }.max { ($0.state == .off ? 1 : 0, $0.changed) < ($1.state == .off ? 1 : 0, $1.changed) }
    }

    public init(state: State, changed: Date, leftAlone: Bool = false, stopped: Bool = false, builtIn: Bool = false) {
        self.state = state; self.changed = changed; self.leftAlone = leftAlone; self.stopped = stopped; self.builtIn = builtIn
    }

    /// The one to show when the app opens. Said once per change, not at every start while basic graphics stay on; one that stays off is
    /// shown as long as it lasts, because of its button.
    public static func toShow(of urls: [URL] = files, defaults: UserDefaults) -> GraphicsRecord? {
        guard let record = worst(of: urls), record.state == .off || defaults.object(forKey: "toldGraphics") as? Date != record.changed else { return nil }
        defaults.set(record.changed, forKey: "toldGraphics")
        return record
    }

    /// Nil when there is no record, or nothing in it the user would notice.
    init?(contentsOf url: URL) {
        guard let data = try? Data(contentsOf: url), data.count <= 4096, let text = String(data: data, encoding: .utf8),
              let changed = (try? FileManager.default.attributesOfItem(atPath: url.path))?[.modificationDate] as? Date else { return nil }
        let lines = text.split(separator: "\n")
        let inProcessor = lines.first == "anathema-hsw-accel 1" || lines.first == "anathema-bdw-accel 1"
        guard lines.first == "nvclean-accel 1" || inProcessor, let word = lines.first(where: { $0.hasPrefix("state ") })?.dropFirst(6),
              let state = State(rawValue: String(word)) else { return nil }
        self.state = state
        self.changed = changed
        leftAlone = state == .off && lines.contains("hung 2")
        stopped = state == .off && lines.contains("lostoff 1")
        builtIn = inProcessor
    }

    static let retryHint = "Anathema tries the card again by itself after an update of the graphics driver. If you try it now, the next start can take up to 100 seconds longer, and the picture stands still meanwhile."
    static let retryStoppedHint = "If you try it now, the next start can take up to 100 seconds longer, and the picture stands still meanwhile."
    static let retryBuiltInHint = "Anathema tries them again by itself after an update of the graphics driver. If you try them now and they fail again, the next login can stay black for up to 3 minutes before basic graphics take over."
    public var hint: String { builtIn ? Self.retryBuiltInHint : stopped ? Self.retryStoppedHint : Self.retryHint }
    static let retryReady = "Restart your PC to try the graphics card again. The start can take up to 100 seconds longer, and the picture stands still meanwhile."
    static let retryBuiltInReady = "Restart your PC to try its graphics again. If they fail again, the screen can stay black for up to 3 minutes after you log in before basic graphics take over."
    public var ready: String { builtIn ? Self.retryBuiltInReady : Self.retryReady }
    public static let retryFailed = "Anathema could not set that up. Restart your PC and press Try Again once more."

    public var message: String {
        if builtIn { return builtInMessage }
        switch state {
        case .failed:
            return "Your graphics card had a problem, so Anathema is using basic graphics for now. Everything still works, but moving windows may look less smooth. Anathema tries the card again the next time you restart."
        case .rest:
            return "Your PC stopped without shutting down last time, so Anathema is using basic graphics to be safe. Everything still works, but moving windows may look less smooth. Anathema tries your graphics card again the next time you restart."
        case .gone:
            return "The graphics card stopped responding, so your PC restarted. It now draws with the processor. Changes you hadn't saved may be missing. Everything still works, but moving windows may look less smooth. Anathema tries the card again the next time you restart. If it stops again within a day, Anathema leaves it off until you turn it on again here, under Your PC."
        case .off where leftAlone:
            return "Your graphics card did not answer while your PC started, twice in a row, so Anathema leaves it alone and uses basic graphics. Everything still works, but moving windows may look less smooth."
        case .off where stopped:
            return "The graphics card stopped responding again, so your PC restarted. It now draws with the processor. Changes you hadn't saved may be missing. Everything still works, but moving windows may look less smooth. Anathema leaves the card off until you press Try Again here. If this keeps happening, switch your PC off and check that the card and its power cable sit firmly."
        case .off:
            return "Your graphics card had problems twice in a row, so Anathema is using basic graphics. Everything still works, but moving windows may look less smooth."
        }
    }

    private var builtInMessage: String {
        let plain = "Everything still works, but moving windows may look less smooth."
        switch state {
        case .failed, .gone:
            return "The graphics in your PC's processor stopped working, so Anathema is using basic graphics for now. If you were logged out, changes you hadn't saved may be missing. \(plain) Anathema tries them again the next time you restart."
        case .rest:
            return "Your PC stopped without shutting down last time, so Anathema is using basic graphics to be safe. \(plain) Anathema tries your PC's own graphics again the next time you restart."
        case .off:
            return "The graphics in your PC's processor had problems twice in a row, so Anathema is using basic graphics. If you were logged out, changes you hadn't saved may be missing. \(plain)"
        }
    }
}
