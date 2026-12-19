#!/usr/bin/env python3
# compare.py EXPECTED QPA [mock]: every case of EXPECTED (name, tab, Pass or NotSupported) against the log. On the mock there is no GPU:
# a case counts if the suite started and the case did not pass. Last line: "cts: N as expected, M not".
import re,sys
try: t=open(sys.argv[2],errors='replace').read()
except OSError: t=''
got={}
for m in re.finditer(r'#beginTestCaseResult (\S+)(.*?)(?=#beginTestCaseResult |\Z)',t,re.S):
    s=re.search(r'<Result StatusCode="(\w+)">([^<]*)',m[2]); got[m[1]]=(s[1],s[2]) if s else ('no result: the program ended in it','')
y=n=0
for l in open(sys.argv[1]):
    if not l.strip(): continue
    c,w=l.rstrip('\n').split('\t')[:2]; g=got.get(c,('not run',''))
    ok=('#beginSession' in t and g[0]!='Pass') if sys.argv[3:]==['mock'] else g[0]==w
    y+=ok; n+=not ok
    if not ok: print('differs: %s: %s (want %s) %s'%(c,g[0],w,g[1][:160]))
print('cts: %d as expected, %d not'%(y,n))
