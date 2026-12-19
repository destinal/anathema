import Foundation

public struct StepInfo: Identifiable, Equatable, Sendable {
    public var id: String
    public var title: String
    public var done: Bool
}

/// What a long command has shown so far: its steps, the latest progress, a few notes.
public struct Activity: Equatable, Sendable {
    public var steps: [StepInfo] = []
    public var progress: (done: Int, total: Int, unit: String)?
    public var logs: [String] = []
    public var warnings: [String] = []

    public init() {}

    public static func == (a: Activity, b: Activity) -> Bool {
        a.steps == b.steps && a.logs == b.logs && a.warnings == b.warnings
            && a.progress?.done == b.progress?.done && a.progress?.total == b.progress?.total
    }

    public var currentTitle: String? { steps.last?.title }

    public mutating func apply(_ event: FlashEvent) {
        switch event {
        case .step(let id, _):
            for i in steps.indices { steps[i].done = true }
            steps.append(StepInfo(id: id, title: Texts.stepTitle(id), done: false))
            progress = nil
        case .progress(let done, let total, let unit):
            progress = (done, total, unit)
        case .log(let text):
            logs.append(text)
            if logs.count > 40 { logs.removeFirst(logs.count - 40) }
        case .warn(let text):
            if !warnings.contains(text) { warnings.append(text) }
        default:
            break
        }
    }

    public mutating func finish() {
        for i in steps.indices { steps[i].done = true }
    }

    /// 0...1 for the latest progress of the current step. Steps with no progress show nothing.
    public var fraction: Double? {
        guard let p = progress, p.total > 0 else { return nil }
        return min(1, Double(p.done) / Double(p.total))
    }

    public var progressText: String? {
        guard let p = progress else { return nil }
        let total = p.total > 0 ? " of \(Safety.formatSize(p.total))" : ""
        return Safety.formatSize(p.done) + total
    }
}
