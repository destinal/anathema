import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import importlib

ready = importlib.import_module("ready-image")
CORE = b"\x7fELF" + bytes(5000)


class ReleaseRefusal(unittest.TestCase):
    def check(self, files):
        with tempfile.TemporaryDirectory() as d:
            for name, data in files.items():
                p = Path(d, name)
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(data)
            return subprocess.run([HERE / "no-ready-files.sh", d], capture_output=True).returncode

    def test_a_release_passes(self):
        self.assertEqual(self.check({"anathema-core": b"\x7fELF" + bytes(5000), "etc/anathema/rc": b"x"}), 0)

    def test_a_core_with_the_feature_is_refused(self):
        self.assertEqual(self.check({"anathema-core": b"\x7fELF" + bytes(5000) + ready.MAGIC + bytes(9)}), 1)

    def test_the_marker_is_refused(self):
        self.assertEqual(self.check({"etc/anathema/ready-files": b""}), 1)

    def test_the_text_is_the_one_in_the_core(self):
        src = (HERE / "../../../../crates/anathema-core/src/ready.rs").read_text()
        self.assertIn('b"' + ready.MAGIC.decode().replace("\n", "\\n") + '"', src)

    def test_the_packer_runs_the_check_before_and_after(self):
        text = (HERE / "pack-from-bundle.sh").read_text()
        self.assertEqual(text.count('"$here/no-ready-files.sh"'), 2)

    def test_the_image_build_checks_its_core_before_it_writes_the_image(self):
        text = (HERE / "build.sh").read_text()
        part = text[text.index('(cd "$repo" && CARGO_TARGET_DIR=$work/target-core'):text.index("# (M27AOT_SOURCE_DIR")]
        self.assertLess(text.index(part), text.index('rm -rf "$stage"'))
        for magic, rc in ((b"", 0), (ready.MAGIC, 1)):
            with tempfile.TemporaryDirectory() as d:
                Path(d, "core").write_bytes(CORE + magic)
                Path(d, "cargo").write_text('#!/bin/sh\nmkdir -p "$CARGO_TARGET_DIR/t/release" && cp "$CORE" "$CARGO_TARGET_DIR/t/release/anathema-core"\n')
                Path(d, "cargo").chmod(0o755)
                r = subprocess.run(["sh", "-euc", f"here=$1 repo=$2 work=$2 jobs=1 t=t\n{part}\necho went on", "sh", HERE, d], capture_output=True, text=True,
                                   env={**os.environ, "PATH": f"{d}:{os.environ['PATH']}", "CORE": f"{d}/core"})
                self.assertEqual((r.returncode, "went on" in r.stdout, "TEST build" in r.stderr), (rc, rc == 0, rc == 1), r.stderr)

    def test_the_update_kit_checks_both_cores_before_it_writes(self):
        for bad in (None, "bin", "tools", "m27aot"):
            with tempfile.TemporaryDirectory() as d:
                for n in ("bin", "tools", "assets", "rt", "kdk"):
                    Path(d, n).mkdir()
                for n in ("bin", "tools"):
                    Path(d, n, "anathema-core").write_bytes(CORE + (ready.MAGIC if n == bad else b""))
                    Path(d, n, "m27aot").write_bytes(b"" if bad == "m27aot" else b"/cranelift-codegen-0/")
                for n in ("disk", "notes"):
                    Path(d, n).touch()
                o = {"new": "disk", "old": "disk", "notes": "notes", "out": "out", **{n: n for n in ("bin", "tools", "assets", "rt", "kdk")}}
                r = subprocess.run([sys.executable, HERE / "../../../release/make-kit.py", *(x for k, v in o.items() for x in (f"--{k}", f"{d}/{v}")),
                                    "--version", "0", "--source", "x", "--test"], capture_output=True, text=True)
                self.assertEqual("TEST build" in r.stderr, bad in ("bin", "tools"), r.stderr)
                self.assertEqual("can't translate on a Mac" in r.stderr, bad == "m27aot", r.stderr)
                self.assertEqual(Path(d, "out/input.json").exists(), bad is None, r.stderr)   # it stops later, at the empty disk
                self.assertEqual(Path(d, "out").exists(), bad is None)


class Archive(unittest.TestCase):
    def test_cpio_reads_it(self):
        with tempfile.TemporaryDirectory() as d:
            data = ready.cpio({"a": (0o100644, b"one"), "b": (0o100755, bytes(4097))})
            subprocess.run(["cpio", "-idm", "--quiet"], input=data, cwd=d, check=True)
            self.assertEqual(Path(d, "a").read_bytes(), b"one")
            self.assertEqual(Path(d, "b").stat().st_size, 4097)
            self.assertTrue(Path(d, "b").stat().st_mode & 0o100)


if __name__ == "__main__":
    unittest.main()
