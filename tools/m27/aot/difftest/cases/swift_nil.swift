// difftest: flags="-O -parse-as-library" sdkmin=15
// "No value" of Swift types whose bits differ between arm64 and x86_64, handed to native functions and back.
import Combine
import Foundation

@inline(never) func same<T>(_ v: T) -> T { v }

// Data?: nil is 0xf000000000000000 in the second word on arm64, 0xff00000000000000 on x86_64
func bodies() {
    var r = URLRequest(url: URL(string: "http://localhost/")!)
    r.httpBody = same(Data([1, 2, 3]))
    print("body", r.httpBody.map { $0.count } ?? -1)
    r.httpBody = same(nil)
    print("no body", r.httpBody.map { $0.count } ?? -1, r.httpBody == nil)
    r.httpBody = same(Data(repeating: 7, count: 100))
    print("long body", r.httpBody.map { $0.count } ?? -1)
    print("base64", Data(base64Encoded: same("AQID")).map { $0.count } ?? -1, Data(base64Encoded: same("*")) == nil)
}

// the end of a sequence of Optional objects: nil of a T??, extra inhabitant 1 on arm64, 2 on x86_64
func sequences() async {
    var n = 0, nils = 0
    for await o in [NSNumber(value: 5), nil, NSNumber(value: 7)].publisher.values { if let o { n += o.intValue } else { nils += 1 } }
    print("publisher", n, nils)
    n = 0; nils = 0
    let s = AsyncStream<NSNumber?> { c in c.yield(NSNumber(value: 3)); c.yield(nil); c.yield(NSNumber(value: 4)); c.finish() }
    for await o in s { if let o { n += o.intValue } else { nils += 1 } }
    print("stream", n, nils)
    n = 0; nils = 0
    for await o in s.map({ $0 }) { if let o { n += o.intValue } else { nils += 1 } }
    print("finished stream", n, nils)
    let strings = AsyncStream<String?> { c in c.yield("abc"); c.yield(nil); c.finish() }
    for await o in strings { print("string", o ?? "nil") }
    let datas = AsyncStream<Data?> { c in c.yield(Data([1])); c.yield(nil); c.finish() }
    for await d in datas { print("data", d.map { $0.count } ?? -1) }
    let ints = AsyncStream<Int> { c in c.yield(1); c.finish() }
    for await i in ints { print("int", i) }
}

func boxes() {
    var it = AnyIterator(same([NSNumber(value: 1), nil]).makeIterator())
    var n = 0
    while let o = it.next() { n += o == nil ? 100 : 1 }
    print("any iterator", n)
    n = 0
    for o in AnySequence(same([NSNumber(value: 1), nil, nil])) { n += o == nil ? 100 : 1 }
    print("any sequence", n)
    _ = it.next()
}

@main struct Main {
    static func main() async {
        setvbuf(stdout, nil, _IOLBF, 0)
        bodies()
        boxes()
        await sequences()
        print("done")
    }
}
