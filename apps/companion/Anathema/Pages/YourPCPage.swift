import AnathemaEngine
import SwiftUI

/// About, for this PC.
struct YourPCPage: View {
    @Environment(PCModel.self) private var model

    var body: some View {
        Form {
            if let graphics = model.facts.graphics { GraphicsNote(record: graphics) }
            if let out = model.facts.driversLeftOut {
                LeftOutNote(out: out)
                if let problem = model.facts.driverProblem {
                    Section { Row(title: problem, symbol: "exclamationmark.triangle.fill", color: .orange) { Button("OK") { model.facts.driverProblem = nil } } }
                }
            }
            if let setup = model.cardSetup {
                Section {
                    Row(title: setup.step == .added ? "Restart to finish setting up" : "Finish setting up your \(setup.parts)",
                        about: setup.step == .added ? setup.left.isEmpty ? "Everything is in place." : "The files for your \(setup.parts) are in place."
                            : setup.downloads ? "Files from the maker are missing. You can add them now." : "The files are already on this PC. You can add them now.",
                        symbol: "arrow.down.circle.fill", color: .blue) {
                        Button(setup.step == .added ? "Restart…" : "Continue…") { model.go(.cards) }.buttonStyle(.borderedProminent)
                    }
                }
            }
            Section {
                if let broken = model.broken {
                    Row(title: model.headline, about: broken.problem, symbol: "exclamationmark.triangle.fill", color: .orange) {
                        if model.can(.fix) { FixButton { model.situation = .fine }.buttonStyle(.borderedProminent) }
                    }
                }
                LabeledContent("Name", value: model.name)
                ForEach(model.parts.filter { $0.name == "Processor" }) { LabeledContent($0.name, value: $0.model) }
                LabeledContent("Memory", value: model.memory.totalText)
                if let drive = model.drive { LabeledContent("Drive", value: drive.formatted(.byteCount(style: .file))) }
                LabeledContent("Share these details") { CopyButton(title: "Copy", text: model.report) }
            } header: { picture }

            Section("Software") {
                if !model.macOS.isEmpty { LabeledContent("macOS", value: "Version \(model.macOS)") }
                if !model.version.isEmpty {
                    LabeledContent("Anathema") {
                        Text("Version \(model.version)")
                        if !model.updates.isEmpty {
                            Button("Update…") { model.go(.updates) }.buttonStyle(.borderedProminent)
                        }
                    }
                }
            }

            Section("What Works") {
                ForEach(model.limited + model.working) { part in
                    if part.name == "Processor" {
                        OpenRow(page: .performance, about: part.model) { part.works.label }
                    } else {
                        OpenRow(page: .part(part.name), about: part.model) { part.works.label }
                    }
                }
            }
            HelpCorner()
        }
    }

    private var picture: some View {
        VStack(spacing: 2) {
            Image(nsImage: model.kind.picture).resizable().scaledToFit().frame(width: 190, height: 122).padding(.bottom, 10).accessibilityHidden(true)
            Text(model.name).font(.title.bold()).foregroundStyle(.primary)
            Text(model.headline).font(.subheadline.weight(.regular)).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 14).padding(.bottom, 14)
    }
}

/// The graphics driver switched to basic graphics by itself, and why.
private struct GraphicsNote: View {
    let record: GraphicsRecord
    @Environment(PCModel.self) private var model

    var body: some View {
        Section {
            Row(title: record.message, symbol: "exclamationmark.triangle.fill", color: .orange) {
                if record.state == .off, model.can(.update), model.graphicsRetry != .ready {
                    Button("Try Again") { model.retryGraphics() }.disabled(model.graphicsRetry == .working)
                }
            }
            if record.state == .off, model.can(.update) {
                switch model.graphicsRetry {
                case .offered, .working: Text(record.hint).font(.subheadline).foregroundStyle(.secondary)
                case .ready: Row(title: record.ready, symbol: "checkmark.circle.fill", color: .green) {}
                case .failed: Row(title: GraphicsRecord.retryFailed, symbol: "exclamationmark.triangle.fill", color: .orange) {}
                }
            }
        }
    }
}

#if DEBUG
#Preview { YourPCPage().environment(PCModel.preview).formStyle(.grouped) }
#endif
