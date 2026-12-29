import os,re,struct,sys
hdr=open(os.environ['MESA']+'/src/gallium/drivers/svga/include/svga3d_cmd.h').read()
names={int(n):k for k,n in re.findall(r'SVGA_3D_CMD_(\w+)\s*=\s*(\d+)',hdr)}
d=open(sys.argv[1],'rb').read();at=8;e=0
while at<len(d):
    t,n=struct.unpack_from('<II',d,at);b=d[at+8:at+8+n];at+=8+(n+7&~7);
    if t!=9:continue
    e+=1;print('EXEC',e,n);p=8
    while p<n:
        c,s=struct.unpack_from('<II',b,p);w=struct.unpack_from('<%dI'%(s//4),b,p+8);p+=8+s
        print('  ',names.get(c,c),*('%x'%x for x in w[:28]))
