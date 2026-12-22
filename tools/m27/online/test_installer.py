"""No root, real disks, network, or Apple installer required."""
import contextlib
import io
import json
from pathlib import Path
import shutil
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

    def test_usb_menu_only_takes_other_usb_drives(self):
        usb = dict(EMPTY, name="sdb", tran="usb", rm=True, hotplug=True)
        self.assertTrue(i.eligible(usb, True, "sda"))
        # The booted installer, an unknown installer, internal drives and used disks are refused.
        self.assertFalse(i.eligible(dict(usb, name="sda"), True, "sda"))
        self.assertFalse(i.eligible(usb, True, None))
        self.assertFalse(i.eligible(EMPTY, True, "sdb"))
        self.assertFalse(i.eligible(dict(EMPTY, name="sda", tran="sata"), True, "sdb"))
        for field, value in [
            ("ro", True), ("pttype", "gpt"), ("fstype", "exfat"), ("children", [{"name": "sdb1"}]),
            ("mountpoints", ["/mnt"]), ("log-sec", 4096), ("serial", None),
            ("size", i.MIN_DISK - 1), ("name", "loop0"), ("type", "part")
        ]:
            with self.subTest(field=field):
                self.assertFalse(i.eligible({**usb, field: value}, True, "sda"))

    def test_ssd_menu_still_refuses_usb(self):
        usb = dict(EMPTY, name="sdb", tran="usb", rm=True, hotplug=True)
        self.assertFalse(i.eligible(usb))
        self.assertFalse(i.eligible(usb, False, "sda"))

    def test_usb_menu_fails_closed_without_the_installer_disk(self):
        with patch.object(i, "output", side_effect=["/dev/sda1", ""]):
            with self.assertRaisesRegex(RuntimeError, "installer USB"):
                i.live_disk()
        with patch.object(i, "output", side_effect=["/dev/sda1", "sda"]):
            self.assertEqual(i.live_disk(), "sda")

    def test_usb_disk_changed_before_format(self):
        usb = dict(EMPTY, name="sdb", tran="usb", rm=True, hotplug=True)
        with patch.object(i, "live_disk", return_value="sda"), \
             patch.object(i, "disks", return_value=[dict(usb, serial="changed")]), \
             patch.object(i, "run") as command:
            with self.assertRaisesRegex(RuntimeError, "Drive changed"):
                i.prepare(usb, "13", i.ROOT_MIN, True)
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
        small = dict(EMPTY, size=i.MIN_DISK)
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
                i.populate("efi", out, EMPTY, "13")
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


STICK = {"name": "sdb", "serial": "stick-654321", "type": "disk", "tran": "usb", "ro": False,
         "log-sec": 512, "model": "Stick", "size": 1 << 40,
         "children": [{"name": "sdb1", "mountpoints": [None]},
                      {"name": "sdb2", "mountpoints": ["/run/live/medium"]},
                      {"name": "sdb3", "mountpoints": [None]}]}
SYSFS = {("sdb1", "partition"): 1, ("sdb1", "start"): 2048, ("sdb1", "size"): 32768,
         ("sdb2", "partition"): 2, ("sdb2", "start"): 34816, ("sdb2", "size"): 3145728,
         ("sdb3", "partition"): 3, ("sdb3", "start"): 3180544, ("sdb3", "size"): 2000 * 1024 * 1024 * 2}


class TailTests(unittest.TestCase):
    def target(self, disk=STICK, sysfs=SYSFS, holders=()):
        with patch.object(i, "output", return_value="/dev/sdb2"), \
             patch.object(i, "live_disk", return_value="sdb"), \
             patch.object(i, "disks", return_value=[disk]), \
             patch.object(i, "sysfs", side_effect=lambda n, f: sysfs[(n, f)]), \
             patch.object(i, "holders", return_value=list(holders)):
            return i.tail_target()

    def test_picks_only_the_partition_after_the_installer(self):
        disk, part = self.target()
        self.assertEqual((disk["name"], part["name"]), ("sdb", "sdb3"))

    def test_refuses_unsafe_layouts(self):
        kids = STICK["children"]
        extra = {**SYSFS, ("sdb4", "partition"): 4, ("sdb4", "start"): 9 << 30, ("sdb4", "size"): 1}
        cases = {
            "not usb": dict(STICK, tran="sata"),
            "read only": dict(STICK, ro=True),
            "no serial": dict(STICK, serial=" "),
            "two after": dict(STICK, children=kids + [{"name": "sdb4", "mountpoints": [None]}]),
            "nothing after": dict(STICK, children=kids[:2]),
            "in use": dict(STICK, children=kids[:2] + [{"name": "sdb3", "mountpoints": ["/mnt"]}]),
            "has children": dict(STICK, children=kids[:2] + [{"name": "sdb3", "mountpoints": [None],
                                                            "children": [{"name": "x"}]}]),
        }
        for name, disk in cases.items():
            with self.subTest(name), self.assertRaises(RuntimeError):
                self.target(disk, extra)
        with self.subTest("busy"), self.assertRaisesRegex(RuntimeError, "busy"):
            self.target(holders=["dm-0"])
        with self.subTest("too small"), self.assertRaisesRegex(RuntimeError, "too small"):
            self.target(sysfs={**SYSFS, ("sdb3", "size"): 1 << 20})
        with self.subTest("before the installer"), self.assertRaisesRegex(RuntimeError, "overlaps"):
            self.target(sysfs={**SYSFS, ("sdb3", "start"): 40000})

    def test_tail_keeps_the_partition_table(self):
        part = STICK["children"][2]
        calls = []
        root = i.root_size({"size": SYSFS[("sdb3", "size")] * 512})
        sizes = {"sdb3": i.ESP, "sdb4": root, "sdb5": i.SCRATCH}
        with patch.object(i, "confirm_drive"), patch.object(i, "run", side_effect=lambda *a, **k: calls.append(a)), \
             patch.object(i.sp, "run"), \
             patch.object(i, "sysfs", side_effect=lambda n, f: SYSFS[(n, f)]), \
             patch.object(i, "output", side_effect=lambda *a: "sdb" if "PKNAME" in a[-2] else str(sizes[a[-1][-4:]])):
            parts, nums = i.prepare_tail(STICK, part, "13", root)
        self.assertEqual((parts, nums), (["/dev/sdb3", "/dev/sdb4", "/dev/sdb5"], (3, 4, 5)))
        sgdisk = next(c for c in calls if c[0] == "sgdisk")
        self.assertNotIn("-o", sgdisk)
        self.assertIn("3:3180544:+200M", sgdisk)
        self.assertIn(f"4:0:+{root // i.GIB}G", sgdisk)
        self.assertEqual(sgdisk[1:3], ("-d", "3"))


ESP_T, MSR_T, NTFS_T, REC_T = ("C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "E3C9E316-0B5C-4DB8-817D-F92DF00215AE",
                               "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7", "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC")
LINUX_T = "0FC63DAF-8483-4772-8E79-3D69D8477DE4"


def layout(*parts, last=None):
    rows = [{"num": n, "start": s, "size": z, "type": ty, "uuid": f"U{n}", "name": nm} for n, s, z, ty, nm in parts]
    return {"first": 34, "last": last if last is not None else 1000 * 1024 * 2048 - 34, "parts": rows}


MIB_S = 2048  # sectors per MiB
GIB_S = 1024 * MIB_S
WINDOWS = layout((1, 2048, 100 * MIB_S, ESP_T, "EFI system partition"), (2, 2048 + 100 * MIB_S, 16 * MIB_S, MSR_T, "Microsoft reserved"),
                 (3, 2048 + 116 * MIB_S, 200 * GIB_S, NTFS_T, "Basic data partition"),
                 (4, 2048 + 116 * MIB_S + 200 * GIB_S, 700 * MIB_S, REC_T, "Recovery"), last=512 * GIB_S - 34)
LINUX = layout((1, 2048, 512 * MIB_S, ESP_T, "ESP"), (2, 2048 + 512 * MIB_S, 100 * GIB_S, LINUX_T, "root"),
               (3, 2048 + 512 * MIB_S + 300 * GIB_S, 50 * GIB_S, LINUX_T, "home"), last=512 * GIB_S - 34)


class NetworkTests(unittest.TestCase):
    def test_only_externally_managed_ethernet_is_reactivated(self):
        listing = "enp0s2:ethernet:connected (externally)\nwlo1:wifi:connected (externally)\nlo:loopback:connected (externally)\n" \
                  "enp3s0:ethernet:connected\nenx1:ethernet:disconnected"
        self.assertEqual(i.external_devices(listing), ["enp0s2"])
        self.assertEqual(i.external_devices(""), [])


class BesideTests(unittest.TestCase):
    def test_windows_disk_with_free_space_at_the_end(self):
        regions = i.free_regions(WINDOWS)
        self.assertEqual(len(regions), 1)
        r = regions[0]
        end = 2048 + 116 * MIB_S + 200 * GIB_S + 700 * MIB_S
        self.assertEqual(r["start"], -(-end // 2048) * 2048)
        self.assertEqual(r["start"] % 2048, 0)
        self.assertGreater(r["sectors"] * 512, 250 * i.GIB)
        self.assertIsNone(r["partition"])

    def test_linux_disk_with_a_gap_in_the_middle(self):
        regions = i.free_regions(LINUX)
        starts = [r["start"] for r in regions]
        self.assertIn(2048 + 512 * MIB_S + 100 * GIB_S, starts)  # the 200 GiB hole between root and home
        self.assertEqual(len(regions), 2)
        hole = regions[0]
        self.assertGreaterEqual(hole["sectors"] * 512, 199 * i.GIB)
        self.assertLessEqual(hole["start"] + hole["sectors"], LINUX["parts"][2]["start"])

    def test_too_small_or_no_free_space(self):
        small = layout((1, 2048, 100 * MIB_S, ESP_T, "ESP"), (2, 2048 + 100 * MIB_S, 20 * GIB_S, NTFS_T, "d"), last=60 * GIB_S)
        self.assertEqual(i.free_regions(small), [])
        full = layout((1, 2048, 100 * MIB_S, ESP_T, "ESP"), (2, 2048 + 100 * MIB_S, 300 * GIB_S - 100 * MIB_S - 2048 - 20, NTFS_T, "d"),
                      last=300 * GIB_S - 35)
        self.assertEqual(i.free_regions(full), [])

    def test_only_empty_non_system_partitions_are_offered(self):
        t = layout((1, 2048, 100 * MIB_S, ESP_T, "ESP"), (2, 2048 + 100 * MIB_S, 150 * GIB_S, NTFS_T, "old"),
                   (3, 2048 + 100 * MIB_S + 150 * GIB_S, 150 * GIB_S, ESP_T, "empty esp"), last=301 * GIB_S)
        got = i.empty_partitions(t, lambda n: True)
        self.assertEqual([g["partition"] for g in got], [2])  # the ESP-type ones are never reused
        self.assertEqual(i.empty_partitions(t, lambda n: False), [])

    def test_unsupported_tables_are_refused(self):
        with patch.object(i, "output", return_value=json.dumps({"partitiontable": {"label": "dos", "partitions": []}})):
            with self.assertRaisesRegex(RuntimeError, "GPT"):
                i.gpt("/dev/sda")

    def test_layout_stays_inside_the_space(self):
        region = {"start": 4096, "sectors": 300 * GIB_S, "partition": None}
        root = i.root_size({"size": 300 * i.GIB}, "default")
        esp, mac, scratch = i.plan_layout(region, root)
        self.assertEqual(esp[0], 4096)
        self.assertEqual(esp[1] + 1, mac[0])
        self.assertEqual(mac[1] + 1, scratch[0])
        self.assertEqual(scratch[1], 4096 + 300 * GIB_S - 1)
        self.assertEqual((esp[1] - esp[0] + 1) * 512, i.ESP)
        self.assertEqual((mac[1] - mac[0] + 1) * 512, root)
        with self.assertRaisesRegex(RuntimeError, "too small"):
            i.plan_layout({"start": 4096, "sectors": 80 * GIB_S, "partition": None}, 64 * i.GIB)

    def test_numbers_and_unchanged_check(self):
        self.assertEqual(i.new_numbers(WINDOWS), (5, 6, 7))
        self.assertEqual(i.new_numbers(layout((1, 2048, 1, "A", ""), (3, 4096, 1, "A", "")), None), (2, 4, 5))
        self.assertEqual(i.new_numbers(WINDOWS, 3), (3, 5, 6))
        added = {**WINDOWS, "parts": WINDOWS["parts"] + [{"num": 5, "start": 1 << 30, "size": 1, "type": "X", "uuid": "N", "name": ""}]}
        self.assertTrue(i.unchanged(WINDOWS, added))
        moved = {**WINDOWS, "parts": [dict(p, start=p["start"] + (2048 if p["num"] == 3 else 0)) for p in WINDOWS["parts"]]}
        self.assertFalse(i.unchanged(WINDOWS, moved))
        gone = {**WINDOWS, "parts": [p for p in WINDOWS["parts"] if p["num"] != 4]}
        self.assertFalse(i.unchanged(WINDOWS, gone))
        self.assertTrue(i.unchanged(WINDOWS, gone, removed=4))

    def test_candidates_skip_other_disks(self):
        base = dict(EMPTY, pttype="gpt", size=512 * i.GIB)
        disks = [base, dict(base, name="sdb", tran="usb"), dict(base, name="sdc", pttype=None), dict(base, name="sda", rm=True),
                 dict(base, name="sdd", serial=" "), dict(base, name="nvme1n1", hotplug=True)]
        with patch.object(i, "gpt", return_value=WINDOWS):
            found = i.beside_candidates(disks)
        self.assertEqual([d["name"] for d, _, _ in found], ["nvme0n1"])
        with patch.object(i, "gpt", return_value=WINDOWS):
            self.assertEqual(i.beside_candidates(disks, live="nvme0n1"), [])

    def run_prepare(self, region, tables, sizes=None):
        calls = []
        disk = dict(EMPTY, pttype="gpt", size=512 * i.GIB)
        root = i.root_size({"size": region["sectors"] * 512}, "default")
        lengths = iter([i.ESP, root, 100 * i.GIB])
        with patch.object(i, "confirm_drive"), patch.object(i, "gpt", side_effect=tables), \
             patch.object(i, "partition_is_blank", return_value=True), \
             patch.object(i, "run", side_effect=lambda *a, **k: calls.append(a)), patch.object(i.sp, "run"), \
             patch.object(i, "output", side_effect=lambda *a: str(next(lengths))):
            result = i.prepare_beside(disk, "13", region, root)
        return result, calls, root

    def after(self, base, nums, region_part=None):
        extra = [{"num": n, "start": 1 << 29 + n, "size": 1, "type": "X", "uuid": f"N{n}", "name": ""} for n in nums]
        keep = [p for p in base["parts"] if p["num"] != region_part]
        return {**base, "parts": keep + extra}

    def test_prepare_only_adds_partitions_in_free_space(self):
        region = i.free_regions(WINDOWS)[0]
        (parts, nums), calls, root = self.run_prepare(region, [WINDOWS, self.after(WINDOWS, (5, 6, 7))])
        self.assertEqual(nums, (5, 6, 7))
        sg = next(c for c in calls if c[0] == "sgdisk")
        self.assertNotIn("-o", sg)
        self.assertNotIn("-d", sg)
        self.assertNotIn("-Z", sg)
        self.assertNotIn("-g", sg)
        self.assertEqual(sum(1 for a in sg if a == "-n"), 3)
        # every new partition starts and ends inside the free space
        for a in sg:
            if isinstance(a, str) and a.count(":") == 2 and a[0].isdigit():
                n, lo, hi = a.split(":")
                self.assertGreaterEqual(int(lo), region["start"])
                self.assertLess(int(hi), region["start"] + region["sectors"])

    def test_prepare_replaces_only_the_empty_partition_it_was_given(self):
        t = layout((1, 2048, 100 * MIB_S, ESP_T, "ESP"), (2, 2048 + 100 * MIB_S, 200 * GIB_S, NTFS_T, "ntfs"),
                   (3, 2048 + 100 * MIB_S + 200 * GIB_S, 250 * GIB_S, NTFS_T, "empty"), last=500 * GIB_S)
        region = {"start": t["parts"][2]["start"], "sectors": t["parts"][2]["size"], "partition": 3}
        (parts, nums), calls, root = self.run_prepare(region, [t, self.after(t, (3, 4, 5), 3)])
        self.assertEqual(nums, (3, 4, 5))
        sg = next(c for c in calls if c[0] == "sgdisk")
        self.assertEqual([sg[k + 1] for k, a in enumerate(sg) if a == "-d"], ["3"])

    def test_prepare_stops_when_an_existing_partition_changed(self):
        region = i.free_regions(WINDOWS)[0]
        bad = self.after({**WINDOWS, "parts": [dict(p, size=p["size"] - 2048) if p["num"] == 3 else p for p in WINDOWS["parts"]]}, (5, 6, 7))
        with self.assertRaisesRegex(RuntimeError, "existing partition changed"):
            self.run_prepare(region, [WINDOWS, bad])

    def test_prepare_refuses_if_the_space_is_gone(self):
        region = i.free_regions(WINDOWS)[0]
        taken = {**WINDOWS, "parts": WINDOWS["parts"] + [{"num": 5, "start": region["start"] + 2048, "size": 100 * GIB_S, "type": "X", "uuid": "N", "name": ""}]}
        with self.assertRaisesRegex(RuntimeError, "disk changed"):
            self.run_prepare(region, [taken, taken])

    def test_boot_entry_leaves_the_boot_order_alone(self):
        calls = []

        def fake(cmd, **k):
            calls.append(cmd)
            return type("R", (), {"returncode": 0, "stdout": "BootCurrent: 0001\nBoot0007* Anathema\tHD(5,GPT)"})()
        with patch.object(i.sp, "run", side_effect=fake):
            i.boot_entry("/dev/nvme0n1", 5)
        self.assertIn("--create-only", calls[0])
        self.assertEqual(calls[1], ["efibootmgr", "--bootnext", "0007"])
        self.assertFalse(any("--bootorder" in c or "-o" in c for c in calls))


def part(num, name, kind="0FC63DAF-8483-4772-8E79-3D69D8477DE4", start=2048, size=1000):
    return {"num": num, "start": start * num, "size": size, "type": kind, "uuid": "X", "name": name}


UUID = "11111111-2222-3333-4444-555555555555"
LUKS = "CA7D7CCB-63ED-4C53-861C-1742536059CC"
HALFWAY = {"first": 34, "last": 10**9, "parts": [part(1, "Anathema EFI"), part(2, "Anathema macOS"),
                                                  part(3, "Anathema build", LUKS)]}
GPT_DISK = dict(EMPTY, model="Test SSD", pttype="gpt", children=[{"name": "nvme0n1p1", "mountpoints": [None]}])
FINAL = {"first": 34, "last": 10**9, "parts": [part(1, "Anathema EFI", "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"),
                                               part(2, "Anathema macOS", "7C3457EF-0000-11AA-AA11-00306543ECAC")]}


class UnfinishedTests(unittest.TestCase):
    def test_our_own_three_partitions_are_recognised(self):
        self.assertTrue(i.is_unfinished(HALFWAY, {1: {"vfat"}, 2: {"apfs"}, 3: set()}))
        self.assertTrue(i.is_unfinished(HALFWAY, {}))

    def test_anything_else_is_not(self):
        sig = {1: set(), 2: set(), 3: set()}
        wrong_names = dict(HALFWAY, parts=[dict(p, name="data") if p["num"] == 2 else p for p in HALFWAY["parts"]])
        no_build = dict(HALFWAY, parts=HALFWAY["parts"][:2])  # a finished install: the build partition is gone
        extra = dict(HALFWAY, parts=HALFWAY["parts"] + [part(4, "Anathema build", LUKS)])
        retyped = dict(HALFWAY, parts=[dict(HALFWAY["parts"][0], type="C12A7328-F81F-11D2-BA4B-00A0C93EC93B")] + HALFWAY["parts"][1:])
        renumbered = dict(HALFWAY, parts=[dict(p, num=p["num"] + 1) for p in HALFWAY["parts"]])
        for name, table in [("names", wrong_names), ("finished", no_build), ("extra", extra), ("retyped", retyped),
                            ("numbers", renumbered)]:
            with self.subTest(name):
                self.assertFalse(i.is_unfinished(table, sig))
        for n, kind in [(1, "ntfs"), (1, "ext4"), (2, "ext4"), (2, "ntfs"), (3, "ext4"), (3, "vfat")]:
            with self.subTest(fs=kind, part=n):
                self.assertFalse(i.is_unfinished(HALFWAY, {**sig, n: {kind}}))

    def candidates(self, d, table=HALFWAY, sig=None, live=None):
        sig = sig or {}
        with patch.object(i, "generation", return_value="5"):
            return i.unfinished_candidates([d], live, table=lambda path: table,
                                           signatures=lambda dev: sig.get(dev, set()), loader=lambda dev: "finished")

    def test_candidates(self):
        self.assertEqual(self.candidates(GPT_DISK), [(GPT_DISK, "5")])
        for field, value in [("ro", True), ("rm", True), ("hotplug", True), ("tran", None), ("serial", " "), ("log-sec", 4096),
                             ("name", "loop0"), ("type", "part"), ("pttype", None), ("fstype", "ext4"),
                             ("children", [{"name": "nvme0n1p2", "mountpoints": ["/mnt/windows"]}])]:
            with self.subTest(field=field):
                self.assertEqual(self.candidates({**GPT_DISK, field: value}), [])
        self.assertEqual(self.candidates(GPT_DISK, sig={"/dev/nvme0n1p2": {"ntfs"}}), [])
        self.assertEqual(self.candidates(GPT_DISK, table=dict(HALFWAY, parts=HALFWAY["parts"][:2])), [])
        # the build area that a killed install left mounted does not hide the drive
        mounted = dict(GPT_DISK, children=[{"name": "nvme0n1p3", "mountpoints": ["/run/anathema"]}])
        self.assertEqual(self.candidates(mounted), [(mounted, "5")])

    def test_the_installer_stick_is_never_offered(self):
        stick = dict(GPT_DISK, name="sda", tran="usb", rm=True, hotplug=True)
        self.assertEqual(self.candidates(stick, live="sda"), [])
        self.assertEqual(self.candidates(stick, live=None), [])
        self.assertEqual(self.candidates(stick, live="sdb"), [(stick, "5")])

    def test_unreadable_table_is_skipped(self):
        def boom(path):
            raise RuntimeError("Only GPT disks")
        self.assertEqual(i.unfinished_candidates([GPT_DISK], None, table=boom, signatures=lambda d: set()), [])

    def erase(self, answers, table=HALFWAY):
        calls = []
        with patch.object(i, "disks", return_value=[GPT_DISK]), patch.object(i, "live_disk_or_none", return_value=None), \
             patch.object(i, "generation", return_value="5"), patch.object(i, "confirm_drive"), patch.object(i, "gpt", return_value=table), \
             patch.object(i, "partition_signatures", return_value=set()), patch.object(i, "release_build_area"), \
             patch.object(i, "clear_sample_places"), patch.object(i, "loader_state", return_value="finished"), \
             patch.object(i, "note"), patch.object(i, "run", side_effect=lambda *a, **k: calls.append(list(a))), \
             patch.object(i.sp, "run", side_effect=lambda a, **k: calls.append(list(a))), \
             patch("builtins.input", side_effect=answers):
            try:
                i.erase_unfinished()
                return calls, None
            except RuntimeError as err:
                return calls, str(err)

    def test_wrong_phrase_writes_nothing(self):
        calls, err = self.erase(["nvme0n1", "ERASE nvme0n1 123456"])
        self.assertEqual(err, "Cancelled")
        self.assertEqual(calls, [])
        calls, err = self.erase([""])
        self.assertEqual(err, "No drive selected")
        self.assertEqual(calls, [])

    def test_confirmed_erase_clears_only_that_drive(self):
        calls, err = self.erase(["nvme0n1", "ERASE UNFINISHED nvme0n1 123456"])
        self.assertIsNone(err)
        wiped = [c for c in calls if c[0] == "wipefs"]
        self.assertEqual([c[-1] for c in wiped], ["/dev/nvme0n1p1", "/dev/nvme0n1p2", "/dev/nvme0n1p3", "/dev/nvme0n1"])
        self.assertIn(["sgdisk", "--zap-all", "/dev/nvme0n1"], calls)
        self.assertTrue(all("nvme0n1" in c[-1] for c in calls if c[0] in ("wipefs", "sgdisk")))

    def test_a_table_that_changed_after_the_offer_is_refused(self):
        seen = iter([HALFWAY, dict(HALFWAY, parts=HALFWAY["parts"][:2])])
        calls = []
        with patch.object(i, "disks", return_value=[GPT_DISK]), patch.object(i, "live_disk_or_none", return_value=None), \
             patch.object(i, "generation", return_value="5"), patch.object(i, "confirm_drive"), patch.object(i, "gpt", side_effect=lambda p: next(seen)), \
             patch.object(i, "partition_signatures", return_value=set()), patch.object(i, "release_build_area"), \
             patch.object(i, "clear_sample_places"), patch.object(i, "loader_state", return_value="finished"), \
             patch.object(i, "note"), patch.object(i, "run", side_effect=lambda *a, **k: calls.append(a)), \
             patch.object(i.sp, "run", side_effect=lambda a, **k: calls.append(a)), \
             patch("builtins.input", side_effect=["nvme0n1", "ERASE UNFINISHED nvme0n1 123456"]):
            with self.assertRaisesRegex(RuntimeError, "changed"):
                i.erase_unfinished()
        self.assertEqual(calls, [])

    def test_the_erased_drive_is_empty_for_menus_4_and_6(self):
        with tempfile.NamedTemporaryFile() as f:
            f.truncate(i.MIN_DISK)
            places = [0, i.MIN_DISK - i.MIB, i.MIN_DISK // 17 * 5 // i.MIB * i.MIB]
            for at in places:
                f.seek(at)
                f.write(b"left of the build area")
            f.flush()
            i.clear_sample_places(f.name)
            for at in places:
                f.seek(at)
                self.assertFalse(any(f.read(i.MIB)))

    def test_nothing_to_erase(self):
        with patch.object(i, "disks", return_value=[EMPTY]), patch.object(i, "live_disk_or_none", return_value=None):
            with self.assertRaisesRegex(RuntimeError, "No drive with an unfinished"):
                i.erase_unfinished()

    def test_partitions_are_named_when_made(self):
        disk = dict(EMPTY, size=256 * i.GIB)
        lengths = iter([i.ESP, i.ROOT_DEFAULT, 100 * i.GIB])
        with patch.object(i, "disks", return_value=[disk]), patch.object(i, "blank", return_value="/dev/nvme0n1"), \
             patch.object(i, "confirm_drive"), patch.object(i, "run") as command, \
             patch.object(i, "output", side_effect=lambda *a: "nvme0n1" if "PKNAME" in a[2] else str(next(lengths))):
            i.prepare(disk, "13", i.ROOT_DEFAULT)
        args = command.call_args_list[0].args
        names = [args[n + 1] for n, a in enumerate(args) if a == "-c"]
        self.assertEqual(names, [f"{k}:{v}" for k, v in zip("123", i.PART_NAMES)])
        self.assertEqual(i.PART_NAMES, ("Anathema EFI", "Anathema macOS", "Anathema build"))


class LoaderLastTests(unittest.TestCase):
    def test_a_final_table_without_the_loader_is_an_unfinished_install(self):
        self.assertTrue(i.is_unfinished(FINAL, {1: {"vfat"}, 2: {"apfs"}}, waiting=True))
        # without the loader seen waiting the install may be complete and is never offered for erasing
        self.assertFalse(i.is_unfinished(FINAL, {1: {"vfat"}, 2: {"apfs"}}))
        # and the same table with someone else's filesystem is not ours
        self.assertFalse(i.is_unfinished(FINAL, {1: {"vfat"}, 2: {"ntfs"}}, waiting=True))
        self.assertFalse(i.is_unfinished(dict(FINAL, parts=FINAL["parts"][:1]), {}, waiting=True))
        retyped = dict(FINAL, parts=[dict(FINAL["parts"][0], type=LUKS)] + FINAL["parts"][1:])
        self.assertFalse(i.is_unfinished(retyped, {}, waiting=True))

    def test_candidates_use_the_loader_state(self):
        sig = lambda dev: set()
        for present, want in [("waiting", [(GPT_DISK, "5")]), ("finished", []), (None, [])]:
            with self.subTest(loader=present), patch.object(i, "generation", return_value="5"), contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(i.unfinished_candidates([GPT_DISK], None, table=lambda p: FINAL, signatures=sig,
                                                         loader=lambda dev: present), want)

    def test_populate_hides_the_loader_and_install_loader_names_it_last(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            (out / "volume-uuid").write_text("11111111-2222-3333-4444-555555555555\n")
            for f, data in [("EFI/BOOT/BOOTX64.EFI", b"loader"), ("anathema/xkernel", b"k"), ("anathema/xkc.bin", b"c")]:
                (out / "esp" / f).parent.mkdir(parents=True, exist_ok=True)
                (out / "esp" / f).write_bytes(data)
            (out / "esp/anathema/xargs.txt").write_text("boot-uuid=11111111-2222-3333-4444-555555555555\n")
            calls = []
            with patch.object(i, "run", side_effect=lambda *a, **k: calls.append([str(x) for x in a])), \
                 patch.object(i, "confirm_drive"), patch.object(i, "note"), \
                 patch.object(i, "copy_verified", side_effect=lambda *a, **k: calls.append(["copy_verified"])):
                digest = i.populate("/dev/x1", out, EMPTY, "1")
            self.assertEqual(digest, __import__("hashlib").sha256(b"loader").hexdigest())
            mren = [c for c in calls if c[0] == "mren"]
            self.assertEqual(len(mren), 1)
            self.assertEqual(mren[0][-2:], ["::EFI/BOOT/BOOTX64.EFI", "::EFI/BOOT/BOOTX64.LDR"])
            # the loader is renamed inside the image before the image is copied onto the partition
            self.assertLess(calls.index(mren[0]), calls.index(["copy_verified"]))

    def test_install_loader_renames_syncs_and_verifies(self):
        calls = []
        def fake_run(*a, **k):
            calls.append([str(x) for x in a])
        good = __import__("hashlib").sha256(b"loader").hexdigest()
        with patch.object(i, "run", side_effect=fake_run), patch.object(i, "confirm_drive"), patch.object(i, "note"), \
             patch.object(i.sp, "run", return_value=type("R", (), {"stdout": b"loader"})()):
            i.install_loader("/dev/x1", good, EMPTY, "1")
            self.assertEqual(calls[0][:1], ["mren"])
            self.assertEqual(calls[0][-2:], ["::EFI/BOOT/BOOTX64.LDR", "::EFI/BOOT/BOOTX64.EFI"])
            self.assertEqual(calls[1], ["sync"])
            with self.assertRaisesRegex(RuntimeError, "does not match"):
                i.install_loader("/dev/x1", "0" * 64, EMPTY, "1")

    def test_install_order_finalizes_the_table_before_naming_the_loader(self):
        src = (Path(__file__).parent / "installer.py").read_text()
        body = src[src.index("def install("):src.index("# --- an install that stopped")]
        final = body.index('"-t", first + ":ef00"')
        sync = body.index('run("sync")', final)
        loader = body.index("install_loader(efi, loader, disk, seq)")
        entry = body.index("boot_entry(")
        self.assertLess(final, sync)
        self.assertLess(sync, loader)
        self.assertLess(loader, entry)
        self.assertNotIn("BOOTX64.EFI", body)  # the install flow never names the loader itself


@unittest.skipUnless(all(map(shutil.which, ("mkfs.fat", "mcopy", "mmd", "mren", "mdir"))), "needs mtools and dosfstools")
class ProofTests(unittest.TestCase):
    """Menu 9 offers a drive only when it is proven that the install on it never finished. The boot partitions are image
    files made with the installer's own steps."""
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.esp = str(self.tmp / "esp.img")
        tree = self.tmp / "out/esp"
        for f in ("EFI/BOOT/BOOTX64.EFI", "anathema/xkernel", "anathema/xkc.bin"):
            (tree / f).parent.mkdir(parents=True, exist_ok=True)
            (tree / f).write_bytes(b"x" * 5000)
        uuid = "11111111-2222-3333-4444-555555555555"
        (self.tmp / "out/volume-uuid").write_text(uuid + "\n")
        (tree / "anathema/xargs.txt").write_text("boot-uuid=" + uuid)
        self.digest = i.hashlib.sha256(b"x" * 5000).hexdigest()
        # the installer's own steps make the boot partition, up to the moment before the loader gets its name
        with patch.object(i, "confirm_drive"), patch.object(i, "note"), contextlib.redirect_stdout(io.StringIO()), \
             patch.object(i, "copy_verified", lambda src, dst, size: shutil.copyfile(src, dst)):
            i.populate(self.esp, self.tmp / "out", {}, "1")

    def finish(self):
        with patch.object(i, "confirm_drive"), patch.object(i, "note"):
            i.install_loader(self.esp, self.digest, {}, "1")

    def offered(self, table=FINAL):
        said = io.StringIO()
        with patch.object(i, "partition", lambda path, n: self.esp), patch.object(i, "generation", return_value="5"), contextlib.redirect_stdout(said):
            found = i.unfinished_candidates([GPT_DISK], None, table=lambda p: table, signatures=lambda d: set())
        return bool(found), said.getvalue()

    def assert_kept(self, why):
        offered, said = self.offered()
        self.assertFalse(offered, why)
        self.assertIn("looks like a finished install with a damaged boot partition", said)
        self.assertIn("nothing was changed", said)

    # still offered, as before
    def test_cut_before_the_loader_got_its_name(self):
        self.assertEqual(self.offered(), (True, ""))

    def test_cut_in_the_graphical_installer(self):
        mt = lambda cmd, *a: i.sp.run([cmd, "-i", self.esp, *a], check=True)
        i.sp.run(["mdeltree", "-i", self.esp, "::EFI"], check=True)
        mt("mmd", "::anathema/loader-pending", "::anathema/loader-pending/BOOT")
        self.assertEqual(self.offered(), (True, ""))
        # both names there: the cut came in the middle of the rename, the install is finished
        mt("mmd", "::EFI", "::EFI/BOOT")
        mt("mcopy", str(self.tmp / "out/esp/EFI/BOOT/BOOTX64.EFI"), "::EFI/BOOT/BOOTX64.EFI")
        self.assertEqual(self.offered(), (False, ""))
        # and it stays that way when the loader is lost later
        mt("mren", "::EFI/BOOT/BOOTX64.EFI", "::EFI/BOOT/OLD.EFI")
        self.assert_kept("a leftover waiting folder is no proof once there is an EFI folder")

    def test_three_partitions_are_offered_whatever_the_boot_partition_looks_like(self):
        Path(self.esp).write_bytes(bytes(512))
        self.assertEqual(self.offered(HALFWAY), (True, ""))

    # never offered
    def test_finished(self):
        self.finish()
        self.assertEqual(self.offered(), (False, ""))

    def test_boot_sector_lost(self):
        self.finish()
        with open(self.esp, "r+b") as f:
            f.write(bytes(512))
        self.assert_kept("the boot sector is gone")

    def test_folder_lost(self):
        self.finish()
        with open(self.esp, "r+b") as f:
            b = f.read(64)
            f.seek((int.from_bytes(b[14:16], "little") + b[16] * int.from_bytes(b[36:40], "little")) * 512)
            f.write(bytes(512))
        self.assert_kept("the root folder is gone")

    def test_loader_renamed_or_deleted_by_the_user(self):
        self.finish()
        i.sp.run(["mren", "-i", self.esp, "::EFI/BOOT/BOOTX64.EFI", "::EFI/BOOT/BOOTX64.OLD"], check=True)
        self.assert_kept("the loader was renamed")
        i.sp.run(["mdel", "-i", self.esp, "::EFI/BOOT/BOOTX64.OLD"], check=True)
        self.assert_kept("the loader was deleted")

    def test_an_update_cut_while_it_replaces_the_loader(self):
        # anathema-update and the loader's own roll back use BOOTX64.EFI.new and .prev, never an installer's waiting name
        self.finish()
        for name in ("prev", "new"):
            i.sp.run(["mcopy", "-i", self.esp, str(self.tmp / "out/esp/EFI/BOOT/BOOTX64.EFI"), f"::EFI/BOOT/BOOTX64.EFI.{name}"], check=True)
        i.sp.run(["mdel", "-i", self.esp, "::EFI/BOOT/BOOTX64.EFI"], check=True)
        self.assert_kept("the old loader is .prev, the new one still .new")

    def test_a_build_partition_beside_final_types_is_not_proof(self):
        # not a state the installer makes: whoever made it may be using the macOS partition
        for n, kind in enumerate(i.FINAL_TYPES):
            parts = [dict(p, type=kind) if k == n else p for k, p in enumerate(HALFWAY["parts"])]
            self.assertFalse(self.offered(dict(HALFWAY, parts=parts))[0])

    def test_erase_looks_again(self):
        self.finish()
        calls = []
        with patch.object(i, "disks", return_value=[GPT_DISK]), patch.object(i, "live_disk_or_none", return_value=None), \
             patch.object(i, "unfinished_candidates", return_value=[(GPT_DISK, "5")]), patch.object(i, "confirm_drive"), \
             patch.object(i, "gpt", return_value=FINAL), patch.object(i, "partition_signatures", return_value=set()), \
             patch.object(i, "partition", lambda path, n: self.esp), patch.object(i, "release_build_area"), patch.object(i, "note"), \
             patch.object(i, "run", side_effect=lambda *a, **k: calls.append(a)), contextlib.redirect_stdout(io.StringIO()), \
             patch("builtins.input", side_effect=["nvme0n1", "ERASE UNFINISHED nvme0n1 123456"]):
            with self.assertRaisesRegex(RuntimeError, "changed"):
                i.erase_unfinished()
        self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main()
