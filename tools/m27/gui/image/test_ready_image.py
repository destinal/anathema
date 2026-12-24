import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import importlib

ready = importlib.import_module("ready-image")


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
