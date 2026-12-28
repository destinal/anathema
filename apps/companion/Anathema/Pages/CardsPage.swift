import AnathemaEngine
import SwiftUI

/// Adds what this PC's cards need from their makers. Shown only while something is missing or waits for a restart.
struct CardsPage: View {
    @Environment(PCModel.self) private var model

    var body: some View {
        if let setup = model.cardSetup {
            Form {
                Section { HeaderCard(page: .cards, about: setup.about) }
                step(setup)
                HelpCorner()
            }
        }
    }

    @ViewBuilder private func step(_ setup: CardSetup) -> some View {
        switch setup.step {
        case .offered:
            Section {
                if setup.downloads { LabeledContent("Download", value: setup.size) }
                action("Add", add)
            } footer: {
                VStack(alignment: .leading, spacing: 6) {
                    Text("You'll enter your password at the end.")
                    if FileManager.default.fileExists(atPath: Self.licences.path) {
                        Button("Read the makers' licenses") { NSWorkspace.shared.open(Self.licences) }.buttonStyle(.link)
                    }
                }
            }
        case .downloading where !setup.downloads:
            Section { waiting("Getting the files ready…") }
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
                action("Try Again", add)
            }
        }
    }

    /// All of them in one file, beside the files they belong to.
    private static let licences = URL(filePath: "/Library/Anathema/Firmware/macos.firmware.txt")

    private func add() { model.source.perform(.setUpCards, on: model) }

    private func action(_ title: String, _ run: @escaping () -> Void) -> some View {
        HStack { Spacer(); Button(title, action: run).buttonStyle(.borderedProminent) }
    }

    private func waiting(_ text: String) -> some View {
        HStack { Text(text); Spacer(); ProgressView().controlSize(.small) }
    }
}
