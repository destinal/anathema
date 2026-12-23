# mklist.py CASES OUT: an even sample of the whole conformance suite for hasvk (Gen7.5), without what it can't have
import re,sys,collections,random
n=dict(pipeline=4000,renderpasses=2500,transform_feedback=2000,conditional_rendering=1030,tessellation=1114,geometry=200,clipping=308,rasterization=1500,dynamic_state=671,binding_model=2000,ubo=1000,ssbo=1000,glsl=2000,
 spirv_assembly=2500,texture=2000,robustness=800,subgroups=1000,memory_model=500,multiview=838,fragment_operations=151,graphicsfuzz=757,depth=8,imageless_framebuffer=12,descriptor_indexing=115,image_processing=0)
bad=re.compile(r'shader_object|pipeline_library|fast_linked|mesh|ray_|raytracing|sparse|fragment_shading|_dgc|protected|cooperative|tensor|unlinked_spirv|linked_spirv|unlinked_binary|linked_binary')
g=collections.defaultdict(list)
for l in open(sys.argv[1]):
    c=l.split()[-1] if l.startswith('TEST') else ''; m=c.split('.')
    if len(m)>1 and n.get(m[1]) and not bad.search(c): g[m[1]].append(c)
random.seed(4600); out=[]
for k in sorted(g): out+=sorted(random.sample(g[k],min(n[k],len(g[k])))); print(k,len(g[k]),min(n[k],len(g[k])),end='; ')
open(sys.argv[2],'w').write('\n'.join(out)+'\n'); print(len(out))
