# mkclasses.py <folder with dex files>: "Lcls; file" for every class in them
import sys,struct,glob,os
d=sys.argv[1]
for f in sorted(glob.glob(d+'/*.dex')):
    b=open(f,'rb').read()
    ss,so,ts,to=struct.unpack_from('<IIII',b,56); cs,co=struct.unpack_from('<II',b,96)
    def s(i):
        o=struct.unpack_from('<I',b,so+4*i)[0]
        while b[o]&0x80: o+=1
        o+=1; e=b.index(b'\0',o); return b[o:e].decode('utf8','replace')
    for k in range(cs):
        t=struct.unpack_from('<I',b,co+32*k)[0]; print(s(struct.unpack_from('<I',b,to+4*t)[0]),f)
