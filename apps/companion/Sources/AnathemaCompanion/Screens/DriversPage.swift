import SwiftUI
import UniformTypeIdentifiers
import AnathemaKit
import AnathemaUI

/// Drivers somebody else made, or ours that are not in the image yet: add, try once, keep, remove.
struct DriversPage: View {
    @Environment(DriverModel.self) private var drivers
    @State private var choosing = false
    @State private var removing: AddedDriver?

    var body: some View {
        @Bindable var drivers = drivers
        Scrolling {
            VStack(alignment: .leading, spacing: 14) {
                if let n = drivers.notice { NoticePanel(text: n.text, wantsReport: n.wantsReport) }
                ForEach(drivers.questions) { QuestionPanel(driver: $0) }
                if let p = drivers.problem { ProblemPanel(problem: p) }
                list
                Rule()
                adding
            }
            .padding(.trailing, 4).padding(.bottom, 12)
        }
        .fileImporter(isPresented: $choosing, allowedContentTypes: DriverFile.types) { result in
            if case .success(let url) = result { Task { await drivers.open([url]) } }
        }
        .confirmationDialog(DriverTexts.removeQuestion(removing?.name ?? ""), isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                            titleVisibility: .visible, presenting: removing) { d in
            Button(DriverTexts.remove) { Task { await drivers.remove(d) } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text(DriverTexts.removeNote) }
    }

    @ViewBuilder private var list: some View {
        if drivers.state == nil {
            Text(DriverTexts.reading).voice(19, color: Theme.ink2)
        } else if drivers.added.isEmpty {
            Text(DriverTexts.empty).voice(23).accessibilityAddTraits(.isHeader)
            Text(DriverTexts.intro).voice(19, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
        } else {
            Text(DriverTexts.listTitle).sysText(14, bold: true).accessibilityAddTraits(.isHeader)
            VStack(spacing: 0) {
                ForEach(drivers.added) { d in
                    DriverRow(driver: d) {
                        // nothing has started yet, so there is nothing to confirm
                        if d.state == .waiting { Task { await drivers.remove(d) } } else { removing = d }
                    }
                }
            }
            if drivers.restartNeeded {
                SysButton(title: "Restart now") { drivers.restartNow() }
                if drivers.restartFailed && drivers.dialog == nil { Text(DriverTexts.restartRefused).sysText(13, bold: true) }
            }
            if drivers.isAdministrator {
                SysLink(title: DriverTexts.saveReport) { Task { await drivers.showReport() } }.disabled(drivers.busy)
            }
        }
    }

    @ViewBuilder private var adding: some View {
        if !drivers.isAdministrator {
            Text(DriverTexts.onlyAdministrator).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
        } else if let why = drivers.notReady {
            Text(DriverTexts.reason(why)).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
        } else if drivers.state != nil {
            Text(DriverTexts.whatFits).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
            SysButton(title: DriverTexts.add) { choosing = true }
                .disabled(drivers.busy)
        }
    }
}

enum DriverFile {
    /// Files that may be chosen. What is really inside is decided by the root side.
    static let types: [UTType] = [UTType("com.apple.kernel-extension"), .zip, .diskImage].compactMap { $0 }
}

/// A driver can be dropped anywhere in the window.
struct DriverDrop: ViewModifier {
    @Environment(\.isSnapshot) private var snapshot
    var model: CompanionModel
    @State private var over = false

    func body(content: Content) -> some View {
        // ImageRenderer cannot draw a drop target
        if snapshot { content } else {
            content
                .overlay { if over { DropMark() } }
                .dropDestination(for: URL.self) { urls, _ in
                    guard urls.contains(where: \.isFileURL) else { return false }
                    model.section = .drivers
                    Task { await model.driverPage.open(urls) }
                    return true
                } isTargeted: { over = $0 && model.driverPage.dialog == nil }
        }
    }
}

/// Over the window while a file is dragged onto it.
private struct DropMark: View {
    var body: some View {
        ZStack {
            Theme.pale
            Text(DriverTexts.drop).voice(30)
        }
        .overlay(Rectangle().strokeBorder(Theme.ink, style: StrokeStyle(lineWidth: Theme.line, dash: [8, 6])))
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

// MARK: after the restart

private struct QuestionPanel: View {
    @Environment(DriverModel.self) private var drivers
    var driver: AddedDriver

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(DriverTexts.onTrial(driver.name)).voice(23).fixedSize(horizontal: false, vertical: true).accessibilityAddTraits(.isHeader)
            if drivers.isAdministrator {
                Text(DriverTexts.onTrialNote).voice(19, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
                HStack {
                    SysButton(title: DriverTexts.keep, kind: .primary) { Task { await drivers.keep(driver) } }
                    SysButton(title: DriverTexts.removeIt) { Task { await drivers.remove(driver) } }
                    SysButton(title: DriverTexts.later) { drivers.decideLater(driver) }
                }
                .disabled(drivers.busy)
                .padding(.leading, 5)
                Text(DriverTexts.laterNote).sysText(13, color: Theme.ink2)
            } else {
                Text(DriverTexts.onTrialOther).voice(19, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.bottom, 6)
        .accessibilityElement(children: .contain)
    }
}

/// Something the user didn't do, said once.
private struct NoticePanel: View {
    @Environment(DriverModel.self) private var drivers
    var text: String
    var wantsReport: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HazardBox { Text(text).voice(21).fixedSize(horizontal: false, vertical: true) }
            HStack {
                if wantsReport && drivers.isAdministrator {
                    SysButton(title: DriverTexts.saveReport) { Task { await drivers.showReport() } }
                }
                SysButton(title: "OK") { drivers.noticeRead() }
            }
        }
        .padding(.bottom, 6)
    }
}

private struct ProblemPanel: View {
    var problem: DriverProblem

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HazardBox {
                Text(problem.message).sysText(14, bold: true).fixedSize(horizontal: false, vertical: true)
                Text(problem.todo).voice(18).fixedSize(horizontal: false, vertical: true)
            }
            if !problem.details.isEmpty { DetailsDisclosure(lines: problem.details) }
        }
    }
}

// MARK: one driver in the list

private struct DriverRow: View {
    @Environment(DriverModel.self) private var drivers
    var driver: AddedDriver
    var remove: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).voice(22).fixedSize(horizontal: false, vertical: true)
                    Text(DriverTexts.state(driver)).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
                    Text(driver.file).machine(10).lineLimit(1).truncationMode(.middle)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                DriverChip(driver: driver).padding(.top, 4)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(title). \(DriverTexts.state(driver)) File \(driver.file).")
            if drivers.isAdministrator && driver.state != .removing {
                let title = driver.state == .waiting ? DriverTexts.takeBack : DriverTexts.remove
                SysLink(title: drivers.working == driver.id ? "Working\u{2026}" : title, action: remove)
                    .accessibilityLabel("\(title): \(driver.name)")
                    .disabled(drivers.busy)
            }
        }
        .padding(.vertical, 10)
        .overlay(alignment: .top) { Rule() }
        .accessibilityElement(children: .contain)
    }

    private var title: String { driver.version.map { "\(driver.name) \($0)" } ?? driver.name }
}

/// Never green: signal green only means "works", and nobody has shown that for an added driver.
private struct DriverChip: View {
    var driver: AddedDriver

    var body: some View {
        Text(DriverTexts.chip(driver)).sysText(13, bold: true, color: driver.state.isOff ? Theme.noInk : on ? Theme.paper : Theme.ink)
            .padding(.horizontal, 8).padding(.vertical, 3)
            .background(driver.state.isOff ? Theme.no : on ? Theme.ink : Theme.paper)
            .overlay(Rectangle().strokeBorder(Theme.ink, lineWidth: Theme.line))
            .accessibilityHidden(true)
    }

    private var on: Bool { driver.state == .kept && driver.running }
}

// MARK: the dialog

/// Everything between choosing a file and the restart, in one sheet over the window.
struct DriverDialogView: View {
    @Environment(DriverModel.self) private var drivers
    @State private var saving = false
    @State private var notSaved = false

    var body: some View {
        content
            .onExitCommand { drivers.close() }
            .interactiveDismissDisabled(drivers.dialog?.busy == true)
    }

    @ViewBuilder private var content: some View {
        switch drivers.dialog {
        case .checking(let file):
            DialogPanel(title: DriverTexts.checking(file)) {
                HardProgressBar(fraction: nil, label: DriverTexts.checking(file))
                Text(DriverTexts.checkingNote).voice(18, color: Theme.ink2)
            } buttons: {
                SysButton(title: "Cancel", isCancel: true) { drivers.close() }
            }
        case .offer(let check):
            OfferView(check: check)
        case .adding(let check, let step):
            DialogPanel(title: DriverTexts.adding(check.name)) {
                HardProgressBar(fraction: nil, label: DriverTexts.adding(check.name))
                Text(DriverTexts.step(step)).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
            } buttons: { EmptyView() }
        case .restart(let name):
            DialogPanel(title: DriverTexts.restart(name)) {
                Text(DriverTexts.restartNote).voice(20).fixedSize(horizontal: false, vertical: true)
                Text(DriverTexts.trial).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
                if drivers.restartFailed { Text(DriverTexts.restartRefused).sysText(13, bold: true).fixedSize(horizontal: false, vertical: true) }
            } buttons: {
                SysButton(title: "Later", isCancel: true) { drivers.close() }
                SysButton(title: "Restart now", isDefault: true) { drivers.restartNow() }
            }
        case .refused(let name, let why):
            DialogPanel(title: DriverTexts.refusedTitle(name)) {
                Text(DriverTexts.reason(why)).voice(20).fixedSize(horizontal: false, vertical: true)
                DetailsDisclosure(lines: DriverTexts.technical(why))
            } buttons: {
                SysButton(title: "Close", isDefault: true) { drivers.close() }
            }
        case .failed(let p):
            DialogPanel(title: p.message) {
                Text(p.todo).voice(20).fixedSize(horizontal: false, vertical: true)
                if !p.details.isEmpty { DetailsDisclosure(lines: p.details) }
            } buttons: {
                SysButton(title: "Close", isDefault: true) { drivers.close() }
            }
        case .report(let text):
            report(text)
        case nil:
            EmptyView()
        }
    }

    private func report(_ text: String) -> some View {
        DialogPanel(title: DriverTexts.reportTitle, width: 640) {
            Text(DriverTexts.reportNote).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
            Scroller {
                Text(text).machine().textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding(8)
            }
            .frame(height: 260)
            .overlay(Rectangle().strokeBorder(Theme.rule, lineWidth: Theme.line))
            if notSaved { Text(DriverTexts.couldNotSave).sysText(13, bold: true) }
        } buttons: {
            SysButton(title: "Close", isCancel: true) { drivers.close() }
            SysButton(title: DriverTexts.save, isDefault: true) { saving = true }
        }
        .fileExporter(isPresented: $saving, document: ReportDocument(text: text), contentType: .plainText,
                      defaultFilename: DriverTexts.reportFile) { result in
            if case .success = result { drivers.close() } else { notSaved = true }
        }
    }
}

private struct OfferView: View {
    @Environment(DriverModel.self) private var drivers
    var check: DriverCheck

    var body: some View {
        DialogPanel(title: DriverTexts.question(check.name)) {
            VStack(alignment: .leading, spacing: 8) {
                line("Driver", check.version.map { "\(check.name) \($0)" } ?? check.name)
                line("Made by", DriverTexts.maker(check))
                line("Fits this PC", DriverTexts.fit(check))
                line("Replaces", DriverTexts.replaces(check))
                Text(check.file).machine(10).lineLimit(1).truncationMode(.middle)
                    .accessibilityLabel("File \(check.file)")
            }
            if check.fromAnathema {
                Text(DriverTexts.fromAnathema).voice(20)
            } else {
                HazardBox {
                    Text(DriverTexts.warning).sysText(15, bold: true).fixedSize(horizontal: false, vertical: true)
                    Text(DriverTexts.warningTodo).voice(20).fixedSize(horizontal: false, vertical: true)
                }
            }
            Text(DriverTexts.trial).voice(18, color: Theme.ink2).fixedSize(horizontal: false, vertical: true)
            DetailsDisclosure(lines: DriverTexts.technical(check))
        } buttons: {
            // Return only adds a driver that is ours and has something to do here
            let safe = check.fromAnathema && check.fits != false
            SysButton(title: DriverTexts.tryOnce, isDefault: safe) { Task { await drivers.tryOnce() } }
            SysButton(title: DriverTexts.dontAdd, isDefault: !safe) { drivers.close() }
        }
    }

    private func line(_ title: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(title).sysText(13, color: Theme.ink3).frame(width: 92, alignment: .leading)
            Text(value).voice(20).fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(title): \(value)")
    }
}

/// The report as a file, for the save dialog.
struct ReportDocument: FileDocument {
    static let readableContentTypes: [UTType] = [.plainText]
    var text: String

    init(text: String) { self.text = text }
    init(configuration: ReadConfiguration) throws {
        text = configuration.file.regularFileContents.map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: Data(text.utf8)) }
}
