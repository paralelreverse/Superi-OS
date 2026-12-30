# cpusym.py <binary> <samples> <n>: who takes the time (THREAD=1: only in turns of the app's main thread). Samples: TINYDROID_CPU=<file> and the script commands "cpu on", "cpu off"; the binary needs CARGO_PROFILE_RELEASE_DEBUG=1
import subprocess,sys,collections,re
b=sys.argv[1]; f=sys.argv[2]; top=int(sys.argv[3])
S=[l.split() for l in open(f)]
# a moment starts with the number of its picture since `jank on`; with a fourth word, the log with TINYDROID_JANK=1 (one `jank on` .. `jank off` around all), only those that took longer than so many ms
S=[l for l in S if len(l)>3]
import os
if 'THREAD' in os.environ: S=[l for l in S if l[0].split('.')[1]==os.environ['THREAD']]
if len(sys.argv)>4:
    c=[float(x.split('/')[0]) for x in re.findall(r' jank .*\n([\d./ ]*)\n',open(sys.argv[4],errors='replace').read())[0].split()]; lim=float(sys.argv[5])
    slow={i for i,x in enumerate(c) if x>lim}; S=[l for l in S if int(l[0][1:].split('.')[0]) in slow]; print(len(slow),'of',len(c),'pictures:',' '.join(f'{i}:{c[i]:.0f}' for i in sorted(slow)))
S=[l[1:] for l in S]
# frames 0,1 are the handler and the signal frame; addresses of callers are after the call
ad=sorted({a for s in S for a in s})
q=[]
for a in ad: q.append(a)
import re
r=subprocess.run(['addr2line','-f','-i','-C','-a','-e',b],input='\n'.join('0x'+a for a in q),capture_output=True,text=True).stdout.split('\n')
names={}; cur=None
i=0
while i<len(r):
    l=r[i]
    if l.startswith('0x'): cur='%x'%int(l,16); names[cur]=[]; i+=1; continue
    if cur is not None and l: names[cur].append(l); i+=2; continue
    i+=1
def nm(a):
    n=names.get('%x'%int(a,16),['?']); return n
self_=collections.Counter(); incl=collections.Counter(); 
def short(x): return re.sub(r'tinydroid_core::|core::|alloc::|<|>','',x)[:70]
for s in S:
    fr=[]
    for a in s[2:]: fr+= [short(x) for x in nm(a)]
    fr=[x for x in fr if x!='??']
    if not fr: self_['?']+=1; continue
    self_[fr[0]]+=1
    for x in set(fr): incl[x]+=1
t=len(S)
print(t,'samples'); print('SELF')
for k,v in self_.most_common(top): print('%5.1f%% %s'%(v*100/t,k))
print('INCLUSIVE')
for k,v in incl.most_common(top+25): print('%5.1f%% %s'%(v*100/t,k))
