#!/usr/bin/python3 -I
"""compare.py must see each kind of damage: ./test_compare.py"""
import json, struct, subprocess, sys, tempfile, unittest, zlib
from pathlib import Path

sys.dont_write_bytecode = True   # nothing beside the scripts
HERE = Path(__file__).resolve().parent
GOOD = {"rel": "usr/bin/x", "exit": 0, "message": None, "warnings": [], "unsupported": {}, "traps": 0, "resolved_indirect": 5, "indirect_sites": 7,
        "functions": 2, "code_bytes": 96, "cpu": 1.0, "peak_mb": 50, "imports": ["_a", "_b"], "lift_hash": "1", "c_text_hash": None,
        "runtime_calls": {"_aot_icall": 7}, "parts": {"entry stubs": "1"}, "bridge_hashes": {"_a": "1", "_b": "2"}, "typed": ["1000"]}


class Compare(unittest.TestCase):
    def compare(self, funcs=((0x1000, 48, b"a" * 8), (0x1030, 48, b"b" * 8)), fmt=2, exports=None, **changed):
        with tempfile.TemporaryDirectory() as t:
            for n, rec, fs, f in (("a", GOOD, ((0x1000, 48, b"a" * 8), (0x1030, 48, b"b" * 8)), 2), ("b", GOOD | changed, funcs, fmt)):
                d = Path(t) / n
                (d / "funcs").mkdir(parents=True)
                (d / "run.json").write_text(json.dumps({"format": f, "rt": {}}))
                (d / "results.jsonl").write_text(json.dumps(rec) + "\n")
                (d / "funcs" / "usr_bin_x").write_bytes(zlib.compress(b"".join(struct.pack("<QI8s", *x) for x in fs)))
            cmd = [sys.executable, "-I", "-B", str(HERE / "compare.py"), f"{t}/a", f"{t}/b"]
            if exports:
                (Path(t) / "e").write_text("\n".join(exports) + "\n")
                cmd += ["--exports", f"{t}/e"]
            r = subprocess.run(cmd, capture_output=True, text=True)
            return r.returncode, r.stdout + r.stderr

    def test_same(self):
        rc, out = self.compare()
        self.assertEqual(rc, 0, out)
        self.assertIn("CHANGED: 0 of 1", out)

    def test_failure(self):
        rc, out = self.compare(exit=3, message="no such bridge")
        self.assertEqual(rc, 1, out)
        self.assertRegex(out, r"NEW FAILURES: 1\n  usr/bin/x: no such bridge")

    def test_trap_the_report_does_not_mention(self):
        rc, out = self.compare(traps=1, runtime_calls={"_aot_icall": 7, "_aot_unsup": 1}, lift_hash="2")
        self.assertEqual(rc, 1, out)
        self.assertIn("NEW TRAPS", out)

    def test_missing_import(self):
        rc, out = self.compare(imports=["_a", "_b", "_c"], exports=["_a", "_b"])
        self.assertEqual(rc, 1, out)
        self.assertIn("NEW MISSING IMPORTS", out)
        self.assertEqual(self.compare(imports=["_a", "_b", "_c"], exports=["_a", "_b", "_c"])[0], 0)

    def test_changes_by_cause(self):
        rc, out = self.compare(funcs=((0x1000, 48, b"a" * 8), (0x1030, 48, b"c" * 8)), lift_hash="2", bridge_hashes={"_a": "1", "_b": "3"}, typed=["1000", "1030"])
        self.assertEqual(rc, 0, out)
        for s in ("CHANGED: 1 of 1 programs; 1 in lifted code (1 functions)", "bridge changed: _b", "usr/bin/x: +1 -0"):
            self.assertIn(s, out)

    def test_other_format(self):
        self.assertNotEqual(self.compare(fmt=1)[0], 0)


if __name__ == "__main__":
    unittest.main()
