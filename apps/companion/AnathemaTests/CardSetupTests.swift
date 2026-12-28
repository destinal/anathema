import AnathemaEngine
import Foundation
import Testing
@testable import Anathema

/// "Finish Setting Up" with a made-up `anathema-driver`: nothing here asks a server or for a password.
@Suite struct CardSetupTests {
    private let wifi = CardNeed.Maker(parts: ["Wi-Fi card"], bytes: 0)
    private let bluetooth = CardNeed.Maker(parts: ["Bluetooth adapter"], bytes: 0)
    private let graphics = CardNeed.Maker(parts: ["graphics card"], bytes: 549_763_565)

    /// Presses the button. Gives the step it ends in, and the arguments the program was started with, if it was.
    private func press(_ makers: [CardNeed.Maker], online: Bool, says: String = "") async throws -> (setup: CardSetup?, asked: String?) {
        let folder = FileManager.default.temporaryDirectory.appending(path: "cards-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let program = folder.appending(path: "driver"), asked = folder.appending(path: "asked")
        try "#!/bin/sh\necho \"$@\" > '\(asked.path)'\n\(says)\n".write(to: program, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        let source = RealSource(defaults: UserDefaults(suiteName: "cards-\(UUID().uuidString)")!) { _, _ in UpdateAnswer(systemChecked: true) }
        source.cardProgram = { CardProgram(program: program.path, cards: []) }
        source.online = { online }
        source.mayAdd = { true }
        let model = PCModel(source: source)
        model.cardSetup = CardSetup(makers: makers)
        source.perform(.setUpCards, on: model)
        for _ in 0..<500 where model.cardSetup?.busy == true { try await Task.sleep(for: .milliseconds(20)) }
        return (model.cardSetup, try? String(contentsOf: asked, encoding: .utf8).trimmingCharacters(in: .newlines))
    }

    @Test func offlineTheFilesOnThisPCAreAdded() async throws {
        let one = try await press([wifi], online: false)
        #expect(one.asked == "firmware --offline" && one.setup == nil)
        // the other card waits, and its size is not this one's download
        let two = try await press([wifi, graphics], online: false, says: "echo '{\"event\":\"error\",\"code\":\"busy\"}'; exit 1")
        #expect(two.asked == "firmware --offline" && two.setup?.downloads == false && two.setup?.left == [graphics])
        #expect(two.setup?.step == .failed("Something else is being added right now. Try again in a moment."))
        #expect(try await press([wifi, graphics], online: true).asked == "firmware")
    }

    @Test func offlineAMissingFileNamesItsCard() async throws {
        let one = try await press([graphics], online: false)
        #expect(one.asked == nil)
        #expect(one.setup?.step == .failed("Your graphics card needs files that have to be downloaded from its maker, and this PC isn't online. Connect it with a cable or your phone and try again."))
    }

    @Test func thePageSaysWhereTheFilesAre() {
        func about(_ makers: [CardNeed.Maker], online: Bool? = nil, _ step: CardSetup.Step = .offered) -> String {
            var setup = CardSetup(makers: makers, step: step)
            setup.plan = online.map { CardPlan(makers, online: $0) }
            return setup.about
        }
        #expect(about([wifi, bluetooth]) == "Your Wi-Fi card and Bluetooth adapter need files from their makers. They're already on this PC and only have to be added.")
        #expect(about([graphics]) == "Your graphics card needs files from its maker. They have to be downloaded.")
        #expect(about([graphics, wifi]) == "Your graphics card and Wi-Fi card need files from their makers. Those for your Wi-Fi card are already on this PC. Those for your graphics card have to be downloaded.")
        #expect(about([graphics, wifi], online: true, .added) == "Everything is in place. Restart this PC to use it.")
        #expect(about([graphics, wifi], online: false, .added) == "The files for your Wi-Fi card are in place. Restart this PC to use it. Your graphics card still needs files from its maker. Connect this PC to the internet, then come back here.")
    }
}
