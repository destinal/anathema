// The program's witnesses called by native code (libSee), with values that the two layouts write differently. Prints the same
// natively on arm64 (`doors`) and translated (`doors x86`, where a value is converted before native code gets it).
import Foundation
import See
import SwiftUI
final class K { var v = 7 }
final class Box<T> { var x: T; init(_ x: T) { self.x = x } }
struct Row: Equatable, Identifiable, Hashable {
    var t: [Int]??
    var n: Int
    init(t: [Int]??, n: Int) { self.t = t; self.n = n }
    static func == (a: Row, b: Row) -> Bool { a.id == b.id && a.n == b.n }
    func hash(into h: inout Hasher) { h.combine(id); h.combine(n) }
    var id: Which { switch t { case .none: .none; case .some(.none): .inner(nil); case .some(.some(let k)): k.count == 3 ? .inner(k) : .odd } }
}
enum Which: Hashable { case inner([Int]??), none, odd
    static func == (a: Which, b: Which) -> Bool { switch (a, b) { case (.none, .none), (.odd, .odd): true; case (.inner(let x), .inner(let y)): x == y; default: false } }
    func hash(into h: inout Hasher) { switch self { case .none: h.combine(0); case .odd: h.combine(1); case .inner(let k): h.combine(k == nil ? 2 : k! == nil ? 3 : 4) } }
}
struct Watch { weak var k: K?; var t: [Int]?? }
enum Pick { case one([Int]??), two(Row), three(Watch), four, five }
// not a class of the program: its witnesses follow the arm64 rule already (link.rs ARM_RULE_VWT)
let x86 = CommandLine.arguments.count > 1, w = K(), k = [1, 2, 3].map { $0 + min(CommandLine.arguments.count, 0) }
setbuf(stdout, nil)
swl_test_quiet()
if x86 { swl_test_live(1) }
@inline(never) func give<T>(_ v: T, _ f: (UnsafeRawPointer) -> Void) {
    let p = UnsafeMutablePointer<T>.allocate(capacity: 1)
    p.initialize(to: v)
    var r: Int32 = 0, why: Int32 = 0
    if x86 { swl_test_convert(unsafeBitCast(T.self as Any.Type, to: UnsafeRawPointer.self), p, 0, 1, &r, &why) }
    if r == 2 { print("refused", T.self, why) }
    f(p)
}
func plain(_ s: String) -> String { s.replacingOccurrences(of: "0x[0-9a-f]+", with: "0x", options: .regularExpression).replacingOccurrences(of: "\n", with: "|") }
let rows = [Row(t: nil, n: 1), Row(t: .some(nil), n: 1), Row(t: k, n: 1)]
for (i, a) in rows.enumerated() {
    give(a) { p in
        print("row", i, plain(idNative(p, Row.self)), plain(lastNative(p, Row.self)))
        for b in rows { give(b) { q in print("==", equalNative(p, q, Row.self), terminator: " ") } }
        print()
    }
}
@inline(never) func see<T>(_ v: T) { give(v) { p in print(plain(seeNative(p, T.self)), plain(lastNative(p, T.self))) } }
see(Pick.one(nil)); see(Pick.one(.some(nil))); see(Pick.one(k)); see(Pick.two(rows[1])); see(Pick.four); see(Pick.five)
see(Pick.three(Watch(k: w, t: .some(nil)))); see(Pick?.none); see(Pick??.some(nil)); see([Row??.none, .some(nil), rows[1]][1])
see(Box(5) as Box<Int>??); see(Box<Int>??.some(nil)); see(Box<Int>??.none)
// generic program classes read by the runtime's generic code without any conversion: stage 1's redirection of their witnesses
@inline(never) func plainNative<T>(_ v: T) { withUnsafePointer(to: v) { print(plain(seeNative($0, T.self))) } }
struct VB { var b: Box<Int> }
plainNative(Box<Int>??.some(nil)); plainNative(Box<Int>??.none); plainNative(VB??.some(nil))
// native SwiftUI keeps the program's closures and values and hands them back
final class Store { var v: [Int]?? = nil }
let store = Store()
@inline(never) func bind() -> Binding<[Int]??> { Binding(get: { store.v }, set: { store.v = $0 }) }
for v in [[Int]??.none, .some(nil), k] { let b = bind(); b.wrappedValue = v; print("binding", b.wrappedValue as Any, store.v as Any) }
@inline(never) func state<T>(_ v: T) -> T { State(wrappedValue: v).wrappedValue }
print("state", state([Int]??.none) as Any, state([Int]??.some(nil)) as Any, state(rows[1]))
struct Leaf: View { var t: Text??; var body: some View { if let t { t } else { Text("none") } } }
for v in [Text??.none, .some(nil), Text("x")] { _ = AnyView(v); _ = AnyView(Leaf(t: v)) }
print("views made")
