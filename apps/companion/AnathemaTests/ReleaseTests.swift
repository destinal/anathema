import AnathemaEngine
import AppKit
import Foundation
import SwiftUI
import Testing

/// What stood between the app and handing it out.
@Suite struct ReleaseTests {
    /// A PC as the app reads one, on a source whose answer about updates is given.
    private func real(_ answer: UpdateAnswer, defaults: UserDefaults = UserDefaults(suiteName: "release-\(UUID().uuidString)")!) -> (PCModel, RealSource) {
        defaults.set(false, forKey: "tellAboutUpdates")
        let source = RealSource(defaults: defaults) { _, _ in answer }
        let model = PCModel(source: source)
        model.facts = RealSource.facts(from: PCReading(), appVersion: "0.2.0")
        model.situation = .fine
        return (model, source)
    }

    @Test func upToDateOnlyWhenTheSystemWasCheckedToo() async {
        for (checked, top) in [(true, PCModel.UpdatesTop.upToDate), (false, .partly)] {
            let (model, _) = real(UpdateAnswer(systemChecked: checked))
            model.checkAgain()
            await until("looked") { model.lastCheck != nil }
            #expect(model.updatesTop == top)
        }
    }

    @Test func aVersionThatCantBeInstalledIsNotCalledUpToDate() async {
        let page = URL(string: "https://github.com/summythq/anathema/releases")!
        for refused in [false, true] {
            let (model, _) = real(UpdateAnswer(systemChecked: true, newerOut: NewerOut(version: "0.3.0", page: page, refused: refused)))
            model.checkAgain()
            await until("looked") { model.lastCheck != nil }
            #expect(model.updatesTop == .newer)
            #expect(model.updates.isEmpty)
        }
    }

    @Test func readingThePCAgainKeepsWhatWasFound() async {
        let newer = Newer(version: "0.3.0", page: URL(string: "https://github.com/summythq/anathema/releases")!, notes: [], bytes: 5)
        let (model, source) = real(UpdateAnswer(app: newer))
        model.checkAgain()
        await until("looked") { model.lastCheck != nil }
        model.facts = RealSource.facts(from: PCReading(), appVersion: "0.2.0")
        source.loaded(model)
        #expect(model.updatesTop == .available)
    }

    @Test func anEarlierLookIsNotCalledUpToDate() {
        let defaults = UserDefaults(suiteName: "release-\(UUID().uuidString)")!
        defaults.set(Date.now, forKey: "lastUpdateCheck")
        defaults.set(false, forKey: "checkForUpdates")
        #expect(real(UpdateAnswer(), defaults: defaults).0.updatesTop == .never)
    }

    @Test func theOldCompanionsChoiceIsKept() {
        let defaults = UserDefaults(suiteName: "release-\(UUID().uuidString)")!
        defaults.set(false, forKey: "checkForUpdatesAutomatically")
        #expect(!RealSource(defaults: defaults).automatic)
        defaults.set(true, forKey: "checkForUpdates")
        #expect(RealSource(defaults: defaults).automatic, "what was chosen in this app stays")
    }

    private func history(_ processor: [Double], pressure: Int = 1, hot: Bool = false) -> [Load] {
        processor.map { var load = Load(); load.processor = $0; load.pressure = pressure; load.hot = hot; return load }
    }

    @Test func theSentenceGoesByTheLastFewSeconds() {
        func say(_ values: [Double]) -> String { PerformanceWord.say(history(values)) }
        func steady(_ value: Double) -> String { say(Array(repeating: value, count: 5)) }
        #expect(say([0.1, 0.1, 0.1, 0.1]) == "Reading…")
        #expect(steady(0.88).contains("very busy"))
        #expect(steady(0.7).contains("little room"))
        #expect(steady(0.4).contains("room for more"))
        #expect(steady(0.1) == "Your PC has room to spare.")
        #expect(say([0.9, 0.9, 0.9, 0.9, 0.1]).contains("little room"), "one quiet second doesn't make it idle")
        #expect(say([0.1, 0.1, 0.1, 0.1, 0.95]) == "Your PC has room to spare.", "nor one busy second busy")
        #expect(say([0.95, 0.95, 0.95, 0.95, 0.1, 0.1, 0.1, 0.1, 0.1]) == "Your PC has room to spare.", "older seconds don't count")
        #expect(PerformanceWord.say(history(Array(repeating: 0.1, count: 5), pressure: 2)).contains("Memory"))
        #expect(PerformanceWord.say(history(Array(repeating: 0.1, count: 5), hot: true)).contains("hot"))
    }

    /// 800 by 600, less the menu bar and a Dock.
    @Test func theWindowFitsASmallScreen() {
        #expect(Look.window <= 800)
        #expect(Look.height(screen: 576) <= 576 - 52 && Look.height(screen: 576) >= Look.shortest)
        #expect(Look.shortest + 52 <= 500, "room for a Dock too")
        #expect(Look.height(screen: 1100) == 729 && Look.height(screen: nil) == 729)
        let host = NSHostingController(rootView: RootView().environment(PCModel.preview).environment(PerformanceLog()))
        let least = host.sizeThatFits(in: .zero)
        #expect(least.width <= 800 && least.height <= 500, "the smallest window is \(least)")
    }

    /// The icon alone, as it is until a person asks for a number beside it.
    @Test func theMenuBarItemIsNarrow() {
        let width = NSHostingController(rootView: MenuBarLabel()).sizeThatFits(in: CGSize(width: 200, height: 24)).width
        print("menu bar label: \(width) points wide")
        #expect(width > 0 && width <= 20, "\(width) points")
    }

    @Test func anOpenedDriverFileGetsAnAnswer() {
        let (model, source) = real(UpdateAnswer())
        source.driversOffered = true
        model.look(at: URL(filePath: "/tmp/Something.kext"))
        #expect(model.notAdded?.file == "Something.kext")
        #expect(model.notAdded?.why == "This PC can't add drivers.")
        #expect(model.lookingAt == nil && model.page == .drivers)
    }
}
