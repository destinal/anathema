"""Reads the x86_64 Mach-O objects m27aot leaves in --work and the linked result: hashes of each function that do not
depend on where the build ran, and the calls into the runtime."""
import hashlib, struct
from bisect import bisect_left

LC_SEGMENT_64, LC_SYMTAB, LC_CHAINED, LC_DYLD_INFO, LC_DYLD_INFO_ONLY = 0x19, 2, 0x80000034, 0x22, 0x80000022


def h8(*parts):
    h = hashlib.blake2b(digest_size=8)
    for p in parts:
        h.update(p)
    return h.digest()


def commands(b):
    magic, _, _, _, n, _, _, _ = struct.unpack_from("<8I", b, 0)
    if magic != 0xFEEDFACF:
        raise ValueError("not a 64-bit Mach-O")
    p = 32
    for _ in range(n):
        c, s = struct.unpack_from("<2I", b, p)
        yield c, p, s
        p += s


class Obj:
    def __init__(self, path):
        b = self.b = open(path, "rb").read()
        self.sects, symtab = [], None
        for c, p, _ in commands(b):
            if c == LC_SEGMENT_64:
                n = struct.unpack_from("<I", b, p + 64)[0]
                for k in range(n):
                    q = p + 72 + 80 * k
                    sect, seg = (b[q + o:q + o + 16].rstrip(b"\0").decode() for o in (0, 16))
                    addr, size, off, _, reloff, nreloc, flags = struct.unpack_from("<QQIIIII", b, q + 32)
                    self.sects.append((seg + "," + sect, addr, size, off, reloff, nreloc, flags))
            elif c == LC_SYMTAB:
                symtab = struct.unpack_from("<4I", b, p + 8)
        self.syms = []   # (name, sect 1.., value, type)
        if symtab:
            so, n, st, _ = symtab
            for strx, t, s, _, v in struct.iter_unpack("<IBBHQ", b[so:so + 16 * n]):
                e = b.index(b"\0", st + strx)
                self.syms.append((b[st + strx:e], s if t & 0xE == 0xE else 0, v, t))

    def pieces(self):
        """yields (name, section, bytes, [(offset, type word, target name)]) of every symbol's piece of its section"""
        for k, (sname, addr, size, off, reloff, nreloc, flags) in enumerate(self.sects, 1):
            zero = flags & 0xFF in (1, 0xC, 0x12)
            here = sorted((v - addr, n) for n, s, v, _ in self.syms if s == k)
            rel = []
            for a, w in struct.iter_unpack("<iI", self.b[reloff:reloff + 8 * nreloc]):
                i, ext = w & 0xFFFFFF, w >> 27 & 1
                rel.append((a, w >> 24, self.syms[i][0] if ext else b"sect:" + self.sects[i - 1][0].encode() if 0 < i <= len(self.sects) else b"abs"))
            rel.sort(key=lambda r: r[0])
            starts = [r[0] for r in rel]
            # several symbols at one place share its bytes; bytes before the first symbol are a piece of their own
            if size and (not here or here[0][0] > 0):
                here.insert(0, (0, b"(start)"))
            nexts = sorted({v for v, _ in here} | {size})
            for v, n in here:
                end = nexts[bisect_left(nexts, v + 1)] if v < size else v
                code = b"" if zero else self.b[off + v:off + end]
                yield n, sname, code, [(a - v, t, m) for a, t, m in rel[bisect_left(starts, v):bisect_left(starts, end)]]


def digest(code, rels):
    return h8(code, b"\0".join(b"%x:%x:%s" % r for r in rels))


def bound_imports(path):
    """[(name, weak)] of a linked program's chained fixups (None when it has none)"""
    b = open(path, "rb").read()
    for c, p, _ in commands(b):
        if c != LC_CHAINED:
            continue
        o, _ = struct.unpack_from("<2I", b, p + 8)
        _, _, imp, sym, n, fmt, _ = struct.unpack_from("<7I", b, o)
        out = []
        for k in range(n):
            if fmt == 1 or fmt == 2:
                w = struct.unpack_from("<I", b, o + imp + k * (4 if fmt == 1 else 8))[0]
                weak, noff = w >> 8 & 1, w >> 9
            else:
                w = struct.unpack_from("<Q", b, o + imp + k * 16)[0]
                weak, noff = w >> 16 & 1, w >> 32
            q = o + sym + noff
            out.append((b[q:b.index(b"\0", q)].decode("utf-8", "replace"), weak))
        return out
    return None
