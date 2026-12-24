import Foundation

/// The service's JSON. Unknown fields are ignored, an unknown code is shown as "something went wrong".
enum DriverWire {
    typealias Object = [String: Any]

    static func object(_ data: Data) -> Object? { (try? JSONSerialization.jsonObject(with: data)) as? Object }

    static func reason(_ o: Object) -> DriverReason {
        DriverReason(code: text(o["code"]) ?? "internal", count: o["count"] as? Int, names: (o["names"] as? [Any] ?? []).compactMap(text),
                     neededMB: o["needed_mb"] as? Int, freeMB: o["free_mb"] as? Int, detail: text(o["detail"]))
    }

    static func check(_ o: Object, file: String) -> DriverCheck? {
        let all = o["drivers"] as? [Object] ?? []
        let main = all.first { $0["role"] as? String == "main" } ?? all.first
        let refused = (o["refused"] as? Object).map(reason)
        let sha = text(o["sha256"]) ?? ""
        // a refused file may hold no driver at all, one that can be added always has a name and a checksum
        guard refused != nil || (main != nil && !sha.isEmpty) else { return nil }
        let maker = o["maker"] as? Object ?? [:]
        let id = text(main?["id"]) ?? ""
        return DriverCheck(
            sha256: sha, id: id, name: text(main?["name"]) ?? (id.isEmpty ? file : id), version: text(main?["version"]), file: file,
            plugins: all.filter { $0["role"] as? String == "plugin" }.compactMap { text($0["name"]) },
            fromAnathema: maker["anathema"] as? Bool == true, signer: text(maker["signer"]),
            fits: ["yes": true, "no": false][o["fits_this_pc"] as? String ?? ""], device: text(o["device"]),
            replaces: (o["replaces"] as? [Object] ?? []).compactMap { r in
                (text(r["name"]) ?? text(r["id"])).map { .init(name: $0, version: text(r["version"]), builtin: r["builtin"] as? Bool == true) }
            },
            warnings: Set((o["warnings"] as? [Any] ?? []).compactMap(text)), refused: refused)
    }

    static func state(_ o: Object) -> DriverState? {
        guard o["v"] as? Int == 1 else { return nil }
        let ready = o["ready"] as? Bool ?? true
        return DriverState(
            notReady: ready ? nil : DriverReason(code: text(o["why_not"]) ?? "internal"),
            restartNeeded: o["restart_needed"] as? Bool == true,
            drivers: (o["drivers"] as? [Object] ?? []).compactMap { d in
                guard let id = text(d["id"]) else { return nil }
                return AddedDriver(id: id, name: text(d["name"]) ?? id, version: text(d["version"]), file: text(d["file"]) ?? "",
                                   state: (d["state"] as? String).flatMap(AddedDriver.State.init) ?? .unknown,
                                   reason: text(d["reason"]).map { DriverReason(code: $0) }, running: d["running"] as? Bool == true,
                                   since: text(d["since"]) ?? "")
            },
            notice: (o["notice"] as? Object).flatMap { n in
                guard let number = n["n"] as? Int, let code = text(n["code"]) else { return nil }
                return DriverNotice(n: number, code: code, id: text(n["id"]), name: text(n["name"]))
            })
    }

    /// One line, whatever a file or its maker calls itself: no line breaks, no invisible or direction-turning characters.
    static func text(_ v: Any?) -> String? {
        guard let s = v as? String else { return nil }
        let plain = String(String.UnicodeScalarView(s.unicodeScalars.filter {
            switch $0.properties.generalCategory {
            case .control, .format, .lineSeparator, .paragraphSeparator, .privateUse, .unassigned: return false
            default: return true
            }
        })).trimmingCharacters(in: .whitespaces)
        if plain.isEmpty { return nil }
        return plain.count > 200 ? plain.prefix(200) + "\u{2026}" : plain
    }
}
