import AnathemaEngine
import AppKit

/// What installing needs from outside the app. The tests put their own in.
struct Installing {
    /// Whether this PC has the helper that installs.
    var ready: () -> Bool
    var install: (InstallTarget, String, @escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd
    var undo: (@escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd
    var lastResult: () -> LastResult?
    /// The system version the last update replaced, when it can be put back.
    var earlier: () -> String?
    var earlierHasOwnPasswords: () -> Bool = { false }
    var needsAdministrator: () -> Bool = { false }
    var waitsForRoom: () -> Bool = { false }
    /// The rest of an update of the whole system: its room, its last step, and finding one that was begun.
    var roomToFree: (Newer) -> Int64? = { _ in nil }
    var place: (String, String, @escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd = { _, _, _ in .paused }
    var resume: (String, @escaping @Sendable (InstallStep) async -> Void) async -> InstallEnd? = { _, _ in nil }
    var stopMaking: () -> Bool = { false }
    var retryGraphics: () async -> Bool = { false }
    /// Sees to it that the app the helper has just put in place opens once this one has quit. Two at once would be two icons in
    /// the Dock. False when it can't be opened.
    var openNewApp: () async -> Bool = Installing.openInstalledApp
    /// Has the new app only tell the helper that it starts, with no window.
    var confirmNewApp: () async -> Void = Installing.confirmInstalledApp
    var quit: () -> Void = { NSApp.terminate(nil) }
    /// The person already asked to quit or to log out, and that waited for the update.
    var quitNow: () -> Void = { NSApp.reply(toApplicationShouldTerminate: true) }
    var restart: () -> Bool = Installing.restartThisPC
    /// Tells the helper that this version started. Without that it puts the previous one back.
    var confirm: (String) -> Void = { version in
        if Handover.confirmLaunch(version: version) == .written { Task { await Handover.startNewHelper() } }
    }
    /// Has launchd look for updates once a day, or not any more.
    var lookDaily: (Bool) -> Void = { _ in }
    var wait: (Double) async -> Void = { try? await Task.sleep(for: .seconds($0)) }

    /// What the helper is putting in place right now. The app must not quit by itself then.
    enum Work { case nothing, app, system }
    static var work = Work.nothing
    private(set) static var quitWaits = false

    /// An update of the app needs a moment and then ends this app anyway, so a quit or a log out waits for it.
    static func quitAsked() -> NSApplication.TerminateReply {
        switch work {
        case .nothing: return .terminateNow
        case .system: return .terminateCancel
        case .app:
            quitWaits = true
            return .terminateLater
        }
    }

    /// True when a quit waited.
    static func workDone() -> Bool {
        defer { work = .nothing; quitWaits = false }
        return quitWaits
    }

    static let app = "/Applications/Anathema.app"
    private static let program = app + "/Contents/MacOS/Anathema"

    static func real(defaults: UserDefaults) -> Installing {
        let installer = PCInstaller(defaults: defaults)
        var real = Installing(ready: { installer.ready },
                              install: { await installer.install($0, installed: $1, progress: $2) },
                              undo: { await installer.undo(progress: $0) },
                              lastResult: { installer.lastResult(since: bootTime) },
                              earlier: { installer.earlier })
        real.earlierHasOwnPasswords = { installer.earlierHasOwnPasswords }
        real.needsAdministrator = { installer.needsAdministrator }
        real.waitsForRoom = { installer.waitsForRoom }
        real.roomToFree = { installer.roomToFree(for: $0) }
        real.place = { await installer.finish($0, installed: $1, progress: $2) }
        real.resume = { await installer.resume($0, progress: $1) }
        real.stopMaking = { installer.stopMaking() }
        real.retryGraphics = { await installer.retryGraphics() }
        // the job starts the installed app, so a copy that runs from somewhere else sets up none
        if Bundle.main.bundlePath == app { real.lookDaily = { CheckJob().set(on: $0) } }
        return real
    }

    private nonisolated static var bootTime: Date {
        var time = timeval()
        var size = MemoryLayout<timeval>.stride
        guard sysctlbyname("kern.boottime", &time, &size, nil, 0) == 0, time.tv_sec > 0 else { return .distantPast }
        return Date(timeIntervalSince1970: TimeInterval(time.tv_sec))
    }

    /// Waits for this app to end, at most a minute, then opens the installed one.
    static let openAfterQuit = """
        n=0; while kill -0 "$1" 2>/dev/null; do n=$((n+1)); [ $n -lt 300 ] || exit 0; sleep 0.2; done
        /usr/bin/open "$2" || { sleep 2; /usr/bin/open "$2"; }
        """

    private static func openInstalledApp() async -> Bool {
        guard FileManager.default.isExecutableFile(atPath: program) else { return false }
        let shell = Process()
        shell.executableURL = URL(filePath: "/bin/sh")
        shell.arguments = ["-c", openAfterQuit, "sh", "\(ProcessInfo.processInfo.processIdentifier)", app]
        return (try? shell.run()) != nil
    }

    private static func confirmInstalledApp() async {
        let new = Process()
        new.executableURL = URL(filePath: program)
        new.arguments = [Handover.confirmArgument]
        guard (try? new.run()) != nil else { return }
        // the log out doesn't wait for ever
        for _ in 0..<150 where new.isRunning { try? await Task.sleep(for: .milliseconds(200)) }
        if new.isRunning { new.terminate() }
    }

    /// The restart Apple event sent to loginwindow. False when macOS refuses.
    private nonisolated static func restartThisPC() -> Bool {
        let target = NSAppleEventDescriptor(bundleIdentifier: "com.apple.loginwindow")
        let event = NSAppleEventDescriptor(eventClass: AEEventClass(kCoreEventClass), eventID: AEEventID(kAERestart), targetDescriptor: target,
                                           returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
        guard let descriptor = event.aeDesc else { return false }
        return AESendMessage(descriptor, nil, AESendMode(kAENoReply), kAEDefaultTimeout) == noErr
    }
}

extension RealSource {
    func install(_ chosen: [Component], on model: PCModel) {
        guard model.canStart(chosen) else { return }
        // the new app may be what knows how to install the rest, so it goes first and alone
        let app = chosen.contains { $0.name == "Anathema App" }
        let target: InstallTarget = app ? .app : .system
        guard let installed = app ? model.components.first(where: { $0.name == "Anathema App" })?.installed : model.facts.system else { return }
        // an update of the whole system asks once more, since it takes long
        let more = app && chosen.count > 1 && !model.inTwoSteps
        start(model, Set(app ? ["Anathema App"] : chosen.map(\.name)))
        let installing = installing
        Task {
            let end = await installing.install(target, installed) { step in
                await MainActor.run { Self.show(step, of: app ? .app : .system, on: model) }
            }
            // not when the person quit meanwhile: then no app opens
            if more, end == .relaunch, !Installing.quitWaits { notes.goOn(at: .now) }
            await finish(end, on: model)
        }
    }

    /// True when there is too little.
    @discardableResult func measureRoom(_ model: PCModel) -> Bool {
        model.facts.roomToFree = answer?.system.flatMap(installing.roomToFree)
        return model.facts.roomToFree != nil
    }

    /// The rest of "Update All", after the new app has opened and looked.
    func goOn(_ model: PCModel) {
        let rest = model.updates
        guard !rest.isEmpty, model.facts.whole == nil, !rest.contains(where: { $0.name == "Anathema App" }) else { return }
        model.go(.updates)
        install(rest, on: model)
    }

    func undoUpdate(on model: PCModel) {
        guard model.canGoBack else { return }
        start(model, [])
        let installing = installing
        Task {
            let end = await installing.undo { step in await MainActor.run { Self.show(step, of: .system, on: model) } }
            if end == .restart { model.restarting = .once }
            await finish(end, on: model)
        }
    }

    /// The last step of a whole update. This PC restarts right after it: until then old and new programs are mixed.
    func placeUpdate(on model: PCModel) {
        guard model.updateStep == .made, let version = model.facts.wholeVersion, let installed = model.facts.system else { return }
        start(model, model.updating)
        let installing = installing
        Task {
            let end = await installing.place(version, installed) { step in await MainActor.run { Self.show(step, of: .system, on: model) } }
            if end == .restart { model.restarting = .twice }
            await finish(end, on: model)
        }
    }

    /// The helper goes on while the app is closed. This shows how far it is with the update that is offered.
    func resumeWhole(_ model: PCModel) async {
        guard let version = model.facts.wholeVersion, model.updateStep == .waiting, !resuming else { return }
        resuming = true
        defer { resuming = false }
        let end = await installing.resume(version) { step in await MainActor.run { Self.show(step, of: .system, on: model) } }
        // the person may have started something meanwhile
        switch model.updateStep {
        case .waiting, .making:
            // still waiting: the helper only repeats how an earlier try ended, and what was just said is newer
            if case .failed = end, model.updateStep == .waiting, model.facts.updateProblem != nil { return }
            if let end { await finish(end, on: model) }
        default: break
        }
    }

    func stopMaking(on model: PCModel) {
        guard case .making = model.updateStep, !model.stopping else { return }
        // not asked: the button stays, and the work goes on
        model.stopping = installing.stopMaking()
    }

    func retryGraphics(on model: PCModel) {
        guard model.facts.graphics?.state == .off, model.graphicsRetry == .offered || model.graphicsRetry == .failed else { return }
        model.graphicsRetry = .working
        let installing = installing
        Task { model.graphicsRetry = await installing.retryGraphics() ? .ready : .failed }
    }

    func restart(on model: PCModel) {
        guard !installing.restart() else { return }
        model.facts.updateProblem = InstallProblem("This PC didn't accept the restart. Choose Restart from the Apple menu.", details: "")
    }

    private func start(_ model: PCModel, _ names: Set<String>) {
        model.facts.updateProblem = nil
        model.updating = names
        model.updateStep = .installing(0)
    }

    private static func systemParts(_ model: PCModel) -> Set<String> { Set(model.updates.map(\.name)).subtracting(["Anathema App"]) }

    private static func show(_ step: InstallStep, of work: Installing.Work, on model: PCModel) {
        // the page says "Downloading" below 0.6 and "Installing" from there
        switch (step, model.updateStep) {
        case (.making(let what, let done), .waiting), (.making(let what, let done), .installing), (.making(let what, let done), .making):
            if model.updating.isEmpty { model.updating = systemParts(model) }
            model.updateStep = .making(what, done)
        case (.downloading(let done), .installing): model.updateStep = .installing(0.59 * done)
        case (.checking, .installing): model.updateStep = .installing(0.59)
        case (.installing(let done), .installing):
            Installing.work = work              // from here on the helper changes files
            model.updateStep = .installing(0.6 + 0.4 * done)
        default: break
        }
    }

    private func finish(_ end: InstallEnd, on model: PCModel) async {
        model.stopping = false
        var problem: InstallProblem?
        switch end {
        case .restart:
            model.updateStep = .ready
            quitIfItWaited()
            if model.restarting != nil { restart(on: model) }
            return
        case .ready:
            model.updating = Self.systemParts(model)
            model.updateStep = .made
            return
        case .paused:
            model.updating = []
            model.updateStep = .paused
            return
        case .relaunch:
            if Installing.quitWaits {
                await installing.confirmNewApp()
                quitIfItWaited()
                return
            }
            if await installing.openNewApp() {
                if Installing.workDone() { installing.quitNow() } else { installing.quit() }
                return
            }
            problem = InstallProblem("The new version couldn't be opened. Your previous version comes back in about two minutes.",
                                     details: "macOS did not open \(Installing.app)")
            // the helper is busy with that until then
            model.updatesHeld = true
            Task { await installing.wait(120); model.updatesHeld = false }
        case .failed(let why):
            problem = why
        }
        model.updateStep = .waiting
        model.updating = []
        model.facts.updateProblem = problem
        quitIfItWaited()
        await askAgain(model)
    }

    /// A try that ended badly may leave new files already made, or a helper that waits for room. Ask as a window that has
    /// just opened does, or the page offers what a newly opened one wouldn't.
    private func askAgain(_ model: PCModel) async {
        readHelper(model)
        // the top of the page says this one itself
        if model.facts.waitsForRoom { model.facts.updateProblem = nil }
        measureRoom(model)
        await resumeWhole(model)
    }

    private func readHelper(_ model: PCModel) {
        model.facts.earlier = installing.ready() ? installing.earlier() : nil
        model.facts.earlierHasOwnPasswords = installing.earlierHasOwnPasswords()
        model.facts.needsAdministrator = installing.ready() && installing.needsAdministrator()
        model.facts.waitsForRoom = installing.waitsForRoom()
    }

    private func quitIfItWaited() { if Installing.workDone() { installing.quitNow() } }

    /// What the helper did while the app was closed.
    func showWhatHappened(_ model: PCModel) {
        readHelper(model)
        switch installing.lastResult() {
        case .restartWaiting:
            if model.updateStep == .waiting { model.updateStep = .ready }
        case .note(let text, let id):
            guard defaults.string(forKey: "toldResult") != id else { return }
            defaults.set(id, forKey: "toldResult")
            // the top of the page says this one itself, for as long as it lasts
            if !model.facts.waitsForRoom { model.facts.updateProblem = InstallProblem(text, details: "") }
            model.go(.updates)
        case nil:
            break
        }
    }
}
