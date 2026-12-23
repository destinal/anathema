"""live.py: swap.py's steps on a running copy of a saved state (a warm.Vm: QMP `q`, ssh `g`, folder `out` with gdb.sock and base-ram)."""
import re, time
import swap
from kmem import RamFile
from vmio import Gdb


class SwapVm:
    def __init__(self, v, bid): self.v, self.bid, self.rec = v, bid, None

    def loaded(self):
        r = self.v.g.sh(f"kmutil showloaded --list-only -b {self.bid} 2>/dev/null | grep -F {self.bid}").stdout.strip()
        return re.sub(r"\s+", " ", r) or "not loaded"

    def last_log(self, word, n=2): return " / ".join(l.strip() for l in self.v.g.sh(f"sudo dmesg | grep -a {word} | tail -{n}").stdout.strip().split("\n"))
    def regs(self): return self.v.q.cmd("human-monitor-command", **{"command-line": "info registers -a"})

    def unload(self):
        r = self.v.g.sh(f"sudo kmutil unload -b {self.bid} 2>&1", 180)
        if self.loaded() != "not loaded": raise swap.Refused(f"macOS did not unload it: {r.stdout.strip()[-300:]} | kernel: {self.last_log(self.bid, 4)}")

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
