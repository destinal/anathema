#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""A planted path of a build machine is noticed, plain and inside every kind of container the check opens."""
import gzip, io, lzma, os, subprocess, sys, tarfile, tempfile, unittest, zipfile

CHECK = os.path.join(os.path.dirname(os.path.realpath(__file__)), "check-paths.py")
# put together here, so that no such path stands in the sources
HOME = "/".join(["", "home", "builder-of-this-test"])
PLANT = f"assert failed: {HOME}/src/a.c".encode()
CLEAN = b"assert failed: kext/a.c, /Users/runner/work/x, /home/NAME/"


def cpio(name, data):
    def entry(name, data, mode):
        head = "070701" + "".join(f"{v:08x}" for v in (0, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name) + 1, 0))
        out = head.encode() + name.encode() + b"\0"
        out += b"\0" * (-len(out) % 4)
        return out + data + b"\0" * (-len(data) % 4)
    return entry(name, data, 0o100644) + entry("TRAILER!!!", b"", 0)


def tar(name, data):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w", format=tarfile.USTAR_FORMAT) as t:
        info = tarfile.TarInfo(name)
        info.size = len(data)
        t.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def zipped(name, data):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(name, data)
    return buf.getvalue()


KINDS = {
    "plain": lambda d: d,
    "utf16": lambda d: d.decode().encode("utf-16-le"),
    "gz": gzip.compress,
    "xz": lzma.compress,
    "tar": lambda d: tar("a/b", d),
    "tar.gz": lambda d: gzip.compress(tar("a/b", d)),
    "zip": lambda d: zipped("a/b", d),
    "cpio": lambda d: cpio("a/b", d),
}


class CheckPaths(unittest.TestCase):
    def check(self, files, *args, home=HOME):
        with tempfile.TemporaryDirectory() as tmp:
            for name, data in files.items():
                os.makedirs(os.path.dirname(os.path.join(tmp, name)), exist_ok=True)
                with open(os.path.join(tmp, name), "wb") as f:
                    f.write(data)
            return subprocess.run([sys.executable, "-I", CHECK, *args, tmp], capture_output=True, text=True,
                                  env=dict(os.environ, HOME=home))

    def test_planted_path_is_noticed_in_every_container(self):
        for kind, pack in KINDS.items():
            with self.subTest(kind=kind):
                found = self.check({"x." + kind: pack(PLANT)})
                self.assertEqual(found.returncode, 1, found.stdout + found.stderr)

    def test_clean_files_pass(self):
        found = self.check({"x." + kind: pack(CLEAN) for kind, pack in KINDS.items() if kind != "utf16"})
        self.assertEqual(found.returncode, 0, found.stdout + found.stderr)

    def test_anybodys_home_and_the_builders_own_folder(self):
        other = "/".join(["", "Users", "somebody", ".cargo"]).encode()
        self.assertEqual(self.check({"a": other}).returncode, 1)
        self.assertEqual(self.check({"a": b"/work/tree-of-mine/a.c"}).returncode, 0)
        self.assertEqual(self.check({"a": b"/work/tree-of-mine/a.c"}, "--forbid", "/work/tree-of-mine/").returncode, 1)

    def test_firmware_of_others_may_name_their_folders_not_ours(self):
        theirs = "/".join(["", "home", "vendor", "fw.c"]).encode()
        self.assertEqual(self.check({"firmware/a.bin": theirs}).returncode, 0)
        self.assertEqual(self.check({"firmware/a.bin": PLANT}).returncode, 1)
        self.assertEqual(self.check({"LICENSES/macos-ath11k-Notice.txt": theirs}).returncode, 0)
        self.assertEqual(self.check({"LICENSES/macos-ath11k-Notice.txt": PLANT}).returncode, 1)
        self.assertEqual(self.check({"LICENSES/linux.txt": theirs}).returncode, 1)

    def test_what_cannot_be_opened_is_not_clean(self):
        self.assertEqual(self.check({"a.gz": gzip.compress(CLEAN)[:12]}).returncode, 2)


if __name__ == "__main__":
    unittest.main()
