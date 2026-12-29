import AnathemaEngine

extension RealSource {
    /// A login can be faster than the service: the state is then still the one of the start before, and the question the
    /// app was opened for isn't in it yet. Waits for the state of this start and looks again.
    func lookAgainWhenTheServiceHas(_ model: PCModel) {
        guard let seen = drivers.state()?.session, seen != DriverSystem.bootSession else { return }
        Task { [weak self, weak model] in
            // as long as the service's own window waits (anathema-driver, notice)
            for _ in 0..<60 {
                try? await Task.sleep(for: .seconds(1))
                guard let self, let model else { return }
                guard let state = self.drivers.state(), state.session == DriverSystem.bootSession else { continue }
                self.apply(state, to: &model.facts)
                return self.showAQuestion(model)
            }
        }
    }

    /// A question or news about a driver is why the app was opened: it starts on that page.
    func showAQuestion(_ model: PCModel) {
        if model.facts.driverNotice != nil || model.driverOnTrial?.state == .trying { model.go(.drivers) }
    }

    /// Why no driver can be added to this system, in words. Nil when the system is new enough, or there is none to ask about.
    static func systemTooOld(_ system: String?) -> String? {
        guard let system, !DriverSystem.isNewEnough(system) else { return nil }
        return "Anathema has to be updated first. Then drivers can be added to this PC."
    }
}
