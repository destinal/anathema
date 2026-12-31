// libflags: -enable-library-evolution -parse-as-library
// The framework of swift_witness_getter.swift: the getter of `id` and the witness of Identifiable.id are the same code here,
// and the linker keeps one of them (lld only with --icf=all; without that the case passes on a faulty translator too). `none` and `nothing` are the witnesses of Only and Sole that tell the case and that set it.
import Foundation
public struct Feed: Identifiable {
    public let id: UUID
    public let tag: String
    public let items: [Int]
    public init(_ n: UInt8, _ tag: String) { id = UUID(uuid: (n, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15)); self.tag = tag; items = [Int(n)] }
}
public struct Crate<T>: Identifiable {  // its witness table is made at run time
    public let id: UUID
    public let v: T
    public init(_ n: UInt8, _ v: T) { id = UUID(uuid: (n, 9, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15)); self.v = v }
}
public enum Only: Hashable { case one }
public enum Sole<T> { case one }  // its metadata is made at run time
@inline(never) public func none(_ a: UInt64, _ b: UInt64) -> Int32 { 0 }
@inline(never) public func nothing(_ a: UInt64, _ b: UInt64, _ c: UInt64) {}
