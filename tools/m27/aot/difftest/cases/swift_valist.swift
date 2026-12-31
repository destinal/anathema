// difftest: flags="-O"
// withVaList is inlined into the program; the class behind it (__VaListBuilder) has other fields on x86_64 than on arm64
import Foundation

func f(_ s: String, _ a: CVarArg...) -> String {
    var b = [CChar](repeating: 0, count: 200)
    let n = withVaList(a) { vsnprintf(&b, 200, s, $0) }
    return "\(n) " + String(cString: b)
}
print(f("plain"))
print(f("%d %s", 7, ("x" as NSString).utf8String!))
print(f("%d %.3f %ld %c %.1e %x %d %d %d %.2f", 1, 2.5, 1 << 40, 65, 1e9, 255, 6, 7, 8, 9.25))
print(f("%f %f %f %f %f %f %f %f %f %f", 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0))
print(withVaList([3, 4.5, "s" as NSString]) { NSString(format: "%ld %.1f %@", arguments: $0) as String })
for i in 0..<20000 where f("%d %d", i, i + 1).isEmpty { print("empty") }  // the objects end one after the other
