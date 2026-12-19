import AppKit
import AnathemaKit
import AnathemaUI

let environment = ProcessInfo.processInfo.environment

MainActor.assumeIsolated {
    let helper = Flasher.locate()
    let controller = FlashController(runner: helper.map { Flasher(executable: $0) })

    // Auto mode (CI): the whole flow with no window and no clicks. Exit 0 at Done, 1 on any failure.
    if environment["ANATHEMA_FLASH_AUTORUN"] == "1" {
        guard helper != nil else {
            FileHandle.standardError.write(Data("anathema-flash was not found (looked next to the app, then ANATHEMA_FLASH)\n".utf8))
            exit(1)
        }
        Task { @MainActor in
            let code = await controller.autorun { print($0); fflush(stdout) }
            exit(code)
        }
        dispatchMain()
    }

    AppFonts.register()
    // Light only, so text fields, scrollbars, sheets and alerts stay light in Dark Mode (DESIGN.md 9.5).
    NSApplication.shared.appearance = NSAppearance(named: .aqua)
    AppContext.controller = controller
}

AnathemaApp.main()
