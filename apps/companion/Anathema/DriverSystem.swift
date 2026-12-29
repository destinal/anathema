import AnathemaEngine

extension RealSource {
    /// Why no driver can be added to this system, in words. Nil when the system is new enough, or there is none to ask about.
    static func systemTooOld(_ system: String?) -> String? {
        guard let system, !DriverSystem.isNewEnough(system) else { return nil }
        return "Anathema has to be updated first. Then drivers can be added to this PC."
    }
}
