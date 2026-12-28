"""python3 tools/m27/gui/image/test_firmware_file.py"""
import importlib.util
import json
import os
import subprocess
import sys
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
        paths = [r["path"] for r in rows]
        self.assertFalse([p for p in paths if "NVIDIA" in p or "gsp" in p], "the asked licence and its files stay out")
        self.assertEqual({t["sha256"] for t in texts}, {r["sha256"] for r in rows if r["path"].startswith("LICENSES/") or "otice" in r["path"]})
        self.assertEqual(len(rows), len({r["sha256"] for r in rows}))

    def test_from_an_earlier_file_without_a_network_and_the_texts(self):
        blobs = {"WHENCE": b"whence", "LICENSES/L": b"the words", "a/Notice.txt": b"notice", "a/x.bin": b"x" * 5000}
        v = {
            "tag": "1", "sources": [], "whence": row("WHENCE", blobs["WHENCE"]),
            "licences": [row("LICENSES/L", blobs["LICENSES/L"], ask=False, notices=[row("a/Notice.txt", blobs["a/Notice.txt"])]),
                         row("asked", b"not this")],
            "files": [row("a/x.bin", blobs["a/x.bin"]), row("off.bin", b"off"), row("p.bin", b"p", package="p")],
            "cards": [{"files": ["a/x.bin", "p.bin"]}, {"files": ["off.bin"], "on": False}],
        }
        with tempfile.TemporaryDirectory() as d:
            lst, have, out, texts = (os.path.join(d, n) for n in ("list", "have", "out", "texts"))
            with open(lst, "w") as f:
                json.dump(v, f)
            ff.write(have, ff.build(list(blobs.values())))
            subprocess.run([sys.executable, os.path.join(HERE, "firmware-file.py"), out, "--list", lst, "--have", have, "--texts", texts], check=True, capture_output=True)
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


if __name__ == "__main__":
    unittest.main()
