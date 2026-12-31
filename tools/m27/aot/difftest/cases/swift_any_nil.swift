// difftest: lib=swift_any_nil_lib.swift:libAnyNil.dylib flags="-O -parse-as-library" sdkmin=15
// The nil of Any??, (any P)??, AnyObject?? and closures, alone, in arrays, enums, structs and class fields, through native generic code.
import Foundation
import AnyNil

nonisolated(unsafe) var alive = 0
final class Node: P { let id: Int; init(_ n: Int) { id = n; alive += 1 }; deinit { alive -= 1 } }
struct Wide: P { var a = Node(1), b = 2, c = 3, d = 4; var id: Int { a.id + b } }
struct Has { var any: Any??; var p: (any P)??; var n: Int }
enum Picks { case a(Any??), b, c }
final class Keeper { lazy var p: (any P)? = Node(4); var any: Any??; var f: (() -> Int)??; init(_ a: Any??, _ f: (() -> Int)??) { any = a; self.f = f } }

func say<W>(_ v: W??, _ f: (W) -> String) -> String { switch v { case .none: "nil"; case .some(.none): "inner"; case .some(.some(let x)): f(x) } }
func one(_ x: Any) -> String { x is Node ? "node" : "\(x)" }
func any2(_ i: Int) -> Any?? { i == 0 ? Any??.none : i == 1 ? Any??.some(.none) : i == 2 ? Any??.some(.some(7)) : Any??.some(.some(Node(3))) }
func p2(_ i: Int) -> (any P)?? { i == 0 ? (any P)??.none : i == 1 ? (any P)??.some(.none) : i == 2 ? (any P)??.some(.some(Wide())) : (any P)??.some(.some(Node(3))) }
func o2(_ i: Int) -> AnyObject?? { i == 0 ? AnyObject??.none : i == 1 ? AnyObject??.some(.none) : AnyObject??.some(.some(Node(3))) }
func f2(_ i: Int) -> (() -> Int)?? { i == 0 ? (() -> Int)??.none : i == 1 ? (() -> Int)??.some(.none) : (() -> Int)??.some(.some({ i })) }
func s(_ v: Any??) -> String { say(v, one) }
func s(_ v: (any P)??) -> String { say(v) { "\($0.id)" } }
func s(_ v: Has) -> String { "\(s(v.any))/\(s(v.p))/\(v.n)" }
func s(_ v: Picks) -> String { switch v { case .a(let a): "a " + s(a); case .b: "b"; case .c: "c" } }

// Still wrong (KNOWN-ISSUES E11), only with OPEN=1 in the environment: a function that spells the type in its name; a struct or enum
// that holds an Any??, lent to a closure of the program or returned by a take.
let withOpen = getenv("OPEN") != nil
func isOpen(_ s: String) -> Bool {
    s.hasPrefix("named 0") || (s.hasPrefix("has") || s.hasPrefix("enum")) && (s.hasSuffix(" maps") || s.hasSuffix("tuple") || s.hasSuffix("cell"))
}
nonisolated(unsafe) var only = -1, step = 0
@inline(never) func go(_ name: String, _ f: () -> String) { // each step in a process of its own: one that dies doesn't hide the next
    defer { step += 1 }
    if !withOpen && isOpen(name) { return }
    if only >= 0 { if only == step { let r = autoreleasepool(invoking: f); print(name, r, "alive", alive); exit(0) }; return }
    var pid: pid_t = 0, st: Int32 = 0
    var argv: [UnsafeMutablePointer<CChar>?] = [strdup(CommandLine.arguments[0]), strdup("\(step)"), nil]
    if posix_spawn(&pid, CommandLine.arguments[0], nil, nil, &argv, environ) != 0 { print(name, "no start"); return }
    waitpid(pid, &st, 0)
    if st != 0 { print(name, "died", st & 127) }
}
@inline(never) func all<T>(_ t: String, _ make: @escaping (Int) -> T, _ show: @escaping (T) -> String) {
    for i in 0..<4 {
        go("\(t) \(i) echo") { show(echo(make(i))) }
        go("\(t) \(i) array") { let a = [make(i), make(3 - i)]; let b = echo(a); return b.map(show).joined(separator: ",") }
        go("\(t) \(i) fill") { fill(3) { make(i) }.map(show).joined(separator: ",") }
        go("\(t) \(i) maps") { maps([make(i), make(3 - i)]) { show($0) }.joined(separator: ",") }
        go("\(t) \(i) mapsto") { maps([i, 3 - i]) { make($0) }.map(show).joined(separator: ",") }
        go("\(t) \(i) lend") { lend(make(i), show) }
        go("\(t) \(i) wrap") { "\(wrap(make(i), true).map(show) ?? "none") \(wrap(make(i), false).map(show) ?? "none")" }
        go("\(t) \(i) isnil") { "\(isNil(make(i))) \(isNil(T?.none))" }
        go("\(t) \(i) tuple") { let r = swapped((make(i), make(3 - i))); return show(r.0) + "," + show(r.1) }
        go("\(t) \(i) cell") {
            let c = Cell(make(i)); let a = show(c.get()); c.set(make(3 - i)); let b = show(c.get()); var x = make(i); c.put(&x)
            return "\(a) \(b) \(show(x)) \(show(c.get())) \(c.back().map(show) ?? "none") \(c.back().map(show) ?? "none")"
        }
        go("\(t) \(i) dict") { let d = echo(["k": make(i)]); return "\(d["k"].map(show) ?? "none") \(d["l"].map(show) ?? "none")" }
    }
}
@main enum Main {
    static func main() {
        setvbuf(stdout, nil, _IOLBF, 0)
        if CommandLine.arguments.count > 1 { only = Int(CommandLine.arguments[1])! }
        all("any1", { any2($0) ?? nil }) { (v: Any?) in v.map(one) ?? "nil" }
        all("any2", any2) { s($0) }
        all("p1", { p2($0) ?? nil }) { (v: (any P)?) in v.map { "\($0.id)" } ?? "nil" }
        all("p2", p2) { s($0) }
        all("obj2", o2) { say($0) { $0 is Node ? "node" : "?" } }
        all("fun2", f2) { say($0) { "\($0())" } }
        all("pair", { ($0, any2($0)) }) { "\($0.0) \(s($0.1))" }
        all("list", { [any2($0), any2(1)] }) { $0.map { s($0) }.joined(separator: "+") }
        all("has", { Has(any: any2($0), p: p2(3 - $0), n: $0) }) { s($0) }
        all("enum", { $0 == 0 ? Picks.b : $0 == 1 ? .c : .a(any2($0 - 2)) }) { s($0) }
        all("enum?", { $0 == 0 ? Picks?.none : $0 == 1 ? .c : .a(any2($0 - 2)) }) { $0.map { s($0) } ?? "nil" }
        all("class", { Keeper(any2($0), f2($0)) }) { "\(s($0.any)) \(say($0.f) { "\($0())" })" }
        for i in 0..<4 {
            go("named \(i) any") { seeAny2(i == 3 ? 5 : any2(i)) }
            go("named \(i) p") { seeP2(p2(i)) }
            go("named \(i) give") { s(giveAny2(i)) }
        }
    }
}
