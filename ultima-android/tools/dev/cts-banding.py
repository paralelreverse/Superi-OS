#!/usr/bin/env python3
"""cts-banding.py <older folder> <newer folder> [pattern of classes]: which tests got better, which got worse"""
import sys, os, re
def read(d):
    R = {}
    for f in sorted(os.listdir(d)):
        if not f.endswith('.txt'): continue
        cur = {}; k = None
        for l in open(os.path.join(d, f), errors='replace').read().split('\n'):
            m = re.match(r'INSTRUMENTATION_STATUS: ([^=]+)=(.*)', l)
            if m: k = m.group(1); cur[k] = m.group(2); continue
            m = re.match(r'INSTRUMENTATION_STATUS_CODE: (-?\d+)', l)
            if m:
                c = int(m.group(1))
                if c != 1 and cur.get('id') == 'AndroidJUnitRunner': R[cur.get('class', f) + '#' + cur.get('test', '?')] = (c, cur.get('stack', '').split('\n')[0][:150])
                cur = {}; k = None; continue
            if k and not l.startswith('INSTRUMENTATION'): cur[k] += '\n' + l
    return R
a, b = read(sys.argv[1]), read(sys.argv[2])
if len(sys.argv) > 3: a, b = ({n: v for n, v in x.items() if re.search(sys.argv[3], n)} for x in (a, b))
ok = lambda R: sum(1 for v in R.values() if v[0] == 0)
print(f'older: {ok(a)} of {len(a)} pass; newer: {ok(b)} of {len(b)}')
for n in sorted(set(a) | set(b)):
    x, y = a.get(n, (None, ''))[0], b.get(n, (None, ''))[0]
    if x == 0 and y != 0: print('WORSE ', n, y, b.get(n, ('', 'did not run'))[1])
print('better:', sum(1 for n in b if b[n][0] == 0 and a.get(n, (1,))[0] != 0))
