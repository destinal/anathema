import Foundation
import AnathemaKit

/// The app can be newer than the system under it. It brings its own driver manager, which can't add a driver to the
/// drivers' parts of an older system, so nothing is offered to one.
public enum DriverSystem {
    public static let oldest = "0.2.0"

    /// This start, as the driver service names it in its state.
    public static var bootSession: String { Native.sysctlString("kern.bootsessionuuid") ?? "" }

    /// `installed` is the system's version as install.json has it. Not readable is not new enough.
    public static func isNewEnough(_ installed: String) -> Bool {
        guard let have = SemVer(PCUpdates.three(installed)), let need = SemVer(oldest) else { return false }
        return have >= need
    }
}
