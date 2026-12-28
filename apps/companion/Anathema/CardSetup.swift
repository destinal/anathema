import AnathemaEngine
import Foundation

/// What this PC's cards still need from their makers, and how far adding it is.
struct CardSetup: Equatable {
    enum Step: Equatable {
        case offered
        /// From 0 to 1, or nil before the first byte.
        case downloading(Double?)
        case password, adding, added
        case failed(String)
    }
    var makers: [CardNeed.Maker]
    var step = Step.offered
    /// What the last click adds.
    var plan: CardPlan?

    /// "Wi-Fi card and Bluetooth adapter", of what is being added once that is clear.
    var parts: String { Self.names((plan?.now ?? makers).flatMap(\.parts)) }
    /// What is left for later, because this PC isn't online.
    var left: [CardNeed.Maker] { plan?.waiting ?? [] }
    var downloads: Bool { (plan?.now ?? makers).contains { !$0.isHere } }
    static func names(_ parts: [String]) -> String {
        let order = ["graphics card", "Wi-Fi card", "Bluetooth adapter"]
        return Set(parts).sorted { (order.firstIndex(of: $0) ?? 9, $0) < (order.firstIndex(of: $1) ?? 9, $1) }.formatted(.list(type: .and))
    }
    static func isOne(_ makers: [CardNeed.Maker]) -> Bool { Set(makers.flatMap(\.parts)).count == 1 }
    var size: String { makers.reduce(0) { $0 + $1.bytes }.formatted(.byteCount(style: .file)) }

    var busy: Bool {
        switch step {
        case .downloading, .password, .adding: true
        default: false
        }
    }

    /// The page's first lines.
    var about: String {
        if step == .added {
            guard !left.isEmpty else { return "Everything is in place. Restart this PC to use it." }
            let one = Self.isOne(left), rest = Self.names(left.flatMap(\.parts))
            return "The files for your \(parts) are in place. Restart this PC to use \(Self.isOne(plan?.now ?? []) ? "it" : "them"). Your \(rest) still \(one ? "needs" : "need") files from \(one ? "its maker" : "their makers"). Connect this PC to the internet, then come back here."
        }
        let these = plan.map(\.now) ?? makers, one = Self.isOne(these)
        let needs = "Your \(parts) \(one ? "needs" : "need") files from \(one ? "its maker" : "their makers")."
        let here = these.filter(\.isHere), not = these.filter { !$0.isHere }
        if not.isEmpty { return needs + " They're already on this PC and only have to be added." }
        if here.isEmpty { return needs + " They have to be downloaded." }
        return needs + " Those for your \(Self.names(here.flatMap(\.parts))) are already on this PC. Those for your \(Self.names(not.flatMap(\.parts))) have to be downloaded."
    }

    /// Nothing can be added until this PC is online.
    static func needsInternet(_ waiting: [CardNeed.Maker]) -> String {
        let one = isOne(waiting)
        return "Your \(names(waiting.flatMap(\.parts))) \(one ? "needs" : "need") files that have to be downloaded from \(one ? "its maker" : "their makers"), and this PC isn't online. Connect it with a cable or your phone and try again."
    }

    static func sentence(_ fault: DriverFault) -> String {
        switch fault.code {
        case "offline": return "The files couldn't be downloaded. Check that this PC is online, with a cable or your phone if Wi-Fi doesn't work yet, and try again."
        case "disk-full":
            guard let needed = fault.neededMb, let free = fault.freeMb, needed > free else {
                return "There isn't enough free space on the macOS drive. Make some room and try again."
            }
            return "There isn't enough free space on the macOS drive. Free up another \((Int64(needed - free + 1) << 20).formatted(.byteCount(style: .file))) and try again."
        case "wrong-file", "not-firmware": return "What was downloaded isn't what your card needs, so nothing was added. Try again later. If it happens again, tell us in Help."
        case "cancelled": return "You stopped before the files were added. What was downloaded is kept, so it's quicker next time."
        case "password": return "The password wasn't accepted, so nothing was added. Try again."
        case "not-admin": return "Only an administrator of this PC can add these files. Ask one to sign in and open Anathema."
        case "busy": return "Something else is being added right now. Try again in a moment."
        default: return "The files couldn't be added, and nothing was changed. Restart this PC and try again."
        }
    }
}

extension RealSource {
    /// The start of this PC, so that "restart" is still asked for when the app was closed in between.
    private static var thisStart: Double {
        var time = timeval(), size = MemoryLayout<timeval>.size
        return sysctlbyname("kern.boottime", &time, &size, nil, 0) == 0 ? Double(time.tv_sec) : 0
    }

    func lookForCardFiles(_ model: PCModel) {
        guard drivers.isThere, model.cardSetup?.busy != true, model.cardSetup?.step != .added else { return }
        Task {
            let need = await cardProgram().needs()
            guard model.cardSetup?.busy != true else { return }
            if let need {
                if model.cardSetup?.makers != need.makers { model.cardSetup = CardSetup(makers: need.makers) }
            } else if abs(defaults.double(forKey: "cardFilesAdded") - Self.thisStart) < 60 {
                model.cardSetup = CardSetup(makers: [], step: .added)
            } else {
                model.cardSetup = nil
            }
        }
    }

    func performCards(_ action: PCAction, on model: PCModel) {
        switch action {
        case .setUpCards: setUpCards(model)
        case .stopCards: call?.cancel()
        case .restartForCards:
            if !installing.restart() { model.cardSetup?.step = .failed("This PC didn't accept the restart. Choose Restart from the Apple menu.") }
        default: break
        }
    }

    private func setUpCards(_ model: PCModel) {
        guard let setup = model.cardSetup, !setup.busy else { return }
        guard mayAdd() else { return fail(DriverFault("not-admin"), model) }
        let plan = CardPlan(setup.makers, online: online())
        guard !plan.now.isEmpty else {
            model.cardSetup?.plan = nil
            return fail(DriverFault("offline"), model, CardSetup.needsInternet(plan.waiting))
        }
        let call = DriverCall()
        self.call = call
        model.cardSetup?.plan = plan
        model.cardSetup?.step = .downloading(nil)
        Task {
            do {
                let files = try await cardProgram().get(plan, call: call) { done in
                    Task { @MainActor in if case .downloading = model.cardSetup?.step { model.cardSetup?.step = .downloading(done) } }
                }
                guard !files.isEmpty else { model.cardSetup = nil; return }
                model.cardSetup?.step = .password
                _ = try await changing(["do": "firmware"], files: files, call: call) { said in
                    Task { @MainActor in if said == "writing", model.cardSetup?.step == .password { model.cardSetup?.step = .adding } }
                }
                defaults.set(Self.thisStart, forKey: "cardFilesAdded")
                model.cardSetup?.step = .added
            } catch {
                fail(error as? DriverFault ?? DriverFault("internal"), model)
            }
        }
    }

    private func fail(_ fault: DriverFault, _ model: PCModel, _ why: String? = nil) {
        // several causes share a sentence: the log has the word for it
        NSLog("Finish Setting Up: %@ %@", fault.code, fault.detail ?? "")
        model.cardSetup?.step = .failed(why ?? CardSetup.sentence(fault))
    }
}
