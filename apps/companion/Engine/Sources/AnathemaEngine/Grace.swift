/// Right after the login the driver service may not be up yet: one that doesn't answer is looked for again, `every` so
/// often, and counts as not answering only when `grace` is over.
public func answersWithin(_ grace: Duration, every: Duration = .seconds(2), _ look: @Sendable () async -> Bool) async -> Bool {
    let end = ContinuousClock.now + grace
    while true {
        if await look() { return true }
        if ContinuousClock.now >= end || Task.isCancelled { return false }
        try? await Task.sleep(for: every)
    }
}
