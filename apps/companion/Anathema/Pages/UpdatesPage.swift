import SwiftUI

struct UpdatesPage: View {
    @Environment(PCModel.self) private var model
    @Environment(\.openURL) private var openURL
    @AppStorage("tellAboutUpdates") private var tellAboutUpdates = true
    @AppStorage("checkForUpdates") private var automatic = true
    @AppStorage("early") private var early = false

    var body: some View {
        Form {
            if let problem = model.facts.updateProblem {
                Section {
                    Row(title: problem.message, symbol: "exclamationmark.triangle.fill", color: .orange) { Button("OK") { model.facts.updateProblem = nil } }
                    if !problem.details.isEmpty {
                        DisclosureGroup("Details") { Text(problem.details).textSelection(.enabled).foregroundStyle(.secondary) }
                    }
                }
            }
            if model.can(.checkForUpdates) { Section { state } }

            Section {
                ForEach(model.components) { ComponentRow(component: $0) }
            } header: { Text("Everything Anathema Updates") } footer: {
                if !model.can(.checkForUpdates) { Text("Anathema can't look for updates from here yet.") }
                else if model.updatesTop == .available && !model.facts.systemChecked { Text("macOS, the boot loader and drivers were not checked.") }
            }

            if model.can(.checkForUpdates) {
                Section {
                    InfoRow(title: "Automatic Updates", value: automatic ? "On" : "Off") {
                        SettingsSheet {
                            Section("Automatic Updates") {
                                Toggle(isOn: $automatic) {
                                    Text("Look for updates automatically")
                                    Text("You always choose when to install.")
                                }
                                Toggle("Tell me when one is ready", isOn: $tellAboutUpdates).disabled(!automatic)
                            }
                        }
                    }
                    if model.can(.earlyUpdates) {
                        InfoRow(title: "Early Updates", value: early ? "On" : "Off") {
                            SettingsSheet {
                                Section("Early Updates") {
                                    Toggle(isOn: $early) {
                                        Text("Get updates before everyone else")
                                        Text("They break more often.")
                                    }
                                }
                            }
                        }
                    }
                } footer: { Text("Updating keeps your files, apps and settings.") }
            }

            if model.facts.earlier != nil {
                Section("Something Broke?") {
                    Row(title: "Go back to before the last update", about: "Your files stay. This PC restarts to finish.") {
                        AskButton(title: "Go Back…", question: "Go back to before the last update?",
                                  about: "The system this PC had before is put back. Your files and apps stay.", yes: "Go Back") { model.undoUpdate() }
                            .disabled(model.updateStep != .waiting)
                    }
                }
            }

            if model.can(.goBack) {
                Section {
                    ForEach(model.saves) { save in
                        Row(title: save.name, about: "\(save.when), Anathema \(save.version)") {
                            AskButton(title: "Go Back…", question: "Go back to how it was?",
                                      about: "This is how your Mac was: \(save.when), with Anathema \(save.version). Your own files stay as they are now. Apps you installed since may be gone.",
                                      yes: "Go Back") { withAnimation { model.goBack(to: save) } }
                        }
                    }
                    Row(title: "Save how your Mac is now", about: "Good before you try something new.") {
                        Button("Save Now") { withAnimation { model.saveNow() } }
                    }
                } header: { Text("Something Broke? Go Back") } footer: {
                    Text(model.saves.isEmpty
                         ? "Nothing saved yet. Anathema saves by itself before every update."
                         : "Anathema also saves before every update. All of it uses \(model.savesSize), and the oldest goes away when your drive gets full.")
                }
            }
            HelpCorner()
        }
    }

    @ViewBuilder private var state: some View {
        switch model.updatesTop {
        case .offline:
            top("Couldn't look for updates", "You're offline. Connect to the internet and try again.") {
                Button("Try Again") { model.checkAgain() }.buttonStyle(.borderedProminent)
            }
        case .loading:
            top("Looking for updates…", "This takes a few seconds.") { ProgressView().controlSize(.small) }
        case .restart:
            top("Restart to finish", "Everything is downloaded and ready.") {
                AskButton(title: "Restart Now…", question: "Restart to finish?", about: "Save your work first.", yes: "Restart") {
                    withAnimation { model.finishUpdate() }
                }
                .buttonStyle(.borderedProminent)
            }
        case .installing:
            if case .installing(let part) = model.updateStep {
                let names = model.components.filter { model.updating.contains($0.name) }.map(\.name)
                top(part < 0.6 && !names.isEmpty ? "Downloading…" : "Installing…",
                    names.isEmpty ? "Putting the earlier version back. Keep this PC on." : names.formatted(.list(type: .and))) { EmptyView() }
                ProgressView(value: part)
            }
        case .available:
            let size = model.downloadSize.formatted(.byteCount(style: .file))
            let title = model.updates.count == 1 ? "1 update is ready" : "\(model.updates.count) updates are ready"
            if model.can(.update) {
                top(title, "\(size)\(model.updates.contains(where: \.restarts) ? ", with one restart" : "")") {
                    Button("Update All") { model.startUpdate(model.updates) }.buttonStyle(.borderedProminent)
                }
            } else {
                top(title, "\(size). Get it from the Anathema releases page.") {
                    if let page = model.facts.downloadPage {
                        Button("Open Releases Page…") { openURL(page) }.buttonStyle(.borderedProminent)
                    }
                }
            }
        case .failed:
            top("Couldn't look for updates", "Check your internet connection, then try again.") {
                Button("Try Again") { model.checkAgain() }.buttonStyle(.borderedProminent)
            }
        case .never:
            top("Look for updates", model.lastCheck.map { "Last checked: \($0.spoken)" } ?? "This PC hasn't looked yet.") {
                Button("Check Now") { model.checkAgain() }
            }
        case .newer where model.facts.newerOut?.refused == true:
            // no way to the page: what lies there may not be the project's
            top("A newer version is out", "This app couldn't make sure that Anathema \(model.facts.newerOut?.version ?? "") really comes from the Anathema project, so it won't install it. Nothing was changed. Try again later.") {
                Button("Check Now") { model.checkAgain() }
            }
        case .newer:
            top("A newer version is out", "Anathema \(model.facts.newerOut?.version ?? "") can't be installed from here. See the release notes.") {
                VStack(alignment: .trailing) {
                    if let page = model.facts.newerOut?.page {
                        Button("Open Release Notes…") { openURL(page) }.buttonStyle(.borderedProminent)
                    }
                    Button("Check Now") { model.checkAgain() }
                }
            }
        case .partly:
            top("No newer version of this app",
                "This app can't check macOS, the boot loader or drivers on this PC. The releases page shows the newest versions.") {
                VStack(alignment: .trailing) {
                    Button("Open Releases Page…") { openURL(URL(string: "https://github.com/summythq/anathema/releases")!) }.buttonStyle(.borderedProminent)
                    Button("Check Now") { model.checkAgain() }
                }
            }
        case .upToDate:
            top("Your PC is up to date", "Last checked: \((model.lastCheck ?? .now).spoken)") {
                Button("Check Now") { model.checkAgain() }
            }
        }
    }

    private func top(_ title: String, _ about: String, @ViewBuilder _ trailing: () -> some View) -> some View {
        HStack(spacing: 10) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 40, height: 40).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.headline)
                Text(about).font(.subheadline).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
            trailing()
        }
        .padding(.vertical, 2)
    }
}

/// One thing with its version. What's new is behind the ⓘ, and Update takes along what has to match.
private struct ComponentRow: View {
    let component: Component
    @Environment(PCModel.self) private var model
    @State private var reading = false
    @State private var asking = false

    private var hasUpdate: Bool { model.updates.contains { $0.name == component.name } }
    private var others: [String] { model.goesWith(component).map(\.name).filter { $0 != component.name } }

    var body: some View {
        HStack(spacing: 10) {
            Tile(symbol: component.symbol, color: component.color, size: 28)
            VStack(alignment: .leading, spacing: 1) {
                Text(component.name)
                Text(component.about).font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer()
            if model.updating.contains(component.name) {
                Text(model.updateStep == .ready ? "After a restart" : "Updating…").foregroundStyle(.secondary)
            } else if hasUpdate {
                Text("\(component.installed) → \(component.newest)").foregroundStyle(.secondary).monospacedDigit()
                if model.can(.update) {
                    Button("Update") { if others.isEmpty { model.startUpdate([component]) } else { asking = true } }
                        .disabled(model.updateStep != .waiting)
                        .accessibilityLabel("Update \(component.name)")
                }
                Button("What's new in \(component.name)", systemImage: "info.circle") { reading = true }
                    .labelStyle(.iconOnly).buttonStyle(.borderless).font(.title3)
            } else {
                Text(component.installed).foregroundStyle(.secondary).monospacedDigit()
            }
        }
        .padding(.vertical, 1)
        .alert("Update \((([component.name] + others)).formatted(.list(type: .and)))?", isPresented: $asking) {
            Button("Update") { model.startUpdate(model.goesWith(component)) }
            Button("Cancel", role: .cancel) {}
        } message: { Text("They only work together, so they're updated together.") }
        .sheet(isPresented: $reading) {
            SettingsSheet {
                Section("New in \(component.name) \(component.newest)") {
                    ForEach(component.changes, id: \.self) { Text($0) }
                    LabeledContent("Download", value: component.bytes.formatted(.byteCount(style: .file)))
                    LabeledContent("Needs a restart", value: component.restarts ? "Yes" : "No")
                }
            }
        }
    }
}

#if DEBUG
#Preview { UpdatesPage().environment(PCModel.preview).formStyle(.grouped) }
#endif
