import AnathemaEngine
import SwiftUI

/// Adds what this PC's cards need from their makers. Shown only while something is missing or waits for a restart.
struct CardsPage: View {
    @Environment(PCModel.self) private var model
    @State private var agreed: Set<String> = []

    var body: some View {
        if let setup = model.cardSetup {
            Form {
                Section { HeaderCard(page: .cards, about: about(setup)) }
                step(setup)
                HelpCorner()
            }
        }
    }

    private func about(_ setup: CardSetup) -> String {
        if setup.step == .added { return "Everything is in place. Restart this PC to use it." }
        return "Your \(setup.parts) \(setup.verb("needs", "need")) files that only \(setup.verb("its maker gives", "their makers give")) out. They weren't there when macOS was installed without the internet."
    }

    @ViewBuilder private func step(_ setup: CardSetup) -> some View {
        switch setup.step {
        case .offered:
            Section {
                LabeledContent("Download", value: setup.size)
                action("Continue") { go([]) }
            } footer: { Text("You'll see the maker's license first, and enter your password at the end.") }
        case .gettingLicences:
            Section { waiting("Getting the license…") }
        case .reading(let licences):
            ForEach(licences) { licence in
                Section {
                    ScrollView {
                        Text(licence.text).font(.caption.monospaced()).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(height: licences.count == 1 ? 260 : 150)
                    Toggle("I agree to this license", isOn: Binding { agreed.contains(licence.id) } set: { if $0 { agreed.insert(licence.id) } else { agreed.remove(licence.id) } })
                } header: { Text(title(licence, setup)) }
            }
            Section {
                action("Download and Add") { go(licences.map(\.id).filter(agreed.contains)) }.disabled(agreed.isEmpty)
            } footer: {
                Text(licences.count == 1 ? "Without a yes, nothing is downloaded." : "Only what you agree to is downloaded.")
            }
        // the last byte is there, but NVIDIA's package still has to be checked and unpacked: over a minute
        case .downloading(let done) where (done ?? 0) >= 1:
            Section {
                waiting("Checking the files…")
                HStack { Spacer(); Button("Stop") { model.source.perform(.stopCards, on: model) } }
            } footer: { Text("This can take a few minutes.") }
        case .downloading(let done):
            Section {
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: done) { Text("Downloading…") } currentValueLabel: {
                        Text(done.map { "\(Int($0 * 100))%" } ?? "This can take a few minutes.").monospacedDigit()
                    }
                }
                HStack { Spacer(); Button("Stop") { model.source.perform(.stopCards, on: model) } }
            } footer: { Text("If the connection breaks, the download goes on where it stopped.") }
        case .password:
            Section { waiting("Enter your password in the window from macOS…") }
        case .adding:
            Section { waiting("Adding the files…") }
        case .added:
            Section { action("Restart…") { model.source.perform(.restartForCards, on: model) } } footer: { Text("Save your work first.") }
        case .failed(let why):
            Section {
                Row(title: "Not added yet", about: why, symbol: "exclamationmark.triangle.fill", color: .orange) { EmptyView() }
                action("Try Again") { go(setup.agreed) }
            }
        }
    }

    private func go(_ agreed: [String]) { model.source.perform(.setUpCards(agreed), on: model) }

    private func title(_ licence: CardLicence, _ setup: CardSetup) -> String {
        guard let maker = setup.makers.first(where: { $0.licence == licence.sha256 }) else { return "License" }
        let from = licence.from.map { ", from \($0)" } ?? ""
        return "For your \(CardSetup.names(maker.parts)): \(maker.bytes.formatted(.byteCount(style: .file)))\(from)"
    }

    private func action(_ title: String, _ run: @escaping () -> Void) -> some View {
        HStack { Spacer(); Button(title, action: run).buttonStyle(.borderedProminent) }
    }

    private func waiting(_ text: String) -> some View {
        HStack { Text(text); Spacer(); ProgressView().controlSize(.small) }
    }
}
