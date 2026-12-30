"""Run the actual capture instructions on synthetic memory, never boot a guest."""
from contextlib import redirect_stdout
import io
import os
from pathlib import Path
import re
import struct
import unittest
from unittest.mock import patch

import unicorn as uc
from unicorn import x86_const as x

import panic_cpus as pc

REPO = Path(__file__).resolve().parents[3]
BASE = 0x10000000
TAIL = BASE + 0x608b000
STACK = 0x20000800
THREAD = 0x30000000
STATE = THREAD + 0x2000
ARGS = THREAD + 0x3000
CPUS = THREAD + 0x4000
TICKS = 251688420
REGS = [getattr(x, "UC_X86_REG_R" + s) for s in
        "AX BX CX DX SI DI BP 8 9 10 11 12 13 14 15".split()]


class Capture(unittest.TestCase):
    def put(self, addr, value, width=8):
        self.u.mem_write(addr, value.to_bytes(width, "little"))

    def setUp(self):
        u = self.u = uc.Uc(uc.UC_ARCH_X86, uc.UC_MODE_64)
        for addr, size in [(BASE, 0x1100000), (BASE + 0x6000000, 4096),
                           (TAIL, 4096), (STACK - 2048, 4096), (THREAD, 0x15000)]:
            u.mem_map(addr, size)
        u.mem_write(BASE + pc.CAVE, pc.assemble())
        for i, (site, _) in enumerate(pc.SITES):
            u.mem_write(BASE + site, pc.branch(site, pc.CAVE + 10*i))
        u.mem_write(BASE + 0x6000000, b"ANXLOG01")
        self.put(BASE + 0xe9ab48, TAIL - 0x3000)
        self.put(BASE + 0xe78fb8, 0x3000)
        self.put(BASE + 0x105c980, ARGS)
        u.mem_write(ARGS + 8, b"-v -anxcpus debug=0x14e\0")
        self.put(THREAD + 0x74, 0x10000)
        self.put(THREAD + 0x728, 12345)
        self.put(THREAD + 0x4c0, THREAD + 0x1000)
        self.put(THREAD + 0x1048, 9)
        self.put(BASE + 0xe8cf94, 12)
        for i in range(17):
            cpu = CPUS + i*4096
            self.put(BASE + 0xe7b060 + i*8, cpu)
            self.put(cpu, cpu)
            self.put(cpu + 0x20, i)
            self.put(cpu + 0x10, THREAD if i == 9 else 0xdead0000 + i)
            self.put(cpu + 0x48, 0x300000008)
            self.put(cpu + 0x54, 1, 4)
            self.put(cpu + 0x58, 0x100000002)
        for offset, ret in [(8, 0x28f8de), (0x68, 0x28fd31), (0xb8, 0x2a640c)]:
            self.put(STACK + 0x100 + offset, BASE + ret)
        self.put(STATE, 15)
        self.put(STATE + 0xa0, 2)
        self.put(STATE + 0xb8, BASE + 0x123456)
        self.put(STATE + 0xc0, 8)
        self.put(STATE + 0xc8, 0x46)
        self.put(STATE + 0xd0, STATE + 0x100)
        self.put(STATE + 0x70, STATE + 0x200)
        self.put(STATE + 0x200, STATE + 0x220)
        self.put(STATE + 0x208, 0x1234)
        self.put(STATE + 0x228, 0x5678)

    def invoke(self, hook=0, cpu=6, state=STATE):
        site, target = pc.SITES[hook]
        u = self.u
        u.reg_write(x.UC_X86_REG_GS_BASE, CPUS + 4096*cpu)
        u.reg_write(x.UC_X86_REG_RSP, STACK)
        before = [0, state if hook else 0xf000000, 0x10000, TICKS, THREAD + 0x74,
                  state if hook == 1 else 0xcafe, STACK + 0x100, 100, 100 + TICKS,
                  10, 11, 12, 13, 14, 15]
        for reg, value in zip(REGS, before):
            u.reg_write(reg, value)
        u.emu_start(BASE + site, BASE + target, count=100000)
        self.assertEqual(u.reg_read(x.UC_X86_REG_RIP), BASE + target)
        self.assertEqual([u.reg_read(r) for r in REGS], before)
        self.assertEqual(u.reg_read(x.UC_X86_REG_RSP), STACK - 8)
        self.assertEqual(u.mem_read(STACK - 8, 8), struct.pack("<Q", BASE + site + 5))

    def log(self):
        data = bytes(self.u.mem_read(TAIL, 4096)).replace(b"\0", b"")
        return b"\n== panic / debug buffer ==\npanic text" + data + b"\n== kprintf (serial) ==\n"

    def test_silent_target(self):
        self.invoke()
        self.invoke(1, 3)
        w, c, r, errors = pc.decode(self.log())
        self.assertEqual(w, (6, THREAD + 0x74, 65536, 65536, 12345, 9, 12,
                             TICKS + 100, TICKS, 0xf000000))
        self.assertEqual(c[9], (9, THREAD, 0x300000008, 1 << 32, 0x100000002))
        self.assertEqual(set(r), {3})
        self.assertFalse(errors)
        with redirect_stdout(io.StringIO()) as out:
            pc.report(self.log())
        self.assertIn("MATCH", out.getvalue())
        self.assertIn("no saved reply", out.getvalue())
        self.assertIn("ast_bit_pending=True", out.getvalue())

    def test_nmi_and_fixed_bounds(self):
        self.put(BASE + 0xe8cf94, 64)
        self.invoke()
        self.invoke(2, 15)
        self.put(STATE + 0xb8, 0)
        self.invoke(1, 15)
        self.invoke(2, 16)
        _, c, r, errors = pc.decode(self.log())
        self.assertEqual(len(c), 16)
        self.assertEqual(set(r), {15})
        self.assertEqual(r[15][2:], (BASE + 0x123456, 0x46, STATE + 0x100,
                                     STATE + 0x200, 0x1234, 0x5678))
        self.assertFalse(errors)
        self.assertEqual(self.u.mem_read(TAIL + 4094, 2), b"!\n")

    def test_untrusted_frame_and_user_mode(self):
        self.invoke()
        self.put(STATE + 0x70, 0xdead8888)
        self.invoke(2, 9)
        self.put(STATE + 0xc0, 0x2b)
        self.invoke(1, 4)
        _, _, r, errors = pc.decode(self.log())
        self.assertFalse(errors)
        self.assertEqual(r[9][-2:], (0, 0))
        self.assertEqual(r[4][2:], (0,)*6)

    def test_polled_with_interrupts_off(self):
        frame = STACK + 0x100
        self.put(frame, frame + 0x150)
        self.put(frame + 0x158, 0x1234)
        self.put(frame + 0x150, 0xdead0000)
        self.invoke(1, 9, state=0)
        self.assertEqual(self.u.mem_read(TAIL, 4096), bytes(4096))
        self.invoke()
        self.invoke(1, 9, state=0)
        _, _, r, errors = pc.decode(self.log())
        self.assertFalse(errors)
        self.assertEqual(r[9][0], 0x8ffff0009)
        self.assertEqual(r[9][2], BASE + 0x28f8de)  # what setUp left there as the return address
        self.assertFalse(r[9][3] & 0x200)
        self.assertEqual(r[9][4:], (frame + 16, frame + 0x150, 0x1234, 0))
        with redirect_stdout(io.StringIO()) as out:
            pc.report(self.log())
        self.assertIn("polled its signals", out.getvalue())

    def test_off_and_wrong_caller(self):
        self.invoke(2, 2)
        for args in [b"", b"x-anxcpus", b"-anxcpus=1", b"-anxcpusX", b"x"*1024]:
            self.u.mem_write(ARGS + 8, args + b"\0")
            self.invoke()
        self.u.mem_write(ARGS + 8, b"-anxcpus\0")
        self.put(STACK + 0x1b8, BASE + 1)
        self.invoke()
        self.put(STACK + 0x1b8, BASE + 0x2a640c)
        self.put(BASE + 0xe78fb8, 0x13ff48)
        self.invoke()
        self.assertEqual(self.u.mem_read(TAIL, 4096), bytes(4096))

    def test_late_ack_and_missing_cpu(self):
        self.put(THREAD + 0x74, 0)
        self.put(THREAD + 0x4c0, 0)
        self.put(BASE + 0xe7b060 + 9*8, 0)
        self.invoke()
        first = self.log()
        self.invoke(cpu=1)
        self.assertEqual(first, self.log())
        w, c, _, errors = pc.decode(first)
        self.assertEqual(w[2:6], (65536, 0, 12345, 0xffffffff))
        self.assertNotIn(9, c)
        self.assertFalse(errors)

    def test_damaged(self):
        self.invoke()
        self.invoke(2, 9)
        log = self.log()
        with self.assertRaises(ValueError):
            pc.decode(log.replace(b"PC1W:0", b"PC1W:1"))
        _, _, r, errors = pc.decode(log.replace(b"PC1R:0", b"PC1R:1"))
        self.assertTrue(errors)
        self.assertFalse(r)
        self.assertTrue(pc.decode(log[:log.index(b"PC1R") + 20])[3])
        with self.assertRaises(ValueError):
            pc.decode(log.replace(b"PC1W:", b"PC1W:" + b"x"*4096))

    def test_report_txt(self):
        self.invoke()
        self.invoke(2, 9)
        raw = self.log()
        text = raw.split(b"buffer ==\n")[1].split(b"\n== kprintf")[0]
        # xboot's build_report, which trims the text's end
        log = b"# Anathema boot report\n\n## Panic text\n```\n" + text.rstrip() + b"\n```\n\n## kprintf, last 80 lines\n"
        self.assertEqual(pc.decode(log), pc.decode(raw))
        self.assertFalse(pc.decode(log)[3])
        self.assertTrue(pc.decode(log[:-60])[3])

    def test_panic_txt(self):
        self.invoke()
        self.invoke(2, 9)
        raw = self.log()
        text = raw.split(b"buffer ==\n")[1].split(b"\n== kprintf")[0]
        # xboot's panic_report: a heading, the trimmed text, one line end
        log = b"# Anathema: the last kernel panic\nSaved by anathema-xboot 0.2.0.\n\n" + text.strip() + b"\n"
        self.assertEqual(pc.decode(log), pc.decode(raw))
        self.assertFalse(pc.decode(log)[3])
        self.assertTrue(pc.decode(log[:-1])[3])
        self.assertTrue(pc.decode(log[:-60])[3])

    def test_loader_leaves_our_places_alone(self):
        ours = [(pc.CAVE, pc.CAVE + len(pc.assemble()))] + [(s, s + 5) for s, _ in pc.SITES]
        taken = []
        for f in sorted((REPO / "crates/anathema-xboot/src").glob("*.rs")):
            for word in re.findall(r"0x[0-9a-fA-F_]+", f.read_text(encoding="utf-8")):
                at = int(word.replace("_", ""), 16)
                at -= 0xffffff8000000000 if at >= 0xffffff8000000000 else 0
                taken.append((at, at + 64, f.name))  # longer than any patch of ours nearby
        self.assertIn((0xc4d200, 0xc4d240, "patches.rs"), taken)
        # the boot markers: a site of n bytes and a cave with its code, 34 times
        b = (REPO / "tools/m27/debian/xmark-273.bin").read_bytes()
        at = 8
        for i in range(int.from_bytes(b[4:8], "little")):
            site, n, _, cave, size = struct.unpack_from("<QB8sQH", b, at)
            taken += [(site, site + n, f"xmark {i}"), (cave, cave + size, f"xmark {i}")]
            at += 27 + size
        self.assertEqual(at, len(b))
        for lo, hi in ours:
            self.assertEqual([t for t in taken if t[0] < hi and lo < t[1]], [], hex(lo))

    def test_expected_bytes(self):
        with self.assertRaisesRegex(ValueError, "unsupported"):
            pc.instrument(b"wrong")
        image = bytearray(pc.CAVE + 1200 - pc.TEXT)
        for site, target in pc.SITES:
            image[site-pc.TEXT:site-pc.TEXT+5] = pc.branch(site, target)
        for address in [pc.CAVE] + [s for s, _ in pc.SITES]:
            image[address-pc.TEXT] ^= 1
            with patch.object(pc, "IMAGES", {pc.hashlib.sha256(image).hexdigest()}):
                with self.assertRaisesRegex(ValueError, "unexpected bytes"):
                    pc.instrument(image)
            image[address-pc.TEXT] ^= 1

    @unittest.skipUnless(os.getenv("ANATHEMA_KERNEL"), "optional 26C60 xkernel")
    def test_real_wait_path(self):
        image = Path(os.environ["ANATHEMA_KERNEL"]).read_bytes()
        patched = pc.instrument(image)
        self.assertEqual(len(patched), len(image))
        wrong = bytearray(image)
        wrong[-1] ^= 1
        with self.assertRaisesRegex(ValueError, "unsupported"):
            pc.instrument(wrong)
        u = self.u
        u.mem_write(BASE + pc.TEXT, bytes(patched[:0xa4e000]))
        for addr, size in [(0xe78de8, 8), (0x10ee9e0, 32), (0x10eeebc, 4)]:
            off = addr - pc.TEXT
            u.mem_write(BASE + addr, image[off:off + size])
        u.reg_write(x.UC_X86_REG_GS_BASE, CPUS + 6*4096)
        u.reg_write(x.UC_X86_REG_RSP, STACK)
        u.reg_write(x.UC_X86_REG_RDI, THREAD + 0x74)
        u.reg_write(x.UC_X86_REG_RSI, 65536)
        # Emulate only the clock reads. Execute the real wait/timeout frames.
        ticks = iter([100, TICKS + 100])

        def clock(machine, address, size, data):
            sp = machine.reg_read(x.UC_X86_REG_RSP)
            machine.reg_write(x.UC_X86_REG_RAX, next(ticks))
            machine.reg_write(x.UC_X86_REG_RSP, sp + 8)
            machine.reg_write(x.UC_X86_REG_RIP, int.from_bytes(machine.mem_read(sp, 8), "little"))

        u.hook_add(uc.UC_HOOK_CODE, clock, begin=BASE + 0x2030c0, end=BASE + 0x2030c0)
        # Rebase the callback pointer in the synthetic low mapping.
        self.put(BASE + 0x10ee9f8, BASE + 0x28fd50)
        u.emu_start(BASE + 0x2a6407, BASE + 0xafd05c, count=150000)
        self.assertEqual(u.reg_read(x.UC_X86_REG_RIP), BASE + 0xafd05c)
        self.assertEqual(pc.decode(self.log())[0][-2:], (TICKS, 0xf000000))

        # Enter the two actual handlers and stop at their original callees.
        for cpu, entry, callee in [(3, 0x40ade0, 0x400480), (9, 0x40aa20, 0x203110)]:
            self.put(CPUS + 4096*cpu + 0x48, 2)
            u.reg_write(x.UC_X86_REG_GS_BASE, CPUS + cpu*4096)
            u.reg_write(x.UC_X86_REG_RSP, STACK)
            u.reg_write(x.UC_X86_REG_RDI, STATE)
            u.emu_start(BASE + entry, BASE + callee, count=30000)
            self.assertEqual(u.reg_read(x.UC_X86_REG_RIP), BASE + callee)
            self.assertEqual(pc.decode(self.log())[2][cpu][2], BASE + 0x123456)

        # kprintf's wait for its lock calls the handler with NULL (0xabfa77).
        self.put(CPUS + 4096*5 + 0x48, 2)
        u.reg_write(x.UC_X86_REG_GS_BASE, CPUS + 5*4096)
        u.reg_write(x.UC_X86_REG_RSP, STACK)
        u.emu_start(BASE + 0xabfa75, BASE + 0x400480, count=30000)
        self.assertEqual(u.reg_read(x.UC_X86_REG_RIP), BASE + 0x400480)
        self.assertEqual(pc.decode(self.log())[2][5][2], BASE + 0xabfa7c)


if __name__ == "__main__":
    unittest.main()
