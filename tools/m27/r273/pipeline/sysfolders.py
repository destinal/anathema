#!/usr/bin/env python3
"""Build sysfolders.bin from sysfolders.c, and find where it goes in the x86_64 cache: Security.framework's own statfs.

usage: sysfolders.py              needs clang; rewrites sysfolders.bin
       sysfolders.py CACHE_ROOT   also links it for that cache: writes sysfolders.26C62.bin and prints what payload.rs needs

No function of Apple's is touched and none is looked at. Two things of the linker's are used: Security's import table
says which 6-byte stub (jmp *slot) stands for statfs, and between Security's last section and the next library are
zeros. The code goes into those zeros and the stub jumps to it. Only Security's calls go through that stub.
"""
import os, re, struct, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SECURITY = '/System/Library/Frameworks/Security.framework/Versions/A/Security'
STATFS, GETATTRLIST = '_statfs$INODE64', '_getattrlist'
# what sysfolders.c's imports are called through: a call through statfs' own slot (its stub leads here), getattrlist's stub
CALLS = {'_real_statfs': 0x12, '_getattrlist': 0x5e}
# the clang that made sysfolders.bin and CALLS: another one may order the same code differently
MADE_WITH = 23
FLAGS = ('-target x86_64-apple-macos13 -Oz -ffreestanding -fno-builtin -fno-stack-protector -fno-jump-tables '
         '-fno-asynchronous-unwind-tables -fno-unwind-tables -mno-sse -mno-mmx -mno-red-zone -fomit-frame-pointer').split()


def blob():
    with open(os.path.join(HERE, 'sysfolders.bin'), 'rb') as f:
        return f.read()


def link(code, at, targets, calls=CALLS):
    """The code placed at address `at`, its imports calling targets[name]."""
    out = bytearray(code)
    for name, off in calls.items():
        struct.pack_into('<i', out, off, targets[name] - (at + off + 4))
    return bytes(out)


def source():
    with open(os.path.join(HERE, 'sysfolders.c')) as f:
        return f.read()


def clang_major():
    line = subprocess.run(['clang', '--version'], capture_output=True, text=True, check=True).stdout.split('\n')[0]
    m = re.search(r'clang version (\d+)', line)
    return int(m[1]) if m and not line.startswith('Apple') else None  # Apple counts its own way


def build(text):
    """(code, {import: offset}) from the C text. Fails on anything that could not be copied as is."""
    with tempfile.TemporaryDirectory() as tmp:
        obj = os.path.join(tmp, 'sysfolders.o')
        subprocess.run(['clang', *FLAGS, '-x', 'c', '-', '-c', '-o', obj], input=text.encode(), check=True)
        with open(obj, 'rb') as f:
            d = f.read()
    p, sections, symtab = 32, [], None
    for _ in range(struct.unpack_from('<I', d, 16)[0]):
        cmd, size = struct.unpack_from('<II', d, p)
        if cmd == 0x19:
            for i in range(struct.unpack_from('<I', d, p + 64)[0]):
                s = d[p + 72 + 80 * i:p + 152 + 80 * i]
                sections.append((s[:16].rstrip(b'\0'),) + struct.unpack_from('<QQIIII', s, 32))
        elif cmd == 2:
            symtab = struct.unpack_from('<IIII', d, p + 8)
        p += size
    if [s[0] for s in sections] != [b'__text']:
        raise SystemExit(f'sysfolders.c has more than code: {[s[0] for s in sections]}')
    _name, _addr, size, off, _align, reloff, nreloc = sections[0]
    code = bytearray(d[off:off + size])
    symoff, nsyms, stroff, _ = symtab
    syms = []
    for i in range(nsyms):
        strx, _type, sect, _desc, value = struct.unpack_from('<IBBHQ', d, symoff + 16 * i)
        syms.append((d[stroff + strx:d.index(b'\0', stroff + strx)].decode(), sect, value))
    if [v for n, _s, v in syms if n == '_anathema_statfs'] != [0]:
        raise SystemExit('anathema_statfs is not first')
    calls = {}
    for i in range(nreloc):
        at, info = struct.unpack_from('<iI', d, reloff + 8 * i)
        num, kind, extern = info & 0xffffff, info >> 28, info >> 27 & 1
        name, sect, value = syms[num]
        if kind not in (1, 2) or not extern or (kind == 1 and not sect):  # X86_64_RELOC_SIGNED, _BRANCH
            raise SystemExit(f'unexpected relocation at {at:#x}')
        if sect:
            struct.pack_into('<i', code, at, value - (at + 4) + struct.unpack_from('<i', code, at)[0])
        elif name in calls:
            raise SystemExit(f'{name} is called twice')
        else:
            calls[name] = at
    return bytes(code), calls


def imports(cache, image):
    """{name: address of its stub}, from the image's indirect symbol table"""
    for cmd, c in cache.load_commands(image):
        if cmd == 0x19 and c[8:24].rstrip(b'\0') == b'__LINKEDIT':
            le_va, _vmsize, le_off = struct.unpack_from('<QQQ', c, 24)
        elif cmd == 2:  # LC_SYMTAB
            symoff, _nsyms, stroff, _strsize = struct.unpack_from('<IIII', c, 8)
        elif cmd == 0xb:  # LC_DYSYMTAB
            indirect, = struct.unpack_from('<I', c, 56)
    for cmd, c in cache.load_commands(image):
        if cmd == 0x19:
            for i in range(struct.unpack_from('<I', c, 64)[0]):
                s = c[72 + 80 * i:152 + 80 * i]
                if s[:16].rstrip(b'\0') == b'__stubs':
                    va, size = struct.unpack_from('<QQ', s, 32)
                    first, stub = struct.unpack_from('<II', s, 68)
    if stub != 6:
        sys.exit(f'{image}: stubs of {stub} bytes, not 6')
    names = {}
    for i in range(size // stub):
        n, = struct.unpack('<I', cache.read(le_va + indirect - le_off + 4 * (first + i), 4))
        strx, = struct.unpack('<I', cache.read(le_va + symoff - le_off + 16 * n, 4))
        _rel, off, m = cache.loc(le_va + stroff - le_off + strx)
        names[m[off:m.find(b'\0', off)].decode()] = va + stub * i
    return names


def room(cache, image):
    """(address, size) of what lies between the image's last section and the next image, from the next 16 bytes on"""
    text = cache.images[image]
    end = max(struct.unpack_from('<Q', c, 104 + 80 * i)[0] + struct.unpack_from('<Q', c, 112 + 80 * i)[0]
              for cmd, c in cache.load_commands(image) if cmd == 0x19 and c[8:24].rstrip(b'\0') == b'__TEXT'
              for i in range(struct.unpack_from('<I', c, 64)[0]))
    at = (end + 15) & ~15
    return at, min(v for v in cache.images.values() if v > text) - at


def sites(cache):
    """gen_cache.py's patches (address, old, new, what): the code first, then the stub that leads to it"""
    what = 'fix273rf Security: only the system folders count as the root file system'
    stubs, (at, size) = imports(cache, SECURITY), room(cache, SECURITY)
    stub, code = stubs[STATFS], blob()
    if len(code) + 6 > size:
        sys.exit(f'{SECURITY}: {size} bytes behind it, {len(code) + 6} needed ({what})')
    jump = b'\xe9' + struct.pack('<i', at - (stub + 5)) + b'\x90'
    have = cache.read(stub, 6)
    if have == jump:  # an earlier build of this cache: the moved stub follows the code
        old = cache.read(at + len(code), 6)
        slot = at + len(code) + 6 + struct.unpack('<i', old[2:])[0]
    else:
        old = have
        slot = stub + 6 + struct.unpack('<i', have[2:])[0]
    if old[:2] != b'\xff\x25':  # jmp *slot(%rip)
        sys.exit(f'{SECURITY}: the stub of {STATFS} is not a jump through its slot ({what})')
    # behind the code: Apple's stub once more, for the code itself
    moved = at + len(code)
    new = link(code, at, {'_real_statfs': moved, '_getattrlist': stubs[GETATTRLIST]}) + b'\xff\x25' + struct.pack('<i', slot - (moved + 6))
    first = b'\xff\x25' + struct.pack('<i', slot - (stub + 6))
    return [(at, bytes(len(new)).hex(), new.hex(), what), (stub, first.hex(), jump.hex(), what + ' (its statfs stub)')]


if __name__ == '__main__':
    code, calls = build(source())
    print(len(code), 'bytes, imports at', {k: hex(v) for k, v in calls.items()})
    if calls != CALLS or clang_major() != MADE_WITH:
        raise SystemExit(f'update CALLS and MADE_WITH (clang {clang_major()})')
    with open(os.path.join(HERE, 'sysfolders.bin'), 'wb') as f:
        f.write(code)
    if len(sys.argv) > 1:
        import gen_cache
        c = gen_cache.Cache(sys.argv[1])
        (at, _zero, new, _), (stub, old, jump, _) = sites(c)
        with open(os.path.join(HERE, 'sysfolders.26C62.bin'), 'wb') as f:
            f.write(bytes.fromhex(new))
        print('code', c.loc(at)[:2], len(new) // 2, 'bytes; room', room(c, SECURITY)[1])
        print('stub', c.loc(stub)[:2], old, '->', jump)
