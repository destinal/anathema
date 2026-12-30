// difftest: lib=swift_cvw_fields_lib.swift:libcvwfields.dylib xlib=swift_cvw_fields_parts.swift:libcvwparts.dylib flags="-O -parse-as-library -enable-experimental-feature LayoutStringValueWitnesses -enable-experimental-feature LayoutStringValueWitnessesInstantiation -Xfrontend -enable-layout-string-value-witnesses -Xfrontend -enable-layout-string-value-witnesses-instantiation" sdkmin=26
// Compact value witnesses (layout strings), which Apple's own programs are built with: native code destroys or copies a value of
// the program, the Swift runtime does it by the string and calls the witnesses of the fields that have none. Which form such a
// field is in shows neither in its address nor on the stack. Control Center died in the destruction of one.
import Foundation
import cvwfields
import cvwparts

nonisolated(unsafe) var alive = 0
final class Node { let n: Int; init(_ n: Int) { self.n = n; alive += 1 }; deinit { alive -= 1 } }
struct Mixed<A> { var a: A; var t: Node??; var any: Any?? }
enum Which<A> { case one(Mixed<A>), two(Node??), none, other }
enum Tight<A> { case one(Node), two(Node), three(Mixed<A>) }
struct Holder<A> { var n: Node; var m: Mixed<A>; var w: Which<A>; weak var back: Node? }
struct Fixed { var n: Node??; var m: Mixed<Int>; var q: Mixed<Node??> }
struct Boxed { var x: Any; var m: [Mixed<Node??>] }

func say(_ n: Node??) -> String { switch n { case .none: "nil"; case .some(.none): "some(nil)"; case .some(.some(let k)): "\(k.n)" } }
func inner<A>(_ a: A) -> String { // Node?? comes last: a cast to it takes everything
    switch A.self {
    case is Int.Type: "int"
    case is Mixed<Int>.Type: "(" + say(a as! Mixed<Int>) + ")"
    case is Mixed<Node??>.Type: "(" + say(a as! Mixed<Node??>) + ")"
    case is Which<Node??>.Type: "(" + say(a as! Which<Node??>) + ")"
    case is Fixed.Type: "(" + say(a as! Fixed) + ")"
    default: say(a as! Node??)
    }
}
// types of another module of the program: the string has no more than "ask its witnesses" for them
struct Uses { var n: Node; var p: Part<Int>; var q: Whole }
struct Over<A> { var a: A; var p: Part<Node??>; var q: Whole?; var r: Part<A> }
// The same with the value's type word further and further back: a destroy that took the type for a value found one of the type's
// own witnesses there and read its code as an object (Control Center on a MacBook Air, 12-29).
struct Room<A, P> { var a: A; var p: P; var any: Any??; var more: Any?? } // the nil of an Optional of it lies in any: read wrongly, more isn't retained
struct Far<P> { var n: Node; var q: Room<Int, P>? } // an Optional has no string: the runtime asks its witnesses, they ask Room's
func say(_ p: Whole) -> String { "\(partly(p.t)) \(anything(p.any))" }
func say<A>(_ p: Part<A>) -> String { "\(inner(p.a)) \(partly(p.t)) \(anything(p.any))" }
func partly(_ t: Piece??) -> String { switch t { case .none: "nil"; case .some(.none): "some(nil)"; case .some(.some(let k)): "\(k.n)" } }
func anything(_ a: Any??) -> String { switch a { case .none: "nil"; case .some(.none): "some(nil)"; case .some(.some(let x)): "\(type(of: x))" } }
func say(_ f: Fixed) -> String { "\(say(f.n)) \(say(f.m)) \(say(f.q))" }
func say<A>(_ m: Mixed<A>) -> String {
    let any = switch m.any { case .none: "nil"; case .some(.none): "some(nil)"; case .some(.some(let x)): "\(type(of: x))" }
    return "\(inner(m.a)) \(say(m.t)) \(any)"
}
func say<A>(_ w: Which<A>) -> String { switch w { case .one(let m): "one " + say(m); case .two(let n): "two " + say(n); case .none: "none"; case .other: "other" } }

@inline(never) func round<T>(_ name: String, _ make: () -> T, _ show: @escaping (T) -> String) {
    autoreleasepool {
        let s = Slot<T>()
        for _ in 0..<3 { s.put(make()); s.pair(make()) }
        print(name, show(s.first()), show(s.second()))
        let c = Slot<T>()
        c.put(s.first()); c.pair(s.second())
        s.clear()
        print(name, "copy", show(c.first()), show(c.second()))
        c.clear()
    }
    print(name, "alive", alive)
}
@inline(never) func all<A>(_ what: String, _ a: @escaping () -> A) {
    for i in 0..<3 {
        let t: () -> Node?? = { if i == 0 { return Node??.none }; if i == 1 { return Node??.some(.none) }; return Node??.some(.some(Node(i))) }
        let any: () -> Any?? = { if i == 0 { return Any??.some(.none) }; if i == 1 { return Any??.none }; return Any??.some(.some(Node(9))) }
        let m = { Mixed(a: a(), t: t(), any: any()) }
        round("\(what) \(i) mixed", m) { say($0) }
        round("\(what) \(i) one", { Which<A>.one(m()) }) { say($0) }
        round("\(what) \(i) two", { Which<A>.two(t()) }) { say($0) }
        round("\(what) \(i) none", { i == 0 ? Which<A>.none : Which<A>.other }) { say($0) }
        round("\(what) \(i) tight", { () -> Tight<A> in if i == 0 { return .one(Node(1)) }; if i == 1 { return .two(Node(2)) }; return .three(m()) }) { switch $0 { case .one(let n): "one \(n.n)"; case .two(let n): "two \(n.n)"; case .three(let m): say(m) } }
        round("\(what) \(i) tight three", { Tight<A>.three(m()) }) { if case .three(let m) = $0 { say(m) } else { "wrong" } }
        round("\(what) \(i) holder", { Holder(n: Node(5), m: m(), w: .one(m()), back: nil) }) { "\($0.n.n) \(say($0.m)) \(say($0.w)) \($0.back == nil)" }
        let p: () -> Piece?? = { if i == 0 { return Piece??.none }; if i == 1 { return Piece??.some(.none) }; return Piece??.some(.some(Piece(i))) }
        round("\(what) \(i) whole", { Whole(t: p(), any: any()) }) { say($0) }
        round("\(what) \(i) part", { Part(a: a(), t: p(), any: any()) }) { say($0) }
        round("\(what) \(i) uses", { Uses(n: Node(6), p: Part(a: 1, t: p(), any: any()), q: Whole(t: p(), any: any())) }) { "\($0.n.n) \(say($0.p)) \(say($0.q))" }
        round("\(what) \(i) over", { Over(a: a(), p: Part(a: t(), t: p(), any: any()), q: i == 2 ? nil : Whole(t: p(), any: any()), r: Part(a: a(), t: p(), any: any())) }) {
            "\(inner($0.a)) \(say($0.p)) \($0.q.map { say($0) } ?? "no whole") \(say($0.r))" }
        round("\(what) \(i) boxed", { m() as Any }) { "\(type(of: $0))" }
    }
}
@inline(never) func far<P>(_ k: Int, _ p: P) {
    for i in 0..<4 {
        let any: () -> Any?? = { if i == 0 { return Any??.some(.none) }; if i == 1 { return Any??.none }; return Any??.some(.some(Node(9))) }
        let make = { Far(n: Node(8), q: i == 3 ? nil : Room(a: 3, p: p, any: any(), more: Node(7))) }
        let show = { (f: Far<P>) in f.q.map { "\(f.n.n) \($0.a) \(anything($0.any)) \(anything($0.more))" } ?? "no room" }
        round("far \(k) \(i)", make, show)
        autoreleasepool { // the program's own array, in memory that no address tells from native code's
            var row = [make(), make()]
            let same = row
            row.append(make())
            print("far \(k) \(i) row", row.map(show), same.map(show))
            row.removeFirst()
            print("far \(k) \(i) less", row.map(show), same.count)
        }
        print("far \(k) \(i) row alive", alive)
    }
}
@main enum Main {
    static func main() {
        setbuf(stdout, nil)
        let kinds: [() -> Node??] = [{ .none }, { .some(.none) }, { Node(3) }]
        all("int") { 7 }
        for (i, k) in kinds.enumerated() {
            all("node\(i)", k)
            all("mixed int \(i)") { Mixed(a: 4, t: k(), any: Any??.none) }
            all("mixed node \(i)") { Mixed(a: k(), t: Node??.none, any: Any??.none) }
            all("which \(i)") { Which<Node??>.one(Mixed(a: k(), t: k(), any: Any??.none)) }
            all("fixed \(i)") { Fixed(n: k(), m: Mixed(a: 1, t: k(), any: Any??.none), q: Mixed(a: k(), t: k(), any: Any??.none)) }
            for (j, l) in kinds.enumerated() {
                round("fixed \(i)\(j)", { Fixed(n: k(), m: Mixed(a: 1, t: l(), any: .some(.none)), q: Mixed(a: l(), t: k(), any: nil)) }) { say($0) }
                round("array \(i)\(j)", { Boxed(x: Mixed(a: k(), t: l(), any: nil), m: [Mixed(a: l(), t: k(), any: nil), Mixed(a: k(), t: l(), any: 5)]) }) { $0.m.map { say($0) }.joined(separator: "|") }
            }
        }
        far(1, 1); far(2, (1, 1)); far(3, (1, 1, 1)); far(4, (1, 1, 1, 1)); far(5, (1, 1, 1, 1, 1)); far(6, (1, 1, 1, 1, 1, 1)); far(7, (1, 1, 1, 1, 1, 1, 1))
        far(8, (1, 1, 1, 1, 1, 1, 1, 1)); far(9, (1, 1, 1, 1, 1, 1, 1, 1, 1)); far(10, (1, 1, 1, 1, 1, 1, 1, 1, 1, 1)); far(11, (1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1))
        far(12, (1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1)); far(13, (1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1)); far(14, (1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1))
        print("done", alive, pieces)
    }
}
