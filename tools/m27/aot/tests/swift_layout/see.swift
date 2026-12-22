// Native side of live.sh: reads a value through its metadata, as AttributeGraph and SwiftUI's generic code do.
import Darwin
private final class Job { var run: () -> Void; init(_ r: @escaping () -> Void) { run = r } }
private let room = 1 << 20
public func seeNative<T>(_ p: UnsafeRawPointer, _: T.Type, trusted: Bool) -> String {
    if trusted { var s = ""; dump(p.assumingMemoryBound(to: T.self).pointee, to: &s); return s }
    var out: UnsafeMutablePointer<CChar>?
    let j = Job {
        var s = ""
        dump(p.assumingMemoryBound(to: T.self).pointee, to: &s)
        _ = s.withCString { strlcpy(out!, $0, room) }
    }
    let sig = swl_test_guard({ Unmanaged<Job>.fromOpaque($0!).takeUnretainedValue().run() }, Unmanaged.passUnretained(j).toOpaque(), &out, room)
    return sig == 0 ? String(cString: out!) : "CRASH \(sig)"
}
