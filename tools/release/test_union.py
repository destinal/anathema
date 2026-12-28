# two released caches that differ (0.1.3 and 0.1.4) get one patch, and it makes either of them the new one
import ast, os, unittest
src = open(os.path.join(os.path.dirname(__file__), "started-set.py")).read()
ns = {}
exec(compile(ast.Module([n for n in ast.parse(src).body if getattr(n, "name", "") == "union"], []), "started-set.py", "exec"), ns)


class Union(unittest.TestCase):
    def test_every_old_becomes_new(self):
        new = bytes(range(20))
        a, b = bytearray(new), bytearray(new)
        a[2] = a[3] = 99
        b[3], b[10] = 98, 97
        runs = lambda x: [{"at": i, "new": new[i:i + 1].hex()} for i in range(20) if x[i] != new[i]]
        patch = ns["union"]([runs(a), runs(b)])
        for old in (a, b, bytearray(new)):
            got = bytearray(old)
            for r in patch:
                v = bytes.fromhex(r["new"]); got[r["at"]:r["at"] + len(v)] = v
            self.assertEqual(bytes(got), new)


if __name__ == "__main__": unittest.main()
