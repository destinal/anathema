"""live.py: swap.py's steps on a running copy of a saved state (a warm.Vm: QMP `q`, ssh `g`, folder `out` with gdb.sock and base-ram)."""
import re, time
import swap
from kmem import RamFile, phys
from vmio import Gdb


class SwapVm:
    def __init__(self, v, bid): self.v, self.bid, self.rec = v, bid, None

    def loaded(self):
        r = self.v.g.sh(f"kmutil showloaded --list-only -b {self.bid} 2>/dev/null | grep -F {self.bid}").stdout.strip()
        return re.sub(r"\s+", " ", r) or "not loaded"

    def last_log(self, word, n=2): return " / ".join(l[max(l.rfind(word), 0):].strip() for l in self.v.g.sh(f"sudo dmesg | grep -a {word} | tail -{n}").stdout.strip().split("\n"))
    def regs(self): return self.v.q.cmd("human-monitor-command", **{"command-line": "info registers -a"})

    def unload(self, wait=30):
        """A driver's object is released some time after its stop(): "in use" is asked again for `wait` seconds before it counts."""
        end = time.monotonic() + wait
        while True:
            r = self.v.g.sh(f"sudo kmutil unload -b {self.bid} 2>&1", 60)
            if self.loaded() == "not loaded": return
            if time.monotonic() > end: raise swap.Refused(f"macOS did not unload it in {wait} s: {r.stdout.strip()[-200:]} | kernel: {self.last_log(self.bid, 4)}")
            time.sleep(2)

    def load(self):
        r = self.v.g.sh(f"sudo kmutil load -b {self.bid} 2>&1", 180)
        if self.loaded() == "not loaded": raise RuntimeError(f"it did not load: rc {r.returncode} {r.stdout.strip()[-300:]} | kernel: {self.last_log(self.bid, 4)}")

    def still(self, f):
        """f(gdb, registers) while every CPU stands still."""
        self.v.q.cmd("stop")
        try:
            r = self.regs(); d = Gdb(self.v.out / "gdb.sock")
            try: return f(d, r)
            finally: d.close()
        finally: self.v.q.cmd("cont")

    def swap(self, sw):
        t0 = time.monotonic()
        if self.rec is None: ram = RamFile(self.v.out / "base-ram"); self.rec = swap.saved_copy(ram.find, ram.read, sw.old)
        self.v.g.sh(f"logger -t kextswap 'TEST ONLY: the host puts another build of {self.bid} into the kernel'")
        self.unload(); t1 = time.monotonic(); done = None
        for _ in range(20):
            done = self.still(lambda d, r: swap.write(d, r, sw, self.rec))
            if done: break
            time.sleep(0.2)
        if not done: raise RuntimeError("the kernel's saved copy stays out of memory, nothing written; load the old build again")
        t2 = time.monotonic(); self.load(); now = self.loaded(); u = sw.new.uuid
        if f"{u[:8]}-{u[8:12]}-{u[12:16]}-{u[16:20]}-{u[20:]}".upper() not in now.upper(): raise RuntimeError(f"macOS reports another build: {now}")
        print(f"swapped {self.bid} -> {u[:8]}: {done}; unload {t1 - t0:.1f} s, write {t2 - t1:.1f} s, load {time.monotonic() - t2:.1f} s", flush=True)
        if sw.info: print(f"NOT taken over (the kernel read Info.plist at boot): {', '.join(sw.info)}")

    def leftovers(self, k):
        """After an unload, all CPUs standing still: who still points into the kext's code? {symbol+offset: [physical addresses]}. What lies in the
        slot itself and in the kernel's own records of the kext does not count. A hit is a hint (old stack contents look the same), a kext
        whose stop() left a timer, a callback or a thread behind always has one."""
        import numpy as np
        pid = self.v.p.pid; ram = str((self.v.out / "base-ram").resolve()); found = {}
        maps = [l.split() for l in open(f"/proc/{pid}/maps") if l.rstrip().endswith(ram)]
        base = int(maps[0][0].split("-")[0], 16); size = (self.v.out / "base-ram").stat().st_size; text = [s for s in k.segs if s[0] == "__TEXT"][0]
        lo, n = np.uint64(k.va + 4096 if text[2] > 4096 else k.va), np.uint64(text[2] - 4096)
        with open(f"/proc/{pid}/mem", "rb", 0) as f:
            for o in range(0, size, 1 << 26):
                f.seek(base + o); a = np.frombuffer(f.read(1 << 26), dtype=np.uint64)
                for i in np.nonzero((a - lo) < n)[0]:
                    p = phys(o + 8 * int(i), size)
                    if not 0 <= p - (k.va & 0xffffffff) < len(k.img): found.setdefault(k.name(int(a[i])), []).append(hex(p))
        return found
