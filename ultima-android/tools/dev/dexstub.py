# Turn dex files into signature-only .class files, so javac can compile against hidden APIs.
import sys,os,struct,zipfile
def uleb(b,o):
    r=0;s=0
    while True:
        x=b[o];o+=1;r|=(x&0x7f)<<s
        if x<0x80: return r,o
        s+=7
class Dex:
    def __init__(s,b):
        s.b=b; g=s.g
        s.strn,s.stro,s.typn,s.typo,s.pron,s.proo,s.fldn,s.fldo,s.metn,s.meto,s.clsn,s.clso=[g(0x38+4*i) for i in range(12)]
        s.sc={}
    def g(s,o): return struct.unpack_from('<I',s.b,o)[0]
    def h(s,o): return struct.unpack_from('<H',s.b,o)[0]
    def S(s,i):
        if i in s.sc: return s.sc[i]
        l,o=uleb(s.b,s.g(s.stro+4*i)); e=s.b.index(0,o); r=s.b[o:e]; s.sc[i]=r; return r
    def T(s,i): return s.S(s.g(s.typo+4*i))
    def tl(s,o): return [s.T(s.h(o+4+2*j)) for j in range(s.g(o))] if o else []
    def P(s,i):
        o=s.proo+12*i; return b'('+b''.join(s.tl(s.g(o+8)))+b')'+s.T(s.g(o+4))
    def val(s,o):
        b=s.b; t=b[o]; o+=1; a=t>>5; t&=31
        def u(n):
            return int.from_bytes(b[o:o+n],'little')
        if t in(0,2,3,4,6,0x10,0x11,0x15,0x16,0x17,0x18,0x19,0x1a,0x1b):
            n=a+1; v=u(n)
            if t in (0,2,4,6) and v>>(8*n-1): v-=1<<(8*n)
            if t==0x10: v=(v<<(32-8*n))&0xffffffff
            if t==0x11: v=(v<<(64-8*n))&0xffffffffffffffff
            return (t,v),o+n
        if t==0x1c:
            n,o=uleb(b,o); r=[]
            for _ in range(n): v,o=s.val(o); r.append(v)
            return (t,r),o
        if t==0x1d: v,o=s.ann(o); return (t,v),o
        return (t,a),o
    def ann(s,o):
        t,o=uleb(s.b,o); n,o=uleb(s.b,o); r={}
        for _ in range(n):
            k,o=uleb(s.b,o); v,o=s.val(o); r[s.S(k)]=v
        return (s.T(t),r),o
    def aset(s,o):
        r={}
        if o:
            for i in range(s.g(o)):
                p=s.g(o+4+4*i)
                if s.b[p]==2: (t,v),_=s.ann(p+1); r[t]=v
        return r
class CP:
    def __init__(s): s.d=[];s.m={};s.n=1
    def a(s,k,raw,w=1):
        if k in s.m: return s.m[k]
        s.d.append(raw); i=s.n; s.m[k]=i; s.n+=w; return i
    def u(s,x): return s.a(('u',x),b'\1'+struct.pack('>H',len(x))+x)
    def c(s,x): return s.a(('c',x),b'\7'+struct.pack('>H',s.u(x)))
    def i(s,v): return s.a(('i',v),b'\3'+struct.pack('>i',v))
    def l(s,v): return s.a(('l',v),b'\5'+struct.pack('>q',v),2)
    def f(s,v): return s.a(('f',v),b'\4'+struct.pack('>I',v))
    def D(s,v): return s.a(('d',v),b'\6'+struct.pack('>Q',v),2)
    def s_(s,x): return s.a(('s',x),b'\x08'+struct.pack('>H',s.u(x)))
def sig(d,an):
    v=an.get(b'Ldalvik/annotation/Signature;')
    return b''.join(d.S(x[1]) for x in v[b'value'][1]) if v else None
def n(t): return t[1:-1] if t[:1]==b'L' else t
out=zipfile.ZipFile(sys.argv[1],'w',zipfile.ZIP_DEFLATED); seen=set()
skip=(b'Ljava/',b'Ljavax/',b'Lorg/w3c/',b'Lorg/xml/')
dx=[]
for p in sys.argv[2:]:
    b=open(p,'rb').read(); dx.append(Dex(b))
inner={}
defs=[]
for d in dx:
    for i in range(d.clsn):
        c=struct.unpack_from('<8I',d.b,d.clso+32*i); t=d.T(c[0])
        if t in seen or t.startswith(skip): continue
        seen.add(t); ao=c[5]; an=d.aset(d.g(ao)) if ao else {}
        ic=an.get(b'Ldalvik/annotation/InnerClass;')
        if ic:
            ec=an.get(b'Ldalvik/annotation/EnclosingClass;')
            nm=ic[b'name']; inner[t]=(d.T(ec[b'value'][1]) if ec else None, d.S(nm[1]) if nm[0]==0x17 else None, ic[b'accessFlags'][1])
        defs.append((d,c,t,an))
members={}
for t,(o,nm,f) in inner.items():
    if o: members.setdefault(o,[]).append(t)
for d,c,t,an in defs:
    if t in inner and inner[t][1] is None: continue
    cp=CP(); b=d.b; ao=c[5]; fa={};ma={}
    if ao:
        nf,nm_,np_=d.g(ao+4),d.g(ao+8),d.g(ao+12); o=ao+16
        for k in range(nf): fa[d.g(o)]=d.g(o+4); o+=8
        for k in range(nm_): ma[d.g(o)]=d.g(o+4); o+=8
    fs=[];ms=[];sv=[]
    if c[7]:
        k,o=uleb(b,c[7])
        for _ in range(k): v,o=d.val(o); sv.append(v)
    def attrs(l): return struct.pack('>H',len(l))+b''.join(struct.pack('>HI',cp.u(k),len(v))+v for k,v in l)
    if c[6]:
        o=c[6]; sf,o=uleb(b,o);inf,o=uleb(b,o);dm,o=uleb(b,o);vm,o=uleb(b,o)
        for grp,cnt in ((0,sf),(1,inf)):
            fi=0
            for j in range(cnt):
                q,o=uleb(b,o);fi+=q;fl,o=uleb(b,o)
                if fl&0x1000: continue
                p=d.fldo+8*fi; ty=d.T(d.h(p+2)); nm=d.S(d.g(p+4)); at=[]
                if grp==0 and fl&16 and j<len(sv):
                    vt,v=sv[j]; ix=None
                    if ty in (b'I',b'S',b'B',b'C',b'Z'): ix=cp.i(int(v))
                    elif ty==b'J': ix=cp.l(v)
                    elif ty==b'F': ix=cp.f(v if vt==0x10 else 0)
                    elif ty==b'D': ix=cp.D(v if vt==0x11 else 0)
                    elif ty==b'Ljava/lang/String;' and vt==0x17: ix=cp.s_(d.S(v))
                    if ix: at.append((b'ConstantValue',struct.pack('>H',ix)))
                sg=sig(d,d.aset(fa.get(fi,0)))
                if sg: at.append((b'Signature',struct.pack('>H',cp.u(sg))))
                fs.append(struct.pack('>HHH',fl&0xffff,cp.u(nm),cp.u(ty))+attrs(at))
        for cnt in (dm,vm):
            mi=0
            for _ in range(cnt):
                q,o=uleb(b,o);mi+=q;fl,o=uleb(b,o);co,o=uleb(b,o)
                p=d.meto+8*mi; nm=d.S(d.g(p+4)); pr=d.P(d.h(p+2))
                if nm==b'<clinit>' or fl&0x1000: continue
                a=d.aset(ma.get(mi,0)); at=[]
                th=a.get(b'Ldalvik/annotation/Throws;')
                if th: x=[cp.c(n(d.T(v[1]))) for v in th[b'value'][1]]; at.append((b'Exceptions',struct.pack('>H',len(x))+b''.join(struct.pack('>H',y) for y in x)))
                sg=sig(d,a)
                if sg: at.append((b'Signature',struct.pack('>H',cp.u(sg))))
                # an annotation without its defaults could not be written without saying everything; which value it is does not matter here
                if c[1]&0x2000 and fl&0x400:
                    r=pr[pr.index(b')')+1:]; v=lambda r: b'[\0\0' if r[:1]==b'[' else b's'+struct.pack('>H',cp.u(b'')) if r==b'Ljava/lang/String;' else b'c'+struct.pack('>H',cp.u(b'V')) if r==b'Ljava/lang/Class;' else r+struct.pack('>H',{b'J':cp.l,b'F':cp.f,b'D':cp.D}.get(r,cp.i)(0)) if len(r)==1 else None
                    if v(r): at.append((b'AnnotationDefault',v(r)))
                fl&=0xffff
                if not fl&0x400: fl=(fl&~0x20)|0x100
                ms.append(struct.pack('>HHH',fl&~0x100 if nm==b'<init>' else fl,cp.u(nm),cp.u(pr))+attrs(at))
    at=[]
    sg=sig(d,an)
    if sg: at.append((b'Signature',struct.pack('>H',cp.u(sg))))
    # (the dex does not say any more which annotations are looked for while the program runs, and the compiler would leave them out)
    if c[1]&0x2000: at.append((b'RuntimeVisibleAnnotations',struct.pack('>HHHHcHH',1,cp.u(b'Ljava/lang/annotation/Retention;'),1,cp.u(b'value'),b'e',cp.u(b'Ljava/lang/annotation/RetentionPolicy;'),cp.u(b'RUNTIME'))))
    ics=[]; x=t
    while x in inner: ics.append(x); x=inner[x][0]
    ics+=members.get(t,[])
    if ics:
        r=b''
        for x in ics:
            o_,nm,f=inner[x]; r+=struct.pack('>HHHH',cp.c(n(x)),cp.c(n(o_)) if o_ else 0,cp.u(nm) if nm else 0,f&0xffff)
        at.append((b'InnerClasses',struct.pack('>H',len(ics))+r))
    fl=c[1]&0xffff
    if t in inner: fl=(inner[t][2]&0xffff)&~0xe|(1 if inner[t][2]&5 else 0)
    if not fl&0x200: fl|=0x20
    body=struct.pack('>HHH',fl,cp.c(n(t)),cp.c(n(d.T(c[2]))) if c[2]!=0xffffffff else 0)
    ifs=d.tl(c[3]); body+=struct.pack('>H',len(ifs))+b''.join(struct.pack('>H',cp.c(n(x))) for x in ifs)
    body+=struct.pack('>H',len(fs))+b''.join(fs)+struct.pack('>H',len(ms))+b''.join(ms)+attrs(at)
    out.writestr(n(t).decode('utf8','replace')+'.class',struct.pack('>IHHH',0xCAFEBABE,0,52,cp.n)+b''.join(cp.d)+body)
out.close(); print(len(seen),'classes')
