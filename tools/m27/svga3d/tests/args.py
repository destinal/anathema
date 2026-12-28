import os, re, struct, sys
hdr = open(os.environ['MESA'] + '/src/gallium/drivers/svga/include/svga3d_cmd.h').read()  # MESA=the patched Mesa tree
names = {int(n): k for k, n in re.findall(r'SVGA_3D_CMD_(\w+)\s*=\s*(\d+)', hdr)}
d = open(sys.argv[1], 'rb').read(); at = 8
while at < len(d):
    t, n = struct.unpack_from('<II', d, at); b = d[at+8:at+8+n]; at += 8 + (n + 7 & ~7)
    if t == 4: print('SURFACE', struct.unpack_from('<%dI' % (n//4), b))
    if t != 9: continue
    p = 8
    while p < n:
        c, s = struct.unpack_from('<II', b, p); p += 8
        if re.search(sys.argv[2], names.get(c, '')): print(names[c], struct.unpack_from('<%dI' % min(s//4, 12), b, p))
        p += s
