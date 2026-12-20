"""No root, real disks, network, or Apple installer required."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import installer as i


EMPTY = {"name": "nvme0n1", "serial": "test-123456", "type": "disk", "tran": "nvme",
         "size": i.MIN_DISK, "log-sec": 512, "rm": False, "ro": False, "hotplug": False,
         "mountpoints": [None], "pttype": None, "fstype": None}


def any_drive(d, seq):
    """In place of held() where a test is not about which drive it is: no test opens a real one."""
    return contextlib.nullcontext()


class Bay:
    """Drives and their names as the kernel hands them out: another drive gets the name of one that was unplugged only when
    nobody has that one open any more. At the moment `when`, the chosen drive (number 5) is replaced by another (number 6):
    a moment is a name, or n for just before the nth command that changes a drive opens it by its name."""

    def __init__(self, when):
        self.when, self.names, self.holders, self.count, self.calls = when, {"nvme0n1": 5}, 0, 0, []

    def moment(self, name, result=None):
        if name == self.when:
            del self.names["nvme0n1"]
            self.names["nvme1n1" if self.holders else "nvme0n1"] = 6
        return result

    def number(self, path):
        name = str(path).removeprefix("/dev/").partition("p")[0]
        if name not in self.names:
            raise FileNotFoundError(2, "No such file or directory", str(path))
        return self.names[name]

    def generation(self, d):
        return str(self.number(d["name"]))

    @contextlib.contextmanager
    def open(self, path, mode="r", **kw):
        if not str(path).startswith("/dev/nvme"):
            with open(path, mode, **kw) as f:
                yield f
            return
        number = self.number(path)
        self.holders += 1
        try:
            yield type("Drive", (), {"number": number, "write": lambda f, data: self.calls.append(("write", number)),
                                     "fileno": lambda f: -1})()
        finally:
            self.holders -= 1

    def ioctl(self, f, request, number):
        number[:] = f.number.to_bytes(8, i.sys.byteorder)

    def run(self, *args, **kw):
        if args[:2] == ("cryptsetup", "close"):
            self.holders -= 1
        path = next((a for a in args if str(a).startswith("/dev/nvme")), None)
        if path is None or args[0] == "partx":  # partx only tells the kernel about partitions
            return
        self.count += 1
        self.moment(self.count)
        self.calls.append((args[0], self.number(path)))
        if args[:2] == ("cryptsetup", "open"):
            self.holders += 1

    def sp_run(self, args, **kw):
        if args[0] == "mtype":
            return type("R", (), {"stdout": b"loader"})()
        with contextlib.suppress(OSError):  # check=False
            self.run(*args)

    @contextlib.contextmanager
    def installer(self):
        with patch.object(i, "open", self.open, create=True), patch.object(i.fcntl, "ioctl", self.ioctl), \
             patch.object(i, "generation", self.generation), patch.object(i, "run", self.run), \
             patch.object(i.sp, "run", self.sp_run), patch.object(i.os, "fsync"), patch.object(i, "note"), \
             patch.object(i, "live_disk_or_none", return_value=None), contextlib.redirect_stdout(io.StringIO()):
            yield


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
             patch.object(i, "held", any_drive), patch.object(i, "run"), \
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


class EmptyDriveTests(unittest.TestCase):
    """Image files in the place of drives: what counts as empty, and what is only not recognised."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.size = i.MIN_DISK
        self.img = str(Path(tmp.name) / "disk.img")
        with open(self.img, "wb") as f:
            f.truncate(self.size)
        self.disk = dict(EMPTY, name=i.os.path.relpath(self.img, "/dev"), model="Test SSD")
        self.seqs = iter("56789")  # another drive under the same name every time it is asked

    def put(self, at, data):
        with open(self.img, "r+b") as f:
            f.seek(at)
            f.write(data)

    def blank(self):
        with patch.object(i.Path, "iterdir", lambda self: iter(())):
            return i.blank(self.disk)

    def choose(self):
        said = io.StringIO()
        try:
            with patch.object(i, "disks", return_value=[self.disk]), patch.object(i, "eligible", return_value=True), \
                 patch.object(i, "generation", side_effect=lambda d: next(self.seqs)), \
                 patch.object(i, "live_disk", return_value="sdz"), patch.object(i.Path, "iterdir", lambda self: iter(())), \
                 patch("builtins.input", return_value=self.disk["name"]), contextlib.redirect_stdout(said):
                return i.select_disk(), i.select_disk(usb=True), said.getvalue()
        except RuntimeError as err:
            return None, str(err), said.getvalue()

    def test_an_empty_drive_is_offered(self):
        self.assertEqual(self.blank(), "/dev/" + self.disk["name"])
        internal, usb, said = self.choose()
        self.assertEqual((internal, usb), ((self.disk, "5"), (self.disk, "6")))  # the one from the list
        self.assertIn("serial ending", said)
        self.assertNotIn("Not offered", said)

    def test_data_without_a_signature_is_never_called_empty(self):
        for at in (0, self.size - 4096, self.size // 17 * 5):  # from the start, only at the end, only in the middle
            with self.subTest(at=at):
                self.put(at, i.os.urandom(4096))
                with self.assertRaisesRegex(RuntimeError, "may be encrypted"):
                    self.blank()
                found, err, said = self.choose()
                self.assertIsNone(found)
                self.assertIn("serial ending 123456   Not offered: contains data we don't recognise, may be encrypted", said)
                self.assertLess(said.index("Check the serial number first"), said.index("overwrite the whole drive"))
                self.assertIn("use the graphical installer", said)
                self.assertIn("lost for good", said)
                self.put(at, bytes(4096))
        self.blank()
        # the graphical installer takes no USB drive with data either
        self.assertNotIn("graphical", i.way_out(usb=True))
        self.assertIn("overwrite the whole drive", i.way_out(usb=True))

    def test_an_empty_partition_table_is_named_as_the_reason(self):
        gpt = dict(EMPTY, model="Test SSD", pttype="gpt")
        usb = dict(gpt, name="sdb", tran="usb", rm=True)
        for disk, is_usb, shown in ((gpt, False, True), (usb, True, True), (dict(gpt, pttype="dos"), False, True),
                                    (usb, False, False), (gpt, True, False),  # the other menu's drives
                                    (dict(gpt, children=[{"name": "nvme0n1p1"}]), False, False), (dict(gpt, fstype="ntfs"), False, False),
                                    (dict(gpt, serial=None), False, False), (dict(gpt, size=i.MIN_DISK - 1), False, False)):
            said = io.StringIO()
            with self.subTest(disk=disk, usb=is_usb), patch.object(i, "disks", return_value=[disk]), \
                 patch.object(i, "live_disk", return_value="sdz"), contextlib.redirect_stdout(said):
                with self.assertRaisesRegex(RuntimeError, "No empty"):
                    i.select_disk(is_usb)
                line = "serial ending 123456   Not offered: still has a partition table"
                self.assertEqual((line in said.getvalue(), "Check the serial number first" in said.getvalue()), (shown, shown))
                self.assertEqual("graphical installer" in said.getvalue(), shown and not is_usb)

    def test_the_same_goes_for_the_empty_partition_of_menu_8(self):
        with patch.object(i, "partition", return_value=self.img):
            self.assertTrue(i.partition_is_blank(self.disk, 2))
            for at in (0, self.size // 17 * 9, self.size - 4096):
                self.put(at, i.os.urandom(4096))
                self.assertFalse(i.partition_is_blank(self.disk, 2), at)
                self.put(at, bytes(4096))
            with patch.object(i, "output", return_value="linux_raid_member\n"):
                self.assertFalse(i.partition_is_blank(self.disk, 2))

    def test_a_drive_that_cannot_be_read_is_not_empty(self):
        self.assertFalse(i.reads_empty(self.img + ".gone"))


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

    def test_device_kinds_tell_wifi_from_wired(self):
        listing = "lo:loopback:unmanaged\nenp0s2:ethernet:connected\nwlp1s0:wifi:disconnected\n"
        self.assertEqual(i.device_kinds(listing), ["ethernet", "wifi"])
        self.assertEqual(i.device_kinds("lo:loopback:unmanaged"), [])
        self.assertEqual(i.device_kinds(""), [])

    def test_no_wifi_adapter_says_so_and_skips_the_empty_form(self):
        ran = []
        notes = []
        outputs = {"nmcli": "lo:loopback:unmanaged\n"}
        with patch.object(i, "output", lambda *c: outputs.get(c[0], "")), \
                patch.object(i, "run", lambda *c, **k: ran.append(c)), \
                patch.object(i, "note", notes.append), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            i.configure_network()
        self.assertEqual(ran, [])
        self.assertIn("No Wi-Fi adapter was found", out.getvalue())
        self.assertIn("USB tethering", out.getvalue())

    def test_wired_only_still_opens_the_network_form(self):
        ran = []
        with patch.object(i, "output", lambda *c: "enp0s2:ethernet:connected" if c[0] == "nmcli" else ""), \
                patch.object(i, "run", lambda *c, **k: ran.append(c)), \
                patch.object(i, "note", lambda t: None), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            i.configure_network()
        self.assertEqual(ran, [("nmtui",)])
        self.assertIn("No Wi-Fi adapter was found", out.getvalue())

    def test_wifi_present_goes_straight_to_the_form(self):
        ran = []
        with patch.object(i, "output", lambda *c: "wlp1s0:wifi:disconnected"), \
                patch.object(i, "run", lambda *c, **k: ran.append(c)), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            i.configure_network()
        self.assertEqual(ran, [("nmtui",)])
        self.assertNotIn("No Wi-Fi", out.getvalue())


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
        with patch.object(i, "gpt", return_value=WINDOWS), patch.object(i, "generation", return_value="13"), \
             patch.object(i, "table_problem", return_value=None):
            self.assertEqual([(d["name"], seq) for d, seq, _, _ in i.beside_candidates(disks)], [("nvme0n1", "13")])
            self.assertEqual(i.beside_candidates(disks, live="nvme0n1"), [])

    def run_prepare(self, region, tables, sizes=None, sectors=None):
        calls = []
        writes = []
        sectors = iter(sectors if sectors is not None else [PROTECTIVE] * 4)
        disk = dict(EMPTY, pttype="gpt", size=512 * i.GIB)
        root = i.root_size({"size": region["sectors"] * 512}, "default")
        lengths = iter([i.ESP, root, 100 * i.GIB])
        with patch.object(i, "confirm_drive"), patch.object(i, "confirm_open"), patch.object(i, "gpt", side_effect=tables), \
             patch.object(i, "table_problem", return_value=None), \
             patch.object(i, "partition_is_blank", return_value=True), patch.object(i, "read_sector0", side_effect=lambda p: next(sectors)), \
             patch("builtins.open", side_effect=lambda *a, **k: ("+" in a[1] and writes.append(a)) or __import__("tempfile").TemporaryFile()), \
             patch.object(i.os, "fsync"), patch.object(i, "note"), \
             patch.object(i, "run", side_effect=lambda *a, **k: calls.append(a)), patch.object(i.sp, "run"), \
             patch.object(i, "output", side_effect=lambda *a: str(next(lengths))):
            result = i.prepare_beside(disk, "13", region, root)[:2]
        self.writes = writes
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

    def test_prepare_refuses_if_the_empty_partition_is_another_now(self):
        t = layout((1, 2048, 100 * MIB_S, ESP_T, "ESP"), (2, 2048 + 100 * MIB_S, 250 * GIB_S, NTFS_T, "empty"), last=500 * GIB_S)
        region = {"start": t["parts"][1]["start"], "sectors": t["parts"][1]["size"], "partition": 2}
        moved, smaller, system = (dict(t, parts=[t["parts"][0], dict(t["parts"][1], **change)])
                                  for change in ({"start": region["start"] + 2048}, {"size": 200 * GIB_S}, {"type": ESP_T}))
        for now in (moved, smaller, system, dict(t, parts=t["parts"][:1])):
            with self.assertRaisesRegex(RuntimeError, "disk changed"):
                self.run_prepare(region, [now, now])

    EFI = "BootCurrent: 0001\nBootOrder: 0001,0002\nBoot0001* Windows Boot Manager\tHD(1,GPT,aaaa)/File(\\EFI\\x.efi)\nBoot0002* UEFI USB\tUSB()\n"

    def run_boot_entry(self, efi_text, partuuid="1111-2222"):
        calls = []

        def fake(cmd, **k):
            calls.append(cmd)
            if cmd[:2] == ["efibootmgr", "-v"]:
                return type("R", (), {"returncode": 0, "stdout": efi_text})()
            return type("R", (), {"returncode": 0, "stdout": "Boot0007* Anathema\tHD(5,GPT,1111-2222)"})()
        with patch.object(i.sp, "run", side_effect=fake), patch.object(i, "output", lambda *c: partuuid):
            i.boot_entry("/dev/nvme0n1", 5)
        return calls

    def test_boot_entry_appends_ours_at_the_end_of_the_boot_order(self):
        calls = self.run_boot_entry(self.EFI)
        self.assertTrue(any("--create-only" in c for c in calls))
        self.assertIn(["efibootmgr", "--bootnext", "0007"], calls)
        self.assertIn(["efibootmgr", "--bootorder", "0001,0002,0007"], calls)

    def test_boot_entry_reuses_our_entry_for_the_same_partition(self):
        text = self.EFI.replace("BootOrder: 0001,0002", "BootOrder: 0001,0002,0009") + "Boot0009* Anathema\tHD(5,GPT,1111-2222)/File(\\EFI\\BOOT\\BOOTX64.EFI)\n"
        calls = self.run_boot_entry(text)
        self.assertFalse(any("--create-only" in c for c in calls))
        self.assertIn(["efibootmgr", "--bootnext", "0009"], calls)
        self.assertFalse(any("--bootorder" in c for c in calls))

    def test_boot_entry_does_not_reuse_another_partitions_entry(self):
        text = self.EFI + "Boot0009* Anathema\tHD(5,GPT,9999-9999)\n"
        self.assertTrue(any("--create-only" in c for c in self.run_boot_entry(text)))

    def test_boot_entry_creates_no_boot_order_when_the_pc_has_none(self):
        calls = self.run_boot_entry("BootCurrent: 0001\nBoot0001* Windows Boot Manager\tHD(1,GPT,aaaa)\n")
        self.assertIn(["efibootmgr", "--bootnext", "0007"], calls)
        self.assertFalse(any("--bootorder" in c for c in calls))

    def test_boot_order_with_never_moves_or_puts_ours_first(self):
        self.assertEqual(i.boot_order_with(["0003", "0001"], "0007"), ["0003", "0001", "0007"])
        self.assertIsNone(i.boot_order_with(["0007", "0001"], "0007"))
        self.assertIsNone(i.boot_order_with(["0001", "000a"], "000A"))
        self.assertIsNone(i.boot_order_with(None, "0007"))


@unittest.skipUnless(all(map(i.shutil.which, ("sgdisk", "sfdisk", "wipefs"))), "needs sgdisk, sfdisk and wipefs")
class BesideOnAnImageTests(unittest.TestCase):
    """Menu 8 with the real partition tools, on an image file of a drive with Windows and free space."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.img = str(Path(tmp.name) / "disk.img")
        self.size = i.MIN_REGION + 20 * i.GIB
        with open(self.img, "wb") as f:
            f.truncate(self.size)
        self.sgdisk("-n", "1:2048:+100M", "-t", "1:ef00", "-n", "2:0:+2G", "-t", "2:0700")
        with open(self.img, "r+b") as f:
            f.seek(101 * i.MIB)
            f.write(b"somebody's files" * 4096)
        self.disk = dict(EMPTY, name=i.os.path.relpath(self.img, "/dev"), model="Test SSD", pttype="gpt")

    def sgdisk(self, *args):
        i.sp.run(["sgdisk", *args, self.img], check=True, stdout=i.sp.DEVNULL, stderr=i.sp.DEVNULL)

    def contents(self):
        """Everything but the free space: the front of the drive and its last MiB."""
        with open(self.img, "rb") as f:
            front = f.read(102 * i.MIB)
            f.seek(-i.MIB, 2)
            return front, f.read()

    def listed(self):
        said = io.StringIO()
        with patch.object(i, "generation", return_value="13"), contextlib.redirect_stdout(said), \
             patch.object(i.re, "fullmatch", return_value=True):  # the name of an image is not sda
            return i.beside_candidates([self.disk]), said.getvalue()

    def prepare(self, region):
        lengths = iter([i.ESP, i.ROOT_MIN, 10 ** 15])
        run, output = i.run, i.output
        quiet = {"stdout": i.sp.DEVNULL, "stderr": i.sp.DEVNULL}
        with patch.object(i, "confirm_drive"), patch.object(i, "confirm_open"), patch.object(i, "note"), \
             patch.object(i, "run", lambda *a, **k: None if a[0] == "udevadm" else run(*a, **quiet, **k)), \
             patch.object(i, "output", lambda *a: str(next(lengths)) if a[0] == "blockdev" else output(*a)):
            return i.prepare_beside(self.disk, "13", region, i.ROOT_MIN)[:2]

    def install(self, meanwhile=lambda: None):
        """Menu 8 from the choice to the end. Only the partition tool really runs; `meanwhile` happens during the build."""
        region = i.free_regions(i.gpt(self.img))[0]
        lengths = iter([i.ESP, i.ROOT_MIN, 10 ** 15])
        run, output = i.run, i.output
        quiet = {"stdout": i.sp.DEVNULL, "stderr": i.sp.DEVNULL}
        with tempfile.TemporaryDirectory() as tmp, patch.dict(i.os.environ), patch.object(i.Path, "is_file", return_value=True), \
             patch.object(i.tempfile, "TemporaryDirectory", lambda dir: contextlib.nullcontext(tmp)), \
             patch.object(i.getpass, "getpass", return_value="password"), contextlib.redirect_stdout(io.StringIO()), \
             patch("builtins.input", side_effect=["AGREE", f"INSTALL BESIDE {self.disk['name']} 123456"]), \
             patch.multiple(i, WORK=Path(tmp) / "work", MAPPER=tmp + "/ana-build", select_beside=lambda: (self.disk, "13", region),
                            choose_root=lambda d: i.ROOT_MIN, engine=lambda what, *a, **k: (meanwhile() if what == "build" else None, "terms")[1],
                            run=lambda *a, **k: run(*a, **quiet, **k) if a[0] == "sgdisk" else None,
                            output=lambda *a: str(next(lengths)) if a[0] == "blockdev" else output(*a),
                            **{name: (lambda *a: None) for name in ("check_assets", "processor_gate", "watch_scratch", "wait_online", "boot_entry",
                                                                    "save_log", "note", "confirm_drive", "confirm_open", "populate", "install_loader")}):
            i.install(beside=True)

    def old_entries(self):
        """The two partitions from before, as they stand in the table and in its copy at the end of the drive."""
        with open(self.img, "rb") as f:
            f.seek(2 * i.SECTOR)
            first = f.read(256)
            f.seek(-33 * i.SECTOR, 2)
            return first, f.read(256)

    def odd_sector0(self, code):
        """As other tools leave it: a protective entry of the largest size, not the drive's, and perhaps boot code."""
        sector = bytearray(i.read_sector0(self.img))
        sector[:len(code)] = code
        sector[458:462] = b"\xff" * 4
        with open(self.img, "r+b") as f:
            f.write(sector)
        return bytes(sector)

    def test_a_whole_install_keeps_sector_zero_the_old_entries_and_their_contents(self):
        for code in (b"", b"\xeb\x63" + b"\x90" * 400):
            with self.subTest(boot_code=bool(code)):
                self.setUp()
                sector, entries, files = self.odd_sector0(code), self.old_entries(), self.contents()[0][i.MIB:]
                self.install()
                self.assertEqual([(p["name"], p["type"]) for p in i.gpt(self.img)["parts"]][2:], list(zip(i.PART_NAMES, i.FINAL_TYPES)))
                self.assertEqual(i.read_sector0(self.img), sector)
                self.assertEqual(self.old_entries(), entries)
                self.assertEqual(self.contents()[0][i.MIB:], files)

    def test_a_partition_tool_that_writes_and_then_fails_leaves_sector_zero_as_it_was(self):
        sector = self.odd_sector0(b"the boot code.")
        for swapped in (False, True):
            number = ["13"]
            failure = i.sp.CalledProcessError(4, ["sgdisk"])

            def sgdisk(*a):
                self.write_boot_code(b"something else")
                number[0] = "14" if swapped else "13"
                raise failure
            with self.subTest(swapped=swapped), patch.object(i, "run", sgdisk), patch.object(i, "note"), \
                 patch.object(i.fcntl, "ioctl", lambda f, request, n: n.__setitem__(slice(None), int(number[0]).to_bytes(8, i.sys.byteorder))):
                with self.assertRaises(Exception) as caught:
                    i.change_table(self.disk, "13", sector, "-d", "2")
                if swapped:  # not the chosen drive any more: nothing is written, and both reasons are named
                    self.assertRegex(str(caught.exception), "sgdisk.* exit status 4.*sector 0 could not be .*removed or replaced")
                    self.assertEqual(i.read_sector0(self.img)[:14], b"something else")
                else:
                    self.assertIs(caught.exception, failure)
                    self.assertEqual(i.read_sector0(self.img), sector)

    def test_a_sector_zero_that_something_else_changed_meanwhile_is_left_alone(self):
        self.odd_sector0(b"the boot code.")
        with self.assertRaisesRegex(RuntimeError, "Something else changed sector 0"):
            self.install(lambda: self.write_boot_code(b"a newer loader"))
        self.assertEqual(i.read_sector0(self.img)[:14], b"a newer loader")
        self.assertEqual([p["name"] for p in i.gpt(self.img)["parts"]][2:], list(i.PART_NAMES))  # the final change was not made

    def assert_refused(self, why):
        found, said = self.listed()
        self.assertEqual(found, [])
        self.assertRegex(said, "serial ending 123456   Not offered: .*" + why)
        before = self.contents()
        with self.assertRaisesRegex(RuntimeError, "was not touched: .*" + why):
            self.prepare(i.free_regions(i.gpt(self.img))[0])
        self.assertEqual(self.contents(), before)

    def test_an_ordinary_drive_is_offered_and_keeps_what_it_has(self):
        (found,), said = self.listed()
        self.assertEqual((found[1], said), ("13", ""))
        files = self.contents()[0][i.MIB:]
        parts, nums = self.prepare(found[3][0])
        self.assertEqual(nums, (3, 4, 5))
        self.assertEqual([p["name"] for p in i.gpt(self.img)["parts"]][2:], ["Anathema EFI", "Anathema macOS", "Anathema build"])
        self.assertEqual(self.contents()[0][i.MIB:], files)
        self.assertIsNone(i.table_problem(self.img))

    def test_a_table_that_ends_before_the_drive_does(self):
        # a mirror made by the mainboard or mdadm 1.0: the last sectors belong to the RAID
        with open(self.img, "r+b") as f:
            f.truncate(self.size + i.GIB)
            f.seek(-65536, 2)
            f.write(b"RAIDMETA" * 8192)
        self.assert_refused("not at the end of the drive")

    def test_copies_that_differ_or_are_damaged(self):
        with open(self.img, "rb") as f:
            f.seek(-33 * i.SECTOR, 2)
            old = f.read()
        self.sgdisk("-c", "2:renamed")
        with open(self.img, "r+b") as f:
            f.seek(-33 * i.SECTOR, 2)
            f.write(old)
        self.assert_refused("differ")
        with open(self.img, "r+b") as f:
            f.seek(-33 * i.SECTOR, 2)
            f.write(bytes(33 * i.SECTOR))
        self.assert_refused("not at the end of the drive")

    def test_a_signature_on_the_drive_itself(self):
        real = i.output
        with patch.object(i, "output", lambda *a: real(*a) + ("\nlinux_raid_member" if a[0] == "wipefs" else "")):
            self.assert_refused("signature .linux_raid_member.")

    def test_a_drive_marked_as_a_raid_member(self):
        self.disk["fstype"] = "isw_raid_member"
        found, said = self.listed()
        self.assertEqual(found, [])
        self.assertIn("marked as isw_raid_member", said)

    def test_a_drive_swapped_while_the_list_is_on_the_screen(self):
        now = ["13"]
        region = i.free_regions(i.gpt(self.img))[0]

        def swap(prompt):
            now[0] = "14"
            return "1"
        with patch.object(i, "generation", lambda d: now[0]), patch.object(i, "disks", return_value=[self.disk]), \
             patch.object(i, "live_disk_or_none", return_value=None), patch.object(i.re, "fullmatch", return_value=True), \
             contextlib.redirect_stdout(io.StringIO()), patch("builtins.input", side_effect=swap):
            disk, seq, region = i.select_beside()
            with self.assertRaisesRegex(RuntimeError, "replaced"):
                i.prepare_beside(disk, seq, region, i.ROOT_MIN)

    def prepare_with(self, after, answers=True):
        """prepare_beside() where `after(command, now)` runs after each step, and may put another drive in place by
        setting now[0]. Without `answers` the kernel does not know the query on the open drive."""
        now, calls = ["13"], []
        lengths = iter([i.ESP, i.ROOT_MIN, 10 ** 15])
        run, output, problem = i.run, i.output, i.table_problem
        quiet = {"stdout": i.sp.DEVNULL, "stderr": i.sp.DEVNULL}

        def fake_run(*a, **k):
            calls.append(a[0])
            if a[0] != "udevadm":
                run(*a, **quiet, **k)
            after(a[0], now)

        def looked(path):
            found = problem(path)
            after("look", now)
            return found

        def ioctl(f, request, number):
            self.assertEqual((request, f.name), (0x80081280, "/dev/" + self.disk["name"]))
            if not answers:
                raise OSError(25, "Inappropriate ioctl for device")
            number[:] = int(now[0]).to_bytes(8, i.sys.byteorder)
        region = i.free_regions(i.gpt(self.img))[0]
        with patch.object(i, "generation", lambda d: now[0]), patch.object(i, "note"), patch.object(i, "run", fake_run), \
             patch.object(i, "table_problem", looked), patch.object(i.fcntl, "ioctl", ioctl), \
             patch.object(i, "output", lambda *a: str(next(lengths)) if a[0] == "blockdev" else output(*a)):
            try:
                i.prepare_beside(self.disk, "13", region, i.ROOT_MIN)
                return calls, None
            except (RuntimeError, OSError) as err:
                return calls, str(err)

    def write_boot_code(self, code):
        with open(self.img, "r+b") as f:
            f.write(code)

    def test_a_drive_swapped_while_the_table_is_looked_at(self):
        before = self.contents()

        def after(step, now):
            if step == "look":
                now[0] = "14"
        self.assertEqual(self.prepare_with(after), ([], "Drive was removed or replaced"))
        self.assertEqual(self.contents(), before)

    def test_a_kernel_that_cannot_answer_stops_it_before_the_first_write(self):
        before = self.contents()
        calls, err = self.prepare_with(lambda step, now: None, answers=False)
        self.assertEqual(calls, [])
        self.assertIn("Inappropriate ioctl", err)
        self.assertEqual(self.contents(), before)

    def test_sector_zero_is_put_back_only_on_the_same_drive(self):
        for other in (False, True):
            def after(step, now):
                if step == "sgdisk":  # this drive after a partition tool that rewrites the sector, or another drive
                    self.write_boot_code(b"something else")
                    now[0] = "14" if other else "13"
            with self.subTest(other=other):
                self.write_boot_code(b"the boot code.")
                calls, err = self.prepare_with(after)
                self.assertEqual(err, "Drive was removed or replaced" if other else None)
                self.assertEqual(i.read_sector0(self.img)[:14], b"something else" if other else b"the boot code.")
                self.sgdisk("-d", "3", "-d", "4", "-d", "5")


def part(num, name, kind="0FC63DAF-8483-4772-8E79-3D69D8477DE4", start=2048, size=1000):
    return {"num": num, "start": start * num, "size": size, "type": kind, "uuid": "X", "name": name}


UUID = "11111111-2222-3333-4444-555555555555"
LUKS = "CA7D7CCB-63ED-4C53-861C-1742536059CC"
HALFWAY = {"first": 34, "last": 10**9, "parts": [part(1, "Anathema EFI"), part(2, "Anathema macOS"),
                                                  part(3, "Anathema build", LUKS)]}
GPT_DISK = dict(EMPTY, model="Test SSD", pttype="gpt", children=[{"name": "nvme0n1p1", "mountpoints": [None]}])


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
             patch.object(i, "generation", return_value="5"), patch.object(i, "held", any_drive), patch.object(i, "gpt", return_value=table), \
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
             patch.object(i, "generation", return_value="5"), patch.object(i, "held", any_drive), patch.object(i, "gpt", side_effect=lambda p: next(seen)), \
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
            for at in i.sample_places(i.MIN_DISK):
                f.seek(at)
                f.write(b"left of the build area")
            f.flush()
            self.assertFalse(i.reads_empty(f.name))
            i.clear_sample_places(f.name)
            self.assertTrue(i.reads_empty(f.name))

    def test_nothing_to_erase(self):
        with patch.object(i, "disks", return_value=[EMPTY]), patch.object(i, "live_disk_or_none", return_value=None):
            with self.assertRaisesRegex(RuntimeError, "No drive with an unfinished"):
                i.erase_unfinished()

    def test_partitions_are_named_when_made(self):
        disk = dict(EMPTY, size=256 * i.GIB)
        lengths = iter([i.ESP, i.ROOT_DEFAULT, 100 * i.GIB])
        with patch.object(i, "disks", return_value=[disk]), patch.object(i, "blank", return_value="/dev/nvme0n1"), \
             patch.object(i, "held", any_drive), patch.object(i, "run") as command, \
             patch.object(i, "output", side_effect=lambda *a: "nvme0n1" if "PKNAME" in a[2] else str(next(lengths))):
            i.prepare(disk, "13", i.ROOT_DEFAULT)
        args = command.call_args_list[0].args
        names = [args[n + 1] for n, a in enumerate(args) if a == "-c"]
        self.assertEqual(names, [f"{k}:{v}" for k, v in zip("123", i.PART_NAMES)])
        self.assertEqual(i.PART_NAMES, ("Anathema EFI", "Anathema macOS", "Anathema build"))


class FinishingTests(unittest.TestCase):
    def menu(self, answers, dev=False, erase_error=None):
        said = []
        with patch.object(i, "check_assets"), patch.object(i, "watch_memory"), patch.object(i, "dev_mode", return_value=dev), \
             patch.object(i, "install") as install, patch.object(i, "erase_unfinished", side_effect=erase_error) as erase, \
             patch.object(i, "save_log") as save, patch.object(i, "run"), patch.object(i, "note"), \
             patch("builtins.input", side_effect=answers), patch("builtins.print", side_effect=lambda *a, **k: said.append(" ".join(map(str, a)))):
            i.main()
        return said, install, erase, save

    def test_menu_7_is_hidden_without_the_dev_flag(self):
        said, install, _, _ = self.menu(["7", "0"])
        self.assertFalse(any(line.startswith("7 ") for line in said))
        install.assert_not_called()

    def test_menu_7_with_the_dev_flag(self):
        said, install, _, _ = self.menu(["7", "0"], dev=True)
        self.assertTrue(any(line.startswith("7 ") and "developers" in line for line in said))
        install.assert_called_once_with(tail=True)

    def test_dev_flag_sources(self):
        with patch.object(Path, "read_text", return_value="quiet anathema.dev splash"):
            self.assertTrue(i.dev_mode())
        with patch.object(Path, "read_text", return_value="quiet splash"), patch.dict(i.os.environ, {"ANATHEMA_DEV": ""}):
            self.assertFalse(i.dev_mode())
        with patch.object(Path, "read_text", return_value="quiet"), patch.dict(i.os.environ, {"ANATHEMA_DEV": "1"}):
            self.assertTrue(i.dev_mode())

    def test_menu_9_and_the_log_at_power_off_and_after_a_failure(self):
        _, _, erase, save = self.menu(["9", "0"])
        erase.assert_called_once_with()
        save.assert_called_with("poweroff")
        _, _, _, save = self.menu(["9", "0"], erase_error=RuntimeError("boom"))
        save.assert_any_call("stopped")

    def test_log_is_copied_with_a_timestamp_and_synced(self):
        with tempfile.TemporaryDirectory() as tmp:
            medium, log = Path(tmp) / "medium", Path(tmp) / "install.log"
            medium.mkdir()
            log.write_text("[0.0s] hello\n")
            calls = []
            with patch.object(i, "LOG", log), patch.object(Path, "is_mount", return_value=True), \
                 patch.object(i.sp, "run", side_effect=lambda a, **k: calls.append(a) or type("R", (), {"returncode": 0})()):
                saved = i.save_log("done", medium)
            self.assertRegex(saved.name, r"^anathema-\d{8}-\d{6}-done\.log$")
            self.assertEqual(saved.parent, medium / "logs")
            self.assertEqual(saved.read_text(), "[0.0s] hello\n")
            self.assertIn(["sync"], calls)
            self.assertEqual(calls[0][:3], ["mount", "-o", "remount,rw"])
            self.assertEqual(calls[-1][:3], ["mount", "-o", "remount,ro"])

    def test_log_saving_never_raises(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "install.log"
            log.write_text("x")
            with patch.object(i, "LOG", log), patch.object(Path, "is_mount", return_value=True), \
                 patch.object(i.sp, "run", return_value=type("R", (), {"returncode": 1})()), \
                 patch.object(i.shutil, "copyfile", side_effect=OSError("read-only")):
                self.assertIsNone(i.save_log("done", Path(tmp) / "medium-gone"))
            with patch.object(i, "LOG", Path(tmp) / "none"):
                self.assertIsNone(i.save_log("done"))

    def test_one_minimum_number_in_the_messages_and_the_readme(self):
        readme = (Path(__file__).parent / "README.md").read_text()
        self.assertEqual(i.MIN_DISK_GIB, 103)
        self.assertEqual(i.MIN_REGION_GIB, 102)
        self.assertIn(f"at least {i.MIN_DISK_GIB} GiB (a nominal", readme)
        self.assertIn(f"needs at least {i.MIN_REGION_GIB} GiB of free space", readme)
        self.assertGreaterEqual(i.MIN_DISK_GIB * i.GIB, i.MIN_DISK)
        self.assertLess((i.MIN_DISK_GIB - 1) * i.GIB, i.MIN_DISK)
        self.assertGreaterEqual(i.MIN_REGION_GIB * i.GIB, i.MIN_REGION)
        self.assertLess((i.MIN_REGION_GIB - 1) * i.GIB, i.MIN_REGION)
        with patch.object(i, "beside_candidates", return_value=[]), patch.object(i, "disks", return_value=[]), \
             patch.object(i, "live_disk_or_none", return_value=None):
            with self.assertRaisesRegex(RuntimeError, f"at least {i.MIN_REGION_GIB} GiB"):
                i.select_beside()
        with patch.object(i, "disks", return_value=[]):
            with self.assertRaisesRegex(RuntimeError, f"at least {i.MIN_DISK_GIB} GiB"):
                i.select_disk()


FINAL = {"first": 34, "last": 10**9, "parts": [part(1, "Anathema EFI", "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"),
                                               part(2, "Anathema macOS", "7C3457EF-0000-11AA-AA11-00306543ECAC")]}


class SwapTests(unittest.TestCase):
    """Menus 4, 8 and 9 from the choice to the last write, with another drive plugged in at each moment in turn."""

    def erase(self, bay):
        answers = iter([("choice", "nvme0n1"), ("phrase", "ERASE UNFINISHED nvme0n1 123456")])
        with bay.installer(), patch.object(i, "disks", return_value=[GPT_DISK]), patch.object(i, "gpt", return_value=HALFWAY), \
             patch.object(i, "partition_signatures", return_value=set()), \
             patch.object(i, "release_build_area", lambda: bay.moment("release")), \
             patch.object(i, "clear_sample_places", lambda path: bay.run("zeros", path)), \
             patch("builtins.input", side_effect=lambda prompt: bay.moment(*next(answers))):
            i.erase_unfinished()

    def install(self, bay, beside=False):
        disk = dict(EMPTY, model="Test SSD", size=512 * i.GIB)
        region = i.free_regions(WINDOWS)[0]
        lengths = iter([i.ESP, i.ROOT_MIN, 10 ** 15])
        tables = iter([WINDOWS, BesideTests().after(WINDOWS, (5, 6, 7))])
        boot = mbr_sector(boot=b"boot code")

        def engine(what, *args, **kw):
            if what == "build":
                out = args[args.index("--out") + 1]
                for name, data in (("volume-uuid", UUID), ("esp/EFI/BOOT/BOOTX64.EFI", "loader"), ("esp/anathema/xkernel", "k"),
                                   ("esp/anathema/xkc.bin", "c"), ("esp/anathema/xargs.txt", "boot-uuid=" + UUID)):
                    (out / name).parent.mkdir(parents=True, exist_ok=True)
                    (out / name).write_text(data)
            return "terms"

        def sector0(path):  # the partition tool changes it, and beside other systems it has to be put back
            return PROTECTIVE if not beside or bay.calls[-1:] == [("sgdisk", 5)] else boot
        real = tempfile.TemporaryDirectory
        phrase = ("INSTALL BESIDE" if beside else "ERASE") + " nvme0n1 123456"
        with real() as tmp, bay.installer(), patch.dict(i.os.environ), patch.object(i.Path, "is_file", return_value=True), \
             patch.object(i.tempfile, "TemporaryDirectory", lambda dir: real()), patch.object(i.getpass, "getpass", return_value="password"), \
             patch("builtins.input", side_effect=["AGREE", phrase]), \
             patch.multiple(i, WORK=Path(tmp) / "work", MAPPER=tmp + "/ana-build", engine=engine, read_sector0=sector0,
                            gpt=lambda path: next(tables), disks=lambda: [disk], select_disk=lambda usb: (disk, "5"),
                            select_beside=lambda: (disk, "5", region), choose_root=lambda d: i.ROOT_MIN,
                            blank=lambda d: "/dev/nvme0n1", table_problem=lambda path: None,
                            output=lambda *a: "nvme0n1" if a[0] == "lsblk" else str(next(lengths)),
                            copy_verified=lambda image, device, size: bay.run("copy", device),
                            **{name: (lambda *a: None) for name in ("check_assets", "processor_gate", "watch_scratch", "wait_online",
                                                                    "boot_entry", "save_log")}):
            i.install(beside=beside)

    MENUS = (("menu 4", lambda t, bay: t.install(bay), ["sgdisk", "cryptsetup", "copy", "sgdisk", "mren"]),
             ("menu 8", lambda t, bay: t.install(bay, beside=True), ["sgdisk", "write", "cryptsetup", "copy", "sgdisk", "write", "mren"]),
             ("menu 9", lambda t, bay: t.erase(bay), ["wipefs"] * 3 + ["sgdisk", "wipefs", "zeros"]))

    def test_no_moment_to_swap_the_drive_leads_to_a_write_on_the_other_one(self):
        for name, menu, commands in self.MENUS:
            bay = Bay(None)
            menu(self, bay)
            self.assertEqual(bay.calls, [(c, 5) for c in commands], name)
            self.assertEqual(bay.holders, 0, name)
            for when in (["choice", "phrase", "release"] if name == "menu 9" else []) + list(range(1, bay.count + 1)):
                with self.subTest(name, when=when):
                    bay = Bay(when)
                    with self.assertRaises((RuntimeError, OSError)):
                        menu(self, bay)
                    self.assertEqual([c for c in bay.calls if c[1] != 5], [])
                    self.assertEqual(bay.holders, 0)

    def test_a_check_before_each_command_alone_would_not_do(self):
        @contextlib.contextmanager
        def checked(d, seq):
            i.confirm_drive(d, seq)
            yield
        for name, menu, commands in self.MENUS:
            with self.subTest(name), patch.object(i, "held", checked):
                bay = Bay(1)
                with contextlib.suppress(RuntimeError, OSError):
                    menu(self, bay)
                self.assertIn((commands[0], 6), bay.calls)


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
                 patch.object(i, "held", any_drive), patch.object(i, "note"), \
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
        with patch.object(i, "run", side_effect=fake_run), patch.object(i, "held", any_drive), patch.object(i, "note"), \
             patch.object(i.sp, "run", return_value=type("R", (), {"stdout": b"loader"})()):
            i.install_loader("/dev/x1", good, EMPTY, "1")
            self.assertEqual(calls[0][:1], ["mren"])
            self.assertEqual(calls[0][-2:], ["::EFI/BOOT/BOOTX64.LDR", "::EFI/BOOT/BOOTX64.EFI"])
            self.assertEqual(calls[1], ["sync"])
            with self.assertRaisesRegex(RuntimeError, "does not match"):
                i.install_loader("/dev/x1", "0" * 64, EMPTY, "1")

    def test_install_order_finalizes_the_table_before_naming_the_loader(self):
        src = (Path(__file__).parent / "installer.py").read_text()
        body = src[src.index("def install("):src.index("def dev_mode")]
        final = body.index('"-t", first + ":ef00"')
        sync = body.index('run("sync")', final)
        loader = body.index("install_loader(efi, loader, disk, seq)")
        entry = body.index("boot_entry(")
        self.assertLess(final, sync)
        self.assertLess(sync, loader)
        self.assertLess(loader, entry)
        self.assertNotIn("BOOTX64.EFI", body)  # the install flow never names the loader itself


@unittest.skipUnless(all(map(i.shutil.which, ("mkfs.fat", "mcopy", "mmd", "mren", "mdir"))), "needs mtools and dosfstools")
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
        with patch.object(i, "held", any_drive), patch.object(i, "note"), contextlib.redirect_stdout(io.StringIO()), \
             patch.object(i, "copy_verified", lambda src, dst, size: i.shutil.copyfile(src, dst)):
            i.populate(self.esp, self.tmp / "out", {}, "1")

    def finish(self):
        with patch.object(i, "held", any_drive), patch.object(i, "note"):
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
             patch.object(i, "unfinished_candidates", return_value=[(GPT_DISK, "5")]), patch.object(i, "held", any_drive), \
             patch.object(i, "gpt", return_value=FINAL), patch.object(i, "partition_signatures", return_value=set()), \
             patch.object(i, "partition", lambda path, n: self.esp), patch.object(i, "release_build_area"), patch.object(i, "note"), \
             patch.object(i, "run", side_effect=lambda *a, **k: calls.append(a)), contextlib.redirect_stdout(io.StringIO()), \
             patch("builtins.input", side_effect=["nvme0n1", "ERASE UNFINISHED nvme0n1 123456"]):
            with self.assertRaisesRegex(RuntimeError, "changed"):
                i.erase_unfinished()
        self.assertEqual(calls, [])


class ProcessorTests(unittest.TestCase):
    def gate(self, events, answers=()):
        def fake_engine(*args, events=None, **k):
            if events is not None:
                events.extend(events_in)
        events_in = events
        said, notes = [], []
        with patch.object(i, "engine", side_effect=fake_engine), patch.object(i, "note", side_effect=notes.append), \
             patch("builtins.input", side_effect=list(answers)), \
             patch("builtins.print", side_effect=lambda *a, **k: said.append(" ".join(map(str, a)))):
            try:
                i.processor_gate("nvme0n1")
                return said, notes, None
            except RuntimeError as err:
                return said, notes, str(err)

    def cpu(self, status, detail="not tried yet"):
        return [{"event": "check", "item": "cpu", "name": "Intel Core Ultra 7", "status": status, "detail": detail}]

    def test_known_processors_go_straight_through(self):
        for status in ("supported", "partial"):
            said, notes, err = self.gate(self.cpu(status))
            self.assertIsNone(err)
            self.assertEqual(len([n for n in notes if "processor" in n]), 1)
            self.assertFalse(any("WARNING" in line for line in said))

    def test_unknown_processor_needs_the_typed_phrase(self):
        for status in ("unknown", "unsupported"):
            said, notes, err = self.gate(self.cpu(status), ["TRY ANYWAY nvme0n1"])
            self.assertIsNone(err)
            self.assertTrue(any("WARNING" in line and "Intel Core Ultra 7" in line for line in said))
            self.assertTrue(any("chose to try anyway" in n for n in notes))

    def test_anything_else_cancels_and_is_logged(self):
        for answer in ["", "try anyway nvme0n1", "TRY ANYWAY sda", "TRY ANYWAY"]:
            with self.subTest(answer=answer):
                said, notes, err = self.gate(self.cpu("unknown"), [answer])
                self.assertEqual(err, "Cancelled")
                self.assertTrue(any("cancelled" in n for n in notes))

    def test_no_processor_line_is_treated_as_unknown(self):
        said, notes, err = self.gate([], [""])
        self.assertEqual(err, "Cancelled")
        self.assertTrue(any("WARNING" in line for line in said))

    def test_install_runs_the_gate_right_after_the_drive_is_picked(self):
        src = (Path(__file__).parent / "installer.py").read_text()
        body = src[src.index("def install("):src.index("def dev_mode")]
        self.assertLess(body.index("disk, seq = select_disk(usb)"), body.index("processor_gate(disk[\"name\"])"))
        self.assertLess(body.index("processor_gate(disk[\"name\"])"), body.index("wait_online()"))
        self.assertLess(body.index("processor_gate(disk[\"name\"])"), body.index("Type {phrase} to begin"))


def mbr_sector(entries=((0xEE,),), boot=b"", sig=b"\x55\xaa"):
    sector = bytearray(512)
    sector[:len(boot)] = boot
    for n, (kind,) in enumerate(entries):
        sector[446 + 16 * n + 4] = kind
        sector[446 + 16 * n + 8:446 + 16 * n + 12] = (1).to_bytes(4, "little")
    sector[510:512] = sig
    return bytes(sector)


PROTECTIVE = mbr_sector()


class SectorZeroTests(unittest.TestCase):
    def test_protective_mbr_is_recognised(self):
        self.assertTrue(i.protective_mbr(PROTECTIVE))
        self.assertTrue(i.protective_mbr(mbr_sector(boot=b"\xeb\x63" + b"\x90" * 400)))  # boot code is fine
        for bad in (mbr_sector(entries=((0xEE,), (0x83,))), mbr_sector(entries=((0x83,),)), mbr_sector(sig=b"\x00\x00"),
                    bytes(512), PROTECTIVE[:511]):
            self.assertFalse(i.protective_mbr(bad))

    def test_hybrid_mbr_is_refused_before_anything_is_written(self):
        region = i.free_regions(WINDOWS)[0]
        hybrid = mbr_sector(entries=((0xEE,), (0x83,)))
        t = BesideTests()
        with self.assertRaisesRegex(RuntimeError, "hybrid"):
            t.run_prepare(region, [WINDOWS], sectors=[hybrid])

    def test_rewritten_sector_zero_is_put_back(self):
        region = i.free_regions(WINDOWS)[0]
        boot = mbr_sector(boot=b"\xeb\x63" + b"\x90" * 400)
        t = BesideTests()
        (parts, nums), calls, root = t.run_prepare(region, [WINDOWS, t.after(WINDOWS, (5, 6, 7))],
                                                   sectors=[boot, boot, PROTECTIVE, boot])
        self.assertEqual(len(t.writes), 1)  # the saved sector was written back, once
        with self.assertRaisesRegex(RuntimeError, "could not be restored"):
            t.run_prepare(region, [WINDOWS, t.after(WINDOWS, (5, 6, 7))], sectors=[boot, boot, PROTECTIVE, PROTECTIVE])

    def test_choosing_a_disk_with_a_hybrid_mbr_is_refused_at_once(self):
        region = i.free_regions(WINDOWS)[0]
        disk = dict(EMPTY, pttype="gpt", size=512 * i.GIB, name="nvme0n1", model="Test SSD")
        for sector, ok in ((mbr_sector(entries=((0xEE,), (0x83,))), False), (PROTECTIVE, True)):
            with patch.object(i, "beside_candidates", return_value=[(disk, "13", WINDOWS, [region])]), \
                 patch.object(i, "live_disk_or_none", return_value=None), patch.object(i, "disks", return_value=[disk]), \
                 patch.object(i, "read_sector0", return_value=sector), patch.object(i, "kept_listing", return_value=[]), \
                 patch("builtins.input", return_value="1"), patch("builtins.print"):
                if ok:
                    self.assertEqual(i.select_beside(), (disk, "13", region))
                else:
                    with self.assertRaisesRegex(RuntimeError, "hybrid or unusual MBR"):
                        i.select_beside()

    def test_untouched_sector_zero_is_not_written(self):
        region = i.free_regions(WINDOWS)[0]
        t = BesideTests()
        t.run_prepare(region, [WINDOWS, t.after(WINDOWS, (5, 6, 7))])
        self.assertEqual(t.writes, [])

    def test_usable_range_must_stay(self):
        moved_first = dict(WINDOWS, first=WINDOWS["first"] + 2048)
        moved_last = dict(WINDOWS, last=WINDOWS["last"] - 1)
        self.assertFalse(i.unchanged(WINDOWS, moved_first))
        self.assertFalse(i.unchanged(WINDOWS, moved_last))
        self.assertTrue(i.unchanged(WINDOWS, dict(WINDOWS)))


if __name__ == "__main__":
    unittest.main()
