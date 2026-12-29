"""python3 tools/m27/gui/image/test_firmware_file.py"""
import importlib.util
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("firmware_file", os.path.join(HERE, "firmware-file.py"))
ff = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ff)


def row(path, data, **more):
    return {"path": path, "file": path, "sha256": ff.sha(data), "size": len(data), **more}


class File(unittest.TestCase):
    def test_what_goes_in(self):
        with open(ff.LIST) as f:
            v = json.load(f)
        rows, texts = ff.items(v)
        paths = [ff.name(r) for r in rows]
        on = {f for c in v["cards"] if c.get("on") is not False for f in c["files"]}
        self.assertEqual({r["file"] for r in rows if r.get("package")}, {"gsp_ga10x.bin", "ucodes_ga10x.bin"}, "NVIDIA's for the cards that are on")
        self.assertEqual({r["file"] for r in rows if r in v["files"]} - on, set())
        self.assertIn("NVIDIA-Driver-License.txt", paths)
        self.assertEqual({t["sha256"] for t in texts}, {r["sha256"] for r in rows if ff.name(r).startswith(("LICENSES/", "NVIDIA-")) or "otice" in ff.name(r)})
        for c in v["cards"]:
            c.pop("on", None)
        self.assertEqual({r["file"] for r in ff.items(v)[0] if r.get("package")}, {f["file"] for f in v["files"] if f.get("package")}, "a card switched on brings its files")
        self.assertEqual(len(rows), len({r["sha256"] for r in rows}))

    def test_from_an_earlier_file_without_a_network_and_the_texts(self):
        blobs = {"WHENCE": b"whence", "LICENSES/L": b"the words", "a/Notice.txt": b"notice", "a/x.bin": b"x" * 5000}
        v = {
            "tag": "1", "sources": [], "whence": row("WHENCE", blobs["WHENCE"]),
            "licences": [row("LICENSES/L", blobs["LICENSES/L"], notices=[row("a/Notice.txt", blobs["a/Notice.txt"])])],
            "files": [row("a/x.bin", blobs["a/x.bin"]), row("off.bin", b"off")],
            "cards": [{"files": ["a/x.bin"]}, {"files": ["off.bin"], "on": False}],
        }
        with tempfile.TemporaryDirectory() as d:
            lst, have, out, texts = (os.path.join(d, n) for n in ("list", "have", "out", "texts"))
            with open(lst, "w") as f:
                json.dump(v, f)
            ff.write(have, ff.build(list(blobs.values())))
            subprocess.run([sys.executable, os.path.join(HERE, "firmware-file.py"), out, "--list", lst, "--have", have, "--texts", texts], check=True, stdout=subprocess.DEVNULL)
            self.assertEqual(set(ff.read_have(out).values()), set(blobs.values()))
            self.assertEqual(sorted(os.listdir(texts)), ["macos-L", "macos-a-Notice.txt"])
            with open(out + ".txt", "rb") as f:
                text = f.read()
            self.assertIn(b"the words", text)
            self.assertIn(b"notice", text)
            # a byte changed in the earlier file: not taken, and there is nowhere else to get it
            with open(have, "r+b") as f:
                f.seek(-1 - (-len(blobs["a/x.bin"]) % ff.ALIGN), 2)
                f.write(b"y")
            r = subprocess.run([sys.executable, os.path.join(HERE, "firmware-file.py"), out + "2", "--list", lst, "--have", have], capture_output=True)
            self.assertNotEqual(r.returncode, 0)
            self.assertFalse(os.path.exists(out + "2"))

    def test_a_makers_package(self):
        """Out of the package come the pinned bytes and nothing else, or no file at all."""
        def run(words, gsp):
            tar = io.BytesIO()
            with tarfile.open(fileobj=tar, mode="w") as t:
                for name, data in (("LICENSE", words), ("firmware/g.bin", gsp), ("firmware/other.bin", b"other")):
                    i = tarfile.TarInfo("./" + name)
                    i.size = len(data)
                    t.addfile(i, io.BytesIO(data))
            return b"#!/bin/sh\n" + subprocess.run(["zstd", "-qc"], input=tar.getvalue(), capture_output=True, check=True).stdout

        with open(os.path.join(ff.DATA, "NVIDIA-Driver-License.txt"), "rb") as f:
            words = f.read()
        gsp = os.urandom(300_000)
        with tempfile.TemporaryDirectory() as d:
            at = lambda n: os.path.join(d, n)

            def make(package, *more, served=True):
                ff.write(at("p.run"), package)
                v = {
                    "tag": "1", "sources": [], "whence": row("WHENCE", b"whence"),
                    "licences": [{"name": "NVIDIA-Driver-License.txt", "embedded": True, "sha256": ff.sha(words)}],
                    "packages": [{"name": "p", "file": "p.run", "payload": 10, "size": len(package), "sha256": ff.sha(package), "sources": ["file://" + at("p.run")] if served else []}],
                    "files": [{"file": "g.bin", "package": "p", "member": "firmware/g.bin", "size": len(gsp), "sha256": ff.sha(gsp), "licence": "NVIDIA-Driver-License.txt"}],
                    "cards": [{"files": ["g.bin"]}],
                }
                with open(at("list"), "w") as f:
                    json.dump(v, f)
                ff.write(at("have"), ff.build([b"whence"]))
                if os.path.exists(at("out")):
                    os.remove(at("out"))
                r = subprocess.run([sys.executable, os.path.join(HERE, "firmware-file.py"), at("out"), "--list", at("list"), "--have", at("have"), *more], capture_output=True)
                self.assertFalse(os.path.exists(at("out.package")), "the package is deleted")
                self.assertEqual(r.returncode == 0, os.path.exists(at("out")), r.stderr)
                return r.returncode == 0

            good = run(words, gsp)
            for more in ([], ["--package", at("p.run")]):
                self.assertTrue(make(good, *more, served=not more))
                self.assertEqual(set(ff.read_have(at("out")).values()), {b"whence", words, gsp})
                with open(at("out.txt"), "rb") as f:
                    text = f.read()
                self.assertIn(words, text)
                self.assertIn(b"(g.bin), unchanged from p.run", text)
            self.assertFalse(make(run(b"other words", gsp)), "another licence")
            self.assertFalse(make(run(words, gsp[:-1] + b"!")), "a changed file")
            self.assertFalse(make(good, served=False), "no way to get it")


if __name__ == "__main__":
    unittest.main()
