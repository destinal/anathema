#!/usr/bin/env python3
# select.py NVK-RESULT LAVAPIPE-RESULT OUT-DIR: the cases for the card, in three lists with the expected result of each.
# NotSupported: NVK says so itself (on the model of the card). Pass: lavapipe passes it too, so the case and our build of it are sound.
import sys,re,os
def rd(f): return {l.split('\t')[0]:l.rstrip('\n').split('\t') for l in open(f) if l.strip()}
n,l=rd(sys.argv[1]),rd(sys.argv[2]); out=sys.argv[3]; os.makedirs(out,exist_ok=True)
cap={'api.smoke':6,'api.copy_and_blit':12,'api.fill_and_update_buffer':5,'api.image_clearing':2,'api.buffer_view':3,'memory.allocation':6,'memory.mapping':3,'memory.binding':3,'memory.pipeline_barrier':4,
 'compute.pipeline':44,'draw.renderpass':14,'draw.dynamic_rendering':3,'image.':9,'sparse_resources.buffer':8,'synchronization.basic':14,'synchronization.smoke':3,'synchronization.op':8,'synchronization2.basic':8,'query_pool.':8,'info.':5}
which={'api.smoke':'graphics','api.image_clearing':'graphics','draw.':'graphics','image.':'graphics','query_pool.':'graphics','info.':'compute','compute.':'compute','synchronization':'compute','api.':'memory','memory.':'memory','sparse':'memory'}
skip=re.compile(r'update_alloc_none_16777216|fill_alloc_none_16777216')       # 256 allocations for one command: tells nothing new
lists={'memory':[],'compute':[],'graphics':[]}; why={}
for g,c in cap.items():
    m=[x for x in n if x[8:].startswith(g) and not skip.search(x)]
    ok=[x for x in m if n[x][1]!='NotSupported' and l[x][1]=='Pass']; no=[x for x in m if n[x][1]=='NotSupported']
    for x in m:
        if n[x][1]!='NotSupported' and l[x][1]!='Pass': why[x]='NVK offers it, lavapipe: '+l[x][1]
    k=min(len(no),max(1,c//6)); p=min(len(ok),c-k); pick=lambda s,q: s if len(s)<=q else [s[i*(len(s)-1)//max(1,q-1)] for i in range(q)]
    t=next(which[w] for w in which if g.startswith(w) or w.startswith(g))
    lists[t]+=[(x,'Pass') for x in pick(ok,p)]+[(x,'NotSupported') for x in pick(no,k)]
for t,v in lists.items():
    seen=set(); v=[e for e in v if not (e in seen or seen.add(e))]
    open(f'{out}/cts-{t}.txt','w').write(''.join('%s\t%s\n'%e for e in v)); print(t,len(v),'pass',sum(e[1]=='Pass' for e in v),'not supported',sum(e[1]!='Pass' for e in v))
print('left out, no reference:',len(why)); [print('  ',x,w) for x,w in list(why.items())[:12]]
