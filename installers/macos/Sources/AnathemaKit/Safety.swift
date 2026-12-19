import Foundation

/// The pure rules around choosing and confirming a drive. The real checks are `anathema-flash`'s; these only decide
/// what the window shows.
public enum Safety {
    /// What the person types to confirm the erase: the model, or the id when the model is empty.
    public static func confirmationName(for d: Drive) -> String {
        let model = d.model.trimmingCharacters(in: .whitespacesAndNewlines)
        return model.isEmpty ? d.id : model
    }

    /// Exact and case sensitive. Only whitespace around the typed text is forgiven.
    public static func nameMatches(typed: String, drive: Drive) -> Bool {
        typed.trimmingCharacters(in: .whitespacesAndNewlines) == confirmationName(for: drive)
    }

    /// Only drives the helper says may be written, in a steady order.
    public static func listed(_ drives: [Drive]) -> [Drive] {
        drives.filter { $0.ok && !$0.system }.sorted { ($0.model, $0.id) < ($1.model, $1.id) }
    }

    public enum Recheck: Equatable, Sendable { case same, changed }

    /// Before writing: the drive picked earlier must still be listed, writable, with the same model and size.
    public static func recheck(selected: Drive, current: [Drive]) -> Recheck {
        guard let now = current.first(where: { $0.id == selected.id }), now.ok, !now.system,
              now.model == selected.model, now.size == selected.size else { return .changed }
        return .same
    }

    /// Volume names for a drive card.
    public static func volumeNames(_ d: Drive) -> [String] {
        d.volumes.map { ($0 as NSString).lastPathComponent }
    }

    /// "31.9 GB", decimal, at most one decimal.
    public static func formatSize(_ bytes: Int) -> String {
        let gb = Double(bytes) / 1_000_000_000
        if gb >= 1 { return trimmed(gb) + " GB" }
        return trimmed(Double(bytes) / 1_000_000) + " MB"
    }

    private static func trimmed(_ v: Double) -> String {
        let s = String(format: "%.1f", v)
        return s.hasSuffix(".0") ? String(s.dropLast(2)) : s
    }
}
