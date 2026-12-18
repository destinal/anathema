#!/usr/bin/env python3
# trace-diff.py: compare BAR0 register sequences from different runs of the same card (docs/TESTPLAN.md 1.3).
#
#   trace-diff.py A B [--context N] [--values]
#
# Each input is one of:
#   - a QEMU trace with the vfio_region_read / vfio_region_write events (a macOS or a Linux guest with the GPU passed
#     through; with x-no-mmap=on every BAR access is in it). Only region 0 (BAR0) is kept.
#   - the register log of the host tests (tests/host, "index R32 offset -> value [xN]" lines).
# Both are reduced to "R32 offset" / "W32 offset value" lines (read values are compared only with --values: the fake
# register file answers differently from silicon), runs of the same access are folded into one line, and the first
# place where the two sequences differ is printed with the accesses before it.
# SPDX-License-Identifier: MIT
import argparse, difflib, re, sys

QEMU_W = re.compile(r'vfio_region_write\s*\(?\s*[0-9a-f:.]+:region(\d+)\+0x([0-9a-f]+),\s*0x([0-9a-f]+),\s*(\d+)\)?')
QEMU_R = re.compile(r'vfio_region_read\s*\(?\s*[0-9a-f:.]+:region(\d+)\+0x([0-9a-f]+),\s*(\d+)\)?\s*=\s*0x([0-9a-f]+)')
HOST = re.compile(r'^\s*\d+\s+([RW])(\d+)\s+([0-9a-f]+)(?:\.\.([0-9a-f]+))?\s+(?:->|<-)\s+([0-9a-f]+)(?:\s+x(\d+))?'
                  r'(?:\s+\(each of (\d+)\))?')


def parse(path, values):
    out = []
    with open(path, errors='replace') as f:
        for line in f:
            m = QEMU_W.search(line)
            if m:
                if m.group(1) == '0':
                    out.append('W%d %06x %08x' % (int(m.group(4)) * 8, int(m.group(2), 16), int(m.group(3), 16)))
                continue
            m = QEMU_R.search(line)
            if m:
                if m.group(1) == '0':
                    v = ' %08x' % int(m.group(4), 16) if values else ''
                    out.append('R%d %06x%s' % (int(m.group(3)) * 8, int(m.group(2), 16), v))
                continue
            m = HOST.match(line)
            if m:
                rw, width, lo, hi, val, rep, each = m.groups()
                lo = int(lo, 16)
                n = int(each) if each else 1
                step = (int(hi, 16) - lo) // (n - 1) if hi and n > 1 else 0
                for i in range(n):
                    if rw == 'W' or values:
                        out.append('%s%s %06x %s' % (rw, width, lo + i * step, val))
                    else:
                        out.append('%s%s %06x' % (rw, width, lo + i * step))
                    if rep:
                        out.extend([out[-1]] * (int(rep) - 1))
    return fold(out)


def fold(seq):
    """runs of one access (polls) become one line with a count"""
    res = []
    for s in seq:
        if res and res[-1][0] == s:
            res[-1][1] += 1
        else:
            res.append([s, 1])
    return ['%s%s' % (s, '' if n == 1 else '  (poll)') for s, n in res]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('a')
    ap.add_argument('b')
    ap.add_argument('--context', type=int, default=20)
    ap.add_argument('--values', action='store_true', help='also compare the values read')
    o = ap.parse_args()
    a, b = parse(o.a, o.values), parse(o.b, o.values)
    print('%s: %d accesses after folding; %s: %d' % (o.a, len(a), o.b, len(b)))
    sm = difflib.SequenceMatcher(a=a, b=b, autojunk=False)
    for tag, i1, i2, j1, j2 in sm.get_opcodes():
        if tag == 'equal':
            continue
        print('first difference at A[%d] / B[%d] (%s)' % (i1, j1, tag))
        for k in range(max(0, i1 - o.context), i1):
            print('   ', a[k])
        for k in range(i1, min(i2, i1 + o.context)):
            print(' A ', a[k])
        for k in range(j1, min(j2, j1 + o.context)):
            print(' B ', b[k])
        ratio = sm.ratio()
        print('similarity %.3f' % ratio)
        return 1
    print('same sequence')
    return 0


if __name__ == '__main__':
    sys.exit(main())
