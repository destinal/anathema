# emu.py LISTING RECORDING: runs a vertex shader's listing (vkd3d-compiler -b d3d-asm) for 3 vertices against the recorded heap
import os, re, struct, sys
M = 0xffffffff
heap = {}
d = open(sys.argv[2], 'rb').read(); at = 8; staging = {}; cb = None
import importlib
hdr = open(os.environ['MESA'] + '/src/gallium/drivers/svga/include/svga3d_cmd.h').read()  # MESA=the patched Mesa tree
COPY = int(re.search(r'SVGA_3D_CMD_DX_BUFFER_COPY\s*=\s*(\d+)', hdr).group(1))
while at < len(d):
    t, n = struct.unpack_from('<II', d, at); b = d[at+8:at+8+n]; at += 8 + (n + 7 & ~7)
    if t == 8:
        mob, off = struct.unpack_from('<II', b)
        staging.setdefault(mob, bytearray(1 << 20))[off:off+n-8] = b[8:]
    if t == 9:
        p = 8
        while p < n:
            c, s = struct.unpack_from('<II', b, p); p += 8
            if c == COPY:
                _, _, dst, src, w = struct.unpack_from('<5I', b, p)
                heap[dst] = bytes(staging[4][src:src+w])
            p += s
cb = struct.unpack_from('<20I', staging[7], 256)
def load(a):
    for base, data in heap.items():
        if base <= a < base + len(data): return struct.unpack_from('<I', data, a - base)[0]
    return 0
L = open(sys.argv[1]).read().split('\n')
icb = [int(x, 16) for l in L for x in re.findall(r'0x[0-9a-f]{8}', l) if l.startswith('    {')]
code = [l for l in L if re.match(r'[a-z_]+ ([ro]\d|null)', l) and not l.startswith('dcl')]
f = lambda x: struct.unpack('<f', struct.pack('<I', x & M))[0]
u = lambda x: struct.unpack('<I', struct.pack('<f', x))[0]
sg = lambda x: x - (1 << 32) if x >> 31 else x
two = {'iadd': lambda a, b: a + b, 'ult': lambda a, b: M * (a < b), 'uge': lambda a, b: M * (a >= b), 'and': lambda a, b: a & b, 'or': lambda a, b: a | b,
       'ieq': lambda a, b: M * (a == b), 'ine': lambda a, b: M * (a != b), 'ishl': lambda a, b: a << (b & 31), 'ushr': lambda a, b: a >> (b & 31),
       'ishr': lambda a, b: sg(a) >> (b & 31), 'mul': lambda a, b: u(f(a) * f(b)), 'add': lambda a, b: u(f(a) + f(b)), 'imul': lambda a, b: a * b}
for vid in range(3):
    R = {}
    def rd(s, i):
        if s[0] == '-': return rd(s[1:], i) ^ 0x80000000
        m = re.match(r'(\w+?)(\d*)(?:\[(\d+)\])?\.(\w+)$', s); sw = m[4]; c = 'xyzw'.index(sw[min(i, len(sw) - 1)])
        if s.startswith('icb'): return icb[4 * int(m[3]) + c]
        if s.startswith('cb0'): return cb[4 * int(m[3]) + c]
        if s.startswith('v0'): return vid
        return R.get(s.split('.')[0], [0] * 4)[c]
    for l in code:
        op, rest = l.split(' ', 1); a = [x.strip() for x in rest.split(',')]
        if op == 'umul':  # high word, low word
            hi, lo = a[0], a[1]; x = rd(a[2], 0) * rd(a[3], 0)
            for o, r in ((hi, x >> 32), (lo, x & M)):
                if o != 'null': R.setdefault(o.split('.')[0], [0] * 4)['xyzw'.index(o.split('.')[1])] = r
            continue
        reg, mask = a[0].split('.'); out = {}
        for ch in mask:
            i = 'xyzw'.index(ch); v = [rd(x, i) if not x.startswith('t') else None for x in a[1:]]
            if op == 'ld_raw':
                k = 'xyzw'.index(a[2].split('.')[1][i]); ad = rd(a[1], 0); r = load(ad + 4 * k)
                if '-v' in sys.argv and vid == 1: print(l, hex(ad), hex(r))
            elif op == 'mov': r = v[0]
            elif op == 'movc': r = v[1] if v[0] else v[2]
            elif op == 'ineg': r = -v[0]
            elif op == 'not': r = ~v[0]
            else: r = two[op](*v)
            out[i] = r & M
        R.setdefault(reg, [0] * 4)
        for i, r in out.items(): R[reg][i] = r
    print('vertex', vid, 'position', [round(f(x), 3) for x in R['o0']], 'colour', [round(f(x), 3) for x in R['o1'][:3]])
