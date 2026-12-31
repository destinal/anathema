import AnathemaEngine
import SwiftUI

// Drivers a person adds. The tool that checks, tries and removes them is not part of the app: the app shows what it says.

/// Why a driver can't be used: a code from the service. A code this app doesn't know yet gets a general sentence.
struct DriverRefusal: Equatable, Hashable {
    let code: String
    var said: String?
    var names: [String] = []
    var count: Int?

    static let sentences = [
        "arm64-only": "It is made for Macs with Apple silicon only. This PC needs a version for Intel.",
        "not-a-driver": "It is not a driver this PC can start.",
        "none": "There is no driver for macOS in this file.",
        "several": "There is more than one driver in this file. Unpack it and add the one you need.",
        "damaged": "The file is damaged or incomplete. Download it again.",
        "too-big": "The file is too big to be a driver.",
        "apple": "It is one of Apple's own drivers. Those only come with macOS itself.",
        "protected": "This driver protects macOS and only comes with Anathema.",
        "patcher": "It changes macOS while it runs. Anathema doesn't support that.",
        "missing-functions": "It doesn't fit this version of macOS.",
        "needs-other": "It needs another driver first. Look for a download that has both.",
        "class-clash": "It can't be used together with another driver that is already here.",
        "already-added": "This PC already uses exactly this driver.",
        "cannot-join": "It can't be fitted into this version of macOS.",
        "update-first": "Anathema has to be updated first. Then this driver can be tried.",
        "download": "It couldn't be downloaded. Check your internet connection and try again.",
        "damaged-download": "The file from Anathema is damaged. Try again later.",
        "no-answer": "The driver service isn't answering. Restarting your PC may help.",
        "list-bad": "It couldn't be checked that this driver is from Anathema, so nothing was added.",
        "list-old": "This PC has seen a newer list of drivers. Try again later.",
        "list-withdrawn": "This driver was withdrawn.",
        "list-mismatch": "The download isn't what Anathema signed. Try again.",
        "list-other-macos": "It is made for another version of macOS.",
        "list-other-pc": "It isn't made for the parts of this PC.",
        "descriptions-full": "There is no room for another driver. Remove one first.",
    ]
    var sentence: String {
        if code == "missing-functions", let count {
            return "It doesn't fit this version of macOS: \(count == 1 ? "one thing it needs is" : "\(count) things it needs are") missing."
        }
        if code == "needs-other", !names.isEmpty { return "It needs \(names.formatted(.list(type: .and))) first. Look for a download that has both." }
        return Self.sentences[code] ?? said ?? "This driver can't be used on this PC."
    }
}

/// Why something couldn't be done, when the reason is this PC or this moment and not the file.
enum DriverTrouble {
    static func sentence(_ code: String, neededMB: Int? = nil, freeMB: Int? = nil, canGoBack: Bool = false) -> String {
        switch code {
        case "descriptions-full": "There is no room for another driver. Remove one first."
        case "damaged-download": "The file from Anathema is damaged. Try again later."
        case "no-answer": "The driver service isn't answering. Restarting your PC may help."
        case "password": "The password wasn't accepted. Try again."
        case "not-admin": "Only an administrator of this PC can add, keep or remove drivers."
        case "check-first": "Too much time has passed since the file was looked at. Add it again."
        case "trial-running": "Another driver is on trial. Keep or remove that one first."
        case "system-too-old": "Anathema has to be updated first. Then drivers can be added to this PC."
        case "no-parts": "This installation can't add drivers. A new installation of Anathema can, but installing erases the drive, so save your files first."
        case "parts-other": canGoBack
            ? "The last update came without the files for adding drivers. To add one, open General, then Software Update, and choose Go Back."
            : "The files for adding drivers are missing from this version of Anathema. Tell us in Report."
        case "no-room":
            if let neededMB, let freeMB { "There isn't enough room on the startup partition: it takes \(neededMB) MB, and \(freeMB) MB are free." }
            else { "There isn't enough room on the startup partition." }
        case "disk-full": "There isn't enough free space on the macOS drive. Make some room and try again."
        case "update-waiting": "An update is waiting for a restart. Restart this PC first, then try again."
        case "no-boot-partition": "The partition this PC starts from wasn't found. Tell us in Report."
        case "not-in-trial": "It can only be kept while it is on trial. Add the file again to try it once more."
        case "unknown-driver": "It is no longer in the list."
        case "nothing-left-out": "No driver of this PC is turned off any more."
        case "busy": "Something else is being added or removed. Try again in a moment."
        default: "Try again. If it keeps happening, tell us in Report."
        }
    }
}

/// Something that happened to a driver while nobody was looking. Said once.
struct DriverNotice: Equatable {
    let n: Int
    let code, name: String
    /// Why it was turned off, when that's known.
    var reason: String?
    /// The names of the others the same happened to.
    var more: [String] = []

    var sentence: String? {
        let one = more.isEmpty
        let names = ([name] + more).formatted(.list(type: .and))
        return switch code {
        case "trial-failed": "This PC didn't start with \(name), so the driver is off."
        case "off-bad-starts": "This PC had trouble starting twice, so \(names) \(one ? "is" : "are") off."
        case "off-after-update":
            reason == "parts-other" ? "The update turned off \(names), because it came without the files for adding drivers." : "The update turned off \(names), because \(one ? "it doesn't" : "they don't") fit the new version."
        case "set-aside":
            one ? "Anathema now comes with its own driver in place of \(names), so the one you added is off."
                : "Anathema now comes with its own drivers in place of \(names), so the ones you added are off."
        case "trial-over": "The trial of \(name) is over. Nobody chose to keep it, so it is off."
        case "rejoined": "The drivers you added are ready for the new version. They are back after a restart."
        default: nil
        }
    }
}

/// A driver of the signed release that is for this PC.
struct DriverOffer: Equatable, Identifiable {
    let driver: ListedDriver
    /// The parts it is for, as "pci:14e4:4359". None when it goes by the processor or a part of the board.
    var parts: Set<String> = []
    var id: String { driver.id }
    /// "14e4:4359", for a chip that has no name here.
    var chips: String { parts.sorted().map { String($0.drop { $0 != ":" }.dropFirst()) }.joined(separator: ", ") }
}

/// What the tool found in a file, before anything is added.
struct DriverFile: Identifiable, Equatable {
    /// `forThisPC`: the release says it fits, and there is no one part to name.
    enum Verdict: Equatable { case fits(String), forThisPC, noPart, unknown, refused(DriverRefusal) }
    var id: String { identifier + version }
    let name, identifier, version, fileName: String
    /// Nil when the file doesn't say.
    let maker: String?
    let bytes: Int64
    var verdict: Verdict
    /// The version it takes the place of.
    var replaces: String?
    /// From the signed release, with what it says. Nil for a file from elsewhere.
    var listed: ListedDriver?
    /// Only the service may say so.
    var fromAnathema = false
    /// What `try` sends back, so that exactly the checked file is added.
    var sha256 = ""
    /// The name of Anathema's own driver it takes the place of.
    var replacesBuiltIn: String?
    /// The part's hardware id, when the service names one.
    var device: String?
    /// The driver that waited to be tried until this one took its place.
    var pushedOut: String?
    /// The driver service didn't answer, so this says nothing about the file.
    var unanswered = false

    var madeBy: String {
        if fromAnathema { return "Anathema" }
        return maker.map { "The file says: \($0)" } ?? "Not known"
    }

    var usable: Bool { if case .refused = verdict { false } else { true } }
}

struct DriverChange: Equatable {
    /// Trying our own turned-off drivers again: no one row of the added ones.
    static let retry = "retry"
    /// The added driver's id.
    let id: String
    /// What happens at the moment, in words.
    var step: String
}

struct AddedDriver: Identifiable, Equatable {
    enum State: Equatable {
        /// Added, and starts working with the next start.
        case waiting
        /// Works in this start only, unless the person keeps it.
        case trying
        case kept
        /// Gone after the next start.
        case leaving
        /// The PC didn't start well with it, so it was left out.
        case leftOut
        /// The trial start worked and nobody kept it.
        case trialOver
        /// The trial start never got to macOS.
        case trialFailed
        /// An update turned it off.
        case offAfterUpdate
        /// An update brought Anathema's own driver for the same part, as new or newer. Nothing is wrong.
        case setAside
        /// Off for a reason this app doesn't know.
        case off

        /// Listed, not in use.
        var isOff: Bool { [.leftOut, .trialOver, .trialFailed, .offAfterUpdate, .setAside, .off].contains(self) }
        /// Off because something went wrong or was left undone.
        var isTrouble: Bool { isOff && self != .setAside }
    }
    var id: String { file.identifier }
    let file: DriverFile
    var state: State
    let added: Date
    /// Whether it is in use in this start.
    var running = true
    var reason: String?
    /// False: it was added for this start, but no part of this PC is using it, as when it didn't load.
    var inUse: Bool?
    /// The driver that runs the part in its place.
    var instead: String?

    var unused: Bool { running && inUse == false && (state == .kept || state == .trying) }
    var unusedWhy: String {
        instead.map { "\($0) runs the part instead." } ?? "It may not have started, or this PC has no part for it."
    }

    var about: String {
        switch state {
        case .waiting: "Starts with the next restart"
        case .trying: "On trial, until you restart"
        case .kept: unused ? "On, but not in use. \(unusedWhy)" : running ? "On since \(added.formatted(date: .abbreviated, time: .omitted))" : "On from the next restart"
        case .leaving: "Gone after the next restart"
        case .leftOut: "Left out, because this PC didn't start well with it"
        case .trialOver: "Off, because nobody chose to keep it. To try it again, add the file again."
        case .trialFailed: "Off, because this PC didn't start with it."
        case .offAfterUpdate:
            if reason == "parts-other" { "Off since the last update. Once drivers can be added again, add the file again." }
            else if let reason, let why = DriverRefusal.sentences[reason] { "Off since the last update. \(why)" }
            else { "Off since the last update. To try it again, add the file again." }
        case .setAside: "Off, because Anathema now comes with its own driver for this."
        case .off: "Off."
        }
    }

    /// For the person who made it.
    func report(_ model: PCModel) -> String {
        let fits = if case .fits(let part) = file.verdict { part } else { "no part of this PC" }
        return """
        Driver: \(file.name) \(file.version) (\(file.identifier))
        State: \(about)
        For: \(fits)

        \(model.fullReport)
        """
    }
}

/// A driver that comes with Anathema. Only to read.
struct BuiltInDriver: Identifiable, Equatable {
    var id: String { name }
    let name, about, version: String
    let running: Bool
}

/// A part that could do more, and the drivers there are for it.
struct PartNeed: Identifiable {
    var id: String { part.name }
    let part: Part
    let drivers: [DriverOffer]
}

extension PCModel {
    /// The offers that aren't added yet. One that was left out may be tried again.
    func offers(withTest: Bool) -> [DriverOffer] {
        let added = Set(facts.addedDrivers.filter { !$0.state.isOff }.map(\.file.fileName))
        return (facts.driverOffers ?? []).filter { (withTest || $0.driver.level == .approved) && !added.contains($0.driver.file) }
    }

    /// Parts that don't fully work, those with a driver to try first.
    func needs(withTest: Bool) -> [PartNeed] {
        // a part that has one, on trial or for good, needs none. One that was left out doesn't count
        let served = Set(facts.addedDrivers.filter { !$0.state.isOff && $0.state != .leaving }.compactMap { self.part(for: $0.file)?.name })
        let offers = offers(withTest: withTest)
        return limited.filter { $0.works != .off && !served.contains($0.name) }.map { part in
            PartNeed(part: part, drivers: offers.filter { part.hardwareID.map($0.parts.contains) == true })
        }
        .sorted { !$0.drivers.isEmpty && $1.drivers.isEmpty }
    }
    /// For this PC, but not for a part that is listed as needing one.
    func otherOffers(withTest: Bool) -> [DriverOffer] {
        let shown = Set(needs(withTest: withTest).flatMap(\.drivers).map(\.id))
        return offers(withTest: withTest).filter { !shown.contains($0.id) }
    }
    /// Of those, the ones for a chip that has no row of its own and that macOS isn't using: it may need a driver.
    func looseOffers(withTest: Bool) -> [DriverOffer] {
        let known = facts.chipsInUse.union(parts.compactMap(\.hardwareID))
        return otherOffers(withTest: withTest).filter { !$0.parts.isEmpty && $0.parts.isDisjoint(with: known) }
    }
    /// The rest: nothing they're for is waiting for a driver.
    func spareOffers(withTest: Bool) -> [DriverOffer] {
        let loose = Set(looseOffers(withTest: withTest).map(\.id))
        return otherOffers(withTest: withTest).filter { !loose.contains($0.id) }
    }
    /// The switch is for what could be tried. Without a driver service, or with a silent one, nothing can.
    var offersTestSwitch: Bool { facts.driverOffers != nil && !facts.noDriverService && !facts.driverServiceSilent }
    /// How many more there are with test drivers shown.
    var testDriversForThisPC: Int { offers(withTest: true).filter { $0.driver.level == .test }.count }

    /// The part of this PC a driver is for, for its icon.
    func part(for file: DriverFile) -> Part? {
        if case .fits(let model) = file.verdict, let part = parts.first(where: { $0.model == model }) { return part }
        // the service names a device as "Realtek 10ec:8125"
        guard let id = file.device?.split(separator: " ").last else { return nil }
        return parts.first { $0.hardwareID?.hasSuffix(":\(id)") == true }
    }

    /// Somebody chose one of the offers: it is downloaded, and the driver service says what it is.
    func look(at offer: DriverOffer) {
        guard can(.tryListed), canAddDrivers, driverOnTrial == nil else { return }
        switch lookingAt {
        case .reading, .adding, .ready: return
        default: break
        }
        go(.drivers)
        lookingAt = .reading(offer.driver.name)
        Task {
            var file = await source.inspect(offer)
            if file.listed != nil, file.usable {
                // the release's rules put it on the page, so they say whether it fits, not what the file says about itself
                file.verdict = parts.first { $0.hardwareID.map(offer.parts.contains) == true }.map { .fits($0.model) } ?? .forThisPC
            }
            found(file)
        }
    }

    /// The one that is being tried, or waits for it. One at a time, so that it's clear which one caused trouble.
    var driverOnTrial: AddedDriver? { facts.addedDrivers.first { $0.state == .waiting || $0.state == .trying } }
    /// What the list shows. The one on trial has its own place above it.
    var addedDriversListed: [AddedDriver] { facts.addedDrivers.filter { $0.id != driverOnTrial?.id } }
    var driversWaitForRestart: Bool {
        facts.driverRestartNeeded || facts.addedDrivers.contains { $0.state == .waiting || $0.state == .leaving }
    }
    /// Adding, keeping and removing: with the service, on an installation that has what it needs, as an administrator.
    var canChangeDrivers: Bool { can(.addDrivers) && facts.administrator }
    var canAddDrivers: Bool { canChangeDrivers && facts.driversNotReady == nil }

    /// Somebody chose, dropped or double-clicked a file.
    func look(at url: URL) {
        guard canAddDrivers, driverOnTrial == nil else {
            // somebody opened a file: say why nothing happens
            notAdded = NotAdded(file: url.lastPathComponent, why: whyNothingCanBeAdded)
            if can(.driversPage) { go(.drivers) }
            return
        }
        // what is being asked about is never swapped for another file
        switch lookingAt {
        case .reading, .adding, .ready: return
        case .found(let file) where file.usable: return
        default: break
        }
        go(.drivers)
        lookingAt = .reading(url.lastPathComponent)
        Task {
            let file = await source.inspect(url)
            found(file)
        }
    }

    /// How an added driver that is off is tried again: as the one the list has now, or from what was added. Either way
    /// the person sees what it is and adds it themselves. None when a listed one isn't in the list.
    func tryingAgain(_ driver: AddedDriver) -> (() -> Void)? {
        guard canAddDrivers, driverOnTrial == nil, changingDriver == nil else { return nil }
        if let offer = offers(withTest: true).first(where: { $0.driver.file == driver.file.fileName }) {
            return can(.tryListed) ? { self.look(at: offer) } : nil
        }
        guard !driver.file.fromAnathema else { return nil }
        return {
            switch self.lookingAt {
            case .reading, .adding, .ready: return
            default: break
            }
            self.lookingAt = .reading(driver.file.name)
            Task {
                let file = await self.source.inspect(again: driver)
                self.found(file)
            }
        }
    }

    /// What came of looking at a file or an offer.
    private func found(_ file: DriverFile) {
        // the page stops offering what can't be done now
        if file.unanswered { facts.driverServiceSilent = true }
        // closed meanwhile
        if case .reading = lookingAt { lookingAt = .found(file) }
    }

    private var whyNothingCanBeAdded: String {
        if !can(.addDrivers) { return "This PC can't add drivers." }
        if !facts.administrator { return "Only an administrator of this PC can add drivers." }
        if let why = facts.driversNotReady { return why }
        return "Finish trying “\(driverOnTrial?.file.name ?? "the other driver")” first."
    }

    /// Cancel while a file is being looked at.
    func stopLooking() { if case .reading = lookingAt { source.stopLooking() } }

    func tryDriver(_ file: DriverFile) { if file.usable, driverOnTrial == nil { source.perform(.tryDriver(file), on: self) } }
    func keepDriver(_ driver: AddedDriver) { if changingDriver == nil { source.perform(.keepDriver(driver), on: self) } }
    func removeDriver(_ driver: AddedDriver) { if changingDriver == nil { source.perform(.removeDriver(driver), on: self) } }
    func useAllDrivers() { if changingDriver == nil { source.perform(.useAllDrivers, on: self) } }
    func restartForDrivers() { source.perform(.restartForDrivers, on: self) }
    func retryDrivers() { if canChangeDrivers, driverOnTrial == nil, changingDriver == nil, !facts.turnedOffDrivers.isEmpty { source.perform(.retryDrivers, on: self) } }
    func readDriverNotice() {
        guard let notice = facts.driverNotice else { return }
        source.perform(.readDriverNotice(notice.n), on: self)
        facts.driverNotice = nil
    }
    func openDrivers(again: Bool = false) async { await source.openDrivers(self, again: again) }
}

struct NotAdded: Equatable {
    let file, why: String
}

/// The sheet that shows a file.
enum LookingAt: Identifiable, Equatable {
    case reading(String), found(DriverFile)
    /// The service is at work: its step, and then what came of it.
    case adding(DriverFile, step: String), ready(DriverFile), failed(title: String, sentence: String, details: String)
    var id: String { "sheet" }
}

/// Drivers this start does without, because the PC didn't get as far as the desktop before.
struct DriversLeftOut: Equatable {
    var why: String
    var drivers: [String]
    /// Those that macOS stopped with twice in a row.
    var off: [String] = []
    var added: [String] = []
    var back = false
    /// Added drivers that turning on doesn't bring back.
    var stayOff: [AddedDriver] = []
    /// The last start was fine, but that couldn't be noted for the loader.
    var untold = false

    /// What to say of a part whose own driver this start does without, or nil. `part` is the page's name.
    func withoutDriver(of part: String, hardware: String?, works: Bool) -> String? {
        let id = hardware?.split(separator: ":").map(String.init) ?? []
        guard !over, id.count == 3, id[0] == "pci" else { return nil }
        let maker = id[1], chip = "\(id[1]):\(id[2])", out = drivers + off
        let theirs: [String], lost: String
        switch part {
        case "Ethernet":
            let makers = ["10ec": "Realtek", "8086": "Intel", "1969": "Atheros", "1d6a": "Aquantia", "14e4": "Broadcom", "11ab": "Marvell", "15ad": "VMware"]
            guard let name = makers[maker],
                  // Apple drives these two itself: with ours left out, a port that works is Apple's doing
                  !(works && (name == "Aquantia" || name == "Broadcom")) else { return nil }
            theirs = out.filter { $0.hasSuffix(" Ethernet") && $0.contains(name) }
            lost = "the network may not work"
        case "Wi-Fi":
            // Apple drives Broadcom, and many cards of these makers have no driver at all
            guard Self.wifiCards[maker]?.contains(id[2]) == true else { return nil }
            theirs = out.filter { $0 == "Wi-Fi" }
            lost = "Wi-Fi may not work"
        case "Sound":
            // sound that plays is played by another driver. Ours leaves a graphics card's own sound alone
            guard !works, maker != "10de", maker != "1002" || chip == "1002:4383" else { return nil }
            theirs = out.filter { $0 == "sound" }
            lost = "there may be no sound"
        case "Graphics":
            // a card that is drawn in full is drawn by another driver. Most cards have none of ours at all
            guard !works, let name = Self.graphicsDriver(maker: maker, device: id[2]) else { return nil }
            theirs = out.filter { $0 == name }
            lost = "animations may be slow and games may not run well"
        default:
            return nil
        }
        guard !theirs.isEmpty else { return nil }
        if back { return "Its driver isn't in use yet. Restart your PC." }
        if why == "stay" || theirs.contains(where: off.contains) { return "Its driver is off, so \(lost). On Your PC, click Turn On, then restart." }
        return "This start is without its driver, so \(lost). Restart your PC."
    }

    /// The Wi-Fi cards ours starts on by itself: IOPCIMatch in AnxWiFi80211's Info.plist without those that are "off" in kexts.json.
    private static let wifiCards: [String: Set<String>] = [
        "8086": ["2723", "02f0", "06f0", "34f0", "3df0", "4df0", "43f0", "a0f0", "2725", "7af0", "7f70", "51f0", "51f1", "54f0", "7a70", "7e40", "2729",
                 "2526", "271b", "271c", "30dc", "31dc", "9df0", "a370", "0887", "0888", "088e", "088f", "0894", "0895"],
        "14c3": ["7961", "0608", "7922", "0616"],
        "17cb": ["1103", "1101"],
        "168c": ["0030", "0032", "0033", "0034", "0036", "0037", "003e", "0041", "0042"],
        "10ec": ["c852", "8852", "a85a", "b821", "c821", "b822", "c822", "c82f", "d723", "b723"],
    ]

    /// NVClean's rows that are "on" in firmware.json. Between them lie the RTX 3060 and others it leaves alone.
    private static let nvidiaCards = [0x2480...0x24ff, 0x2580...0x25ff, 0x2b80...0x2bff, 0x2c00...0x2c7f, 0x2d00...0x2dff, 0x2f00...0x2fff]

    /// The driver of ours that starts on this graphics chip by itself, as the list of those left out names it. Not those "off" in kexts.json.
    private static func graphicsDriver(maker: String, device: String) -> String? {
        let chip = Int(device, radix: 16) ?? 0
        switch maker {
        case "10de": return nvidiaCards.contains { $0.contains(chip) } ? "NVIDIA graphics" : nil
        case "1002": return device == "1638" ? "AMD graphics" : nil
        case "8086": return device == "0412" ? "Intel graphics" : nil
        case "1af4", "15ad", "1234": return "the accelerated screen"
        default: return nil
        }
    }

    /// Some stay off until a person turns them on.
    var stay: Bool { why == "stay" || !off.isEmpty }

    /// This start has them all: the last one was without, and nobody was told then.
    var over: Bool { why == "was" }

    var title: String { over ? "All drivers are in use again" : why == "stay" || why == "twice" ? "Some drivers are off" : "This start is without some drivers" }

    var about: String {
        func listed(_ names: [String]) -> String { names.formatted(.list(type: .and).locale(Locale(identifier: "en_US"))) }
        var what = listed(why == "stay" ? drivers : drivers.filter { !off.contains($0) })
        if !added.isEmpty { what += ". It is also without \(added.formatted(.list(type: .and).locale(Locale(identifier: "en_US")))), which you added" }
        if back {
            if stayOff.isEmpty { return "Restart, and all drivers are used again." }
            let names = stayOff.map { "“\($0.file.name)”" }.formatted(.list(type: .and).locale(Locale(identifier: "en_US")))
            return "Restart, and the other drivers are used again. \(names), which you added, \(stayOff.count == 1 ? "stays" : "stay") off: this PC had trouble with \(stayOff.count == 1 ? "it" : "them")."
        }
        let more = off.isEmpty || why == "stay" ? "" : " The drivers for \(listed(off)) stay off until you turn them on."
        if why == "twice" { return "macOS stopped more than once while it was starting, and the drivers for \(listed(off)) are the likely cause. They are off until you turn them on. Everything else is in use." }
        let unnoted = "The last start got as far as the desktop, but Anathema couldn't note that, because its boot partition was mounted and nothing could be written to it."
        let text = switch why {
        case "once" where untold: "\(unnoted) This one leaves out the drivers for \(what). The next restart uses them again. If a drive called EFI is open, eject it before you restart. Otherwise they stay off after that until you turn them on."
        case "stay" where untold: "\(unnoted) It was the second start in a row that didn't count, so the drivers for \(what) are off until you turn them on. If a drive called EFI is open, eject it first."
        case "once": "The last start didn't get as far as the desktop, or the PC lost its power in it. This one leaves out the drivers for \(what). The next restart uses them again. If that one goes wrong too, they stay off until you turn them on."
        case "was": "The last start left some drivers out, because the one before it didn't get as far as the desktop, or the PC lost its power in it. If this start goes wrong too, they stay off until you turn them on."
        case "stay": "Twice this PC didn't get as far as the desktop with all drivers, or it was turned off or lost its power before that. The drivers for \(what) are off until you turn them on."
        default: "macOS stopped several times in a row while it was starting. This start leaves out the drivers for \(what). The next restart uses them again."
        }
        return text + more
    }
}
