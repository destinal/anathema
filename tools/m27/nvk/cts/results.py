#!/usr/bin/env python3
# results.py LIST QPA...: name, status, ms, text of every case of LIST ("none": the log has no result)
import re,sys
r={}
for q in sys.argv[2:]:
    for m in re.finditer(r'#beginTestCaseResult (\S+)(.*?)(?=#beginTestCaseResult |\Z)',open(q,errors='replace').read(),re.S):
        s=re.search(r'<Result StatusCode="(\w+)">([^<]*)',m[2]); t=re.search(r'Name="TestDuration"[^>]*>(\d+)',m[2])
        r[m[1]]=(s[1] if s else 'crashed', '%.1f'%(int(t[1])/1000) if t else '', s[2] if s else '')
for c in open(sys.argv[1]):
    c=c.strip()
    if c: print('\t'.join((c,)+r.get(c,('none','',''))))
