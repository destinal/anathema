// libflags: -enable-library-evolution -enable-experimental-feature LayoutStringValueWitnesses -enable-experimental-feature LayoutStringValueWitnessesInstantiation -Xfrontend -enable-layout-string-value-witnesses -Xfrontend -enable-layout-string-value-witnesses-instantiation
// A module of the program whose types' layouts its users don't know (library evolution), translated too.
nonisolated(unsafe) public var pieces = 0
public final class Piece { public let n: Int; public init(_ n: Int) { self.n = n; pieces += 1 }; deinit { pieces -= 1 } }
public struct Whole { public var t: Piece??; public var any: Any??; public init(t: Piece??, any: Any??) { self.t = t; self.any = any } }
public struct Part<A> { public var a: A; public var t: Piece??; public var any: Any??; public init(a: A, t: Piece??, any: Any??) { self.a = a; self.t = t; self.any = any } }
