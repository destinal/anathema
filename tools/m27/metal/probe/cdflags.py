#!/usr/bin/env python3
"""cdflags.py IN OUT FLAGS: copy an ad-hoc signed thin x86_64 Mach-O with its CodeDirectory flags set to FLAGS
(e.g. 0x12002 = adhoc|runtime|library-validation). The page hashes do not cover the CodeDirectory, so an ad-hoc
signature stays valid; the cdhash changes."""
import struct, sys
d = bytearray(open(sys.argv[1], 'rb').read())
flags = int(sys.argv[3], 0)
ncmds = struct.unpack_from('<I', d, 16)[0]
off = 32
for _ in range(ncmds):
    cmd, size = struct.unpack_from('<II', d, off)
    if cmd == 0x1d:
        dataoff, = struct.unpack_from('<I', d, off + 8)
        break
    off += size
else:
    sys.exit('no LC_CODE_SIGNATURE')
magic, length, count = struct.unpack_from('>III', d, dataoff)
assert magic == 0xfade0cc0, hex(magic)
for i in range(count):
    typ, o = struct.unpack_from('>II', d, dataoff + 12 + 8 * i)
    if typ == 0:
        cd = dataoff + o
        assert struct.unpack_from('>I', d, cd)[0] == 0xfade0c02
        old = struct.unpack_from('>I', d, cd + 12)[0]
        struct.pack_into('>I', d, cd + 12, flags)
        print('flags 0x%x -> 0x%x' % (old, flags))
open(sys.argv[2], 'wb').write(d)
