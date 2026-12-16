#!/usr/bin/env python3
"""summarize.py LOG: device selectors by phase from a probe log. For each phase: selectors sent to the device,
whether _MTLDevice implements them ('base') or nobody does ('UNIMPL', the subclass must), the device's own
overrides ('own', D lines), and who sent them first (the test program or a framework)."""
import re, sys, collections
phase = 'load'
rows = collections.OrderedDict()
for line in open(sys.argv[1], errors='replace'):
    m = re.search(r'======== phase (.*)', line)
    if m:
        phase = m.group(1).strip(); continue
    m = re.search(r'\] *(> ([A-Z]\w*)|UNIMPL ([A-Z]\w*(?:\.\w+)?)) ([-+][^ (]+) \((.*?)\)(?: \[[^\]]*\])? from (.+?)(?: < |$)', line)
    if not m: continue
    kind = 'base' if m.group(1).startswith('>') else 'UNIMPL'
    sel, caller = m.group(4), m.group(6)
    if '.' in (m.group(3) or ''):
        kind = 'UNIMPL on ' + m.group(3)
    who = 'test' if caller.startswith('mtlprobe!') else caller.split('!')[0]
    key = (phase, sel, kind)
    if key not in rows: rows[key] = [0, who, caller]
    rows[key][0] += 1
for line in open(sys.argv[1], errors='replace'):
    pass
cur = None
for (ph, sel, kind), (n, who, caller) in rows.items():
    if ph != cur:
        print('\n### %s' % ph); cur = ph
        print('| selector | answer | calls | first sender |'); print('|---|---|---|---|')
    print('| `%s` | %s | %d | %s |' % (sel, kind, n, caller[:110]))
