"""No root, real disks, network, or Apple installer required."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import installer as i


EMPTY = {"name": "nvme0n1", "serial": "test-123456", "type": "disk", "tran": "nvme",
         "size": i.MIN_DISK, "log-sec": 512, "rm": False, "ro": False, "hotplug": False,
         "mountpoints": [None], "pttype": None, "fstype": None}


class GuardTests(unittest.TestCase):
    def test_only_unused_internal_disks(self):
        self.assertTrue(i.eligible(EMPTY))
        self.assertTrue(i.eligible(dict(EMPTY, name="sda", tran="sata")))
        for field, value in [
            ("tran", "usb"), ("tran", None), ("rm", True), ("ro", True), ("hotplug", True),
            ("pttype", "gpt"), ("fstype", "ext4"), ("children", [{"name": "nvme0n1p1"}]),
            ("mountpoints", ["/"]), ("log-sec", 4096), ("serial", None), ("serial", " "),
            ("name", "loop0"), ("type", "part"), ("size", i.MIN_DISK - 1)
        ]:
            with self.subTest(field=field):
                self.assertFalse(i.eligible({**EMPTY, field: value}))

    def test_disk_changed_before_format(self):
        with patch.object(i, "disks", return_value=[dict(EMPTY, serial="changed")]), \
             patch.object(i, "run") as command:
            with self.assertRaisesRegex(RuntimeError, "Drive changed"):
                i.prepare(EMPTY, "13", i.ROOT_DEFAULT)
            command.assert_not_called()

    def test_replugged_disk(self):
        with patch.object(i, "generation", return_value="14"):
            with self.assertRaisesRegex(RuntimeError, "replaced"):
                i.confirm_drive(EMPTY, "13")

    def test_signature(self):
        with patch.object(i, "output", return_value="gpt"):
            with self.assertRaisesRegex(RuntimeError, "signatures"):
                i.blank(EMPTY)

    def test_size_choices(self):
        big = dict(EMPTY, size=256 * i.GIB)
        self.assertEqual(i.root_size(big), i.ROOT_DEFAULT)
        self.assertEqual(i.root_size(big, "min"), i.ROOT_MIN)
        room = (256 * i.GIB - i.ESP - i.SCRATCH - 4 * i.MIB) // i.GIB * i.GIB
        self.assertEqual(i.root_size(big, "max"), room)
        self.assertEqual(i.root_size(big, 100 * i.GIB + 5), 100 * i.GIB)
        small = dict(EMPTY, size=128 * 10**9)
        self.assertLess(i.root_size(small), i.ROOT_DEFAULT)
        self.assertGreaterEqual(i.root_size(small), i.ROOT_MIN)
        self.assertEqual(i.root_size(small, "max"), i.root_room(small))
        self.assertTrue(i.eligible(small))
        with self.assertRaisesRegex(RuntimeError, "at least"):
            i.root_size(big, i.ROOT_MIN - i.GIB)
        with self.assertRaisesRegex(RuntimeError, "room for at most"):
            i.root_size(big, room + i.GIB)
        self.assertEqual(i.root_room(dict(EMPTY, size=4 << 40)), i.ROOT_MAX)

    def test_smallest_drive_holds_the_floor(self):
        self.assertGreaterEqual(i.MIN_DISK, i.ESP + i.ROOT_MIN + i.SCRATCH)
        self.assertEqual(i.root_room(EMPTY) >= i.ROOT_MIN, True)
        self.assertTrue(i.eligible(dict(EMPTY, size=i.MIN_DISK)))

    def test_chooser(self):
        big = dict(EMPTY, size=256 * i.GIB)
        for typed, want in [("", i.ROOT_DEFAULT), ("1", i.ROOT_MIN), ("80", 80 * i.GIB), ("80 GiB", 80 * i.GIB)]:
            with patch("builtins.input", return_value=typed):
                self.assertEqual(i.choose_root(big), want, typed)
        with patch("builtins.input", return_value="lots"):
            with self.assertRaises(RuntimeError):
                i.choose_root(big)

    def test_only_the_used_prefix_is_written(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(i, "output", return_value="8"), patch.object(i, "run"):
            src, dst = Path(tmp) / "src", Path(tmp) / "dst"
            src.write_bytes(b"datafree")
            dst.write_bytes(b"XXXXXXXX")
            i.copy_verified(src, dst, 8, 4)
            self.assertEqual(dst.read_bytes(), b"dataXXXX")

    def test_prepare_hands_back_the_three_partitions(self):
        disk = dict(EMPTY, size=256 * i.GIB)
        lengths = iter([i.ESP, i.ROOT_DEFAULT, 100 * i.GIB])
        with patch.object(i, "disks", return_value=[disk]), patch.object(i, "blank", return_value="/dev/nvme0n1"), \
             patch.object(i, "generation", return_value="13"), patch.object(i, "run"), \
             patch.object(i, "output", side_effect=lambda *a: "nvme0n1" if "PKNAME" in a[2] else str(next(lengths))):
            parts = i.prepare(disk, "13", i.ROOT_DEFAULT)
        self.assertEqual(parts, ["/dev/nvme0n1p1", "/dev/nvme0n1p2", "/dev/nvme0n1p3"])

    def test_partition_names(self):
        self.assertEqual(i.partition("/dev/nvme0n1", 3), "/dev/nvme0n1p3")
        self.assertEqual(i.partition("/dev/sda", 1), "/dev/sda1")

    def test_efi_must_point_to_root(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(i, "copy_verified") as write:
            out = Path(tmp)
            (out / "esp/anathema").mkdir(parents=True)
            (out / "volume-uuid").write_text("fedcba98-1234-1234-1234-123456789abc")
            (out / "esp/anathema/xargs.txt").write_text("boot-uuid=0000")
            with self.assertRaisesRegex(RuntimeError, "UUID"):
                i.populate("efi", "apfs", i.ROOT_MIN, out, EMPTY, "13")
            write.assert_not_called()

    def test_wrong_size_and_readback(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(i, "output", return_value="4"):
            src, dst = Path(tmp) / "src", Path(tmp) / "dst"
            src.write_bytes(b"test")
            dst.write_bytes(b"disk")
            with self.assertRaisesRegex(RuntimeError, "image size"):
                i.copy_verified(src, dst, 3)
            self.assertEqual(dst.read_bytes(), b"disk")
            with patch.object(i, "run"):
                i.copy_verified(src, dst, 4)
            self.assertEqual(dst.read_bytes(), b"test")
            with patch.object(i, "run", side_effect=lambda *args: dst.write_bytes(b"oops")):
                with self.assertRaisesRegex(RuntimeError, "Read-back"):
                    i.copy_verified(src, dst, 4)


if __name__ == "__main__":
    unittest.main()
