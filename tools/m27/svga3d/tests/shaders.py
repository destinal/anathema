#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# shaders.py FILE OUT: every shader program found in a recording's data, as OUT.N.dxbc for `vkd3d-compiler -x dxbc-tpf -b d3d-asm`
import math, struct, sys
S = [7, 12, 17, 22] * 4 + [5, 9, 14, 20] * 4 + [4, 11, 16, 23] * 4 + [6, 10, 15, 21] * 4
K = [int(abs(math.sin(i + 1)) * 2**32) & 0xffffffff for i in range(64)]
def block(h, b):
    m = struct.unpack('<16I', b); a, x, c, d = h
    for i in range(64):
        if i < 16: f, g = x & c | ~x & d, i
        elif i < 32: f, g = d & x | ~d & c, (5 * i + 1) % 16
        elif i < 48: f, g = x ^ c ^ d, (3 * i + 5) % 16
        else: f, g = c ^ (x | ~d & 0xffffffff), 7 * i % 16
        f = (f + a + K[i] + m[g]) & 0xffffffff
        a, d, c, x = d, c, x, (x + ((f << S[i] | f >> 32 - S[i]) & 0xffffffff)) & 0xffffffff
    return [(p + q) & 0xffffffff for p, q in zip(h, (a, x, c, d))]
def checksum(b):  # MD5 with the container's own padding: bits first, bits * 2 | 1 last
    h = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476]; n = len(b) & ~63; bits = struct.pack('<I', len(b) * 8); last = struct.pack('<I', len(b) * 2 | 1)
    for i in range(0, n, 64): h = block(h, b[i:i + 64])
    r = b[n:]
    if len(r) >= 56:
        h = block(h, (r + b'\x80').ljust(64, b'\0')); h = block(h, bits + bytes(56) + last)
    else: h = block(h, bits + (r + b'\x80').ljust(56, b'\0') + last)
    return struct.pack('<4I', *h)
d = open(sys.argv[1], 'rb').read(); n = 0; seen = set()
for at in range(0, len(d) - 8, 4):
    v, size = struct.unpack_from('<II', d, at)
    if v & 0xfff8ff0f or v >> 4 & 15 not in (4, 5) or v >> 16 > 5 or not 8 < size < 65536 or at + 4 * size > len(d): continue
    t = d[at:at + 4 * size]
    if t[8] not in (0x6a, *range(0x58, 0x6a)) and struct.unpack_from('<I', t, 8)[0] & 0x7ff not in range(0x58, 0xa4): continue
    if t in seen: continue
    seen.add(t); 
    def sig(name, value, count):  # made up: the recording has them elsewhere, the disassembler only wants every register named
        e = b''.join(struct.pack('<IIIIIBBH', 8 + 24 * count, i, value, 3, i, 15, 15, 0) for i in range(count))
        return struct.pack('<II', count, 8) + e + name.ljust(12, b'\0')
    pixel = v >> 16 == 0
    parts = [c + struct.pack('<I', len(x)) + x for c, x in ((b'ISGN', sig(b'IN', 0, 32)), (b'OSGN', sig(b'SV_Target', 0, 8) if pixel else sig(b'OUT', 0, 32)), (b'SHEX', t))]
    off = 32 + 4 * len(parts); tab = b''
    for p in parts: tab += struct.pack('<I', off); off += len(p)
    body = struct.pack('<III', 1, off, len(parts)) + tab + b''.join(parts)
    open('%s.%d.dxbc' % (sys.argv[2], n), 'wb').write(b'DXBC' + checksum(body) + body); print(n, hex(v), size); n += 1
