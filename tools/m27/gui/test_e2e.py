#!/usr/bin/env python3
"""looks_like of e2e.py on drawn screens (real ones show Apple's artwork, so none is kept here), and who drew them: python3 test_e2e.py"""
import os
import random
import sys
import tempfile
import unittest
from importlib.machinery import SourceFileLoader
from pathlib import Path

sys.dont_write_bytecode = True
e2e = SourceFileLoader("e2e", str(Path(__file__).resolve().parent / "e2e.py")).load_module()


class Screen:
    def __init__(self, w=1280, h=800, colour=(0, 0, 0)):
        self.w, self.h, self.px = w, h, bytearray(bytes(colour) * (w * h))

    def box(self, x, y, w, h, colour):
        for r in range(y, y + h):
            self.px[3 * (r * self.w + x):3 * (r * self.w + x + w)] = bytes(colour) * w
        return self

    def wallpaper(self):
        r = random.Random(1)
        for y in range(0, self.h, 9):
            x = 0
            while x < self.w:  # patches of any width: a wallpaper has no rhythm
                n = min(5 + r.randrange(40), self.w - x)
                self.box(x, y, n, min(9, self.h - y), (150 + r.randrange(80), 90 + r.randrange(60), 40 + r.randrange(60)) if y > self.h // 2 else (200, 150, 110))
                x += n
        return self

    def dock(self, icons=20, size=44, gap=11):
        left = (self.w - icons * (size + gap)) // 2
        self.box(left - 8, self.h - 64, icons * (size + gap) + 8, 60, (130, 130, 130))
        r = random.Random(2)
        for i in range(icons):
            self.box(left + i * (size + gap), self.h - 56, size, size, [r.choice((30, 90, 250)) for _ in range(3)])
        return self

    def text(self, x, y, n, colour, w=2, h=10):
        for i in range(n):
            self.box(x + i * 2 * w, y, w, h, colour)
        return self

    def menu_bar(self, back=(240, 240, 240), ink=(0, 0, 0)):
        self.box(0, 0, self.w, 24, back)
        for i in range(6):
            self.text(20 + 45 * i, 7, 8, ink)
        return self

    def login(self, ink):
        self.text(self.w // 2 - 80, 90, 16, ink, w=5, h=50)
        for y in (660, 690, 710, 725):
            self.text(self.w // 2 - 50, y, 25, ink)
        return self

    def look(self):
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "s.ppm")
            Path(p).write_bytes(b"P6\n%d %d\n255\n" % (self.w, self.h) + self.px)
            m = e2e.looks_like(p)
        return e2e.says(m)


class LooksLike(unittest.TestCase):
    def test_desktop_on_any_wallpaper(self):
        for back in (Screen(), Screen(colour=(255, 255, 255)), Screen().wallpaper(), Screen(1920, 1080).wallpaper()):
            self.assertEqual(back.dock().menu_bar().look(), "desktop")

    def test_dark_menu_bar(self):
        self.assertEqual(Screen().wallpaper().dock().menu_bar((30, 30, 50), (255, 255, 255)).look(), "desktop")

    def test_dark_window_over_the_desktop(self):
        self.assertEqual(Screen().wallpaper().dock().menu_bar().box(0, 24, 1280, 700, (35, 40, 55)).look(), "desktop")

    def test_menu_bar_that_comes_late(self):
        self.assertEqual(Screen().wallpaper().dock().look(), "desktop, no menu bar")

    def test_not_yet_a_desktop(self):
        self.assertEqual(Screen().wallpaper().look(), "no Dock")
        self.assertEqual(Screen().wallpaper().menu_bar().look(), "no Dock")
        self.assertEqual(Screen().menu_bar().look(), "no Dock")

    def test_black_screen(self):
        self.assertEqual(Screen().look(), "dark")

    def test_login_window_in_grey_white_and_black(self):
        for back, ink in (((170, 170, 170), (40, 40, 40)), ((228, 228, 228), (40, 40, 40)), ((0, 0, 0), (70, 70, 70))):
            self.assertEqual(Screen(colour=back).login(ink).look(), "login window")

    def test_login_window_over_a_picture(self):
        self.assertEqual(Screen().wallpaper().login((250, 250, 250)).look(), "login window")


class CardDrew(unittest.TestCase):
    SHOW = "2026-12-24T22:00:00.000000Z virtio_gpu_cmd_res_flush res 0x1, w 1280, h 800, x 0, y 0\n"
    WORK = "2026-12-24T22:00:00.000000Z virtio_gpu_cmd_ctx_submit ctx 0x{:x}, size 64\n"

    def test_windowserver_on_the_card(self):
        f = e2e.card_drew((self.WORK.format(2) * 9 + self.WORK.format(14) + self.SHOW) * 30 + self.SHOW)
        self.assertEqual((f["card"], f["pictures"], f["after_work_of_one_program"]), (True, 31, 30))

    def test_the_processor_draws(self):
        self.assertFalse(e2e.card_drew("")["card"])
        self.assertFalse(e2e.card_drew(self.SHOW * 200)["card"])

    def test_programs_use_the_card_and_the_processor_draws(self):
        busy = (self.WORK.format(0x14) * 9 + self.SHOW * 4) * 40
        self.assertFalse(e2e.card_drew(busy)["card"])
        # many programs, each now and then: no one of them draws the screen
        self.assertFalse(e2e.card_drew("".join(self.WORK.format(i % 5) + self.SHOW for i in range(100)))["card"])

    def test_a_card_that_stood_still(self):
        self.assertFalse(e2e.card_drew((self.WORK.format(2) + self.SHOW) * 3)["card"])

    def test_the_card_of_this_host(self):
        with tempfile.TemporaryDirectory() as d:
            for node, driver in (("renderD128", "nouveau"), ("renderD129", "amdgpu")):
                (Path(d) / "drivers" / driver).mkdir(parents=True)
                (Path(d) / node / "device").mkdir(parents=True)
                (Path(d) / node / "device/driver").symlink_to(Path(d) / "drivers" / driver)
            self.assertEqual(e2e.render_node(Path(d)), "/dev/dri/renderD129")
            self.assertIsNone(e2e.render_node(Path(d) / "drivers"))


class ReadyFiles(unittest.TestCase):
    def test_a_click_waits_for_its_button(self):
        left = [2]

        def click(label):
            left[0] -= 1
            if left[0] >= 0:
                raise KeyError(label)
            return label
        self.assertEqual(e2e.patient(click, KeyError)("Erase and install"), "Erase and install")
        with self.assertRaises(KeyError):
            left[0] = 100
            e2e.patient(click, KeyError, seconds=1)("x")

    def test_the_region_page_is_waited_for(self):
        """Its state comes before its controls on a busy host: those of the drive page are still there."""
        class Screen:
            def __init__(self, shown): self.shown, self.asked, self.did = shown, 0, []
            def wait(self, test): assert test({"ui": {"screen": "Region", "dialog": "Pick"}})
            def find(self, label):
                self.asked += 1
                if label == "Next" or (self.asked > 4 and label == self.shown): return {"enabled": True}
                raise KeyError(label)
            def click(self, label): self.did.append(label)
            type = key = click
        chosen, open_ = Screen("Change the time zone"), Screen("Choose the time zone")
        e2e.region_page(chosen, "Berlin", KeyError)
        self.assertEqual(chosen.did, ["Next"])
        e2e.region_page(open_, "Berlin", KeyError)
        self.assertEqual(open_.did, ["Choose the time zone", "Berlin", "Enter", "Next"])
        self.assertTrue(min(chosen.asked, open_.asked) > 4)

    def test_no_drive_unless_asked(self):
        self.assertEqual(e2e.ready_drive(None, False), [])

    def test_the_drive_is_read_only_unless_it_is_filled(self):
        with tempfile.TemporaryDirectory() as d:
            store = Path(d, "store")
            with self.assertRaises(OSError):
                e2e.ready_drive(store, False)
            self.assertIn("cache=writeback", " ".join(e2e.ready_drive(store, True)))
            self.assertIn("readonly=on", " ".join(e2e.ready_drive(store, False)))
            store.write_bytes(bytes(512))
            with self.assertRaises(SystemExit):
                e2e.ready_drive(store, True)

    def test_the_line_says_whether_ready_files_were_used(self):
        r = {"seconds": 900.5, "smp": 14, "stages": [{"id": "download", "secs": 100.2}, {"id": "write", "secs": None}]}
        self.assertEqual(e2e.seconds_line(r, "x\n"), "SECONDS 900.5: download 100; 14 processors, no ready files")
        log = "1.0 core warn TEST: uses ready files: /dev/vda with 9 programs\n2.0 core info TEST: uses ready files: 1072 programs taken from the store, 0 added to it\n"
        self.assertIn("READY FILES (1072 programs taken", e2e.seconds_line(r, log))

    def test_pause_while(self):
        """stop when the flag is there, cont only after it is gone; without the flag the socket is not touched"""
        import json, socket, threading, time
        with tempfile.TemporaryDirectory() as t:
            flag, path, seen = Path(t) / "PAUSE", Path(t) / "q.sock", []
            self.assertEqual(e2e.pause_while(flag, path), 0)
            srv = socket.socket(socket.AF_UNIX); srv.bind(str(path)); srv.listen(1)

            def serve():
                c, _ = srv.accept(); f = c.makefile("rw"); f.write('{"QMP": {}}\n'); f.flush()
                for line in f:
                    seen.append((json.loads(line)["execute"], flag.exists())); f.write('{"return": {}}\n'); f.flush()
            threading.Thread(target=serve, daemon=True).start()
            flag.touch(); threading.Timer(0.5, flag.unlink).start()
            self.assertGreaterEqual(e2e.pause_while(flag, path, step=0.1), 0.4)
            srv.close()
        self.assertEqual(seen, [("qmp_capabilities", True), ("stop", True), ("cont", False)])


class FirmwareLicence(unittest.TestCase):
    """The card maker's licence page: a test declines it, or leaves it to a person and then presses nothing."""
    class Page:
        def __init__(self, answered_after=None):
            self.clicks, self.looks, self.after = [], 0, answered_after

        def state(self):
            self.looks += 1
            gone = "Go on without" in self.clicks or (self.after is not None and self.looks > self.after)
            return {"ui": {"screen": "Drive" if gone else "Licence"}}

        def widgets(self):
            return [{"label": "Go on without"}, {"label": "Agree"}]

        def click(self, label):
            self.clicks.append(label)

    def run_page(self, page, owner):
        now, clock = [0.0], e2e.time
        class Clock:
            monotonic = staticmethod(lambda: now[0])
            sleep = staticmethod(lambda s: now.__setitem__(0, now[0] + s))
        e2e.time = Clock
        try:
            return e2e.without_firmware(page, lambda name: None, owner)
        finally:
            e2e.time = clock

    def test_a_test_declines(self):
        page = self.Page()
        self.assertEqual(len(self.run_page(page, 0)), 1)
        self.assertEqual(page.clicks, ["Go on without"])

    def test_a_person_decides(self):
        page = self.Page(answered_after=200)  # five minutes: longer than a test waits
        self.assertEqual(len(self.run_page(page, 20)), 1)
        self.assertEqual(page.clicks, [])

    def test_nobody_there(self):
        page = self.Page()
        with self.assertRaises(SystemExit):
            self.run_page(page, 20)
        self.assertEqual(page.clicks, [])


class IdentityTick(unittest.TestCase):
    """The warning of the generated serial number, seen as the debug port shows it: the window's name and its buttons."""
    TICK, CONFIRM = "Give this Mac a generated serial number", "I understand, turn it on"

    class Page:
        def __init__(self, warns=True):
            self.dialog, self.on, self.clicks, self.warns = "None", False, [], warns

        def state(self):
            return {"ui": {"dialog": self.dialog}}

        def widgets(self):
            more = [{"label": "Cancel", "enabled": True}, {"label": IdentityTick.CONFIRM, "enabled": True}]
            return [{"label": IdentityTick.TICK, "enabled": True}] + (more if self.dialog == "Identity" else [])

        def click(self, label, kind=None):
            self.clicks.append(label)
            if label == IdentityTick.TICK and self.warns:
                self.dialog = "Identity"
            else:
                self.on, self.dialog = label != "Cancel", "None"

    def run_tick(self, page):
        clock, e2e.time = e2e.time, type("Clock", (), {"sleep": staticmethod(lambda s: None)})
        try:
            e2e.identity_tick(page, lambda name: None)
        finally:
            e2e.time = clock

    def test_cancelled_then_confirmed(self):
        page = self.Page()
        self.run_tick(page)
        self.assertEqual(page.clicks, [self.TICK, "Cancel", self.TICK, self.CONFIRM])
        self.assertTrue(page.on)

    def test_no_warning_is_an_error(self):
        with self.assertRaises(SystemExit):
            self.run_tick(self.Page(warns=False))


if __name__ == "__main__":
    unittest.main()
