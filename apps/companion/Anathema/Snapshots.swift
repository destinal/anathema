#if DEBUG
import AnathemaEngine
import SwiftUI

/// `Anathema -snapshots FOLDER` draws pages without showing a window, saves them as PNG and quits. For tests.
/// It draws the made up PC. With `-real YES` it draws this one.
enum Snapshots {
    static var folder: URL? {
        guard let i = CommandLine.arguments.firstIndex(of: "-snapshots"), i + 1 < CommandLine.arguments.count else { return nil }
        return URL(filePath: CommandLine.arguments[i + 1])
    }

    static func take() async {
        guard let folder else { return }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let log = PerformanceLog(file: folder.appending(path: "test.log"))
        let real = UserDefaults.standard.bool(forKey: "real")
        let model = real ? PCModel(source: RealSource()) : PCModel.preview
        if real {
            await model.load()
            await model.openDrivers()
        }
        let only = UserDefaults.standard.string(forKey: "only")     // -only Performance
        for page in [Page.yourPC] + model.sidebar.flatMap(\.self) + [.updates, .startup, .menuBar] + model.questions.map({ .question($0.title) }) {
            if let only, only != page.title { continue }
            model.go(page)
            await save(RootView().environment(model).environment(log), CGSize(width: Look.window, height: 1000), after: page == .performance ? 12 : 0.6, folder, page.title)
        }
        if only == nil || only == "Drivers" {
            let pc = Demo(), files = DemoSource.driverFiles
            func picture(_ name: String) async {
                await save(DriversPage().formStyle(.grouped).environment(pc).environment(log), CGSize(width: 508, height: 900), after: 0.5, folder, name)
            }
            pc.go(.drivers)
            await picture("Drivers empty")
            pc.tryDriver(files[0]); await picture("Drivers waiting")
            pc.restartForDrivers(); await picture("Drivers trying")
            pc.changingDriver = DriverChange(id: pc.facts.addedDrivers[0].id, step: RealSource.changeStep("password")); await picture("Drivers keeping")
            pc.changingDriver = nil
            pc.keepDriver(pc.facts.addedDrivers[0]); pc.tryDriver(files[1]); pc.driverStartedBadly()
            await picture("Drivers kept and left out")
            pc.changingDriver = DriverChange(id: pc.facts.addedDrivers.first { $0.state == .kept }?.id ?? "", step: RealSource.changeStep("building")); await picture("Drivers removing")
            pc.changingDriver = nil
            let off = Demo(); off.go(.drivers)
            off.facts.turnedOffDrivers = ["AMD Radeon Graphics"]
            for (name, admin) in [("Drivers turned off", true), ("Drivers turned off, no administrator", false)] {
                off.facts.administrator = admin
                await save(DriversPage().formStyle(.grouped).environment(off).environment(log), CGSize(width: 508, height: 900), after: 0.5, folder, name)
            }
            off.facts.administrator = true
            off.retryDrivers()
            await save(DriversPage().formStyle(.grouped).environment(off).environment(log), CGSize(width: 508, height: 900), after: 0.5, folder, "Drivers to try again")
            UserDefaults.standard.set(true, forKey: "showTestDrivers")
            let other = Demo(); other.go(.drivers)
            await save(DriversPage().formStyle(.grouped).environment(other).environment(log), CGSize(width: 508, height: 900), after: 0.5, folder, "Drivers with test")
            UserDefaults.standard.removeObject(forKey: "showTestDrivers")
            other.look(at: other.needs(withTest: true)[0].drivers[0])
            while other.lookingAt?.isReading == true { try? await Task.sleep(for: .milliseconds(20)) }
            for (i, looking) in [other.lookingAt!, .found(files[2]), .found(files[4])].enumerated() {
                await save(DriverSheet(looking: looking).environment(other), nil, after: 0.4, folder, "Drivers sheet \(i + 1)")
            }
        }
        if only == nil || only == "Updates" {
            func picture(_ name: String, _ change: (PCModel) -> Void) async {
                let pc = Demo()
                let system = Newer(version: "0.2.0", page: URL(string: "https://example.com")!, notes: ["Faster graphics"], bytes: 14_800_000_000, loader: true, drivers: true, macOS: "27.3",
                                   whole: WholeNeeds(minutes: 45, room: 42_000_000_000, fromApple: 14_300_000_000))
                RealSource.apply(UpdateAnswer(system: system, systemChecked: true), to: &pc.facts)
                pc.facts.earlier = "0.1.3"
                change(pc)
                await save(UpdatesPage().formStyle(.grouped).environment(pc).environment(log), CGSize(width: 508, height: 900), after: 0.5, folder, "Updates \(name)")
            }
            await picture("whole") { _ in }
            await picture("full drive") { $0.facts.roomToFree = 9_000_000_000 }
            await picture("not an administrator") { $0.facts.needsAdministrator = true }
            await picture("making") { $0.updateStep = .making("Making the system files. About 30 minutes left.", 0.4) }
            await picture("paused") { $0.updateStep = .paused }
            await picture("made") { $0.updateStep = .made }
            await picture("restarting") { $0.updateStep = .ready; $0.restarting = .twice }
            for (i, stopped) in [false, true].enumerated() {
                let pc = Demo()
                pc.facts.graphics = GraphicsRecord(state: stopped ? .off : .rest, changed: .now, stopped: stopped)
                await save(YourPCPage().formStyle(.grouped).environment(pc).environment(log), CGSize(width: 508, height: 900), after: 0.5, folder, "Graphics note \(i + 1)")
            }
            await save(NoticeView(text: NoticeText(versions: ["0.2.0"]), open: {}, later: {}), nil, after: 0.4, folder, "message")
        }
        if only == nil || only == "Cards" {
            let wifi = CardNeed.Maker(parts: ["Wi-Fi card"], bytes: 0), graphics = CardNeed.Maker(parts: ["graphics card"], bytes: 549_763_565)
            for (name, makers, step, online) in [("offered", [wifi], .offered, nil), ("offered, one to download", [wifi, graphics], .offered, nil),
                                                 ("getting ready", [wifi], .downloading(nil), true), ("not online", [graphics], .failed(CardSetup.needsInternet([graphics])), nil),
                                                 ("one added", [wifi, graphics], .added, false)] as [(String, [CardNeed.Maker], CardSetup.Step, Bool?)] {
                let pc = Demo()
                pc.cardSetup = CardSetup(makers: makers, step: step, plan: online.map { CardPlan(makers, online: $0) })
                await save(CardsPage().formStyle(.grouped).environment(pc).environment(log), CGSize(width: 508, height: 500), after: 0.5, folder, "Cards \(name)")
            }
        }
        await save(MenuBarView().environment(model).environment(log), nil, after: 3, folder, "menu")
        NSApp.terminate(nil)
    }

    private static func save(_ view: some View, _ size: CGSize?, after seconds: Double, _ folder: URL, _ name: String) async {
        let host = NSHostingView(rootView: AnyView(view.environment(\.scenePhase, .active).background(Color(nsColor: .windowBackgroundColor))))
        let window = NSWindow(contentRect: CGRect(origin: .zero, size: size ?? host.fittingSize), styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        window.contentView = host
        window.setFrameOrigin(CGPoint(x: -20_000, y: 0))
        window.orderBack(nil)
        try? await Task.sleep(for: .seconds(seconds))
        host.layoutSubtreeIfNeeded()
        if let picture = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
            host.cacheDisplay(in: host.bounds, to: picture)
            try? picture.representation(using: .png, properties: [:])?.write(to: folder.appending(path: name.replacing("/", with: "-") + ".png"))
        }
        window.orderOut(nil)
    }
}
#endif
