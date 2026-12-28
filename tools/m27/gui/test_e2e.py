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


class RegionPage(unittest.TestCase):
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
