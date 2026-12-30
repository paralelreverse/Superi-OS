#!/usr/bin/env python3
"""Pack a system image into one file for the web version.

  mkpack.py <image dir> <tinydroid.dex> <class index> <out dir> [--known <dir>] [name=app.apk ...]

Writes system.pack, extra.pack (rarely used code, and other languages) and one pack per app, plus
packs.json. `--known` is /data/system/apps of a device that has seen the apps.

Every file is cut into 32 KiB blocks that are compressed one by one, so any
part of any file can be read without reading what is before it.
"""
import os, sys, struct, zlib, json
from concurrent.futures import ThreadPoolExecutor
B = 32 << 10
src, own, idx, out = sys.argv[1:5]
rest = sys.argv[5:]; known = None
if rest[:1] == ['--known']: known = rest[1]; rest = rest[2:]
COLD = ('classes3.dex', 'classes4.dex', 'classes5.dex', 'classes6.dex', 'world66l.dat', 'words.arsc')
ent = []
for r, ds, fs in os.walk(src):
    for f in fs + [d for d in ds if os.path.islink(os.path.join(r, d))]:
        p = os.path.join(r, f)
        # (web.sh puts the licences beside the page)
        if p != os.path.join(src, 'NOTICE.txt'): ent.append(('/' + os.path.relpath(p, src), p))
ent += [('/system/framework/tinydroid.dex', own), ('/system/framework/' + os.path.basename(idx), idx)]
names = ['system', 'extra']; apps = {}
for a in rest: n, p = a.split('=', 1); apps[f'/system/app/{n}.apk'] = len(names); names.append('app-' + n); ent.append((f'/system/app/{n}.apk', p))
if known:
    for f in sorted(os.listdir(known)):
        if f.endswith('.ram'): continue
        n = f.split('-', 2)[2].rsplit('.apk', 1)[0]
        if n == 'home' or f'/system/app/{n}.apk' in apps: ent.append(('/system/etc/apps/system-app-' + f.split('-', 2)[2], os.path.join(known, f)))
# what the start needs first
ent.sort(key=lambda e: (0 if 'framework/' in e[0] else 1 if 'fonts' in e[0] else 2, e[0]))
ix = b''; blocks = []; cold = []; raw = 0
def pack(b):
    c = zlib.compressobj(9, zlib.DEFLATED, -15); z = c.compress(b) + c.flush()
    return z if len(z) < len(b) else b
for g, p in ent:
    ix += struct.pack('<H', len(g)) + g.encode()
    if os.path.islink(p): t = os.readlink(p); ix += b'\1' + struct.pack('<H', len(t)) + t.encode(); continue
    d = open(p, 'rb').read(); raw += len(d)
    ix += b'\0' + struct.pack('<II', len(d), len(blocks))
    n = [d[i:i + B] for i in range(0, len(d), B)]; blocks += n
    # rarely used code goes to the second file, except for its header
    cold += [apps[g] if g in apps else int(i > 0 and g.endswith(COLD)) for i in range(len(n))]
with ThreadPoolExecutor(os.cpu_count()) as ex: z = list(ex.map(pack, blocks))
tab = []; at = [0] * len(names)
for b, k in zip(z, cold): tab += [at[k], len(b) | k << 20]; at[k] += len(b)
c = zlib.compressobj(9, zlib.DEFLATED, -15); ix = c.compress(ix) + c.flush()
info = {'packs': [], 'apps': apps}
for i, n in enumerate(names):
    with open(f'{out}/{n}.pack', 'wb') as f:
        if i == 0: f.write(b'MPK1' + struct.pack('<III', len(ent), len(z), len(ix)) + ix + struct.pack('<%dI' % len(tab), *tab))
        for b, k in zip(z, cold):
            if k == i: f.write(b)
        info['packs'].append({'file': n + '.pack', 'size': f.tell()})
json.dump(info, open(f'{out}/packs.json', 'w'), indent=1)
print(f'{len(ent)} files, {raw >> 10} KiB -> ' + ', '.join(f"{p['file']} {p['size'] >> 10} KiB" for p in info['packs']))
