// Build per arch as swift_pk_lib.swift, module and library named PS.
// Universal helper for swift_sig_test.swift: Swift functions with arguments past the registers, in the shapes swift_sig.rs
// works out from the mangled name (and, for this module's own types, from the calls).
import CoreGraphics
import Foundation

public enum Theme: UInt32 { case light, dark, other }
public struct Pair { public var a: Int32, b: Bool; public init(a: Int32, b: Bool) { self.a = a; self.b = b } }
public struct Big { public var a, b, c, d, e: Int; public init(_ v: Int) { (a, b, c, d, e) = (v, v, v, v, v) } }
public struct Three { public var a: Int, b: Double, c: UInt8; public init(_ v: Int) { a = v; b = Double(v) / 4; c = UInt8(v & 255) } }
public protocol Named: AnyObject { var name: String { get } }
public protocol Any1 { var name: String { get } }
public final class Obj: Named, Any1 { public let name: String; public init(_ n: String) { name = n } }

@inline(never) public func bools(_ a: String, _ b: String, _ c: String, _ d: Bool, _ e: Bool, _ f: Bool, _ g: Bool, _ h: Bool) {
    print("bools", a, b, c, d, e, f, g, h)
}
// the shape of SkyLight's MenuBar.init
@inline(never) public func bar(conn: UInt32, space: UInt64, display: String, theme: Theme, full: Bool, active: Bool, rects: [CGRect],
                               logo: CGFloat, window: UInt32, revealed: Bool, duration: Double, hidden: Bool, user: Bool, rtl: Bool?) {
    print("bar", conn, space, display, theme, full, active, rects.count, logo, window, revealed, duration, hidden, user, rtl as Any)
}
@inline(never) public func optionals(_ a: Int, _ b: Int, _ c: Int, _ d: Int, _ e: Int, _ f: Int, _ g: Int, _ h: Int, _ i: Int?, _ j: Bool?,
                                     _ k: Double?, _ l: Int32?, _ m: String?, _ n: UInt8?, _ o: CGPoint?, _ p: CGRect?, _ q: Int16) {
    print("optionals", a, b, c, d, e, f, g, h, i as Any, j as Any, k as Any, l as Any, m as Any, n as Any, o as Any, p as Any, q)
}
@inline(never) public func floats(_ a: Double, _ b: Double, _ c: Double, _ d: Double, _ e: Double, _ f: Double, _ g: Double, _ h: Double,
                                  _ i: Float, _ j: Float, _ x: Int, _ k: Double, _ r: CGRect) {
    print("floats", a, b, c, d, e, f, g, h, i, j, x, k, r)
}
@inline(never) public func own(_ a: Int, _ b: Int, _ c: Int, _ p: Pair, _ g: Big, _ t: Three, _ q: Pair, _ x: Bool, _ y: UInt16, _ z: Int32, _ s: String, _ w: Bool) {
    print("own", a, b, c, p, g, t, q, x, y, z, s, w)
}
@inline(never) public func protocols(_ a: Int, _ b: Int, _ c: Int, _ d: Int, _ e: Int, _ f: Int, _ n: Named, _ o: Any1, _ p: Bool, _ q: Int32, _ r: Any, _ s: Bool, _ t: Error) {
    print("protocols", a, b, c, d, e, f, n.name, o.name, p, q, r, s, t)
}
@inline(never) public func generic<T: CustomStringConvertible, U: Hashable>(_ a: String, _ b: String, _ c: String, _ d: T, _ e: U, _ f: Bool, _ g: Int16, _ h: T, _ u: U) {
    print("generic", a, b, c, d, e, f, g, h, u)
}
@inline(never) public func closures(_ a: String, _ b: String, _ c: Int, _ d: Bool, _ e: (Int) -> Int, _ f: Bool, _ g: @escaping () -> Bool, _ h: UInt32, _ i: Date, _ j: Data, _ k: Bool) {
    print("closures", a, b, c, d, e(4), f, g(), h, i.timeIntervalSince1970, j.count, k)
}
@inline(never) public func many(_ a: Int, _ b: (Int32, Bool, Double), _ c: Range<Int>, _ d: ClosedRange<Double>, _ e: Substring, _ f: ArraySlice<Int>, _ g: Bool, _ h: Duration, _ i: Int8, _ j: inout Bool, _ k: Bool.Type, _ l: Bool) -> (String, Bool) {
    j.toggle()
    print("many", a, b, c, d, e, f, g, h, i, j, l)
    return ("r\(a)", !l)
}
extension CGRect {
    @inline(never) public func method(_ a: String, _ b: String, _ c: String, _ d: Bool, _ e: Bool, _ f: Bool, _ g: Bool) { print("method", self, a, b, c, d, e, f, g) }
}
