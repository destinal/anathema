#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# dump.py FILE MESA-SOURCE: the records of a recording, and the commands' names of each EXEC (names from its svga3d_cmd.h)
import re, struct, sys
hdr = open(sys.argv[2] + '/src/gallium/drivers/svga/include/svga3d_cmd.h').read()
names = {int(n): k for k, n in re.findall(r'SVGA_3D_CMD_(\w+)\s*=\s*(\d+)', hdr)}
d = open(sys.argv[1], 'rb').read()
assert d[:8] == b'ANASVGA1'
T = 'x CAPS CONTEXT CONTEXT_END SURFACE SURFACE_END MOB MOB_END DATA EXEC EXPECT'.split()
at = 8
while at < len(d):
    t, n = struct.unpack_from('<II', d, at); b = d[at + 8:at + 8 + n]; at += 8 + (n + 7 & ~7)
    assert len(b) == n, 'cut off'
    if t == 9:
        print('EXEC cid %d fence %d' % struct.unpack_from('<iI', b)); p = 8
        while p < n:
            c, s = struct.unpack_from('<II', b, p); p += 8 + s
            print('   ', names.get(c, c), s)
        assert p == n
    elif t == 1: print('CAPS', struct.unpack_from('<I', b)[0])
    elif t == 8: print('DATA mob %d at %d,' % struct.unpack_from('<II', b), n - 8, 'bytes')
    else: print(T[t], *struct.unpack('<%di' % (n // 4), b))
