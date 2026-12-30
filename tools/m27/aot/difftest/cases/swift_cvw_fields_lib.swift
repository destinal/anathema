// libflags: -enable-library-evolution
// Native generic code that keeps, copies and destroys values of the program, as SwiftUI and AttributeGraph do.
public final class Slot<T> {
    var v: T?
    var two: (T, Int)?
    public init() {}
    @inline(never) public func put(_ x: T) { v = x }
    @inline(never) public func pair(_ x: T) { two = (x, 1) }
    @inline(never) public func read(_ f: (T) -> Void) { if let v { f(v) }; if let two { f(two.0) } }
    @inline(never) public func clear() { two = nil; v = nil }
}
