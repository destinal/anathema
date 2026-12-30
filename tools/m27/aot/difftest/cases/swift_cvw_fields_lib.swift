// libflags: -enable-library-evolution
// Native generic code that keeps, copies and destroys values of the program, as SwiftUI and AttributeGraph do.
public final class Slot<T> {
    var v: [T] = []
    var two: [(T, Int)] = []
    var last: (T, Int)?
    public init() {}
    @inline(never) public func put(_ x: T) { v = [x, x] }
    @inline(never) public func pair(_ x: T) { two.append((x, 1)); last = (x, 2) }
    @inline(never) public func first() -> T { v[0] }
    @inline(never) public func second() -> T { v[1] } // a copy out of an array goes straight to the caller; a tuple's element would be taken (E11, open)
    @inline(never) public func clear() { two = []; v = []; last = nil }
}
