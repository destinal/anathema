"""live.py: swap.py's steps on a running VM (a warm.Vm: QMP `q`, ssh `g`, folder `out` with qemu.pid): a copy of a saved state or one that was booted."""
import contextlib, os, re, struct, time
from pathlib import Path
import swap
from kmem import HostMem, RamFile, phys, uuid_of

NOTES = Path(os.environ.get("HOT_DIR") or Path.home() / "anthem-work/kexthot") / "records"


class SwapVm:
    def __init__(self, v, bid): self.v, self.bid, self.rec = v, bid, None

    def loaded(self):
        r = self.v.g.sh(f"kmutil showloaded --list-only -b {self.bid} 2>/dev/null | grep -F {self.bid}").stdout.strip()
        return re.sub(r"\s+", " ", r) or "not loaded"

    def last_log(self, word, n=2): return " / ".join(l[max(l.rfind(word), 0):].strip() for l in self.v.g.sh(f"sudo dmesg | grep -a {word} | tail -{n}").stdout.strip().split("\n"))
    def regs(self): return self.v.q.cmd("human-monitor-command", **{"command-line": "info registers -a"})

    def here(self, k):
        """(load tag, UUID) of the build in k's slot, read in the kernel's memory from the host: the tag is 0 while it is not loaded (all ones in the file). kmutil says the same, seconds later."""
        m = self.mem()
        try: head = m.read(k.va & 0xffffffff, 4096); tag, = struct.unpack("<I", m.read((k.kmod & 0xffffffff) + 12, 4))
        finally: m.close()
        return 0 if tag == 0xffffffff else tag, uuid_of(head)

    def unload(self, k, wait=30):
        """A driver's object is released some time after its stop(): "in use" is asked again for `wait` seconds before it counts."""
        end = time.monotonic() + wait
        while True:
            r = self.v.g.sh(f"sudo kmutil unload -b {self.bid} 2>&1", 60)
            if not self.here(k)[0]: return
            if time.monotonic() > end: raise swap.Refused(f"macOS did not unload it in {wait} s: {r.stdout.strip()[-200:]} | kernel: {self.last_log(self.bid, 4)}")
            time.sleep(1)

    def load(self, k):
        r = self.v.g.sh(f"sudo kmutil load -b {self.bid} 2>&1", 180); tag, uuid = self.here(k)
        if not tag: raise RuntimeError(f"it did not load: rc {r.returncode} {r.stdout.strip()[-300:]} | kernel: {self.last_log(self.bid, 4)}")
        if uuid != k.uuid: raise RuntimeError(f"the kernel holds another build: {uuid}, not {k.uuid}")

    def mem(self):
        base = self.v.out / "base-ram"; return HostMem(int((self.v.out / "qemu.pid").read_text()), str(base.resolve()) if base.exists() else "/memfd:warm-ram")

    def still(self, f):
        """f(memory, registers) while every CPU stands still."""
        self.v.q.cmd("stop"); m = self.mem()
        try:
            if self.v.q.cmd("query-status")["running"]: raise RuntimeError("the VM did not stop")
            return f(m, self.regs())
        finally: m.close(); self.v.q.cmd("cont")

    def deaf(self):
        """PCI functions whose MSI-X is on while vector 0 is empty: no interrupt ever arrives there. macOS fills the table when it gives out the vectors, for a
        driver without configureInterrupts() at boot; until a driver starts minutes later it is empty again. Unload and load once writes it anew."""
        h = lambda c: self.v.q.cmd("human-monitor-command", **{"command-line": c}); r = []; at = [tuple(map(int, m)) for m in re.findall(r"Bus +(\d+), device +(\d+), function (\d+)", h("info pci"))]
        self.v.q.cmd("stop")
        try:
            for bus, dev, fn in at:
                def cfg(o): h(f"o /w 0xcf8 {0x80000000 | bus << 16 | dev << 11 | fn << 8 | o:#x}"); return int(h("i /w 0xcfc").split("=")[1], 16)
                p, n = cfg(0x34) & 0xfc, 0
                while p and n < 16:
                    c = cfg(p); n += 1
                    if c & 0xff == 0x11 and c >> 31 and cfg(4) & 2:
                        t = cfg(p + 4); b = cfg(0x10 + 4 * (t & 7)); a = (b & ~15) + (t & ~7) + ((cfg(0x14 + 4 * (t & 7)) << 32) if b & 6 == 4 else 0)
                        if not int(h(f"xp /1xw {a:#x}").split(":")[1], 16): r.append(f"{bus:02x}:{dev:02x}.{fn}")
                    p = c >> 8 & 0xfc
        finally: self.v.q.cmd("cont")
        return r

    def objects(self, sw, wait=12):
        """{class: number of objects} of the classes in the driver's personalities, once one is there or `wait` s are over. Objects mean that it took a device."""
        cl = sorted({p.get("IOClass", "") for p in sw.new.info.get("IOKitPersonalities", {}).values()} - {""})
        if not cl: return {}
        end = time.monotonic() + wait
        while True:
            r = {a: int(b) for a, b in re.findall(r"(\S+) = (\d+)", self.v.g.sh(f"ioclasscount {' '.join(cl)} 2>/dev/null").stdout)}
            if any(r.values()) or time.monotonic() > end: return r
            time.sleep(0.5)

    def record(self, k):
        """Where the kernel notes its copy of k's __DATA. The search takes seconds; all copies of one saved state have it at the same place, which is checked."""
        m, f, copy = self.mem(), self.v.out / f"record-{self.bid}", False; want = struct.pack("<3Q", k.mutable()[0][5], *k.mutable()[0][1:3])
        with contextlib.suppress(OSError): s = os.stat(self.v.out / "base-ram"); f, copy = NOTES / f"{self.bid}-{s.st_ino}-{s.st_mtime_ns}", True
        try:
            with contextlib.suppress(OSError, ValueError, TypeError):
                if m.read(pa := int(f.read_text()), 24) == want: return pa
            pa = None
            if copy:                                       # a copy: the saved memory is a file, searched without copying it
                with contextlib.suppress(swap.Refused): b = RamFile(self.v.out / "base-ram"); pa = swap.saved_copy(b.find, b.read, k)
            if pa is None or m.read(pa, 24) != want: pa = swap.saved_copy(m.find, m.read, k)
        finally: m.close()
        f.parent.mkdir(parents=True, exist_ok=True); f.write_text(str(pa))
        return pa

    def swap(self, sw):
        t0 = time.monotonic(); u = sw.new.uuid; done = None
        if self.rec is None: self.rec = self.record(sw.old)
        self.v.g.sh(f"logger -t kextswap 'TEST ONLY: the host puts another build of {self.bid} into the kernel'")
        if self.here(sw.old)[0]: self.unload(sw.old)
        t1 = time.monotonic()
        for n in range(20):
            done = self.still(lambda m, r: swap.write(m, r, sw, self.rec))
            if done: break
            if n == 3: self.load(sw.old); self.unload(sw.old)        # never loaded, and the copy is paged out: an unload reads it
            time.sleep(0.2)
        if not done: raise RuntimeError("the kernel's saved copy stays out of memory, nothing written; load the old build again")
        t2 = time.monotonic(); self.load(sw.new)
        t3 = time.monotonic(); later = os.environ.get("HOT_NO_CARD") == "1"; o = {} if later else self.objects(sw)       # HOT_NO_CARD=1: the card is plugged in afterwards
        print(f"swapped {self.bid} -> {u[:8]}: {done}; unload {t1 - t0:.1f} s, write {t2 - t1:.1f} s, load {t3 - t2:.1f} s, first object {time.monotonic() - t3:.1f} s", flush=True)
        if any(o.values()) and (d := self.deaf()):
            self.unload(sw.new); self.load(sw.new); o = self.objects(sw); left = self.deaf()
            print(f"MSI-X vector of {', '.join(d)} was empty (macOS loses it when a driver starts long after boot): loaded once more, " + (f"STILL EMPTY: {', '.join(left)}" if left else "now it is there"), flush=True)
        if o: print("driver objects: " + ", ".join(f"{k} {v}" for k, v in o.items()) + ("" if any(o.values()) else ": IT RUNS ON NO DEVICE (no such hardware in this VM, or its start failed: see dmesg)"), flush=True)
        if sw.info: print(f"NOT taken over (the kernel read Info.plist at boot): {', '.join(sw.info)}", flush=True)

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
