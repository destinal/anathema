# wantpix.py DIR: the pictures of layertest's "single" against its WANT lines: the colour in the middle of the window
import sys,zlib,struct,collections
def mid(f):
    d=open(f,'rb').read(); i=8; z=b''
    while i<len(d):
        n,t=struct.unpack('>I4s',d[i:i+8]); c=d[i+8:i+8+n]; i+=12+n
        if t==b'IHDR': w,h=struct.unpack('>II',c[:8])
        if t==b'IDAT': z+=c
    r=zlib.decompress(z); s=w*3+1; return r[210*s+1+240*3:210*s+4+240*3].hex()
n=collections.Counter()
for l in open(sys.argv[1]+'/out.txt'):
    p=l.split()
    if p[:1]!=['WANT']: continue
    got=mid('%s/%s.png'%(sys.argv[1],p[1])); k=p[1].split('-'); n[k[0],k[2],got==p[2]]+=1
    if got!=p[2]: print(p[1],'shows',got,'want',p[2])
for k in sorted(n): print('%s, %s: %s %d'%(k[0],k[1],'right' if k[2] else 'NOT SHOWN',n[k]))
