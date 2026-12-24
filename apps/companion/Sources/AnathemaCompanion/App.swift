import AppKit
import SwiftUI
import AnathemaUI

@MainActor
enum AppContext {
    static var model: CompanionModel!
}

struct CompanionApp: App {
    /// AppKit: SwiftUI has no way to quit the app when its last window closes.
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppContext.model!

    var body: some Scene {
        WindowGroup("Anathema") {
            RootView()
                .environment(model)
        }
        // an opened file goes to the window that is there, not to a new one
        .handlesExternalEvents(matching: [])
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 900, height: 680)
        .windowResizability(.contentMinSize)
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    /// A driver file from Finder or dropped on the Dock icon. It is only shown: adding it takes a click and a password.
    func application(_ application: NSApplication, open urls: [URL]) {
        guard let model = AppContext.model, urls.contains(where: \.isFileURL) else { return }
        model.section = .drivers
        Task { await model.driverPage.open(urls) }
    }

    /// Closing the window must not cut an update off halfway.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        let model = AppContext.model
        return model?.busy != true
    }
}
