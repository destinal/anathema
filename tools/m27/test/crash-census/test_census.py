"""Tests for census.py: a made-up census folder (two reports, a serial log, a unified log) is grouped by signature.
cd tools/m27/test/crash-census && python3 -m unittest test_census"""
import json, shutil, subprocess, tempfile, unittest
from pathlib import Path

import census
import frames
import walkstart


def ips(proc, pid, signal, frames, leb=None):
    head = {"bug_type": "309", "name": proc, "incident_id": f"INC-{proc}-{pid}"}
    body = {"procName": proc, "pid": pid, "exception": {"type": "EXC_CRASH", "signal": signal},
            "usedImages": [{"name": "libsystem_kernel.dylib"}, {"name": "Foundation"}, {"name": proc}],
            "threads": [{"triggered": True, "frames": frames}]}
    if leb:
        body["lastExceptionBacktrace"] = leb
    return json.dumps(head) + "\n" + json.dumps(body)


class CensusTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        o = Path(self.tmp.name)
        sys_ = o / "data" / "out" / "sys"
        sys_.mkdir(parents=True)
        abort = [{"imageIndex": 0, "symbol": "__pthread_kill", "symbolLocation": 10},
                 {"imageIndex": 1, "symbol": "-[NSString foo]", "symbolLocation": 4}]
        (sys_ / "mds-2026-12-21-100000.ips").write_text(ips("mds", 113, "SIGABRT", abort))
        # the same incident copied again (Retired/): counted once
        (sys_ / "Retired").mkdir()
        (sys_ / "Retired" / "mds-2026-12-21-100000.ips").write_text(ips("mds", 113, "SIGABRT", abort))
        (sys_ / "Finder-2026-12-21-100100.ips").write_text(
            ips("Finder", 400, "SIGSEGV", [{"imageIndex": 2, "imageOffset": 0x1234}]))
        (sys_ / "Maps-2026-12-21-100200.ips").write_text(
            ips("Maps", 1270, "SIGSEGV", [{"imageIndex": 1, "imageOffset": 0x99}]))
        (o / "serial.log").write_text(
            "boot\n"
            "m27aot-crash[MapsAppKitBundle:1270 uid 501] SIGSEGV(11) pc c+2041b73a7 addr 0\n"
            "m27aot-crash[mds:113 uid 0] SIGABRT(6) pc c+36407f6 addr 7ff807c907f6 arm-lr a+16a3f4\n"
            "  [113] bt c+367ea9b < c+37183f8 < i+90a825\n"
            "m27aot-crash[icdd:430 uid 501] SIGSEGV(11) pc c+9025700 addr 0 arm-lr a+3944\n"
            "  [430] bt 0 < i+e5945\n"
            "m27aot-crash[icdd:431 uid 501] SIGSEGV(11) pc c+9025700 addr 0 arm-lr a+3944\n"
            "Process[630] crashed: WindowManagerCon. Too many corpses being created.\n")
        (o / "data" / "out" / "log.txt").write_text(
            "2026-12-21 10:00:00.0 Df launchd[1:1] [gui/501/com.apple.icdd [430]:] service has crashed 1 times in a row (last was not dirty)\n"
            "2026-12-21 10:00:01.0 Df launchd[1:1] [system/com.apple.security.xprotectd:] Service only ran for 0 seconds. Pushing respawn out by 10 seconds.\n")
        self.out = o

    def tearDown(self):
        self.tmp.cleanup()

    def test_grouping(self):
        evs, exits, panics, reports = census.collect(self.out)
        sigs = {}
        for e in evs:
            sigs.setdefault(census.signature(e), []).append(e)
        # mds: report and serial line are one crash (same pid), keyed by the serial pc and arm call site
        self.assertEqual(len(sigs["mds | SIGABRT | pc c+36407f6 lr a+16a3f4"]), 1)
        self.assertEqual(sigs["mds | SIGABRT | pc c+36407f6 lr a+16a3f4"][0]["files"][0].endswith(".ips"), True)
        # two icdd crashes with the same site are one signature of count 2
        self.assertEqual(len(sigs["icdd | SIGSEGV | pc c+9025700 lr a+3944"]), 2)
        # a report with no serial line keeps its first frame
        self.assertIn("Finder | SIGSEGV | Finder+1234", sigs)
        # a crash the kernel dropped (too many corpses) still counts
        self.assertTrue(any(e["kind"] == "corpse-dropped" and e["pid"] == 630 for e in evs))
        # a serial line under another name than the report's, same pid: one crash
        self.assertEqual([e["proc"] for e in evs if e["pid"] == 1270], ["Maps"])
        self.assertEqual(len(evs), 6)
        self.assertEqual(len(reports), 4)
        self.assertEqual(panics, [])
        hows = {(x["svc"], x["how"]) for x in exits}
        self.assertIn(("com.apple.icdd", "crashed"), hows)
        self.assertIn(("com.apple.security.xprotectd", "ran too short (respawn pushed out)"), hows)

    def test_abort_frames_skipped(self):
        r = census.parse_ips(self.out / "data" / "out" / "sys" / "mds-2026-12-21-100000.ips")
        self.assertEqual(r["frames"][0], "Foundation`-[NSString foo]+4")

    def test_unfinished_run_is_void(self):
        """A boot that never got past the login screen has no crashes to show: that must not read as zero."""
        import contextlib, io, sys
        def run(*args):
            sys.argv = ["census.py", *map(str, args)]
            with contextlib.redirect_stdout(io.StringIO()) as o:
                try:
                    census.main()
                    return 0, o.getvalue()
                except SystemExit as e:
                    return e.code, o.getvalue()
        with tempfile.TemporaryDirectory() as t:
            stuck, good = Path(t, "stuck"), Path(t, "good")
            (stuck / "data").mkdir(parents=True); (good / "data" / "out").mkdir(parents=True)
            (stuck / "serial.log").write_text("boot\n")
            (stuck / "run.json").write_text(json.dumps({"error": "SystemExit('the desktop was not reached')", "collected": False}))
            (good / "data" / "out" / "done.txt").write_text("done\n"); (good / "run.json").write_text('{"collected": true}')
            rc, said = run(stuck)
            self.assertEqual(rc, census.VOID_RC); self.assertIn("VOID", said); self.assertIn("desktop was not reached", said)
            self.assertIsNone(json.loads((stuck / "census.json").read_text())["total"])
            self.assertIn("VOID", (stuck / "census.md").read_text().splitlines()[2])
            self.assertNotIn("|", (stuck / "census.md").read_text())            # no table that looks like a census
            self.assertEqual(run(good)[0], 0)
            # the walk was finished, but not every app of its own list was tried
            walk = 'app() {\n}\napp Finder\napp Safari https://example.com\napp "System Settings"\n'
            log = "06:58:35 walk start (sudo rc=0)\n06:58:35 open Finder\n06:59:20 open Safari\n"
            (good / "data" / "walk.sh").write_text(walk); (good / "data" / "walk.txt").write_text(log)
            rc, said = run(good)
            self.assertEqual(rc, census.VOID_RC); self.assertIn("only 2 of 3 apps", said)
            # one that was tried and did not open is a result, and is named
            (good / "data" / "walk.txt").write_text(log + "07:00:05 open System Settings\n07:00:06 open failed System Settings rc=1\n")
            self.assertEqual(run(good)[0], 0)
            self.assertIn("3 of 3 tried, NOT opened: System Settings rc=1", (good / "census.md").read_text())
            self.assertEqual(run("--compare", good / "census.json", stuck / "census.json")[0], census.VOID_RC)


def frame(path, w, h, fill, rects=()):
    px = bytearray(bytes(fill) * (w * h))
    for x0, y0, x1, y1, rgb in rects:
        for y in range(y0, y1):
            for x in range(x0, x1):
                px[3 * (y * w + x):3 * (y * w + x) + 3] = bytes(rgb)
    Path(path).write_bytes(f"P6\n{w} {h}\n255\n".encode() + px)


class FramesTest(unittest.TestCase):
    def test_continue_button(self):
        with tempfile.TemporaryDirectory() as d:
            # a white sheet with a grey pill (white text in it) at 732..860 x 605..641, as App Store's at 1280x800
            pill = [(400, 100, 880, 660, (255, 255, 255)), (400, 474, 880, 660, (128, 128, 128)),
                    (732, 605, 860, 641, (210, 210, 210)),
                    (770, 618, 776, 628, (250, 250, 250)), (790, 618, 796, 628, (250, 250, 250))]
            frame(f"{d}/a.ppm", 1280, 800, (60, 90, 140), pill)
            x, y = frames.continue_button(f"{d}/a.ppm")
            self.assertTrue(732 < x < 860 and 605 < y < 641, (x, y))
            # the same pill on white (Maps' Enable Notifications, App Store's Turn On) is not clicked
            frame(f"{d}/c.ppm", 1280, 800, (60, 90, 140), [pill[0]] + pill[2:])
            self.assertIsNone(frames.continue_button(f"{d}/c.ppm"))
            # a white window with grey text labels only (Finder) has none
            frame(f"{d}/b.ppm", 1280, 800, (60, 90, 140), [(400, 100, 1100, 700, (255, 255, 255)),
                                                         (700, 480, 704, 492, (200, 200, 200))])
            self.assertIsNone(frames.continue_button(f"{d}/b.ppm"))

    def test_changed(self):
        with tempfile.TemporaryDirectory() as d:
            frame(f"{d}/a.ppm", 200, 100, (0, 0, 0))
            frame(f"{d}/b.ppm", 200, 100, (0, 0, 0), [(100, 0, 200, 100, (255, 255, 255))])
            self.assertEqual(frames.changed(f"{d}/a.ppm", f"{d}/b.ppm", (0.5, 0, 1, 1)), 1.0)
            self.assertEqual(frames.changed(f"{d}/a.ppm", f"{d}/b.ppm", (0, 0, 0.5, 1)), 0.0)


class Shell:
    """A guest whose shell reads from `ready` s on. Keys typed before that are lost, or kept for later (keeps). A line that
    arrives whole starts walk.sh 2 s later, which refuses a second start."""
    def __init__(self, ready, keeps=False):
        self.t, self.ready, self.keeps, self.typed, self.starts, self.notes = 0.0, ready, keeps, [], [], []

    def monotonic(self): return self.t
    def sleep(self, s): self.t += s

    def type_line(self):
        self.t += 4
        self.typed.append(self.t)
        if self.t - 4 >= self.ready: self.starts.append(self.t + 2)
        elif self.keeps: self.starts.append(max(self.ready, self.t) + 2)

    def began(self): return any(s <= self.t for s in self.starts)

    def go(self): return walkstart.start_walk(self.type_line, lambda: None, self.began, self.notes.append, clock=self)


class WalkStart(unittest.TestCase):
    def test_a_good_run_keeps_its_clock(self):
        g = Shell(0)
        self.assertEqual(g.go(), 4)                    # counted from the typing, nothing before it
        self.assertEqual((len(g.typed), g.notes), (1, ["walk.sh started"]))
        self.assertLess(g.t, 4 + 150)                  # the watching fits into the wait that follows

    def test_shell_comes_late(self):
        for ready in (10, 60, 130):
            g = Shell(ready)
            self.assertEqual(g.go(), g.typed[-1]); self.assertGreater(len(g.typed), 1); self.assertGreaterEqual(g.typed[-1] - 4, ready)
            self.assertIn("walk.sh did not start (try 1)", g.notes)

    def test_shell_keeps_the_first_line(self):
        g = Shell(60, keeps=True); g.go()
        self.assertGreater(len(g.starts), 1)           # both lines run: walk.sh has to refuse the second

    def test_walk_refuses_a_second_start(self):
        src = Path(__file__).resolve().parent / "guest" / "walk.sh"
        with tempfile.TemporaryDirectory() as d:
            shutil.copy(src, d); Path(d, "pw").write_text("x"); Path(d, "walk.began").mkdir()
            r = subprocess.run(["sh", f"{d}/walk.sh", "1"], capture_output=True, timeout=20)
            self.assertEqual(r.returncode, 0); self.assertTrue(Path(d, "pw").exists()); self.assertFalse(Path(d, "walk.txt").exists())

    def test_never(self):
        with self.assertRaisesRegex(SystemExit, "never started"): Shell(10**6).go()


if __name__ == "__main__":
    unittest.main()
