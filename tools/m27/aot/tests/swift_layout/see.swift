// Native side of live.sh: reads a value through its metadata, as AttributeGraph and SwiftUI's generic code do.
public func seeNative<T>(_ p: UnsafeRawPointer, _: T.Type) -> String {
    var s = ""
    dump(p.assumingMemoryBound(to: T.self).pointee, to: &s)
    return s
}
