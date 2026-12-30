import SwiftUI
import UniformTypeIdentifiers

/// The driver manager: which parts need a driver, trying one for one start, and what is there already.
struct DriversPage: View {
    @Environment(PCModel.self) private var model
    @AppStorage("showTestDrivers") private var withTest = false
    @State private var choosing = false
    @State private var over = false
    @State private var removing: AddedDriver?
    @State private var showRest = false

    @Environment(\.openURL) private var openURL

    private var idle: Bool { model.driverOnTrial == nil }

    var body: some View {
        @Bindable var model = model
        Form {
            news
            turnedOff
            trial
            needs
            otherDrivers
            if !model.addedDriversListed.isEmpty {
                Section("Added by You") {
                    ForEach(model.addedDriversListed) { AddedRow(driver: $0, removing: $removing) }
                }
            }
            if model.can(.addDrivers) { fromFile }
            if model.facts.noDriverService { noService }
            if !model.facts.builtInDrivers.isEmpty { builtIn }
            HelpCorner()
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first, idle, model.canAddDrivers else { return false }
            model.look(at: url)
            return true
        } isTargeted: { over = $0 && idle && model.canAddDrivers }
        .task { await model.openDrivers() }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.item, .bundle, .zip]) { result in
            if case .success(let url) = result { model.look(at: url) }
        }
        .sheet(item: $model.lookingAt) { DriverSheet(looking: $0) }
        .alert("Remove “\(removing?.file.name ?? "")”?", isPresented: Binding { removing != nil } set: { if !$0 { removing = nil } }) {
            Button("Remove", role: .destructive) { if let removing { withAnimation { model.removeDriver(removing) } } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(removing.map { $0.state == .waiting || $0.state.isOff } == true ? "It isn't used on this PC now." : "It works until you restart. Then it's gone, and your PC is as it was before.")
        }
    }

    // MARK: What happened while nobody was looking

    @ViewBuilder private var news: some View {
        if let out = model.facts.driversLeftOut { LeftOutNote(out: out) }
        if let notice = model.facts.driverNotice, let sentence = notice.sentence {
            Section {
                Row(title: sentence, symbol: "info.circle.fill") { Button("OK") { withAnimation { model.readDriverNotice() } } }
            }
        }
        if let problem = model.facts.driverProblem {
            Section {
                Row(title: problem, symbol: "exclamationmark.triangle.fill", color: .orange) { Button("OK") { model.facts.driverProblem = nil } }
            }
        }
    }

    // MARK: What a person has to decide or do now

    @ViewBuilder private var trial: some View {
        if let driver = model.driverOnTrial {
            let trying = driver.state == .trying
            let changing = model.changingDriver.flatMap { $0.id == driver.id ? $0 : nil }
            Section {
                VStack(spacing: 14) {
                    HStack(spacing: 12) {
                        DriverTile(file: driver.file, size: 40)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(trying ? "Does “\(driver.file.name)” work?" : "“\(driver.file.name)” is ready to try").font(.headline)
                            Text(changing.map(\.step) ?? (!trying ? "Restart, and it's on for one start."
                                 : driver.unused ? "It isn't in use. \(driver.unusedWhy) If you do nothing, it's gone after the next restart."
                                 : "It's on for this start only. If you do nothing, it's gone after the next restart."))
                                .font(.subheadline).foregroundStyle(.secondary)
                        }
                        Spacer(minLength: 0)
                    }
                    Steps(names: ["Added", "Restart", "Try it", "Keep it"], done: trying ? 2 : 1)
                    HStack {
                        if trying, model.facts.administrator {
                            CopyButton(title: "Copy Report", text: driver.report(model))
                                .help("For the person who made it. Holds this PC's parts and versions, no names or serial numbers.")
                        }
                        Spacer()
                        if changing != nil { ProgressView().controlSize(.small) }
                        if model.facts.administrator { Button("Remove…") { removing = driver }.disabled(model.changingDriver != nil) }
                        if !model.facts.administrator {
                            Text("Only an administrator of this PC can add, keep or remove drivers.").foregroundStyle(.secondary)
                        } else if trying {
                            Button("Keep It") { withAnimation { model.keepDriver(driver) } }.buttonStyle(.borderedProminent).disabled(model.changingDriver != nil)
                        } else {
                            AskButton(title: "Restart Now…", question: "Restart now?",
                                      about: "Save your work first. If the screen stays black, hold the power button until the PC turns off, then turn it on again. It starts without the driver then.", yes: "Restart") {
                                withAnimation { model.restartForDrivers() }
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }
                }
                .padding(.vertical, 6)
            }
        } else if model.driversWaitForRestart && !model.facts.driverRetryWaits {
            Section {
                Row(title: "Restart to finish", about: model.facts.addedDrivers.contains { $0.state == .leaving } ? "Then the driver is gone." : "Then your drivers are on again.",
                    symbol: "arrow.clockwise.circle.fill") {
                    AskButton(title: "Restart Now…", question: "Restart now?", about: "Save your work first.", yes: "Restart") { withAnimation { model.restartForDrivers() } }
                        .buttonStyle(.borderedProminent)
                }
            }
        }
    }

    // MARK: Turned off after failed starts

    private static let blackScreen = "If the screen stays black, hold the power button until the PC turns off, then turn it on again. It starts without the driver then."

    @ViewBuilder private var turnedOff: some View {
        let names = model.facts.turnedOffDrivers
        if model.facts.driverRetryWaits {
            Section {
                Row(title: "Restart to try the driver again", about: "It's on for one start. If that one fails, it's turned off again.", symbol: "arrow.clockwise.circle.fill") {
                    if model.facts.administrator {
                        AskButton(title: "Restart Now…", question: "Restart now?", about: "Save your work first. " + Self.blackScreen, yes: "Restart") {
                            withAnimation { model.restartForDrivers() }
                        }
                        .buttonStyle(.borderedProminent)
                    }
                }
            }
        } else if !names.isEmpty {
            let change = model.changingDriver.flatMap { $0.id == DriverChange.retry ? $0 : nil }
            Section {
                Row(title: names.map { "“\($0)”" }.formatted(.list(type: .and)) + (names.count == 1 ? " is turned off" : " are turned off"),
                    about: change?.step ?? "The last starts with \(names.count == 1 ? "it" : "them") failed.", symbol: "exclamationmark.triangle.fill", color: .orange) {
                    if model.canChangeDrivers {
                        if change != nil { ProgressView().controlSize(.small) }
                        Button("Try Again") { withAnimation { model.retryDrivers() } }.disabled(!idle || model.changingDriver != nil)
                    }
                }
            } footer: {
                Text(model.facts.administrator ? "Try Again sets up one more start. You restart this PC for it. " + Self.blackScreen
                     : "Only an administrator of this PC can try again.")
            }
        }
    }

    // MARK: Parts of this PC that need one

    private var needs: some View {
        let needs = model.needs(withTest: withTest), loose = model.looseOffers(withTest: withTest)
        return Section {
            if needs.isEmpty, loose.isEmpty {
                Row(title: "Every part has a driver", about: idle ? "There's nothing to add on this PC." : "Counting the one you're trying.", symbol: "checkmark.circle.fill", color: .green) {}
            }
            ForEach(needs) { need in
                HStack(spacing: 10) {
                    Tile(symbol: need.part.symbol, color: need.part.color, size: 28)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(need.part.name)
                        Text(need.part.model).font(.subheadline).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if need.drivers.isEmpty {
                        if model.facts.driverOffers != nil { Text("No driver yet").foregroundStyle(.secondary) }
                        else if !model.facts.driverListFailed { ProgressView().controlSize(.small) }
                    }
                    VStack(alignment: .trailing, spacing: 6) {
                        ForEach(need.drivers) { OfferButton(offer: $0, named: true) }
                    }
                }
                .padding(.vertical, 1)
            }
            ForEach(loose) { OfferRow(offer: $0, chips: $0.chips) }
            if model.facts.driverListFailed {
                Row(title: "Couldn't get the list", symbol: "wifi.exclamationmark", color: .gray) {
                    Button("Try Again") { Task { await model.openDrivers(again: true) } }
                }
            }
            if model.offersTestSwitch {
                Toggle(isOn: $withTest.animation()) {
                    Text("Show test drivers")
                    Text(model.testDriversForThisPC == 0 ? "Not finished yet. There are none for this PC right now."
                         : "Not finished yet. \(model.testDriversForThisPC) for this PC.")
                }
            }
        } header: { Text("Parts That Need a Driver") } footer: {
            if !idle { Text("Finish trying “\(model.driverOnTrial?.file.name ?? "")” first. One at a time, so it's clear which one caused trouble.") }
        }
    }

    @ViewBuilder private var otherDrivers: some View {
        let spare = model.spareOffers(withTest: withTest)
        if !spare.isEmpty {
            Section("Other Drivers for This PC") {
                ForEach(spare) { OfferRow(offer: $0) }
            }
        }
    }

    private var fromFile: some View {
        Section {
            if !model.facts.administrator {
                Row(title: "Only an administrator of this PC can add, keep or remove drivers.", symbol: "lock.fill", color: .gray) {}
            } else if let why = model.facts.driversNotReady {
                Row(title: why, symbol: "exclamationmark.circle.fill", color: .orange) {}
            } else {
                Row(title: "Add a driver from a file", about: over ? "Let go to look at it." : "Choose it, or drop it here. You see what it is first.", symbol: over ? "arrow.down.circle.fill" : "doc.badge.plus") {
                    Button("Choose File…") { choosing = true }.disabled(!idle)
                }
            }
        }
        .listRowBackground(over ? Color.accentColor.opacity(0.18) : nil)
    }

    /// An installation from before drivers could be added. Say what it can't do, and the one way there is.
    private var noService: some View {
        Section {
            Row(title: "This PC can't add drivers", about: "Only a new installation of Anathema can. Installing erases the drive, so save your files first.",
                symbol: "exclamationmark.circle.fill", color: .orange) {
                Button("Open Releases Page…") { openURL(URL(string: "https://github.com/summythq/anathema/releases")!) }
            }
        }
    }

    // MARK: What comes with Anathema

    private var builtIn: some View {
        let used = model.facts.builtInDrivers.filter(\.running), rest = model.facts.builtInDrivers.filter { !$0.running }
        return Section {
            ForEach(used) { row($0) }
            if !rest.isEmpty {
                DisclosureGroup("\(rest.count) more for other PCs", isExpanded: $showRest) { ForEach(rest) { row($0) } }
            }
        } header: { Text("Comes with Anathema") } footer: { Text("Software Update keeps these up to date.") }
    }

    private func row(_ driver: BuiltInDriver) -> some View {
        LabeledContent {
            Text(driver.version).monospacedDigit()
        } label: {
            Text(driver.name)
            Text(driver.about)
        }
    }
}

/// The button that downloads an offer and shows what the driver service says about it.
struct OfferButton: View {
    let offer: DriverOffer
    /// Says the name too, where the row is about a part.
    var named = false
    @Environment(PCModel.self) private var model

    var body: some View {
        HStack(spacing: 8) {
            if offer.driver.level == .test { TestTag() }
            Text(named ? "\(offer.driver.name) \(offer.driver.version)" : offer.driver.version).foregroundStyle(.secondary)
            // where nothing can be added there is no button; the page says why
            if model.can(.tryListed), model.facts.driversNotReady == nil, model.facts.administrator {
                Button("Try…") { model.look(at: offer) }
                    .buttonStyle(.borderedProminent).disabled(model.driverOnTrial != nil)
                    .accessibilityLabel("Try \(offer.driver.name)")
            }
        }
    }
}

/// An offer on a row of its own.
struct OfferRow: View {
    let offer: DriverOffer
    /// The chip it's for, where the row is under the parts that need one.
    var chips: String?

    var body: some View {
        HStack(spacing: 10) {
            Tile(symbol: "puzzlepiece.extension.fill", color: .purple, size: 28)
            VStack(alignment: .leading, spacing: 1) {
                Text(offer.driver.name)
                if let chips { Text("For \(chips)").font(.subheadline).foregroundStyle(.secondary) }
                if !offer.driver.about.isEmpty { Text(offer.driver.about).font(.subheadline).foregroundStyle(.secondary) }
            }
            Spacer()
            OfferButton(offer: offer)
        }
        .padding(.vertical, 1)
    }
}

/// A driver's icon is the part it's for. One that fits nothing here gets the puzzle piece.
struct DriverTile: View {
    let file: DriverFile
    var size: CGFloat = 28
    var off = false
    @Environment(PCModel.self) private var model

    var body: some View {
        let part = model.part(for: file)
        Tile(symbol: part?.symbol ?? "puzzlepiece.extension.fill", color: off ? .gray : part?.color ?? .purple, size: size)
    }
}

struct TestTag: View {
    var body: some View {
        Text("Test").font(.caption.weight(.semibold)).foregroundStyle(.orange)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(.orange.opacity(0.16), in: .capsule)
            .help("Not finished yet")
    }
}

/// Where a trial stands: the steps that are done, the one that's next, the rest.
private struct Steps: View {
    let names: [String]
    let done: Int

    var body: some View {
        HStack(spacing: 0) {
            ForEach(Array(names.enumerated()), id: \.offset) { i, name in
                if i > 0 { Capsule().fill(i <= done ? AnyShapeStyle(.tint) : AnyShapeStyle(.quaternary)).frame(height: 2).padding(.horizontal, 6) }
                HStack(spacing: 5) {
                    Image(systemName: i < done ? "checkmark.circle.fill" : i == done ? "circle.inset.filled" : "circle")
                        .foregroundStyle(i <= done ? AnyShapeStyle(.tint) : AnyShapeStyle(.tertiary))
                    Text(name).font(.subheadline.weight(i == done ? .semibold : .regular)).foregroundStyle(i == done ? .primary : .secondary)
                }
                .fixedSize()
            }
        }
        .accessibilityElement()
        .accessibilityLabel("Step \(done + 1) of \(names.count): \(names[min(done, names.count - 1)])")
    }
}

private struct AddedRow: View {
    let driver: AddedDriver
    @Binding var removing: AddedDriver?
    @Environment(PCModel.self) private var model
    @State private var details = false
    private var change: DriverChange? { model.changingDriver.flatMap { $0.id == driver.id ? $0 : nil } }

    var body: some View {
        HStack(spacing: 10) {
            DriverTile(file: driver.file, off: driver.state.isOff)
            VStack(alignment: .leading, spacing: 1) {
                Text("\(driver.file.name) \(driver.file.version)")
                if let step = change?.step { Text(step).font(.subheadline).foregroundStyle(.secondary) }
                else { Text(driver.about).font(.subheadline).foregroundStyle(driver.state.isTrouble || driver.unused ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary)) }
            }
            Spacer()
            if change != nil { ProgressView().controlSize(.small) }
            else if driver.state != .leaving, model.canChangeDrivers { Button("Remove…") { removing = driver }.disabled(model.changingDriver != nil) }
            Button("More about \(driver.file.name)", systemImage: "info.circle") { details = true }
                .labelStyle(.iconOnly).buttonStyle(.borderless).font(.title3)
        }
        .sheet(isPresented: $details) {
            SettingsSheet {
                Section(driver.file.name) { DriverFacts(file: driver.file) }
                Section {
                    Row(title: "Report for its maker", about: "This PC's parts and versions. No names, serial numbers or passwords.") {
                        CopyButton(title: "Copy", text: driver.report(model) + (model.facts.driverServiceReport.map { "\n\nFrom the driver service:\n\($0)" } ?? ""))
                    }
                }
            }
        }
    }
}

private struct DriverFacts: View {
    let file: DriverFile
    var body: some View {
        LabeledContent("Version", value: file.replaces.map { "\(file.version), replaces \($0)" } ?? file.version)
        LabeledContent("Made by", value: file.madeBy)
        if case .fits(let part) = file.verdict { LabeledContent("For", value: part) }
        if file.listed != nil {
            LabeledContent("Download", value: file.bytes.formatted(.byteCount(style: .file)))
        } else if !file.fileName.isEmpty {
            LabeledContent("File", value: "\(file.fileName), \(file.bytes.formatted(.byteCount(style: .file)))")
        }
    }
}

/// What's in the file, whether it fits, and the choice. "Don't Add" is what Return does.
struct DriverSheet: View {
    let looking: LookingAt
    @Environment(PCModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            Form {
                switch looking {
                case .reading(let name):
                    Row(title: "Looking at “\(name)”…") { ProgressView().controlSize(.small) }
                case .found(let file): found(file)
                case .adding(let file, let step):
                    Row(title: "Adding “\(file.name)”…", about: step) { ProgressView().controlSize(.small) }
                case .ready(let file):
                    Row(title: "“\(file.name)” is ready to try.", about: "It starts with the next restart. After you log in, Anathema asks whether to keep it. It is on for one start only. If this PC doesn't start with it, restart again and the driver is off.",
                        symbol: "checkmark.circle.fill", color: .green) {}
                    if let old = file.pushedOut { Text("“\(old)” was waiting to be tried. This one replaces it.") }
                case .failed(let title, let sentence, let details):
                    Row(title: title, about: sentence, symbol: "exclamationmark.triangle.fill", color: .orange) {}
                    DisclosureGroup("Details") { Text(details).textSelection(.enabled).foregroundStyle(.secondary) }
                }
            }
            .formStyle(.grouped)
            .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                switch looking {
                case .found(let file) where file.usable:
                    Button("Try for One Start") {
                        withAnimation { model.tryDriver(file) }
                        // the service takes a while and reports here. Without one the sheet is done
                        if case .found = model.lookingAt { dismiss() }
                    }
                    Button("Don't Add") { dismiss() }.keyboardShortcut(.defaultAction)
                case .ready:
                    Button("Later") { dismiss() }
                    Button("Restart Now") { model.restartForDrivers(); dismiss() }.keyboardShortcut(.defaultAction)
                case .adding:
                    EmptyView()
                default:
                    Button(looking.isReading ? "Cancel" : "OK") { model.stopLooking(); dismiss() }.keyboardShortcut(.defaultAction)
                }
            }
            .padding([.horizontal, .bottom], 20)
        }
        .frame(width: 460)
        .interactiveDismissDisabled(looking.isAdding)
    }

    @ViewBuilder private func found(_ file: DriverFile) -> some View {
        Section {
            HStack(spacing: 12) {
                DriverTile(file: file, size: 40, off: !file.usable)
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.usable ? "Add “\(file.name)”?" : "“\(file.name)” can't be added").font(.headline)
                    verdict(file)
                }
                Spacer(minLength: 0)
                if file.listed?.level == .test { TestTag() }
            }
            .padding(.vertical, 2)
            if let about = file.listed?.about, !about.isEmpty { Text(about).foregroundStyle(.secondary) }
        }
        if file.usable {
            Section { DriverFacts(file: file) }
            Section {
                if file.fromAnathema {
                    Row(title: "A driver gets full control of your PC",
                        about: "It can read your files and stop macOS from starting. This one is from Anathema\(file.listed?.level == .test ? ", but it isn't finished" : ""). macOS asks for your password.",
                        symbol: "exclamationmark.triangle.fill", color: .orange) {}
                } else {
                    Row(title: "This driver is not from Anathema.", about: "It will have full control of this PC, including your files and passwords. Add it only if you trust its maker.",
                        symbol: "exclamationmark.triangle.fill", color: .red) {}
                }
                if let replaced = file.replacesBuiltIn { Text("It takes the place of Anathema's own \(replaced) for this trial.") }
                Text("It is on for one start only. If this PC doesn't start with it, restart again and the driver is off.").foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder private func verdict(_ file: DriverFile) -> some View {
        switch file.verdict {
        case .fits(let part):
            Label { Text("Fits your \(part)") } icon: { Image(systemName: "checkmark.circle.fill").foregroundStyle(.green) }.foregroundStyle(.secondary)
        case .forThisPC:
            Label { Text("Fits this PC") } icon: { Image(systemName: "checkmark.circle.fill").foregroundStyle(.green) }.foregroundStyle(.secondary)
        case .noPart:
            Label { Text("This PC has no part it's made for, so it won't do anything here.") } icon: { Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.orange) }.foregroundStyle(.secondary)
        case .unknown: Text("The file doesn't say whether it fits this PC.").foregroundStyle(.secondary)
        case .refused(let why): Text(why.sentence).foregroundStyle(.secondary)
        }
    }
}

extension LookingAt {
    var isReading: Bool { if case .reading = self { true } else { false } }
    var isAdding: Bool { if case .adding = self { true } else { false } }
}

#if DEBUG
#Preview { DriversPage().environment(PCModel.preview).formStyle(.grouped) }
#endif

/// Drivers this start does without, why, and the way back. Also on Your PC, which everybody has.
struct LeftOutNote: View {
    let out: DriversLeftOut
    @Environment(PCModel.self) private var model

    var body: some View {
        Section {
            Row(title: out.title, about: out.about, symbol: out.over ? "checkmark.circle.fill" : "exclamationmark.triangle.fill", color: out.over ? .green : .orange) {
                if out.stay, !out.back, model.facts.administrator {
                    Button("Turn On") { withAnimation { model.useAllDrivers() } }.disabled(model.changingDriver != nil)
                }
            }
            if out.back {
                ForEach(out.stayOff) { driver in
                    if let again = model.tryingAgain(driver) {
                        Row(title: "“\(driver.file.name)” is still off", about: "Turning on didn't bring it back.", symbol: "puzzlepiece.extension", color: .orange) {
                            Button("Try Again…", action: again)
                        }
                    }
                }
            }
        }
    }
}
