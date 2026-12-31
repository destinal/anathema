import AnathemaEngine
import AppKit
import Security

// The driver page on this PC: what the service says, the public list for showing, and what a person asks for.

extension RealSource {
    func openDrivers(_ model: PCModel, again: Bool) async {
        guard driversOffered else { return }
        readDrivers(model)
        // a person who asks again is told at once, the page that opens by itself waits for the service to come up
        let silent = await lookForService(within: again ? .zero : serviceGrace)
        show(on: &model.facts)
        // no state file yet: the service knows, a guess would not
        if drivers.isThere, !silent, drivers.state() == nil, let answer = try? await drivers.ask(["do": "state"]),
           let state = DriverState.parse(answer: answer) {
            apply(state, to: &model.facts)
        }
        if drivers.isThere, !silent, model.facts.administrator, !model.facts.addedDrivers.isEmpty, model.facts.driverServiceReport == nil {
            model.facts.driverServiceReport = await serviceReport()
        }
        if again || listAsked.map({ Date.now.timeIntervalSince($0) >= 3600 }) ?? true { await askForDrivers(model) }
        show(on: &model.facts)
    }

    /// The newest signed release, matched against this PC. Without one that can be trusted nothing is offered.
    func askForDrivers(_ model: PCModel) async {
        listAsked = .now
        listFailed = false
        model.facts.driverListFailed = false
        release = await getDrivers()
        listFailed = release == nil
        let read = hardware
        let pc = await Task.detached { read() }.value
        offers = release.map { release in
            release.drivers.compactMap { driver in pc.parts(for: driver).map { DriverOffer(driver: driver, parts: $0) } }
        }
        show(on: &model.facts)
    }

    /// Whether the service is there to be asked but doesn't answer. Without a socket there is none, which is said differently.
    private func lookForService(within grace: Duration = .zero) async -> Bool {
        let drivers = drivers
        serviceSilent = drivers.isThere ? !(await answersWithin(grace) { await drivers.answers() }) : false
        return serviceSilent
    }

    private func show(on facts: inout PCFacts) {
        facts.driverServiceSilent = serviceSilent
        facts.driverOffers = offers
        facts.driverListFailed = listFailed
        if Self.systemTooOld(facts.system) != nil { facts.driversNotReadyCode = "system-too-old" }
    }

    /// What is added and what comes with Anathema, as the service left it in its state file. A file that can't be
    /// read changes nothing.
    func readDrivers(_ model: PCModel) {
        model.facts.administrator = Self.isAdministrator
        show(on: &model.facts)
        model.facts.noDriverService = !drivers.isThere
        if let state = drivers.state() { apply(state, to: &model.facts) }
    }

    func apply(_ state: DriverState, to facts: inout PCFacts) {
        // said on every PC, also while adding drivers isn't offered
        leftOutIsNew = state.leftOut?.new == true
        facts.driversLeftOut = state.leftOut.map {
            var out = DriversLeftOut(why: $0.why, drivers: $0.drivers, off: $0.off ?? [], added: $0.added ?? [], back: $0.back == true)
            out.untold = $0.untold != nil
            return out
        }
        guard driversOffered else { return }
        facts.driversNotReadyCode = Self.systemTooOld(facts.system) != nil ? "system-too-old" : state.ready ? nil : state.whyNot ?? ""
        facts.driverRestartNeeded = state.restartNeeded
        facts.turnedOffDrivers = (state.turnedOff ?? []).map(\.name)
        facts.driverRetryWaits = state.retryWaits == true
        let dates = ISO8601DateFormatter()
        facts.addedDrivers = state.drivers.map { driver in
            let kind: AddedDriver.State = switch driver.state {
            case "waiting-for-restart": .waiting
            case "on-trial": .trying
            case "kept": .kept
            case "removing": .leaving
            case "off-bad-starts": .leftOut
            case "trial-over": .trialOver
            case "trial-failed": .trialFailed
            case "off-after-update": .offAfterUpdate
            case "set-aside": .setAside
            default: .off
            }
            var file = DriverFile(name: driver.name, identifier: driver.id, version: driver.version, fileName: driver.file,
                                  maker: driver.maker?.signer, bytes: 0, verdict: .unknown)
            file.fromAnathema = driver.maker?.anathema == true
            return AddedDriver(file: file, state: kind, added: driver.since.flatMap(dates.date) ?? .now,
                               running: driver.running, reason: driver.reason, inUse: driver.inUse,
                               instead: driver.deviceHas.flatMap { $0.id == driver.id ? nil : $0.name })
        }
        facts.driversLeftOut?.stayOff = facts.addedDrivers.filter { $0.state == .leftOut }
        facts.builtInDrivers = (state.builtin ?? []).map { driver in
            let by = state.drivers.first { $0.id == driver.replacedBy }
            let about = by.map { $0.inUse == false ? "\($0.name) replaces it, but isn't in use" : "\($0.name) runs in its place" }
                ?? (driver.inUse == true ? "In use on this PC" : driver.inUse == false ? "Not used on this PC" : "Comes with Anathema")
            return BuiltInDriver(name: driver.name, about: about, version: driver.version, running: driver.inUse != false)
        }
        facts.driverNotice = state.notice.flatMap { notice in
            guard notice.n > defaults.integer(forKey: "driverNoticeRead") else { return nil }
            let said = DriverNotice(n: notice.n, code: notice.code, name: notice.name ?? "a driver",
                                    reason: state.drivers.first { $0.id == notice.id }?.reason,
                                    more: notice.more ?? [])
            return said.sentence == nil ? nil : said
        }
    }

    func openDriversIfAsked(_ model: PCModel) {
        guard driversOffered, drivers.isThere, !askedAboutDrivers else { return }
        askedAboutDrivers = true
        showAQuestion(model)
        lookAgainWhenTheServiceHas(model)
    }

    func inspect(_ url: URL) async -> DriverFile {
        var file = DriverFile(name: url.lastPathComponent, identifier: "", version: "", fileName: url.lastPathComponent,
                              maker: nil, bytes: 0, verdict: .refused(DriverRefusal(code: "internal")))
        let call = DriverCall()
        self.call = call
        do {
            let files = try await Task.detached { try DriverService.files(of: url) }.value
            if await lookForService() { throw DriverFault("no-answer") }
            let answer = try await drivers.ask(["do": "check", "name": url.lastPathComponent], files: files, call: call)
            guard let check = DriverCheck.parse(answer) else { return file }
            return Self.file(from: check, fileName: url.lastPathComponent)
        } catch let fault as DriverFault {
            file.verdict = .refused(Self.refusal(fault.refused) ?? DriverRefusal(code: fault.code))
            file.unanswered = fault.code == "no-answer"
            return file
        } catch {
            file.verdict = .refused(DriverRefusal(code: "damaged"))
            return file
        }
    }

    /// The added driver that is off, looked at again from what the service kept of it.
    func inspect(again added: AddedDriver) async -> DriverFile {
        var file = added.file
        let call = DriverCall()
        self.call = call
        do {
            if await lookForService() { throw DriverFault("no-answer") }
            let answer = try await drivers.ask(["do": "check-again", "id": added.file.identifier], call: call)
            guard let check = DriverCheck.parse(answer) else { throw DriverFault("internal") }
            return Self.file(from: check, fileName: added.file.fileName)
        } catch let fault as DriverFault {
            file.verdict = .refused(Self.refusal(fault.refused) ?? DriverRefusal(code: fault.code == "bad-request" ? "update-first" : fault.code,
                                                                                 said: DriverTrouble.sentence(fault.code)))
            file.unanswered = fault.code == "no-answer"
            return file
        } catch {
            file.verdict = .refused(DriverRefusal(code: "internal"))
            return file
        }
    }

    func inspect(_ offer: DriverOffer) async -> DriverFile {
        let driver = offer.driver
        var file = DriverFile(name: driver.name, identifier: "", version: driver.version, fileName: driver.file,
                              maker: nil, bytes: Int64(driver.bytes), verdict: .refused(DriverRefusal(code: "download")))
        file.listed = driver
        guard let release else { return file }
        let folder = FileManager.default.temporaryDirectory.appending(path: "driver-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let call = DriverCall()
        self.call = call
        do {
            // before anything is downloaded for it
            if await lookForService() { throw DriverFault("no-answer") }
            let files = try await downloadDriver(driver, release, folder)
            let answer = try await drivers.ask(["do": "check-listed"], files: files, call: call)
            // only the service says it is from Anathema, and nothing that it doesn't say so about goes on from here
            guard let check = DriverCheck.parse(answer), check.maker.anathema else {
                file.verdict = .refused(DriverRefusal(code: "list-bad"))
                return file
            }
            var found = Self.file(from: check, fileName: driver.file)
            found.listed = driver
            return found
        } catch let fault as DriverFault {
            // a service from before this doesn't know the request
            file.verdict = .refused(Self.refusal(fault.refused) ?? DriverRefusal(code: fault.code == "bad-request" ? "update-first" : fault.code,
                                                                                 said: DriverTrouble.sentence(fault.code)))
            file.unanswered = fault.code == "no-answer"
            return file
        } catch {
            return file
        }
    }

    func stopLooking() { call?.cancel() }

    static func refusal(_ refused: DriverRefused?) -> DriverRefusal? {
        refused.map { DriverRefusal(code: $0.code, names: $0.names ?? [], count: $0.count) }
    }

    static func file(from check: DriverCheck, fileName: String) -> DriverFile {
        let main = check.drivers.first { $0.role == "main" } ?? check.drivers.first
        let verdict: DriverFile.Verdict = if let refused = refusal(check.refused) { .refused(refused) }
            else if check.fitsThisPc == "yes" { .fits(check.device ?? "part") }
            else if check.fitsThisPc == "no" { .noPart }
            else { .unknown }
        var file = DriverFile(name: main?.name ?? fileName, identifier: main?.id ?? "", version: main?.version ?? "",
                              fileName: fileName, maker: check.maker.signer, bytes: check.size ?? 0, verdict: verdict)
        file.sha256 = check.sha256
        file.fromAnathema = check.maker.anathema
        file.device = check.device
        if let replaced = check.replaces.first {
            file.replaces = replaced.builtin ? "Anathema's own \(replaced.name) \(replaced.version)" : "\(replaced.name) \(replaced.version)"
            if replaced.builtin { file.replacesBuiltIn = replaced.name }
        }
        return file
    }

    func performDrivers(_ action: PCAction, on model: PCModel) {
        switch action {
        case .tryDriver(let file):
            guard !file.sha256.isEmpty else { return }
            model.lookingAt = .adding(file, step: Self.step(""))
            let call = DriverCall()
            self.call = call
            Task {
                do {
                    if await lookForService() {
                        model.facts.driverServiceSilent = true
                        throw DriverFault("no-answer")
                    }
                    let answer = try await changing(["do": "try", "sha256": file.sha256], call: call) { step in
                        Task { @MainActor in if case .adding = model.lookingAt { model.lookingAt = .adding(file, step: Self.step(step)) } }
                    }
                    take(answer, model)
                    var added = file
                    added.pushedOut = DriverState.replacedWaiting(answer: answer)
                    model.lookingAt = .ready(added)
                } catch {
                    let fault = error as? DriverFault ?? DriverFault("internal")
                    // the password window was closed: back to the question, nothing said
                    if fault.code == "cancelled" { model.lookingAt = .found(file) }
                    else { model.lookingAt = Self.failed(fault, canGoBack: model.facts.earlier != nil) }
                }
            }
        case .keepDriver(let driver):
            change(["do": "keep", "id": driver.id], of: driver, password: true, model)
        case .removeDriver(let driver):
            // one that only waits is taken back without a password, one that is off is only taken off the list
            if driver.state == .waiting { change(["do": "cancel"], of: driver, password: false, model) }
            else { change(["do": "remove", "id": driver.id], of: driver, password: !driver.state.isOff, model) }
        case .readDriverNotice(let n):
            defaults.set(n, forKey: "driverNoticeRead")
        case .useAllDrivers:
            change(["do": "use-all"], password: false, model)
        case .restartForDrivers:
            restart(model)
        case .retryDrivers:
            change(["do": "retry"], row: DriverChange.retry, password: true, model)
        default:
            break
        }
    }

    static func failed(_ fault: DriverFault, canGoBack: Bool = false) -> LookingAt {
        let why = refusal(fault.refused)?.sentence ?? DriverTrouble.sentence(fault.code, neededMB: fault.neededMb, freeMB: fault.freeMb, canGoBack: canGoBack)
        var details = [fault.code, fault.detail].compactMap { $0 }.joined(separator: ": ")
        if let names = fault.refused?.names ?? fault.names { details += "\n" + names.joined(separator: "\n") }
        return .failed(title: "The driver couldn't be added. Nothing was changed.", sentence: why, details: details)
    }

    static func step(_ progress: String) -> String {
        switch progress {
        case "password": "macOS asks for your password. Nothing is changed before that."
        case "building": "Fitting it into macOS. This takes a few seconds."
        case "writing": "Getting the next start ready. Keep this PC on."
        default: "One moment."
        }
    }

    /// The steps of keeping or removing one that is there already.
    static func changeStep(_ progress: String) -> String {
        progress == "building" ? "Putting your other drivers together again. This can take a minute." : step(progress)
    }

    /// `of`, or `row` for what is no added driver: the row that says how far it is.
    private func change(_ request: [String: any Sendable], of driver: AddedDriver? = nil, row: String? = nil, password: Bool, _ model: PCModel) {
        model.facts.driverProblem = nil
        let row = driver?.id ?? row
        if let row { model.changingDriver = DriverChange(id: row, step: Self.changeStep("")) }
        Task {
            defer { if row != nil { model.changingDriver = nil } }
            do {
                let answer = password ? try await changing(request, call: DriverCall(), progress: { step in
                    Task { @MainActor in model.changingDriver?.step = row == DriverChange.retry ? Self.step(step) : Self.changeStep(step) }
                })
                    : try await drivers.ask(request)
                take(answer, model)
            } catch {
                let fault = error as? DriverFault ?? DriverFault("internal")
                if fault.code != "cancelled" {
                    model.facts.driverProblem = DriverTrouble.sentence(fault.code, neededMB: fault.neededMb, freeMB: fault.freeMb, canGoBack: model.facts.earlier != nil)
                }
            }
        }
    }

    /// A request the service wants a password for. It gets a reference that holds no right: the service asks for
    /// it itself, in macOS's window. The app never sees the password.
    func changing(_ request: [String: any Sendable], files: [DriverService.File] = [], call: DriverCall,
                          progress: @escaping @Sendable (String) -> Void) async throws -> Data {
        var reference: AuthorizationRef?
        var form = AuthorizationExternalForm()
        guard AuthorizationCreate(nil, nil, [], &reference) == errAuthorizationSuccess, let reference,
              AuthorizationMakeExternalForm(reference, &form) == errAuthorizationSuccess else { throw DriverFault("password") }
        // kept until the answer is there
        defer { AuthorizationFree(reference, []) }
        let auth = withUnsafeBytes(of: &form.bytes) { Data($0).base64EncodedString() }
        return try await drivers.ask(request.merging(["auth": auth]) { a, _ in a }, files: files, call: call, progress: progress)
    }

    /// The last line of `try`, `keep`, `remove` and `cancel` carries the new state.
    private func take(_ answer: Data, _ model: PCModel) {
        if let state = DriverState.parse(answer: answer) { apply(state, to: &model.facts) } else { readDrivers(model) }
    }

    func serviceReport() async -> String? {
        struct Report: Decodable { var text: String }
        guard let answer = try? await drivers.ask(["do": "report"]) else { return nil }
        return (try? JSONDecoder().decode(Report.self, from: answer))?.text
    }

    private func restart(_ model: PCModel) {
        if !installing.restart() { model.facts.driverProblem = "This PC didn't accept the restart. Choose Restart from the Apple menu." }
    }

    static var isAdministrator: Bool {
        var groups = [gid_t](repeating: 0, count: 64)
        let n = getgroups(Int32(groups.count), &groups)
        return n > 0 && groups.prefix(Int(n)).contains(80)
    }
}
