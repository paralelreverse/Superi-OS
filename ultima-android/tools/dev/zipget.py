#!/usr/bin/env python3
"""zipget.py <address of a ZIP file> [name...]: files out of a ZIP on a web server into this folder, without the rest of it. Without names: what is in it."""
import io, os, sys, urllib.request, zipfile

class Far(io.RawIOBase):
    """A file on a server that gives parts of files"""
    def __init__(s, url):
        s.url, s.at = url, 0
        with urllib.request.urlopen(urllib.request.Request(url, method='HEAD')) as r: s.url, s.size = r.url, int(r.headers['Content-Length'])
    def readable(s): return True
    def seekable(s): return True
    def tell(s): return s.at
    def seek(s, o, whence=0): s.at = o + (0, s.at, s.size)[whence]; return s.at
    def readinto(s, b):
        n = min(len(b), s.size - s.at)
        if n <= 0: return 0
        with urllib.request.urlopen(urllib.request.Request(s.url, headers={'Range': f'bytes={s.at}-{s.at + n - 1}'})) as r:
            if r.status != 206: sys.exit('this server gives no parts of files')
            d = r.read()
        b[:len(d)] = d; s.at += len(d); return len(d)

def main():
    if len(sys.argv) < 2: sys.exit(__doc__)
    z = zipfile.ZipFile(io.BufferedReader(Far(sys.argv[1]), 1 << 20))
    if len(sys.argv) == 2: return print('\n'.join(z.namelist()))
    for n in sys.argv[2:]:
        with z.open(n) as i, open(os.path.basename(n) + '.part', 'wb') as o:
            while b := i.read(1 << 20): o.write(b)
        os.replace(os.path.basename(n) + '.part', os.path.basename(n))
main()
