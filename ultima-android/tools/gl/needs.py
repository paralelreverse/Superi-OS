#!/usr/bin/env python3
"""needs.py <folder of libraries> <system lib64 folder> <worktree>: which functions of the platform's native libraries
the applications import that the runtime does not know. Libraries are found in <folder>/<app>/*.so."""
import sys, os, re, subprocess, glob, collections
folder, lib64, tree = sys.argv[1:4]
STUBS = re.search(r'const STUBS.*?= &\[(.*?)\]', open(tree + '/core/src/a64/hle.rs').read(), re.S).group(1)
STUBS = re.findall(r'"([^"]+)"', STUBS)
def syms(p, undefined):
    o = subprocess.run(['readelf', '--dyn-syms', '-W', p], capture_output=True, text=True).stdout
    r = set()
    for l in o.splitlines():
        f = l.split()
        if len(f) < 8 or not f[0].endswith(':') or f[3] not in ('FUNC', 'NOTYPE', 'OBJECT'): continue
        if (f[6] == 'UND') == undefined: r.add(f[7].split('@')[0])
    return r
have = {}
for s in STUBS:
    p = f'{lib64}/{s}.so'
    if os.path.exists(p):
        for n in syms(p, False): have.setdefault(n, s)
src = ''.join(open(f, errors='replace').read() for f in glob.glob(tree + '/core/src/a64/*.rs') + glob.glob(tree + '/core/src/gl/*.rs'))
known = set(re.findall(r'"([A-Za-z_][A-Za-z0-9_]*)"', src))
# names put together by macros
for pre, body in re.findall(r'concat!\("([A-Za-z_]+)", \$n\)', src) and [(p, None) for p in re.findall(r'concat!\("([A-Za-z_]+)", \$n\)', src)]:
    for n in list(known): known.add(pre + n)
for pre in re.findall(r'format!\("([A-Za-z_]+)\{n\}"\)', src):
    for n in list(known): known.add(pre + n)
suffix = re.compile(r'(OES|EXT|KHR|ANDROID|NV|APPLE|ANGLE|IMG|QCOM|ARM)$')
miss = collections.defaultdict(set)
for f in sorted(glob.glob(folder + '/*/*.so')):
    app = f.split('/')[-2]
    for n in syms(f, True):
        if n in have and n not in known and suffix.sub('', n) not in known: miss[(have[n], n)].add(app)
for (l, n), a in sorted(miss.items()): print(l, n, ' '.join(sorted(a)))
