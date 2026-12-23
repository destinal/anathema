"""kmem.py: a kernel collection file (xkc.bin) and the memory of a VM that runs it: guest page tables, slots, the kernel's saved copies."""
import mmap, plistlib, re, struct
VMBASE = 0xffffff8000000000


class Xkc:
    """xkc.bin as anathema-kc writes it: 8 u64, the linked kexts, the prelink plist."""
    def __init__(self, path):
        self.b = b = open(path, "rb").read()
        magic, self.base, self.total, po, pl = struct.unpack_from("<5Q", b)
        if magic != 0x434b58414e41: raise ValueError(f"{path}: not an xkc.bin")
        self.plist = b[64 + po:64 + po + pl]
        self.infos = {i["CFBundleIdentifier"]: i for i in infos(self.plist)}

    def slot(self, bid):
        i = self.infos[bid]; return Kext(i["_PrelinkExecutableLoadAddr"], self.at(i["_PrelinkExecutableLoadAddr"], i["_PrelinkExecutableSize"]), i["_PrelinkKmodInfo"], i)

    def at(self, va, n): o = 64 + va - self.base; return self.b[o:o + n]


def infos(xml): return plistlib.loads(xml.rstrip(b"\0"))["_PrelinkInfoDictionary"]


def uuid_of(b):
    """The UUID in a Mach-O header."""
    n, = struct.unpack_from("<I", b, 16); o = 32
    for _ in range(min(n, 64)):
        c, z = struct.unpack_from("<II", b, o)
        if c == 0x1b: return b[o + 8:o + 24].hex()
        o += z


class Kext:
    def __init__(self, va, img, kmod, info):
        self.va, self.img, self.kmod, self.info = va, img, kmod, info; self.segs = []; self.uuid = None
        n, = struct.unpack_from("<I", img, 16); o = 32
        for _ in range(n):
            c, s = struct.unpack_from("<II", img, o)
            if c == 0x19:
                name = img[o + 8:o + 24].rstrip(b"\0").decode(); v, vs, _, _, mx, ini = struct.unpack_from("<QQQQii", img, o + 24)
                self.segs.append((name, v, vs, mx, ini, va + o))
            if c == 0x1b: self.uuid = img[o + 8:o + 24].hex()
            o += s

    syms = ()      # [(address in the slot, name)], sorted: symbols(PATH) reads them from the built kext, the collection has none

    def symbols(self, exe):
        b = open(exe, "rb").read(); n, = struct.unpack_from("<I", b, 16); o = 32; out = []
        for _ in range(n):
            c, s = struct.unpack_from("<II", b, o)
            if c == 2:
                so, ns, st, _ = struct.unpack_from("<4I", b, o + 8)
                for i in range(ns):
                    x, t, _, _, v = struct.unpack_from("<IBBHQ", b, so + 16 * i)
                    if t & 0xe == 0xe and not t & 0xe0: out.append((self.va + v, b[st + x:b.index(b"\0", st + x)].decode()))
            o += s
        self.syms = sorted(out); return self

    def name(self, va):
        hit = [s for s in self.syms if s[0] <= va]
        return f"{hit[-1][1]}+{va - hit[-1][0]:#x}" if hit else f"+{va - self.va:#x}"

    def mutable(self): return [s for s in self.segs if s[3] & 2 and s[0] not in ("__DATA_CONST", "__LINKEDIT")]
    def seg_bytes(self, s): return self.img[s[1] - self.va:s[1] - self.va + s[2]]


def phys(off, size):
    low = size if size < 0xB0000000 else 0x80000000
    return off if off < low else off - low + (1 << 32)


def off(pa, size):
    low = size if size < 0xB0000000 else 0x80000000
    return pa if pa < low else pa - (1 << 32) + low


class HostMem:
    """The memory of a VM on this machine, by physical address, read and written from the host: at once, where QEMU's gdb socket gives 1 KB
    a time. For writing all its CPUs must stand still. `ram`: the file or memfd that QEMU got as the VM's memory."""
    def __init__(self, pid, ram):
        m = [l.split(None, 5) for l in open(f"/proc/{pid}/maps").read().splitlines()]
        m = [(*(int(x, 16) for x in l[0].split("-")), int(l[2], 16)) for l in m if len(l) == 6 and l[5].strip().removesuffix(" (deleted)") == ram]
        if not m: raise RuntimeError(f"no memory of {ram} in process {pid}")
        self.maps, self.size = m, sum(b - a for a, b, _ in m); self.f = open(f"/proc/{pid}/mem", "r+b", 0)

    def at(self, pa, n):
        o = off(pa, self.size)
        for a, b, f in self.maps:
            if f <= o and o + n <= f + b - a: return a + o - f
        raise RuntimeError(f"{pa:#x} is not in the VM's memory")

    def read(self, pa, n): self.f.seek(self.at(pa, n)); return self.f.read(n)
    def write(self, pa, d):
        self.f.seek(self.at(pa, len(d)))
        if self.f.write(d) != len(d): raise RuntimeError(f"short write at {pa:#x}")

    def find(self, pat):
        for a, b, f in reversed(self.maps):                 # from the end, as RamFile
            for o in reversed(range(a, b, 1 << 26)):
                self.f.seek(o); d = self.f.read(min((1 << 26) + len(pat), b - o)); i = d.find(pat)
                while 0 <= i < 1 << 26: yield phys(f + o - a + i, self.size); i = d.find(pat, i + 1)

    def close(self): self.f.close()


class RamFile:
    """A saved state's RAM, by physical address."""
    def __init__(self, path): f = open(path, "rb"); self.m = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    def read(self, pa, n): o = off(pa, len(self.m)); return self.m[o:o + n]
    def find(self, pat):
        """From the end: what the kernel sets up early lies there (all records so far in the last 64 MB of 2 GB)."""
        for o in range((len(self.m) - 1) >> 26 << 26, -1, -1 << 26):
            end = min(o + (1 << 26) + len(pat), len(self.m)); i = self.m.find(pat, o, end)
            while i >= 0: yield phys(i, len(self.m)); i = self.m.find(pat, i + 1, end)


def walk(mem, cr3, va):
    """(physical address, page size, writable, executable) of a kernel address, or None."""
    t = cr3 & 0x000ffffffffff000; w = x = True
    for lvl, sh in enumerate((39, 30, 21, 12)):
        e, = struct.unpack("<Q", mem.read(t + 8 * ((va >> sh) & 511), 8))
        if not e & 1: return None
        w &= bool(e & 2); x &= not e >> 63
        a = e & 0x000ffffffffff000
        if lvl == 3 or (lvl and e & 0x80): sz = 1 << sh; return (a & ~(sz - 1)) | (va & (sz - 1)), sz, w, x
        t = a


def vread(mem, cr3, va, n):
    out = b""
    while len(out) < n:
        v = va + len(out); k = min(n - len(out), 4096 - (v & 4095)); p = walk(mem, cr3, v)
        out += mem.read(p[0], k) if p else b"\xEE" * k
    return out
