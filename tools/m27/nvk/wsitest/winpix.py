# winpix.py DIR: for every picture of vkwin in DIR, whether each window shows its coloured corners, its background and a recent frame (out.txt says which)
import os,sys,zlib,struct
def png(f):
    d=open(f,'rb').read(); i=8; z=b''
    while i<len(d):
        n,t=struct.unpack('>I4s',d[i:i+8]); c=d[i+8:i+8+n]; i+=12+n
        if t==b'IHDR': w,h=struct.unpack('>II',c[:8])
        if t==b'IDAT': z+=c
    r=zlib.decompress(z); s=w*3+1
    return lambda x,y: r[y*s+1+x*3:y*s+4+x*3].hex()
D=sys.argv[1]; bad=seen=0; at={}; after={}; order=[]
for l in open(D+'/out.txt'):
    p=l.split()
    if p[:1]==['AT']: at.setdefault(p[1],[]).append([int(v) for v in p[2:8]]+[p[8],float(p[9])])
    if p[:1]==['AFTER']: after[p[1],int(p[2])]=int(p[3])
    if p[:1]==['SHOT']: order.append(p[1])
for n in order:
    if n not in at: print('     %s: nothing to compare'%n); continue
    if not os.path.exists(D+'/'+n+'.png'): print('FAIL %s: no picture'%n); bad+=1; continue
    q=png(D+'/'+n+'.png')
    for id,x,y,w,h,f,bg,rate in at[n]:
        seen+=1; got=[q(x+40,y+40),q(x+w-40,y+40),q(x+40,y+h-40),q(x+w-40,y+h-40),q(x+w//2,y+h//4),q(x+w//2-110,y+h//2)]; want=['ff0000','ffff00','ffffff','0000ff',bg,bg]
        bits=[q(x+w//2-96+k*8+4,y+h//2) for k in range(24)]; no=int(''.join('1' if b=='ffffff' else '0' for b in bits),2) if set(bits)<={'ffffff','000000'} else None
        last=after.get((n,id),f); ok=got==want and no is not None and f-rate-5<=no<=last+1; bad+=not ok
        print('%s %s, window %d, %dx%d: shows frame %s, %d to %d were made around then, %s ms old at most%s'%('ok  ' if ok else 'FAIL',n,id,w,h,no,f,last,'?' if no is None or not rate else round((last-no)*1000/rate),'' if got==want else '; corners %s, want %s'%(got,want)))
print('%d windows in pictures looked at, %d wrong'%(seen,bad)); sys.exit(bad>0)
