"""swap.py: put another build of one of our kexts into a running TEST VM, without a restart. README.md says how and when.

The kext sits in a slot of the test collection (anathema-kextld --slot; OSBundleAllowUserLoad and OSMutableSegmentCopy in Info.plist). It is
unloaded in macOS, the VM stands still, the HOST writes the new build over the old one and into the copy of __DATA that the kernel keeps for
the next unload, and macOS loads it again. Nothing in the kernel, a kext or an image can do this: outside a VM of ours it does not exist."""
import re, struct
from kmem import Xkc, vread, walk


class Refused(RuntimeError): pass


class Swap:
    """Two collections that differ in one slot only."""
    def __init__(self, old, new, bid):
        a, b = Xkc(old), Xkc(new); self.bid = bid
        if bid not in a.infos or bid not in b.infos: raise Refused(f"{bid} is not in both collections")
        o, n = self.old, self.new = a.slot(bid), b.slot(bid)
        if (a.base, a.total, o.va, len(o.img), o.kmod) != (b.base, b.total, n.va, len(n.img), n.kmod): raise Refused("the slot moved: were both builds linked with the same --slot, for the same kexts?")
        if [s[:5] for s in o.segs] != [s[:5] for s in n.segs]: raise Refused(f"segments differ: {o.segs} {n.segs}")
        if len(o.mutable()) != 1: raise Refused("want exactly one writable segment")
        if o.img == n.img: raise Refused("both builds are the same")
        s, e = o.va, o.va + len(o.img)
        if a.at(a.base, s - a.base) != b.at(b.base, s - b.base) or a.at(e, a.base + a.total - e) != b.at(e, b.base + b.total - e): raise Refused("the collections differ outside the slot")
        if [k for k in a.infos if k != bid and a.infos[k] != b.infos.get(k)]: raise Refused("other kexts' Info.plist differ")
        self.rest()

    @classmethod
    def of(cls, o, n, bid):
        """From one build in the slot to another, each from a collection that was compared with the same base."""
        s = cls.__new__(cls); s.bid, s.old, s.new = bid, o, n
        if (o.va, len(o.img), o.kmod, [x[:5] for x in o.segs]) != (n.va, len(n.img), n.kmod, [x[:5] for x in n.segs]): raise Refused("the slot moved")
        s.rest(); return s

    def rest(self):
        o, n = self.old, self.new
        # the kernel read Info.plist at boot and keeps that: what changed there does not come with the swap
        self.info = sorted(k for k in set(o.info) | set(n.info) if o.info.get(k) != n.info.get(k))
        self.data_old, self.data_new = o.mutable()[0], n.mutable()[0]


def saved_copy(find, read, k):
    """Physical address of the kernel's record of its copy: address of the segment command, address, size, pointer to the copy. `find` searches RAM."""
    s = k.mutable()[0]            # the first that fits: write() compares what it points to with the old build before anything is changed
    for p in find(struct.pack("<3Q", s[5], s[1], s[2])):
        if struct.unpack("<Q", read(p + 24, 8))[0] >> 47 == 0x1ffff: return p
    raise Refused("no record of a saved copy: has the kext OSMutableSegmentCopy in Info.plist?")


def kernel_cr3(regs, mem, va):
    """A page table that maps the kernel, from `info registers -a`: a CPU in a program may have one that does not."""
    for c in {int(x, 16) for x in re.findall(r"CR3=([0-9a-f]+)", regs)}:
        w = walk(mem, c, va)
        if w and w[0] == va & 0xffffffff: return c
    return None


def running_in(regs, k): return [r for r in re.findall(r"RIP=([0-9a-f]+)", regs) if k.va <= int(r, 16) < k.va + len(k.img)]


def write(mem, regs, sw, rec):
    """All CPUs stand still and the old build is unloaded. Checks that, writes the new build, reads it back. -> what was done"""
    o, n, s = sw.old, sw.new, sw.data_old; pa = o.va & 0xffffffff
    if running_in(regs, o): raise Refused("a CPU is inside the kext")
    if mem.read(pa, len(o.img)) != o.img: raise Refused("the slot does not hold the unloaded old build")
    cr3 = kernel_cr3(regs, mem, o.va)
    if cr3 is None: return None                                   # let it run on and try again
    for q in range(o.va, o.va + len(o.img), 4096):
        w = walk(mem, cr3, q)
        if not w or w[0] != q & 0xffffffff: raise Refused(f"{q:#x} is not mapped where the collection lies")
    cmd, va, size, copy = struct.unpack("<4Q", mem.read(rec, 32))
    if (cmd, va, size) != (s[5], s[1], s[2]): raise Refused("the kernel's record of the saved copy does not fit the old build")
    pages = [walk(mem, cr3, copy + i) for i in range(0, size, 4096)]
    if not all(pages): return None
    if vread(mem, cr3, copy, size) != o.seg_bytes(s): raise Refused("the kernel's saved copy is not the old build's __DATA")
    new = n.seg_bytes(sw.data_new); done = 0
    for i in range(0, len(n.img), 4096):
        if n.img[i:i + 4096] != o.img[i:i + 4096]: mem.write(pa + i, n.img[i:i + 4096]); done += 1
    for i, w in enumerate(pages): mem.write(w[0], new[i * 4096:i * 4096 + 4096])
    mem.write(rec, struct.pack("<Q", sw.data_new[5]))
    if mem.read(pa, len(n.img)) != n.img or vread(mem, cr3, copy, size) != new: raise RuntimeError("read back something else: this VM is broken now")
    return f"{done} of {len(n.img) >> 12} pages of the slot and {len(pages)} pages of the kernel's copy at {copy:#x} written"
