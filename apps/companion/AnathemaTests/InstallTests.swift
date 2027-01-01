import AnathemaEngine
import AppKit
import Foundation
import Testing

/// The app installs through the root helper. Here the helper, the switch to the new app and the restart are made up.
@Suite struct InstallTests {
    private final class Log {
        var installed: [InstallTarget] = []
        var from: [String] = []
        var opened = 0, quit = 0, restarts = 0
        var confirmed: [String] = []
        var undone = 0
    }

    private let newer = Newer(version: "0.3.0", page: URL(string: "https://github.com/summythq/anathema/releases")!, notes: [], bytes: 5)

    private func pc(_ answer: UpdateAnswer, end: InstallEnd = .relaunch, last: LastResult? = nil, earlier: String? = nil,
                    ready: Bool = true, opens: Bool = true, waitsForRoom: Bool = false) -> (PCModel, RealSource, Log) {
        let defaults = UserDefaults(suiteName: "install-\(UUID().uuidString)")!
        defaults.set(false, forKey: "tellAboutUpdates")
        defaults.set(false, forKey: "checkForUpdates")
        let log = Log()
        var installing = Installing(
            ready: { ready },
            install: { target, installed, progress in
                await progress(.downloading(0.5))
                await MainActor.run { log.installed.append(target); log.from.append(installed) }
                return end
            },
            undo: { _ in await MainActor.run { log.undone += 1 }; return .restart },
            lastResult: { last }, earlier: { earlier })
        installing.waitsForRoom = { waitsForRoom }
        installing.openNewApp = { log.opened += 1; return opens }
        installing.quit = { log.quit += 1 }
        installing.restart = { log.restarts += 1; return true }
        installing.confirm = { log.confirmed.append($0) }
        let source = RealSource(defaults: defaults, installing: installing) { _, _ in answer }
        let model = PCModel(source: source)
        var reading = PCReading()
        reading.system = "0.2.0"
        reading.anathema = "0.2.0"
        reading.drivers = "0.2.0"
        reading.macOS = "27.3"
        model.facts = RealSource.facts(from: reading, appVersion: "0.1.4")
        model.situation = .fine
        source.loaded(model)
        return (model, source, log)
    }

    private func look(_ model: PCModel) async {
        model.checkAgain()
        await until("looked") { model.lastCheck != nil }
    }

    @Test func aNewAppIsInstalledThenOpenedAndThisOneQuits() async {
        let (model, _, log) = pc(UpdateAnswer(app: newer))
        await look(model)
        #expect(model.can(.update) && model.updatesTop == .available)
        model.startUpdate(model.updates)
        await until("quit") { log.quit == 1 }
        #expect(log.installed == [.app] && log.from == ["0.1.4"] && log.opened == 1)
    }

    /// The new app may be what knows how to install the rest, so it goes first and alone.
    @Test func theAppGoesBeforeTheSystem() async {
        let system = Newer(version: "0.2.1", page: newer.page, notes: [], bytes: 5, drivers: true)
        let (model, _, log) = pc(UpdateAnswer(app: newer, system: system, systemChecked: true))
        await look(model)
        model.startUpdate(model.updates)
        await until("installed") { log.quit == 1 }
        #expect(log.installed == [.app])
    }

    @Test func aSystemUpdateWaitsForARestartThatThePersonAsksFor() async {
        let system = Newer(version: "0.2.1", page: newer.page, notes: [], bytes: 5, drivers: true)
        let (model, _, log) = pc(UpdateAnswer(system: system, systemChecked: true), end: .restart)
        await look(model)
        model.startUpdate(model.updates)
        await until("ready") { model.updateStep == .ready }
        #expect(log.installed == [.system] && log.from == ["0.2.0"] && log.restarts == 0)
        model.finishUpdate()
        #expect(log.restarts == 1)
    }

    @Test func aSystemUpdateThatTouchesNeitherLoaderNorDriversIsStillShown() async {
        let system = Newer(version: "0.2.1", page: newer.page, notes: [], bytes: 5)
        let (model, _, _) = pc(UpdateAnswer(system: system, systemChecked: true))
        await look(model)
        #expect(model.updates.map(\.name) == ["Anathema"] && model.updates.first?.installed == "0.2.0" && model.updates.first?.newest == "0.2.1")
    }

    @Test func aFailureIsSaidAndCanBeTriedAgain() async {
        let (model, _, log) = pc(UpdateAnswer(app: newer), end: .failed(InstallProblem("There is not enough room.", details: "x")))
        await look(model)
        model.startUpdate(model.updates)
        await until("said") { model.facts.updateProblem != nil }
        #expect(model.facts.updateProblem?.message == "There is not enough room." && model.updateStep == .waiting && model.updating.isEmpty)
        #expect(log.quit == 0)
    }

    @Test func aNewAppThatDoesNotOpenKeepsThisOneRunning() async {
        let (model, _, log) = pc(UpdateAnswer(app: newer), opens: false)
        await look(model)
        model.startUpdate(model.updates)
        await until("said") { model.facts.updateProblem != nil }
        #expect(log.quit == 0)
    }

    @Test func withoutTheHelperThereIsNoInstallButton() async {
        let (model, _, _) = pc(UpdateAnswer(app: newer), ready: false)
        await look(model)
        #expect(!model.can(.update) && model.facts.earlier == nil)
    }

    /// The helper keeps the new app only if it says that it started, and it may say so only once it really has.
    @Test func theStartIsConfirmedAfterThePCWasRead() {
        let (_, _, log) = pc(UpdateAnswer())
        #expect(log.confirmed == ["0.1.4"])
    }

    @Test func whatHappenedBeforeIsSaidOnce() {
        let (model, source, _) = pc(UpdateAnswer(), last: .note("The new version of the app did not start, so the previous one was put back.", id: "a"))
        #expect(model.facts.updateProblem != nil && model.page == .updates)
        model.facts.updateProblem = nil
        source.loaded(model)
        #expect(model.facts.updateProblem == nil)
    }

    /// Seen with 0.2.0 on a full drive: the banner said the update was not finished, and under it "Your PC is up to date".
    @Test func anUpdateThatWaitsForRoomIsNotUpToDate() {
        let said = "Your disk is almost full, so update 0.2.0 is not finished yet. Free up at least 2 GB of space, then restart your Mac."
        let (model, _, _) = pc(UpdateAnswer(), last: .note(said, id: "w"), waitsForRoom: true)
        model.lastCheck = .now
        #expect(model.updatesTop == .unfinished && model.page == .updates)
        // the top says it: no second box with the same words
        #expect(model.facts.updateProblem == nil)
        #expect(!model.canStart([]))
    }

    @Test func anUpdateThatWaitsForItsRestartIsStillWaitingAfterTheAppWasClosed() {
        #expect(pc(UpdateAnswer(), last: .restartWaiting).0.updatesTop == .restart)
    }

    @Test func theEarlierSystemCanBeBroughtBack() async {
        let (model, _, log) = pc(UpdateAnswer(), earlier: "0.1.4")
        #expect(model.facts.earlier == "0.1.4")
        model.undoUpdate()
        await until("ready") { model.updateStep == .ready }
        #expect(log.undone == 1)
    }
}
