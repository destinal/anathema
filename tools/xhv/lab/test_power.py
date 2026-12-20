#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""power.py's plug handling against a stand-in plug: going away, coming back, switch commands meanwhile."""

import asyncio
import os
import subprocess
import sys
import tempfile
import time
import unittest

import power


class Plug:
    def __init__(self):
        self.there, self.on, self.sent, self.reads = True, True, [], 0

    async def read(self, _c, _cfg):
        self.reads += 1
        if not self.there:
            await asyncio.sleep(60)  # a dead session: no answer, no error
        return self.on

    async def measure(self, c, cfg):
        return {"relay": "on" if await self.read(c, cfg) else "off", "watts": 1.0}

    async def send(self, _c, _cfg, on):
        if not self.there:
            await asyncio.sleep(60)
        self.sent.append(on)
        self.on = on


class Switch(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        power.READ_SECS, power.SEND_SECS = 0.2, 0.1

    async def test_there(self):
        p = Plug()
        self.assertFalse(await power.switch(None, {}, False, 1, p.read, p.send))
        self.assertEqual(p.sent, [False])

    async def test_waits_for_the_plug(self):
        p = Plug()
        p.there = False
        asyncio.get_running_loop().call_later(1, setattr, p, "there", True)
        self.assertFalse(await power.switch(None, {}, False, 10, p.read, p.send))
        self.assertEqual(p.sent, [False])

    async def test_gone_fails_and_never_runs_late(self):
        p = Plug()
        p.there = False
        t = time.monotonic()
        with self.assertRaises(SystemExit) as e:
            await power.switch(None, {}, False, 1, p.read, p.send)
        self.assertIn("NOT switched off", str(e.exception))
        self.assertLess(time.monotonic() - t, 3)
        p.there = True
        await asyncio.sleep(0.5)
        self.assertEqual((p.sent, p.on), ([], True))

    async def test_lost_answer_is_not_sent_twice(self):
        p = Plug()

        async def send(c, cfg, on):
            await p.send(c, cfg, on)
            raise TimeoutError
        self.assertFalse(await power.switch(None, {}, False, 5, p.read, send))
        self.assertEqual(p.sent, [False])


class Watch(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        power.READ_SECS = 0.1

    async def run_watch(self, seen, retry, steps):
        p, log, out, done = Plug(), [], [], []
        t = asyncio.create_task(power.watch(None, {}, 0.05, log.append, out.append, p.measure, lambda: seen(p),
                                            lambda: bool(done), retry))
        for secs, change in steps:
            await asyncio.sleep(secs)
            for k, v in change.items():
                setattr(p, k, v)
        done.append(1)
        await t
        return p, log, out

    async def test_gone_and_back_once_each(self):
        p, log, out = await self.run_watch(lambda p: None, 0.2, [
            (0.3, {"there": False}), (1.5, {"there": True, "on": False}), (1, {})])
        self.assertEqual([l.split(" since")[0].split(" after")[0] for l in log], ["plug gone", "plug back"])
        self.assertIn("switch off", log[1])
        self.assertEqual(p.sent, [])  # reconnecting never switches
        self.assertIn("relay=off", out[-1])

    async def test_one_lost_reading_is_not_gone(self):
        _, log, _ = await self.run_watch(lambda p: None, 0.2, [(0.3, {"there": False}), (0.08, {"there": True}), (0.5, {})])
        self.assertEqual(log, [])

    async def test_announcement_reconnects_at_once(self):
        _, log, out = await self.run_watch(lambda p: p.there, 30, [(0.3, {"there": False}), (1, {"there": True}), (2, {})])
        self.assertEqual(len(log), 3)
        self.assertIn("announces itself", log[1])
        self.assertIn("plug back", log[2])
        self.assertIn("relay=on", out[-1])


class Lock(unittest.TestCase):
    def test_only_one(self):
        with tempfile.TemporaryDirectory() as d:
            f = power.only_one(d, "x", "it")
            r = subprocess.run([sys.executable, "-c", f"import power; power.only_one({d!r}, 'x', 'it')"],
                               cwd=os.path.dirname(os.path.abspath(__file__)), capture_output=True, text=True)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("running already", r.stderr)
            f.close()


if __name__ == "__main__":
    unittest.main()
