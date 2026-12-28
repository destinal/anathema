import AnathemaEngine
import Foundation

/// What this PC's cards still need from their makers, and how far adding it is.
struct CardSetup: Equatable {
    enum Step: Equatable {
        case offered, gettingLicences, reading([CardLicence])
        /// From 0 to 1, or nil before the first byte.
        case downloading(Double?)
        case password, adding, added
        case failed(String)
    }
    var makers: [CardNeed.Maker]
    var step = Step.offered
    /// The licences this person agreed to.
    var agreed: [String] = []

    /// "Wi-Fi card and Bluetooth adapter", of what is agreed to once something is.
    var parts: String {
        let these = agreed.isEmpty ? makers : makers.filter { agreed.contains($0.licence) }
        return Self.names(these.flatMap(\.parts))
    }
    static func names(_ parts: [String]) -> String {
        let order = ["graphics card", "Wi-Fi card", "Bluetooth adapter"]
        return Set(parts).sorted { (order.firstIndex(of: $0) ?? 9, $0) < (order.firstIndex(of: $1) ?? 9, $1) }.formatted(.list(type: .and))
    }
    /// The verb after `parts`.
    func verb(_ one: String, _ more: String) -> String { parts.contains(" and ") ? more : one }
    var size: String { makers.reduce(0) { $0 + $1.bytes }.formatted(.byteCount(style: .file)) }

    var busy: Bool {
        switch step {
        case .gettingLicences, .downloading, .password, .adding: true
        default: false
        }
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
        case .setUpCards(let agreed): setUpCards(agreed, model)
        case .stopCards: call?.cancel()
        case .restartForCards:
            if !installing.restart() { model.cardSetup?.step = .failed("This PC didn't accept the restart. Choose Restart from the Apple menu.") }
        default: break
        }
    }

    private func setUpCards(_ agreed: [String], _ model: PCModel) {
        guard let setup = model.cardSetup, !setup.busy else { return }
        guard mayAdd() else { return fail(DriverFault("not-admin"), model) }
        guard online() else { return fail(DriverFault("offline"), model) }
        let call = DriverCall()
        self.call = call
        model.cardSetup?.agreed = agreed
        model.cardSetup?.step = agreed.isEmpty ? .gettingLicences : .downloading(nil)
        Task {
            do {
                let answer = try await cardProgram().get(accepted: agreed, call: call) { done in
                    Task { @MainActor in if case .downloading = model.cardSetup?.step { model.cardSetup?.step = .downloading(done) } }
                }
                switch answer {
                case .nothing: model.cardSetup = nil
                case .licences(let texts): model.cardSetup?.step = .reading(texts)
                case .ready(let files):
                    model.cardSetup?.step = .password
                    _ = try await changing(["do": "firmware"], files: files, call: call) { said in
                        Task { @MainActor in if said == "writing", model.cardSetup?.step == .password { model.cardSetup?.step = .adding } }
                    }
                    defaults.set(Self.thisStart, forKey: "cardFilesAdded")
                    model.cardSetup?.step = .added
                }
            } catch {
                fail(error as? DriverFault ?? DriverFault("internal"), model)
            }
        }
    }

    private func fail(_ fault: DriverFault, _ model: PCModel) {
        // several causes share a sentence: the log has the word for it
        NSLog("Finish Setting Up: %@ %@", fault.code, fault.detail ?? "")
        model.cardSetup?.step = .failed(CardSetup.sentence(fault))
    }
}
