// libflags: -enable-library-evolution
// Native generic code that keeps, hands back and passes on values with the nil of an Optional in an Optional, whose T it doesn't know.
public protocol P { var id: Int { get } }
@inline(never) public func echo<T>(_ x: T) -> T { x }
@inline(never) public func fill<T>(_ n: Int, _ f: () -> T) -> [T] { var a: [T] = []; for _ in 0..<n { a.append(f()) }; return a }
@inline(never) public func maps<T, U>(_ a: [T], _ f: (T) -> U) -> [U] { var r: [U] = []; for x in a { r.append(f(x)) }; return r }
@inline(never) public func lend<T>(_ x: T, _ f: (T) -> String) -> String { f(x) }
@inline(never) public func wrap<T>(_ x: T, _ there: Bool) -> T? { there ? x : nil }
@inline(never) public func isNil<T>(_ x: T?) -> Bool { x == nil }
@inline(never) public func swapped<T>(_ x: (T, T)) -> (T, T) { (x.1, x.0) }
public final class Cell<T> {
    var v: T
    var old: [T] = []
    public init(_ v: T) { self.v = v }
    @inline(never) public func get() -> T { v }
    @inline(never) public func set(_ x: T) { old.append(v); v = x }
    @inline(never) public func back() -> T? { old.popLast() }
    @inline(never) public func put(_ x: inout T) { swap(&v, &x) }
}
// the same with the type in the function's name
@inline(never) public func seeAny2(_ v: Any??) -> String { switch v { case .none: "nil"; case .some(.none): "inner nil"; case .some(.some(let x)): "\(x)" } }
@inline(never) public func seeP2(_ v: (any P)??) -> String { switch v { case .none: "nil"; case .some(.none): "inner nil"; case .some(.some(let x)): "\(x.id)" } }
@inline(never) public func giveAny2(_ n: Int) -> Any?? { n == 0 ? Any??.none : n == 1 ? Any??.some(.none) : Any??.some(.some(n)) }
