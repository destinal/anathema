// difftest: flags="-O -parse-as-library" sdkmin=15 xlib=swift_witness_getter_lib.swift:libFeeds.dylib
// A getter that is a protocol's witness too, called by another program of ours as a getter: where a witness has its table, the
// register holds what the caller left there (a word of a string: Freeform's Shapes button died of it).
import Feeds
import Foundation

@inline(never) func left(_ a: UInt64, _ b: UInt64) -> (UInt64, UInt64) { (a &+ UInt64(CommandLine.argc) &- 1, b &+ UInt64(CommandLine.argc) &- 1) }
@inline(never) func short(_ i: Int) -> String { ["text", "shapes", "library"][i % 3] }
@_semantics("optimize.sil.specialize.generic.never") @inline(never) func ids<T: Identifiable>(_ a: [T]) -> [T.ID] { a.map(\.id) }
@_semantics("optimize.sil.specialize.generic.never") @inline(never) func id<T: Identifiable>(_ a: T) -> T.ID { a.id }

@main struct Main {
    static func main() {
        let feeds = (0..<4).map { Feed(UInt8($0), short($0)) }, crates = (0..<4).map { Crate(UInt8($0), short($0)) }
        for (n, f) in feeds.enumerated() { let s = short(n); let u = f.id; print(s, u, f.tag, f.items) }
        for (n, c) in crates.enumerated() { let s = short(n); let u = c.id; print(s, u, c.v) }
        // not canonical; canonical and aligned, but nothing is there; nil
        for w: UInt64 in [0xe800000000000000, 0x8000000000000000, 0x7ffffffffff8, 0x600000000000, 0x123456789ab8, 8, 0] {
            let (a, b) = left(w, w); let u = feeds[1].id; print(a, b, u)
            let (p, q) = left(w, w); let v = crates[1].id; print(p, q, v)
            nothing(p, q, p); print(none(p, q))
        }
        // a type, but not one that function is a witness of; then those it is one of
        for t in [Feed.self, Int.self, Only.self, Sole<String>.self] as [Any.Type] {
            let w = UInt64(UInt(bitPattern: unsafeBitCast(t, to: UnsafeRawPointer.self)))
            var v = w; withUnsafeMutablePointer(to: &v) { let a = UInt64(UInt(bitPattern: $0)); nothing(a, w, w); print(none(a, w)) }
            print(v == w)
        }
        print(String(describing: Only.one as Any), String(describing: Sole<Int>.one as Any), [Only.one: 1][.one]!)
        for _ in 0..<3 { print(ids(feeds), ids(crates), id(feeds[2]), id(crates[3])) }
    }
}
