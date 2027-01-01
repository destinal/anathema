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


def with_class(name, defined=True):
    """a program with a symbol table: this class, its own or (not defined) another kext's"""
    names = b"\0__ZN%d%s10gMetaClassE\0" % (len(name), name.encode())
    head = struct.pack("<8I", 0xFEEDFACF, 0x1000007, 3, 11, 1, 24, 0, 0) + struct.pack("<6I", 2, 24, 56, 1, 72, len(names))
    return head + struct.pack("<IBBHQ", 1, 0xF if defined else 1, 1 if defined else 0, 0, 0) + names


def linked(kexts):
    blob, infos = b"", []
    for name, version, code in kexts:
        infos.append({"CFBundleIdentifier": "net.summyt.anathema.t", "CFBundleVersion": version, "_PrelinkBundlePath": f"/System/Library/Extensions/{name}.kext"})
        if code is None:
            continue
        infos[-1]["_PrelinkExecutableLoadAddr"] = BASE + len(blob)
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

    def test_the_list_made_while_linking(self):
        self.assertEqual(self.run_check([("AnathemaT", "1.0.14", b"new"), ("AnathemaTrackpad", "1.0", None)]), (1, []))
        self.assertIn("not built now", self.run_check([("AnathemaT", "1.0.14", b"new"), ("AnathemaTrackpad", "1.0", b"x")])[1][0])

    def test_old_version(self):
        self.assertIn("1.0.13", self.run_check([("AnathemaT", "1.0.13", b"new")])[1][0])

    def test_same_version_other_program(self):
        self.assertIn("another program", self.run_check([("AnathemaT", "1.0.14", b"old")])[1][0])

    def test_not_built(self):
        self.assertIn("not built now", self.run_check([("AnathemaT", "1.0.14", b"new")], ())[1][0])

    def test_classes(self):
        self.assertEqual(c.classes(with_class("AnathemaBacklight")), {"AnathemaBacklight"})
        self.assertEqual(c.classes(with_class("IOFramebuffer", False)), set())

    def test_two_kexts_with_the_same_class(self):
        two = [("AnathemaT", "1.0.14", b"new"), ("AnathemaU", "1.0.14", b"new")]
        real, c.classes = c.classes, lambda e: {"AnathemaBacklight"}
        try:
            faults = self.run_check(two, two)[1]
        finally:
            c.classes = real
        self.assertEqual(len(faults), 1)
        self.assertIn("AnathemaBacklight is in AnathemaT too", faults[0])

    def test_none_of_ours(self):
        self.assertIn("no kext of ours", self.run_check([])[1][0])

    def run_shipped(self, in_assets, in_collection, files=("half.tar.gz",)):
        kexts = [{"kext": "AnathemaA", "ship": "always", "beside": ["half.tar.gz"]}, {"kext": "AnathemaR", "ship": "required"},
                 {"kext": "AnathemaC", "ship": "carried"}, {"kext": "AnathemaN", "ship": "no"}]
        with tempfile.TemporaryDirectory() as d:
            for name in in_assets:
                Path(d, name + ".kext/Contents").mkdir(parents=True)
                Path(d, name + ".kext/Contents/Info.plist").write_bytes(b"")
            for f in files:
                Path(d, f).write_bytes(b"")
            return c.shipped(linked([(n, "1", b"x") for n in in_collection]), kexts, Path(d))

    def test_all_that_ships(self):
        self.assertEqual(self.run_shipped("AnathemaA AnathemaR".split(), "AnathemaA AnathemaR".split()), [])
        self.assertEqual(self.run_shipped("AnathemaA AnathemaR AnathemaC".split(), "AnathemaA AnathemaR AnathemaC".split()), [])

    def test_a_kext_that_ships_and_is_nowhere(self):
        """rounds w and x: AnathemaHSW"""
        f = self.run_shipped(["AnathemaR"], ["AnathemaR"], ())
        self.assertEqual([x.split(": ", 1)[1].split(",")[0] for x in f], ["ships (always)", "ships (always)", "half.tar.gz is not in the assets"])

    def test_in_the_assets_and_not_linked(self):
        self.assertEqual(self.run_shipped("AnathemaA AnathemaR".split(), ["AnathemaR"]), ["AnathemaA: ships (always), but is not in the collection"])
        self.assertEqual(self.run_shipped("AnathemaA AnathemaR AnathemaC".split(), "AnathemaA AnathemaR".split()), ["AnathemaC: ships (carried), but is not in the collection"])

    def test_without_the_file_beside_it(self):
        self.assertIn("half.tar.gz", self.run_shipped("AnathemaA AnathemaR".split(), "AnathemaA AnathemaR".split(), ())[0])

    def test_one_that_must_not_ship(self):
        self.assertIn("must not ship", self.run_shipped("AnathemaA AnathemaR".split(), "AnathemaA AnathemaN AnathemaR".split())[0])
        self.assertIn("not in data/kexts.json", self.run_shipped("AnathemaA AnathemaR".split(), "AnathemaA AnathemaR AnathemaX".split())[0])


if __name__ == "__main__":
    unittest.main()
