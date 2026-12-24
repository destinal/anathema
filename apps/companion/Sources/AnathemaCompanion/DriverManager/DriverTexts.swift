import Foundation

/// Every sentence of the Drivers page in one place, so it can be translated without touching the layout.
enum DriverTexts {
    static let empty = "No drivers added."
    static let intro = "Anathema already comes with the drivers it knows. If a part of this PC doesn't work and somebody made a driver for it, you can try it here."
    static let whatFits = "Drag the driver here, or choose it. It can be a .kext file, or a .zip or .dmg with one inside."
    static let add = "Add a driver\u{2026}"
    static let drop = "Drop the driver here."
    static let onlyAdministrator = "Only an administrator of this PC can add, keep or remove drivers."
    static let reading = "Looking at your drivers\u{2026}"

    // MARK: the dialog

    static func checking(_ file: String) -> String { "Looking at \(file)\u{2026}" }
    static let checkingNote = "Nothing is added yet."
    static func question(_ name: String) -> String { "Add \(name)?" }
    static let fromAnathema = "This driver is from Anathema."
    static let warning = "This driver is not from Anathema."
    static let warningTodo = "It will have full control of this PC, including your files and passwords. Add it only if you trust its maker."
    static func maker(_ c: DriverCheck) -> String {
        if c.fromAnathema { return "Anathema" }
        return c.signer.map { "The file says: \($0). Nobody has checked that." } ?? "Not known"
    }
    static func fit(_ c: DriverCheck) -> String {
        switch (c.fits, c.device) {
        case (true?, let device?): return "Yes, for \(device)"
        case (true?, nil): return "Yes, there is a part it is made for"
        case (false?, _): return "No. This PC has no part it is made for, so it would do nothing."
        case (nil, _): return "Can't be told from the file"
        }
    }
    static func replaces(_ c: DriverCheck) -> String {
        guard !c.replaces.isEmpty else { return "Nothing" }
        let names = list(c.replaces.map { r in r.version.map { "\(r.name) \($0)" } ?? r.name })
        if c.replaces.contains(where: \.builtin) {
            return "Anathema's own \(names)" + (c.warnings.contains("older-than-builtin") ? ". This one is older." : "")
        }
        return "\(names), which you added"
    }
    static let trial = "It is on for one start only. If this PC doesn't start with it, restart again and the driver is off."
    static let dontAdd = "Don't add"
    static let tryOnce = "Try it once"
    static func adding(_ name: String) -> String { "Adding \(name)\u{2026}" }
    static func step(_ s: DriverStep?) -> String {
        switch s {
        case .password: return "macOS asks for your password. Nothing is changed before that."
        case .building: return "Fitting it into macOS. This takes a few seconds."
        case .writing: return "Getting the next start ready. Keep this PC on."
        default: return "One moment."
        }
    }
    static func restart(_ name: String) -> String { "\(name) is ready to try." }
    static let restartNote = "It starts with the next restart. After you log in, Anathema asks whether to keep it."
    static let restartRefused = "Your Mac did not accept the restart. Choose Restart from the Apple menu instead."

    static func refusedTitle(_ name: String) -> String { "\(name) can't be added." }
    /// Why, and where there is something to do, what. Codes come from the service.
    static func reason(_ r: DriverReason) -> String {
        switch r.code {
        case "arm64-only": return "It is made for Macs with Apple silicon only. This PC needs a version for Intel."
        case "not-a-driver": return "It is not a driver this PC can start."
        case "none": return "There is no driver for macOS in this file."
        case "several": return "There is more than one driver in this file. Unpack it and add the one you need."
        case "damaged": return "The file is damaged or incomplete. Download it again."
        case "too-big": return "The file is too big to be a driver."
        case "apple": return "It is one of Apple's own drivers. Those only come with macOS itself."
        case "protected": return "This driver protects macOS and only comes with Anathema."
        case "patcher": return "It changes macOS while it runs. Anathema doesn't support that."
        case "missing-functions":
            let n = r.count ?? r.names.count
            return n == 1 ? "It doesn't fit this version of macOS: one thing it needs is missing."
                : n > 1 ? "It doesn't fit this version of macOS: \(n) things it needs are missing." : "It doesn't fit this version of macOS."
        case "needs-other": return r.names.isEmpty ? "It needs another driver first." : "It needs \(list(r.names)) first. Look for a download that has both."
        case "class-clash": return "It can't be used together with another driver that is already here."
        case "already-added": return "This PC already uses exactly this driver."
        case "descriptions-full": return "There is no room for another driver. Remove one first."
        case "cannot-join": return "It doesn't fit this version of macOS."
        case "password": return "The password wasn't accepted. Try again."
        case "not-admin": return onlyAdministrator
        case "check-first": return "Too much time has passed since the file was looked at. Add it again."
        case "no-parts": return "This installation was made before drivers could be added. Install Anathema 0.1.3 or newer over it. Your files stay."
        case "parts-other": return "This version of Anathema doesn't have what is needed to add drivers yet. Install the latest system update."
        case "no-room":
            if let need = r.neededMB, let free = r.freeMB { return "There isn't enough room on the startup partition: it takes \(need) MB, and \(free) MB are free." }
            return "There isn't enough room on the startup partition."
        case "disk-full": return "There isn't enough free space on the macOS drive. Make some room and try again."
        case "update-waiting": return "An update is waiting for a restart. Restart this PC first, then try again."
        case "no-boot-partition": return "The partition this PC starts from wasn't found. Tell us in Report."
        case "not-in-trial": return "It can only be kept while it is on trial. Add the file again to try it once more."
        case "unknown-driver": return "It is no longer in the list."
        case "trial-running": return "Another driver is on trial. Keep or remove that one first."
        case "busy": return "Something else is being added or removed. Try again in a moment."
        default: return "Try again. If it keeps happening, tell us in Report."
        }
    }

    /// Reasons that belong to the file. The others are about this PC or this moment.
    static func isAboutTheFile(_ code: String) -> Bool {
        ["arm64-only", "not-a-driver", "none", "several", "damaged", "too-big", "apple", "protected", "patcher", "missing-functions", "needs-other",
         "class-clash", "already-added", "cannot-join"].contains(code)
    }

    /// For the driver's developer, under Details.
    static func technical(_ r: DriverReason) -> [String] {
        let more = (r.count ?? 0) - r.names.count
        return ["Reason: \(r.code)"] + (r.detail.map { [$0] } ?? []) + r.names + (more > 0 && !r.names.isEmpty ? ["and \(more) more"] : [])
    }

    static func technical(_ c: DriverCheck) -> [String] {
        ["Identifier: \(c.id)"] + c.plugins.map { "Also inside: \($0)" }
            + (c.warnings.contains("private-functions") ? ["Uses functions that Apple can change with any update"] : []) + ["SHA-256: \(c.sha256)"]
    }

    static let oneAtATime = "One driver at a time."
    static let oneAtATimeTodo = "Try the first one, then add the next. That way you know which one helped."
    static let couldNotCheck = "The file couldn't be looked at."
    static let couldNotAdd = "The driver couldn't be added. Nothing was changed."
    static let couldNotKeep = "The driver couldn't be kept."
    static let couldNotRemove = "The driver couldn't be removed."
    static let couldNotReport = "The report couldn't be made."
    static let couldNotSave = "The report couldn't be saved there."

    // MARK: after the restart

    static func onTrial(_ name: String) -> String { "\(name) is on trial. Is everything working?" }
    static let onTrialNote = "Try what the driver is for, and the internet and sound too."
    static let onTrialOther = "An administrator of this PC can keep it. If nobody does, it is off after the next restart."
    static let keep = "Keep it"
    static let removeIt = "Remove it"
    static let later = "Decide later"
    static let laterNote = "If you decide later, it is off after the next restart."

    /// What happened without the user. Nil for something only a newer app knows.
    static func notice(_ code: String, _ name: String?) -> String? {
        let it = name ?? "an added driver"
        switch code {
        case "trial-failed": return "This PC didn't start with \(it), so the driver is off."
        case "trial-over": return "The trial of \(it) is over. Nobody chose to keep it, so it is off."
        case "off-after-update": return "The update turned off \(it), because it doesn't fit the new version."
        case "off-bad-starts": return "This PC had trouble starting twice, so \(it) is off."
        case "rejoined": return "The drivers you added are ready for the new version. They are back after a restart."
        default: return nil
        }
    }

    // MARK: the list

    static let listTitle = "Added drivers"
    static let remove = "Remove"
    static let saveReport = "Save a report for the developer\u{2026}"
    static func chip(_ d: AddedDriver) -> String {
        switch d.state {
        case .waiting: return "Next start"
        case .onTrial: return "On trial"
        case .kept: return d.running ? "Kept" : "Next start"
        case .removing: return "Removed"
        case .trialOver, .trialFailed, .offAfterUpdate, .offBadStarts, .unknown: return "Off"
        }
    }
    static func state(_ d: AddedDriver) -> String {
        switch d.state {
        case .waiting: return "It starts once, with the next restart."
        case .onTrial: return "It is on until the next restart, unless you keep it."
        case .kept: return d.running ? "It is on every time this PC starts." : "It is on from the next restart."
        case .removing: return "It is gone after the next restart."
        case .trialOver: return "Off, because nobody chose to keep it. \(again)"
        case .trialFailed: return "Off, because this PC didn't start with it."
        case .offBadStarts: return "Off, because this PC had trouble starting twice. \(again)"
        case .offAfterUpdate:
            guard let r = d.reason, isAboutTheFile(r.code) else { return "Off since the last update. \(again)" }
            return "Off since the last update. \(reason(r))"
        case .unknown: return "Off."
        }
    }
    static let again = "To try it again, add the file again."
    static let takeBack = "Don't try it"
    static func removeQuestion(_ name: String) -> String { "Remove \(name)?" }
    static let removeNote = "It is gone after the next restart. Your files are not touched."

    // MARK: the report

    static let reportTitle = "Report for the developer"
    static let reportNote = "This is everything in it. It has no serial numbers, no account names and no network addresses. Nothing is sent: you save it and give it to the developer yourself."
    static let save = "Save\u{2026}"
    static let reportFile = "Driver report"

    private static func list(_ names: [String]) -> String {
        guard let last = names.last, names.count > 1 else { return names.first ?? "" }
        return names.dropLast().joined(separator: ", ") + " and " + last
    }
}
