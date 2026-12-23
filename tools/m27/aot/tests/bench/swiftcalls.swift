// Swift's own ways across the boundary. libswiftCore calls the program's witnesses (==, hash, copy, destroy) for a generic value it holds:
// the layout hooks sit there. "plain" types look the same on arm64 and x86_64, so whatever the hooks cost them is waste.
import Dispatch
import Foundation

final class K { var v = 1 }
struct Plain: Hashable { var a = 1, b = 2 }
struct Text: Hashable { var s = "a string that is too long to be stored inline", n = 3 }
struct Opt: Hashable {   // an empty optional of an optional is another bit pattern on each side
    var k: String??, n = 4
}
struct Big { var a = 1, b = 2, c = 3, d = 4, e = "a string that is too long to be stored inline" }
protocol P { func f(_ x: Int) -> Int }
struct PI: P { var a = 1; @inline(never) func f(_ x: Int) -> Int { x &+ a } }
struct PJ: P { var a = 2; @inline(never) func f(_ x: Int) -> Int { x ^ a } }
nonisolated(unsafe) var ps: [any P] = [PI(), PJ()]
final class Holder { var n = 1; var twice: Int { get { n * 2 } set { n = newValue / 2 } } }

@inline(never) func opaque<T>(_ x: T) -> T { x }
let slices = ProcessInfo.processInfo.environment["BENCH_SLICES"].flatMap { Int($0) } ?? 8
@inline(never) func show(_ name: String, _ n: Int, _ f: (Int) -> Int) {
    if CommandLine.argc > 1, !CommandLine.arguments.dropFirst().contains(where: { $0.hasPrefix("=") ? $0 == "=" + name : name.contains($0) }) { return }
    if ProcessInfo.processInfo.environment["BENCH_OPS"] != nil { return print(name, n) }
    var best = Double.infinity, sum = 0
    for _ in 0..<slices {
        let t = DispatchTime.now().uptimeNanoseconds
        sum = f(n)
        best = min(best, Double(DispatchTime.now().uptimeNanoseconds - t))
    }
    print(name, String(format: "%.3f", best / Double(n)), String(format: "%016x", sum))
}
func equal<T: Hashable>(_ v: T) -> (Int) -> Int {
    let a = opaque(AnyHashable(v)), b = opaque(AnyHashable(v))
    return { n in var s = 0; for _ in 0..<n where a == b { s &+= 1 }; return s }
}
func lookup<T: Hashable>(_ v: T) -> (Int) -> Int {
    let a = opaque(AnyHashable(v)), set: Set<AnyHashable> = [a, 1, "x"]
    return { n in var s = 0; for _ in 0..<n where set.contains(a) { s &+= 1 }; return s }
}
func box<T>(_ v: T) -> (Int) -> Int {
    return { n in
        var s = 0
        for _ in 0..<n { let a: [Any] = opaque([v, v]); s &+= a.count; if a[0] is T { s &+= 1 } }
        return s
    }
}
setvbuf(stdout, nil, _IOLBF, 0)
show("swift.equal-plain", 1 << 15, equal(Plain()))
show("swift.equal-text", 1 << 15, equal(Text()))
show("swift.equal-optional", 1 << 15, equal(Opt(k: .some(nil))))
show("swift.hash-plain", 1 << 14, lookup(Plain()))
show("swift.hash-optional", 1 << 14, lookup(Opt(k: .some(nil))))
show("swift.box-plain", 1 << 14, box(Plain()))
show("swift.box-big", 1 << 14, box(Big()))
show("swift.box-optional", 1 << 14, box(Opt(k: .some(nil))))
show("swift.describe", 1 << 9) { n in var s = 0; for _ in 0..<n { s &+= String(describing: opaque(Opt(k: .some(nil)))).utf8.count }; return s }
show("swift.int-to-string", 1 << 14) { n in var s = 0; for i in 0..<n { s &+= opaque(i).description.utf8.count }; return s }
show("swift.uppercase", 1 << 13) { n in let t = opaque("abcdefghijklmnopqrstuvwxyz"); var s = 0; for _ in 0..<n { s &+= t.uppercased().utf8.count }; return s }
show("swift.protocol", 1 << 18) { n in var s = 0; for i in 0..<n { let p: any P = ps[i & 1]; s = p.f(s) }; return s }
show("swift.keypath", 1 << 14) { n in
    let h = opaque(Holder()), k = opaque(\Holder.twice); var s = 0
    for _ in 0..<n { h[keyPath: k] = 6; s &+= h[keyPath: k] }
    return s
}
let q = DispatchQueue(label: "b")
show("swift.queue-sync", 1 << 14) { n in var s = 0; for i in 0..<n { s &+= q.sync { opaque(i) & 1 } }; return s }
// few waits a task: in a translated program each one that is answered at once leaves something on the stack (8192 in a row end in SIGBUS)
show("swift.await", 1 << 13) { n in
    let done = DispatchSemaphore(value: 0); nonisolated(unsafe) var s = 0
    for _ in 0..<n / 64 {
        Task.detached { for _ in 0..<64 { s &+= await withCheckedContinuation { $0.resume(returning: 1) } }; done.signal() }
        done.wait()
    }
    return s
}
