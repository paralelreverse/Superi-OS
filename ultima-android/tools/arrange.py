#!/usr/bin/env python3
"""Put what every start needs from a DEX file next to each other.

  arrange.py <dex file or image folder>...                 arrange them in their place, after tools/start.used
  arrange.py --learn <image folder> <file of `used`>...    make tools/start.used anew

A DEX file has its strings in the order of the alphabet, so the 0.4 MB of them that are read while an app opens lie on 3.3 MB of pages, and the code that runs lies
between code that does not. Only the lists of numbers have to be sorted, not what they point to: here the contents of strings and the code of methods change places within
their sections. Every number stays what it was, and so does the size. Each file that was changed is compared with what it was before it is written.

What is needed: a development build says it with TINYDROID_USED=1 and the script command `used <file>`, one file for each app. tools/start.used has hashes of names, so it
fits a new image and new Java code, too: what it does not know stays where it is."""
import collections, glob, hashlib, os, struct, sys, zlib
HERE = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'start.used')
MAGIC = b'used 1\n\0'

def uleb(d, p):
    v = s = 0
    while True:
        b = d[p]; p += 1; v |= (b & 127) << s; s += 7
        if b < 128: return v, p

class Dex:
    def __init__(s, d):
        s.d = d; u = lambda o: struct.unpack_from('<I', d, o)[0]; m = u(0x34); s.map = {}; e = []
        for i in range(u(m)):
            k, _, n, o = struct.unpack_from('<HHII', d, m + 4 + i * 12); s.map[k] = (o, n); e.append(o)
        s.ends = sorted(e) + [len(d)]
        s.key = u(8)
        s.str = struct.unpack_from(f'<{u(0x38)}I', d, u(0x3c))
    def end(s, kind): o = s.map[kind][0]; return next(e for e in s.ends if e > o)
    def text(s, i): _, p = uleb(s.d, s.str[i]); return s.d[p:s.d.index(0, p)]
    def string_size(s, o): _, p = uleb(s.d, o); return s.d.index(0, p) + 1 - o
    def code_size(s, o):
        d = s.d; tries, n = struct.unpack_from('<H', d, o + 6)[0], struct.unpack_from('<I', d, o + 12)[0]; p = o + 16 + n * 2
        if tries:
            p += (n & 1) * 2 + tries * 8; k, p = uleb(d, p)
            for _ in range(k):
                q = p
                while d[p] & 128: p += 1
                p += 1; z = uleb(d, q)[0]
                # the number of pairs has a sign; none or less than none: there is one address more, for everything
                if d[p - 1] & 64: z -= 1 << 7 * (p - q)
                for _ in range(abs(z) * 2 + (z <= 0)): _, p = uleb(d, p)
        return p - o
    def methods(s):
        """(number of the method, where its code is, where that is written, and in how many bytes)"""
        d = s.d; o, n = s.map[6]
        for i in range(n):
            p = struct.unpack_from('<I', d, o + i * 32 + 24)[0]
            if not p: continue
            c = []
            for _ in range(4): v, p = uleb(d, p); c.append(v)
            for _ in range((c[0] + c[1]) * 2): _, p = uleb(d, p)
            for k in c[2:]:
                m = 0
                for _ in range(k):
                    v, p = uleb(d, p); m += v; _, p = uleb(d, p); at = p; v, p = uleb(d, p)
                    if v: yield m, v, at, p - at
    def names(s):
        """Hash of class, name and descriptor of each method"""
        d = s.d; u = lambda o: struct.unpack_from('<I', d, o)[0]; types = [zlib.crc32(s.text(i)) for i in struct.unpack_from(f'<{s.map[2][1]}I', d, s.map[2][0])]; protos = []
        for i in range(s.map[3][1]):
            _, r, l = struct.unpack_from('<III', d, s.map[3][0] + i * 12); protos.append((types[r],) + (tuple(types[t] for t in struct.unpack_from(f'<{u(l)}H', d, l + 4)) if l else ()))
        r = []
        for i in range(s.map[5][1]):
            c, p, n = struct.unpack_from('<HHI', d, s.map[5][0] + i * 8); r.append(zlib.crc32(struct.pack(f'<{2 + len(protos[p])}I', types[c], zlib.crc32(s.text(n)), *protos[p])))
        return r
    def meaning(s):
        """What must not change: all strings, and the code of all methods"""
        h = hashlib.sha256()
        for i in range(len(s.str)): h.update(s.d[s.str[i]:s.str[i] + s.string_size(s.str[i])])
        for m, o, _, _ in s.methods(): h.update(struct.pack('<I', m) + s.d[o:o + s.code_size(o)])
        return h.digest()

def order(items, rank, start, step):
    """New places: the lower the rank, the sooner; within a rank as before. `items`: place -> size"""
    r = {}; at = start
    for o in sorted(items, key=lambda o: (rank(o), o)): at = -(-at // step) * step; r[o] = at; at += items[o]
    return r, at

def arrange(d, used):
    x = Dex(d); out = bytearray(d); names = x.names()
    # strings
    hot = {}
    for i, o in enumerate(x.str):
        k = zlib.crc32(x.text(i)); hot[o] = 0 if k in used[0] else 1 if k in used[1] else 2
    size = {o: x.string_size(o) for o in x.str}; a, e = x.map[0x2002][0], x.end(0x2002)
    to, at = order(size, hot.get, a, 1)
    if min(size) != a or at > e or sum(size.values()) != max(size) + size[max(size)] - a: return None
    for o, n in to.items(): out[n:n + size[o]] = d[o:o + size[o]]
    struct.pack_into(f'<{len(x.str)}I', out, x.map[1][0], *(to[o] for o in x.str))
    # code
    M = list(x.methods()); hot = collections.defaultdict(lambda: 2)
    for m, o, _, _ in M: hot[o] = min(hot[o], 0 if names[m] in used[2] else 1 if names[m] in used[3] else 2)
    size = {o: x.code_size(o) for _, o, _, _ in M}; a, e = x.map[0x2001][0], x.end(0x2001)
    # Where the code is stands in as many bytes as the number needs: whoever has three of them cannot go behind 2 MB. So what they need comes last before that place and
    # what the others need first behind it, and all of it is together again. The last one of each part stays the last: it may be longer than the place that is left.
    few = {}
    for _, o, _, n in M: few[o] = min(few.get(o, 9), n)
    low = {o for o in size if few[o] < 4}; high = size.keys() - low; stay = {max(v) for v in (low, high) if v}
    to, at = order(size, lambda o: (0, 3 if o in stay else -hot[o] if high else hot[o]) if o in low else (1, 3 if o in stay else hot[o]), a, 4)
    # code that nobody has, or a place that needs more bytes to write down than there are: then all of it stays
    if len(size) == x.map[0x2001][1] and at <= e and all(to[o] < 1 << 7 * n for _, o, _, n in M):
        out[a:e] = bytes(e - a)
        for o, n in to.items(): out[n:n + size[o]] = d[o:o + size[o]]
        for _, o, p, n in M: v = to[o]; out[p:p + n] = bytes(v >> 7 * i & 127 | (128 if i < n - 1 else 0) for i in range(n))
    else: print('  its code stays where it is')
    out[12:32] = hashlib.sha1(out[32:]).digest(); struct.pack_into('<I', out, 8, zlib.adler32(out[12:]))
    out = bytes(out)
    if len(out) != len(d) or Dex(out).meaning() != x.meaning(): raise SystemExit('arrange.py: that went wrong, nothing was written')
    return out

def load():
    b = open(HERE, 'rb').read(); assert b[:8] == MAGIC; r = []; o = 8
    for _ in range(4): n = struct.unpack_from('<I', b, o)[0]; r.append(set(struct.unpack_from(f'<{n}I', b, o + 4))); o += 4 + n * 4
    return r
def files(p): return sorted(glob.glob(os.path.join(p, 'system/framework/*.dex'))) if os.path.isdir(p) else [p]

def learn(image, lists):
    D = {'%08x' % x.key: x for x in (Dex(open(f, 'rb').read()) for f in files(image))}; C = [collections.Counter(), collections.Counter()]
    names = {k: x.names() for k, x in D.items()}; code = {k: collections.defaultdict(set) for k in D}
    for k, x in D.items():
        for m, o, _, _ in x.methods(): code[k][o].add(names[k][m])
    for f in lists:
        s, c = set(), set()
        for l in open(f):
            w, k, o = l.split(); o = int(o, 16)
            if k not in D: continue
            if w == 's': p = uleb(D[k].d, o)[1]; s.add(zlib.crc32(D[k].d[p:D[k].d.index(0, p)]))
            else: c |= code[k][o]
        C[0].update(s); C[1].update(c)
    n = len(lists); b = MAGIC
    for c in C:
        # what nearly half of them need, and what every tenth does
        for a, e in ((n * .45, n + 1), (n * .1, n * .45)): v = sorted(k for k, m in c.items() if a <= m < e); print(len(v), end=' '); b += struct.pack(f'<{1 + len(v)}I', len(v), *v)
    open(HERE, 'wb').write(b); print(f'names, {len(b) >> 10} KiB')

def main():
    a = sys.argv[1:]
    if a[:1] == ['--learn']: return learn(a[1], a[2:])
    if not a: raise SystemExit(__doc__)
    used = load()
    for p in a:
        for f in files(p):
            d = open(f, 'rb').read(); r = arrange(d, used)
            if r is None: print(f'{os.path.basename(f)}: its strings do not lie as they should, it stays as it is'); continue
            if r != d:
                # page by page: Linux keeps what comes in one piece in pieces of up to 2 MB, and whoever touches a page of one has all of it in his memory
                with open(f + '.new', 'wb', 0) as o:
                    for i in range(0, len(r), 4096): o.write(r[i:i + 4096])
                os.replace(f + '.new', f)
            print(f'{os.path.basename(f)}: ' + ('arranged' if r != d else 'nothing to do'))
if __name__ == '__main__': main()
