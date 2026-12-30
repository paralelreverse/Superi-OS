#!/usr/bin/env python3
"""cts-baca.py <folder of a run> [-v] [filter]: what the tests of a module have said. Prints how many passed, and for every other one why."""
import sys, os, re, json, collections
d = sys.argv[1]; v = '-v' in sys.argv; flt = [a for a in sys.argv[2:] if a != '-v']
R = {}; order = []
def key(c, t): return c + '#' + t
for f in sorted(os.listdir(d)):
    if not f.endswith('.txt'): continue
    cls = f[:-4]; txt = open(os.path.join(d, f), errors='replace').read(); cur = {}; k = None; running = None; ended = False
    for l in txt.split('\n'):
        m = re.match(r'INSTRUMENTATION_STATUS: ([^=]+)=(.*)', l)
        if m: k = m.group(1); cur[k] = m.group(2); continue
        m = re.match(r'INSTRUMENTATION_STATUS_CODE: (-?\d+)', l)
        if m:
            c = int(m.group(1)); n = key(cur.get('class', cls), cur.get('test', '?'))
            if c == 1: running = n
            elif c in (0, -1, -2, -3, -4) and cur.get('id') == 'AndroidJUnitRunner':
                R[n] = ({0: 'ok', -1: 'error', -2: 'failed', -3: 'ignored', -4: 'assumed'}[c], cur.get('stack', '')); running = None
            cur = {}; k = None; continue
        if l.startswith('INSTRUMENTATION_CODE'): ended = True; k = None; continue
        m = re.match(r'INSTRUMENTATION_RESULT: ([^=]+)=(.*)', l)
        if m: k = 'R' + m.group(1); cur[k] = m.group(2); continue
        if k and k in cur: cur[k] += '\n' + l
    if running: R[running] = ('died', cur.get('RlongMsg', '') or 'no end (time was up, or the runtime stopped)')
    elif not ended: R[key(cls, '*')] = ('no run', txt[-300:])
    if 'RshortMsg' in cur and not running: R[key(cls, '*crash')] = ('died', cur.get('RlongMsg', ''))
C = collections.Counter(r[0] for r in R.values())
def short(s):
    L = [x for x in s.split('\n') if x.strip()]; o = L[:1]
    for x in L[1:]:
        if x.startswith('Caused by'): o.append(x[:200]); continue
        x = x.strip()
        if x.startswith('at ') and not re.match(r'at (org\.junit|junit\.|java\.lang\.reflect|androidx\.test|org\.hamcrest|org\.mockito|android\.app\.Instrumentation|com\.google\.common\.truth)', x): o.append('   ' + x[:170])
    return o[:1 + (14 if v else 4)]
G = {}
for n in sorted(R):
    r = R[n]
    if r[0] in ('ok', 'ignored', 'assumed') and not (flt and v): continue
    if flt and not any(re.search(x, n + ' ' + r[1]) for x in flt): continue
    b = short(r[1])
    # those that fail for the same reason are told once
    frames = [x for x in b[1:] if not re.search(r'at android\.[a-z.]*cts\.', x)][:2] if not v else [n]
    k = (r[0], re.sub(r'[0-9a-f]{6,}|\d+', '#', b[0] if b else '')[:120], tuple(frames)); G.setdefault(k, []).append((n, b))
for k, l in sorted(G.items(), key=lambda x: x[1][0][0]):
    print(f'{k[0]:7} ' + (f'({len(l)}) ' if len(l) > 1 else '') + ', '.join((n if i == 0 or n.split("#")[0] != l[0][0].split("#")[0] else '#' + n.split('#')[1]) for i, (n, b) in enumerate(l[:12])) + (' ...' if len(l) > 12 else ''))
    for x in l[0][1]: print('      ', x[:260])
json.dump({n: r[0] for n, r in R.items()}, open(os.path.join(d, 'hasil.json'), 'w'), indent=0)
print(os.path.basename(d.rstrip('/')) + ':', ', '.join(f'{C[k]} {k}' for k in ('ok', 'failed', 'error', 'died', 'no run', 'assumed', 'ignored') if C[k]), f'= {sum(C.values())}')
