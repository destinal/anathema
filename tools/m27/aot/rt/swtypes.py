#!/usr/bin/env python3
"""Writes aot_swtypes.h, the frozen and the resilient structs and enums of the SDK's Swift modules: swtypes.py MacOSX.sdk

arm64 code lays a @frozen type of another module out by itself, by arm64 rules; any other type of a library built with
library evolution it asks the library about. The module interfaces of the SDK say which is which. Kept as hashes (FNV-1a) of
the names that swift_getTypeName gives, without type arguments."""
import glob, os, re, sys

frozen, resilient = set(), set()
TYPE = re.compile(r'\b(struct|enum|class|actor|protocol|extension)\s+([\w`.]+)')
OTHER = re.compile(r'\s*(@\S+(\([^)]*\))?\s+)*((public|package|open|final|static|mutating|override|convenience|required|nonisolated|prefix|postfix|indirect)\s+)*'
                   r'(func|var|let|init|case|subscript|typealias|associatedtype|import|get|set|deinit)\b')
for f in sorted(glob.glob(sys.argv[1] + '/**/*.swiftmodule/arm64e-apple-macos.swiftinterface', recursive=True)):
    text = open(f, encoding='utf-8').read()
    flags = re.search(r'^// swift-module-flags:(.*)$', text, re.M).group(1)
    if '-enable-library-evolution' not in flags: continue
    m = re.search(r'-module-abi-name (\S+)', flags) or re.search(r'-module-name (\S+)', flags)
    module = m.group(1)
    ctx, attrs = [], ''   # ctx: a type name per open brace, None for a brace that is no type's
    for line in text.split('\n'):
        if line.lstrip().startswith(('//', '#')): continue
        bare = re.sub(r'"(\\.|[^"\\])*"', '""', line)
        d = None if OTHER.match(bare) else TYPE.search(bare)
        if d:
            kind, name = d.group(1), d.group(2).replace('`', '')
            home = re.search(r'@_originallyDefinedIn\(module: "(\w+)"', attrs + line)
            outer = [c for c in ctx if c][-1:]
            full = name if kind == 'extension' else '.'.join(outer + [name]) if outer else (home.group(1) if home else module) + '.' + name
            if kind in ('struct', 'enum'): (frozen if '@frozen' in attrs + line else resilient).add(full)
        opens = bare.count('{') - bare.count('}')
        if opens > 0: ctx += [full if d else None] + [None] * (opens - 1)
        elif opens < 0: del ctx[opens:]
        attrs = attrs + line if not d and re.match(r'\s*@', line) and opens == 0 else ''
    if ctx: sys.exit('%s: braces do not match' % f)

def fnv(s):
    h = 0x811c9dc5
    for b in s.encode(): h = (h ^ b) * 0x01000193 & 0xffffffff
    return h
resilient -= frozen
F, S = sorted(map(fnv, frozen)), sorted(map(fnv, resilient))
if len(set(F + S)) != len(F + S): sys.exit('hash collision')
with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'aot_swtypes.h'), 'w') as o:
    o.write('// Made by swtypes.py from the module interfaces of the macOS 27.3 SDK: FNV-1a hashes of type names. %d frozen, %d resilient.\n' % (len(F), len(S)))
    for n, l in (('frozen', F), ('resilient', S)):
        o.write('static const uint32_t swt_%s[] = {\n' % n)
        for i in range(0, len(l), 12): o.write(''.join('0x%x,' % x for x in l[i:i + 12]) + '\n')
        o.write('};\n')
if len(sys.argv) > 2: open(sys.argv[2], 'w').write('\n'.join(['F ' + x for x in sorted(frozen)] + ['R ' + x for x in sorted(resilient)]) + '\n')
