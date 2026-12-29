import Foundation

/// The pure rules around choosing and confirming a drive. The real checks are `anathema-flash`'s; these only decide
/// what the window shows.
public enum Safety {
    /// What the drive is called: the model, or the id when the model is empty.
    public static func name(for d: Drive) -> String {
        let model = d.model.trimmingCharacters(in: .whitespacesAndNewlines)
        return model.isEmpty ? d.id : model
    }

    public enum TypedResult: String, Sendable { case accepted, incomplete, wrong, alike }

    /// What was typed against the text the helper asks for. Capitals, spaces at the ends and characters that look
    /// alike (0 O, 1 I l, 2 Z, 5 S, 8 B) are forgiven while only the picked drive can be meant; the helper is still
    /// given its own text. `attached` is every drive that is listed, the picked one may be among them.
    /// The same rule as NameMatch.cs, with the cases of apps/shared/confirm-cases.json.
    public static func checkTyped(_ typed: String, drive: Drive, attached: [Drive]) -> TypedResult {
        let asked = tidy(drive.confirm)
        let entry = tidy(typed)
        if asked.isEmpty { return .incomplete }
        if entry == asked { return .accepted }
        let loose = fold(entry)
        if loose == fold(asked) {
            return attached.contains { $0.id != drive.id && couldMean(loose, $0) } ? .alike : .accepted
        }
        return entry.unicodeScalars.count < asked.unicodeScalars.count ? .incomplete : .wrong
    }

    public static func nameMatches(typed: String, drive: Drive, attached: [Drive]) -> Bool {
        checkTyped(typed, drive: drive, attached: attached) == .accepted
    }

    private static func tidy(_ s: String) -> String {
        s.trimmingCharacters(in: .whitespacesAndNewlines).precomposedStringWithCanonicalMapping
    }

    private static func fold(_ s: String) -> String {
        var out = String.UnicodeScalarView()
        for c in tidy(s).unicodeScalars {
            let lower = c.properties.lowercaseMapping.unicodeScalars
            switch lower.count == 1 ? lower.first! : c {
            case "0": out.append("o")
            case "1", "i": out.append("l")
            case "2": out.append("z")
            case "5": out.append("s")
            case "8": out.append("b")
            case let other: out.append(other)
            }
        }
        return String(out)
    }

    /// Whether the folded entry also reads as `d`: its text, or its name and any end of its serial number.
    private static func couldMean(_ loose: String, _ d: Drive) -> Bool {
        if loose == fold(d.confirm) { return true }
        let start = fold(name(for: d)) + " "
        guard loose.hasPrefix(start) else { return false }
        let rest = String(loose.dropFirst(start.count))
        let serial = String(d.serial.filter { $0.isASCII && ($0.isLetter || $0.isNumber) })
        return !rest.isEmpty && fold(serial).hasSuffix(rest)
    }

    /// Only drives the helper says may be written, in a steady order.
    public static func listed(_ drives: [Drive]) -> [Drive] {
        drives.filter { $0.ok && !$0.system }.sorted { ($0.model, $0.id) < ($1.model, $1.id) }
    }

    /// Drives that look like another one that is plugged in, or that no PC could start from: shown with the reason, never to
    /// be picked.
    public static func alike(_ drives: [Drive]) -> [Drive] {
        drives.filter { !$0.ok && !$0.system && ["not-alone", "sector-size"].contains($0.reason) }.sorted { ($0.model, $0.id) < ($1.model, $1.id) }
    }

    public static func serialText(_ d: Drive) -> String { d.serial.isEmpty ? "no serial number" : "serial \(d.serial)" }

    public enum Recheck: Equatable, Sendable { case same, changed }

    /// Before writing: the drive picked earlier must still be listed and writable. When the text to type is another one, a
    /// drive was plugged in that looks like it.
    public static func recheck(selected: Drive, current: [Drive]) -> Recheck {
        guard let now = current.first(where: { $0.id == selected.id }), now.ok, !now.system,
              now.model == selected.model, now.size == selected.size,
              now.identity == selected.identity, now.confirm == selected.confirm else { return .changed }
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

    /// A download as "about X" wants it: whole gigabytes, or the plain size below one.
    public static func roundSize(_ bytes: Int) -> String {
        bytes < 1_000_000_000 ? formatSize(bytes) : "\(Int((Double(bytes) / 1_000_000_000).rounded())) GB"
    }

    /// The size on the box of the smallest drive that holds `bytes`. Drives hold a little less than they say
    /// (a "16 GB" one about 15.5).
    public static func soldSize(_ bytes: Int) -> String {
        let sizes = [4, 8, 16, 32, 64, 128, 256, 512]
        guard let gb = sizes.first(where: { bytes <= $0 * 968_750_000 }) else { return formatSize(bytes) }
        return "\(gb) GB"
    }

    private static func trimmed(_ v: Double) -> String {
        let s = String(format: "%.1f", v)
        return s.hasSuffix(".0") ? String(s.dropLast(2)) : s
    }
}
