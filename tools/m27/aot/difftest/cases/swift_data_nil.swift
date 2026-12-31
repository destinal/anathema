// difftest: flags="-O" sdkmin=14
// The nil of a Data? is 0xf000000000000000 on arm64 and 0xff00000000000000 on x86_64. Native generic code reads and writes it in the
// program's memory by asking Data's witnesses (`swift build` took a missing cache entry for an empty one).
import Foundation

@inline(never) func hide<T>(_ x: T) -> T { x }
@inline(never) func make(_ n: Int) -> Data? { n < 0 ? nil : Data(repeating: 7, count: n) }
@inline(never) func make2(_ n: Int) -> Data?? { n == -2 ? .some(nil) : n < 0 ? nil : make(n) }
struct Row { var name: String; var data: Data?; var more: Data?? }
final class Box<T> { var value: T?; init(_ v: T?) { value = v } }

func text(_ d: Data?) -> String { d == nil ? "nil" : "\(d!.count)" }
func text2(_ d: Data??) -> String { switch d { case .none: "none"; case .some(.none): "some none"; case .some(.some(let v)): "\(v.count)" } }

for n in [-2, -1, 0, 3, 40] {
    let d = make(n), dd = make2(n)
    print(n, text(d), String(describing: d), d.map { $0.count } ?? -1, d?.first ?? 0)
    print(" ", text2(dd), String(describing: dd), String(reflecting: dd))
    print(" ", [d, nil, Data()].compactMap { $0 }.count, [dd, nil, .some(nil)].map(text2))
    let row = Row(name: "r", data: d, more: dd)
    print(" ", row, Mirror(reflecting: row).children.map { "\($0.value)" })
    let any: Any = d as Any
    print(" ", any is Data, (any as? Data)?.count ?? -1, String(describing: any))
    print(" ", text(Box(d).value), String(describing: Box(d).value), text2(Box(d).value))
}
var table = ["a": Data(), "b": Data([1, 2])]
for k in ["a", "b", "c"] { let v = hide(table)[k]; print(k, text(v), String(describing: v), text(table.updateValue(Data([9]), forKey: k)), text(table.removeValue(forKey: k))) }
var held: [String: Data?] = ["n": nil, "e": Data()]
for k in ["n", "e", "x"] { let v = held[k]; print(k, text2(v), String(describing: v)) }
held["n"] = nil
print(held.count, text2(held["n"]))
let seq = AnySequence([make(1), make(-1), make(0)])
for v in seq { print(text(v)) }
var it = AnyIterator([Data([1]), Data()].makeIterator())
print(text(it.next()), text(it.next()), text(it.next()))
print(text([Data]().first), text([Data]().last), text([Data([3])].popLastOr()), text2([make(-1)].first), text2([Data?]().first))
extension Array { func popLastOr() -> Element? { var c = self; return c.popLast() } }
func later(_ n: Int) async -> Data? { await Task.yield(); return make(n) }
for n in [-1, 0, 5] { let t = Task { await later(n) }; let v = await t.value; print(text(v), String(describing: v)) }
await withTaskGroup(of: Data?.self) { g in
    g.addTask { make(-1) }
    while let v = await g.next() { print("group", text(v)) }
}
for await v in AsyncStream<Data?>(unfolding: { nil }) { print("never", text(v)) }
let r = await withCheckedContinuation { (c: CheckedContinuation<Data?, Never>) in c.resume(returning: make(-1)) }
print(text(r))
