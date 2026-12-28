#!/usr/bin/env python3
"""python3 tools/release/test_check_kexts.py: check-kexts.py passes a collection of the kexts just built and stops at each other one."""
import importlib.util, os, plistlib, struct, tempfile, unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("check_kexts", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check-kexts.py"))
c = importlib.util.module_from_spec(spec)
spec.loader.exec_module(c)
BASE = 0xFFFFFF8002000000


def macho(code, bundle_id="net.summyt.anathema.t", moved=0):
    """one segment: header, code, a relocated word, kmod_info (moved = as linked)"""
    body = bytearray(4096)
    body[512:512 + len(code)] = code
    struct.pack_into("<Q", body, 1024, 0x100 + moved)
    struct.pack_into("<Qii64s", body, 2048, moved, 1, -1, bundle_id.encode())
    seg = struct.pack("<II16s4Q4I", 0x19, 72, b"__TEXT", 0, 4096, 0, 4096, 7, 7, 0, 0)
    dys = struct.pack("<20I", 0xB, 80, *[0] * 14, 0, 0, 4096, 1)
    body[:32 + 152] = struct.pack("<8I", 0xFEEDFACF, 0x1000007, 3, 11, 2, 152, moved & 0xFF, 0) + seg + dys
    return bytes(body) + struct.pack("<iI", 1024, 3 << 25)


def linked(kexts):
    blob, infos = b"", []
    for name, version, code in kexts:
        infos.append({"CFBundleIdentifier": "net.summyt.anathema.t", "CFBundleVersion": version, "_PrelinkExecutableLoadAddr": BASE + len(blob),
                      "_PrelinkBundlePath": f"/System/Library/Extensions/{name}.kext"})
        blob += macho(code, moved=0x5000)[:4096]
    p = plistlib.dumps({"_PrelinkInfoDictionary": infos})
    return b"ANAXKC\0\0" + struct.pack("<7Q", BASE, len(blob), len(blob), len(p), 0, 0, len(blob) + len(p)) + blob + p


class T(unittest.TestCase):
    def run_check(self, kexts, built=(("AnathemaT", "1.0.14", b"new"),)):
        with tempfile.TemporaryDirectory() as d:
            for name, version, code in built:
                k = Path(d, name + ".kext/Contents")
                (k / "MacOS").mkdir(parents=True)
                (k / "Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier": "net.summyt.anathema.t", "CFBundleVersion": version, "CFBundleExecutable": name}))
                (k / "MacOS" / name).write_bytes(macho(code))
            return c.check(linked(kexts), [d])

    def test_the_one_just_built(self):
        self.assertEqual(self.run_check([("AnathemaT", "1.0.14", b"new")]), (1, []))

    def test_old_version(self):
        self.assertIn("1.0.13", self.run_check([("AnathemaT", "1.0.13", b"new")])[1][0])

    def test_same_version_other_program(self):
        self.assertIn("another program", self.run_check([("AnathemaT", "1.0.14", b"old")])[1][0])

    def test_not_built(self):
        self.assertIn("not built now", self.run_check([("AnathemaT", "1.0.14", b"new")], ())[1][0])

    def test_none_of_ours(self):
        self.assertIn("no kext of ours", self.run_check([])[1][0])


if __name__ == "__main__":
    unittest.main()
