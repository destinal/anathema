import AnathemaEngine
import SwiftUI

struct UpdatesPage: View {
    @Environment(PCModel.self) private var model
    @Environment(\.openURL) private var openURL
    @AppStorage("tellAboutUpdates") private var tellAboutUpdates = true
    @AppStorage("checkForUpdates") private var automatic = true
    @AppStorage("early") private var early = false
    @AppStorage("showTestDrivers") private var withTest = false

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
            if model.can(.checkForUpdates) {
                Section { state } footer: { if model.updatesTop == .available || model.updatesTop == .paused { WholeNeedsText() } }
            }

            Section {
                ForEach(model.components) { ComponentRow(component: $0) }
            } header: { Text("Everything Anathema Updates") } footer: {
                if !model.can(.checkForUpdates) { Text("Anathema can't look for updates from here yet.") }
                else if model.updatesTop == .available && !model.facts.systemChecked { Text("macOS, the boot loader and drivers were not checked.") }
            }

            let offers = model.offers(withTest: withTest)
            if model.can(.tryListed), !offers.isEmpty {
                Section { ForEach(offers) { OfferRow(offer: $0) } } header: { Text("Drivers for This PC") } footer: {
                    Text(model.facts.driversNotReady ?? "A driver is tried for one start. Then you keep it or remove it.")
                }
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
                            .onChange(of: automatic) { model.automaticChanged() }
                            .onChange(of: tellAboutUpdates) { model.automaticChanged() }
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
                } footer: { Text("Updating keeps your files, apps and settings. \(automatic ? "Anathema looks on GitHub once a day and when it opens." : "Anathema looks on GitHub only when you press Check Now, so you could miss fixes.") GitHub can see your IP address. Nothing about you or this PC is sent.") }
            }

            if let earlier = model.facts.earlier {
                Section("Something Broke?") {
                    Row(title: "Go back to before the last update", about: "Your files stay. This PC restarts by itself to finish.") {
                        AskButton(title: "Go Back…", question: "Go back to before the last update?", about: Self.goingBack(to: earlier, model.facts), yes: "Go Back") { model.undoUpdate() }
                            .disabled(!model.canGoBack)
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
        .onChange(of: model.updates.map { $0.name + $0.newest }, initial: true) { if !model.updates.isEmpty { model.sawUpdates() } }
    }

    static func goingBack(to earlier: String, _ facts: PCFacts) -> String {
        var text = "Anathema \(earlier) comes back. Save your work first: your PC restarts by itself when this is done. Your files and apps stay."
        if facts.earlierHasOwnPasswords {
            text += "\n\nPasswords saved since the update will be missing afterwards, because the earlier version can't read them. They are not deleted: your PC keeps them in a separate file. Write down any new ones you need."
            text += "\n\nYour apps go on with what they saved last. What they had before the update is kept in your home folder, in Library/Anathema/Kept. If an app looks empty afterwards, its data is still in Library/Containers."
        }
        return text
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
            top(model.restarting == nil ? "Restart to finish" : "Your PC is restarting", restartText) {
                AskButton(title: "Restart Now…", question: "Restart to finish?", about: "Save your work first.", yes: "Restart") {
                    withAnimation { model.finishUpdate() }
                }
                .buttonStyle(.borderedProminent)
            }
        case .unfinished:
            top(model.restarting == nil ? "The update is not finished" : "Your PC is restarting",
                model.restarting == nil ? "Free up at least 2 GB of space, then restart your PC." : restartText) {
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
        case .making:
            if case .making(let what, let part) = model.updateStep {
                top(model.stopping ? "Stopping…" : "Getting the update ready…", what.isEmpty ? "Checking the update." : what) {
                    Button("Stop") { model.stopMaking() }.disabled(model.stopping)
                }
                ProgressView(value: part)
                Text("You can keep using your PC, and you can close this window. Nothing changes until you restart.")
                    .font(.subheadline).foregroundStyle(.secondary)
            }
        case .paused:
            top("The update\(model.facts.wholeVersion.map { " to Anathema \($0)" } ?? "") is not finished", "What is done so far is kept. Your PC works as before.") {
                if let room = model.facts.roomToFree { checkAgain(afterFreeing: room) }
                else { Button("Continue") { model.continueUpdate() }.buttonStyle(.borderedProminent).disabled(!model.canStart([])) }
            }
            blocked
        case .made:
            top("Anathema \(model.facts.wholeVersion ?? "") is ready to install", "Save your work, close your apps and plug in a laptop first.") {
                AskButton(title: "Restart and Install…", question: "Restart and install?", about: Self.placing, yes: "Restart and Install") { model.placeUpdate() }
                    .buttonStyle(.borderedProminent)
            }
            Text(Self.placing).font(.subheadline).foregroundStyle(.secondary)
        case .available:
            let size = model.downloadSize.formatted(.byteCount(style: .file))
            let title = model.updates.count == 1 ? "1 update is ready" : "\(model.updates.count) updates are ready"
            if model.can(.update) {
                top(title, "\(size)\(model.facts.whole != nil ? ", with two restarts" : model.updates.contains(where: \.restarts) ? ", with one restart" : "")") {
                    if let room = model.facts.roomToFree, !model.inTwoSteps { checkAgain(afterFreeing: room) }
                    else {
                        Button(model.inTwoSteps ? "Update the App" : "Update All") { model.startUpdate(model.updates) }
                            .buttonStyle(.borderedProminent).disabled(!model.canStart(model.updates))
                    }
                }
                blocked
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

    static let placing = "Your PC restarts by itself after a few minutes, and then once more to finish. Wait for the second restart before you log in."

    private var restartText: String {
        switch model.restarting {
        case .twice: "It restarts once more by itself to finish. Wait for that before you log in. If nothing happens now, close your open apps and press Restart Now."
        case .once: "If it does not, close your open apps and press Restart Now. Some apps may not open until then."
        case nil: "Everything is downloaded and ready."
        }
    }

    /// Why nothing can be installed right now, and what helps.
    @ViewBuilder private var blocked: some View {
        if model.facts.needsAdministrator {
            Row(title: "Only an administrator of this PC can install it", about: "Ask them to log in and open Updates in Anathema.", symbol: "person.badge.key.fill", color: .orange) {}
        } else if let room = model.facts.roomToFree {
            Row(title: "There is not enough free space", about: "Free up \(WholeNeeds.shown(room)) more, then press Check Now.", symbol: "externaldrive.fill.badge.exclamationmark", color: .orange) {}
        }
    }

    private func checkAgain(afterFreeing room: Int64) -> some View {
        Button("Check Now") { model.checkAgain() }
            .accessibilityHint("Free up \(WholeNeeds.shown(room)) more first.")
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

/// What an update of the whole system takes, said before it starts.
private struct WholeNeedsText: View {
    @Environment(PCModel.self) private var model

    var body: some View {
        if let whole = model.facts.whole {
            VStack(alignment: .leading, spacing: 6) {
                if model.inTwoSteps {
                    Text("It comes in two steps. First the Anathema app, which takes a moment. The app then opens again and offers you the second step, the system.")
                }
                Text("Getting the system ready takes \(whole.time ?? "a while"). You can keep using your PC and stop at any time. A laptop should be plugged in, and it pauses while it is closed.")
                // an update that has begun has part of it on the drive already: the row above says what is missing
                if whole.room > 0, model.updatesTop != .paused { Text("It needs \(WholeNeeds.shown(whole.room)) of free space.") }
                Text("Your PC restarts twice at the end, and only when you say so. The version you have now is kept, so you can undo the update.")
                if whole.fromApple > 0 { Text("Most of the download comes from Apple, which can see your IP address.") }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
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
                Text(model.updateStep == .ready || model.updateStep == .made ? "After a restart" : "Updating…").foregroundStyle(.secondary)
            } else if hasUpdate {
                Text("\(component.installed) → \(component.newest)").foregroundStyle(.secondary).monospacedDigit()
                if model.can(.update) {
                    Button("Update") { if others.isEmpty { model.startUpdate([component]) } else { asking = true } }
                        .disabled(!model.canStart(model.goesWith(component)))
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
