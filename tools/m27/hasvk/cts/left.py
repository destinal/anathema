# left.py QPA NOW TODO RC: takes the finished cases out of TODO; the one that was running when the process ended goes to "crashed"
import re,sys
q,now,todo,rc=sys.argv[1:]
t=open(q,errors='replace').read(); beg=re.findall(r'^#beginTestCaseResult (\S+)',t,re.M); n=len(re.findall(r'^#endTestCaseResult',t,re.M))
gone=set(beg); N=[l.strip() for l in open(now)]
if n<len(N):
    c=beg[-1] if len(beg)>n else ([x for x in N if x not in gone] or ['?'])[0]
    gone.add(c); open('crashed','a').write(c+'\n'); print(f'{q}: rc {rc} in {c}')
L=[l for l in open(todo) if l.strip() not in gone]; open(todo,'w').writelines(L)
