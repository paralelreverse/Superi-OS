# natives.py <dex...>: native methods of classes whose name matches a prefix (env P, comma separated)
import sys,struct,os
def uleb(b,o):
    r=0;s=0
    while True:
        x=b[o];o+=1;r|=(x&0x7f)<<s
        if x<0x80: return r,o
        s+=7
pre=[p.encode() for p in os.environ['P'].split(',')]
allm=os.environ.get('ALL')
for f in sys.argv[1:]:
    b=open(f,'rb').read(); g=lambda o: struct.unpack_from('<I',b,o)[0]; h=lambda o: struct.unpack_from('<H',b,o)[0]
    strn,stro,typn,typo,pron,proo,fldn,fldo,metn,meto,clsn,clso=[g(0x38+4*i) for i in range(12)]
    def S(i): l,o=uleb(b,g(stro+4*i)); e=b.index(0,o); return b[o:e]
    T=lambda i:S(g(typo+4*i))
    def P(i):
        o=proo+12*i; p=g(o+8); a=[T(h(p+4+2*j)) for j in range(g(p))] if p else []
        return b'('+b''.join(a)+b')'+T(g(o+4))
    for c in range(clsn):
        o=clso+32*c; n=T(g(o))
        if not any(n.startswith(p) for p in pre): continue
        d=g(o+24)
        if not d: continue
        sf,d=uleb(b,d); inf,d=uleb(b,d); dm,d=uleb(b,d); vm,d=uleb(b,d)
        for _ in range(sf+inf):
            _,d=uleb(b,d); _,d=uleb(b,d)
        for k in (dm,vm):
            i=0
            for _ in range(k):
                di,d=uleb(b,d); i+=di; ac,d=uleb(b,d); co,d=uleb(b,d)
                if ac&0x100 or allm:
                    m=meto+8*i
                    print(n.decode(),'static' if ac&8 else 'inst', S(g(m+4)).decode(), P(h(m+2)).decode(), 'N' if ac&0x100 else 'J')
