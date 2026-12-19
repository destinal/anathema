# pix.py DIR: colours at fixed points of every picture in DIR (window at 40,60, 400x300)
import glob,os,sys,zlib,struct
def png(f):
    d=open(f,'rb').read(); i=8; z=b''
    while i<len(d):
        n,t=struct.unpack('>I4s',d[i:i+8]); c=d[i+8:i+8+n]; i+=12+n
        if t==b'IHDR': w,h=struct.unpack('>II',c[:8])
        if t==b'IDAT': z+=c
    r=zlib.decompress(z); s=w*3+1
    return lambda x,y: r[y*s+1+x*3:y*s+4+x*3].hex()
for f in sorted(glob.glob(sys.argv[1]+'/*.png'),key=os.path.getmtime):
    p=png(f); print('%-22s'%os.path.basename(f)[:-4],*['%s %s'%(n,p(x,y)) for n,x,y in (('tl',45,65),('tr',434,65),('bl',45,354),('br',434,354),('mid',240,210),('left',100,210),('right',400,210),('big br',534,414),('big tr',534,65),('big bl',45,414))])
