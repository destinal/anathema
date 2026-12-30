// difftest: lib=swift_cvw_fields_lib.swift:libcvwfields.dylib flags="-O -parse-as-library -enable-experimental-feature LayoutStringValueWitnesses -enable-experimental-feature LayoutStringValueWitnessesInstantiation -Xfrontend -enable-layout-string-value-witnesses -Xfrontend -enable-layout-string-value-witnesses-instantiation" sdkmin=26
// Compact value witnesses (layout strings), which Apple's own programs are built with: native code destroys or copies a value of
// the program, the Swift runtime does it by the string and calls the witnesses of the fields that have none. Which form such a
// field is in shows neither in its address nor on the stack. Control Center died in the destruction of one.
import Foundation
import swift_cvw_fields_lib

nonisolated(unsafe) var alive = 0
final class Node { let n: Int; init(_ n: Int) { self.n = n; alive += 1 }; deinit { alive -= 1 } }
struct Mixed<A> { var a: A; var t: Node??; var any: Any?? }
enum Which<A> { case one(Mixed<A>), two(Node??), none, other }
enum Tight<A> { case one(Node), two(Node), three(Mixed<A>) }
struct Holder<A> { var n: Node; var m: Mixed<A>; var w: Which<A>; weak var back: Node? }
struct Fixed { var n: Node??; var m: Mixed<Int>; var q: Mixed<Node??> }
struct Boxed { var x: Any; var m: [Mixed<Node??>] }

func say(_ n: Node??) -> String { switch n { case .none: "nil"; case .some(.none): "some(nil)"; case .some(.some(let k)): "\(k.n)" } }
func say<A>(_ m: Mixed<A>) -> String {
    let any = switch m.any { case .none: "nil"; case .some(.none): "some(nil)"; case .some(.some(let x)): "\(type(of: x))" }
    return "\(m.a is Int ? "int" : say(m.a as! Node??)) \(say(m.t)) \(any)"
}
func say<A>(_ w: Which<A>) -> String { switch w { case .one(let m): "one " + say(m); case .two(let n): "two " + say(n); case .none: "none"; case .other: "other" } }

@inline(never) func round<T>(_ name: String, _ make: () -> T, _ show: @escaping (T) -> String) {
    autoreleasepool {
        let s = Slot<T>()
        for _ in 0..<3 { s.put(make()); s.pair(make()) }
        s.read { print(name, show($0)) }
        let c = Slot<T>()
        s.read { c.put($0); c.pair($0) }
        s.clear()
        c.read { print(name, "copy", show($0)) }
        c.clear()
    }
    print(name, "alive", alive)
}
@inline(never) func all<A>(_ what: String, _ a: @escaping () -> A) {
    for i in 0..<3 {
        let t: () -> Node?? = { i == 0 ? .none : i == 1 ? .some(.none) : Node(i) }
        let any: () -> Any?? = { i == 0 ? .some(.none) : i == 1 ? .none : Node(9) }
        let m = { Mixed(a: a(), t: t(), any: any()) }
        round("\(what) \(i) mixed", m) { say($0) }
        round("\(what) \(i) one", { Which<A>.one(m()) }) { say($0) }
        round("\(what) \(i) two", { Which<A>.two(t()) }) { say($0) }
        round("\(what) \(i) none", { i == 0 ? Which<A>.none : .other }) { say($0) }
        round("\(what) \(i) tight", { i == 0 ? Tight<A>.one(Node(1)) : i == 1 ? .two(Node(2)) : .three(m()) }) { switch $0 { case .one(let n): "one \(n.n)"; case .two(let n): "two \(n.n)"; case .three(let m): say(m) } }
        round("\(what) \(i) tight three", { Tight<A>.three(m()) }) { if case .three(let m) = $0 { say(m) } else { "wrong" } }
        round("\(what) \(i) holder", { Holder(n: Node(5), m: m(), w: .one(m()), back: nil) }) { "\($0.n.n) \(say($0.m)) \(say($0.w)) \($0.back == nil)" }
        round("\(what) \(i) boxed", { m() as Any }) { "\(type(of: $0))" }
    }
}
@main enum Main {
    static func main() {
        setbuf(stdout, nil)
        let kinds: [() -> Node??] = [{ .none }, { .some(.none) }, { Node(3) }]
        all("int") { 7 }
        for (i, k) in kinds.enumerated() {
            all("node\(i)", k)
            for (j, l) in kinds.enumerated() {
                round("fixed \(i)\(j)", { Fixed(n: k(), m: Mixed(a: 1, t: l(), any: .some(.none)), q: Mixed(a: l(), t: k(), any: nil)) }) { "\(say($0.n)) \(say($0.m)) \(say($0.q))" }
                round("array \(i)\(j)", { Boxed(x: Mixed(a: k(), t: l(), any: nil), m: [Mixed(a: l(), t: k(), any: nil), Mixed(a: k(), t: l(), any: 5)]) }) { $0.m.map { say($0) }.joined(separator: "|") }
            }
        }
        print("done", alive)
    }
}
