"""Tests for census.py: a made-up census folder (two reports, a serial log, a unified log) is grouped by signature.
cd tools/m27/test/crash-census && python3 -m unittest test_census"""
import json, tempfile, unittest
from pathlib import Path

import census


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
        (o / "serial.log").write_text(
            "boot\n"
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
        self.assertEqual(len(evs), 5)
        self.assertEqual(len(reports), 3)
        self.assertEqual(panics, [])
        hows = {(x["svc"], x["how"]) for x in exits}
        self.assertIn(("com.apple.icdd", "crashed"), hows)
        self.assertIn(("com.apple.security.xprotectd", "ran too short (respawn pushed out)"), hows)

    def test_abort_frames_skipped(self):
        r = census.parse_ips(self.out / "data" / "out" / "sys" / "mds-2026-12-21-100000.ips")
        self.assertEqual(r["frames"][0], "Foundation`-[NSString foo]+4")


if __name__ == "__main__":
    unittest.main()
