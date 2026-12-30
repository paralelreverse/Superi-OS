#!/usr/bin/env python3
# siapa.py <program> <file of TINYDROID_SIAPA> [place 0 program 1 java 2 guest 3 big, or -] [how many] [frames]: who brings pages back, by what lies there and by the names of the callers
import bisect, collections, re, subprocess, sys
prog, path = sys.argv[1:3]; want = sys.argv[3] if len(sys.argv) > 3 else '-'; top = int(sys.argv[4]) if len(sys.argv) > 4 else 30; deep = int(sys.argv[5]) if len(sys.argv) > 5 else 4
syms = []
for l in subprocess.run(["nm", "-C", "--defined-only", prog], capture_output=True, text=True).stdout.splitlines():
    p = l.split(" ", 2)
    if len(p) == 3 and p[1] in "tTwW": syms.append((int(p[0], 16), p[2]))
syms.sort(); at = [s[0] for s in syms]; end = at[-1] + 65536
def name(a):
    if a[0] == '=': return 'JIT ' + re.sub(r'\+0x\w+|@\w+', '', a[1:])[:70]
    a = int(a, 16); i = bisect.bisect_right(at, a) - 1
    if i < 0 or a > end: return "libc"
    n = re.sub(r"::h[0-9a-f]{16}$", "", syms[i][1]); return re.sub(r"tinydroid_core::|alloc::|core::|std::", "", n)[:80]
rows, things = [], []
for l in open(path):
    if l[0] == '@': n, a, b = l[1:].split(); things.append((int(a, 16), int(b), n))
    else: rows.append(l.split())
things.sort(); tat = [t[0] for t in things]
def thing(a):
    i = bisect.bisect_right(tat, a) - 1
    for k in range(i, max(-1, i - 3), -1):
        if things[k][0] <= a < things[k][0] + things[k][1]: return things[k][2]
    return '?'
st = {0: 'write to lent', 1: 'locked', 2: 'packed', 3: 'empty'}
print(len(rows), 'questions:', dict(collections.Counter((r[1], st[int(r[2]) & 3]) for r in rows)))
size = collections.Counter(); 
for a, b, n in things: size[n] += b
what = collections.Counter(); wp = collections.defaultdict(set); who = collections.defaultdict(collections.Counter)
by = collections.Counter(); pages = collections.defaultdict(set); first = collections.Counter()
for r in rows:
    if want != '-' and r[1] != want: continue
    f = []
    for x in r[3:]:
        n = name(x)
        if f and f[-1] == n: continue
        f.append(n)
    a = int(r[0], 16); w = thing(a); what[w] += 1; wp[w].add(a >> 12); who[w][f[0]] += 1
    k = ' < '.join(f[:deep]); by[k] += 1; pages[k].add(a >> 12); first[f[0]] += 1
t = sum(by.values()) or 1
print('--- what lies there: share, different pages, size in KiB'); [print(f"{n*100/t:5.1f}% {len(wp[k]):6} {size[k]>>10:7}  {k}: {', '.join(f'{x[:40]} {y*100//n}%' for x, y in who[k].most_common(3))}") for k, n in what.most_common(top)]
print('--- innermost'); [print(f"{n*100/t:5.1f}%  {k}") for k, n in first.most_common(top)]
print('--- chains (share, different pages)'); [print(f"{n*100/t:5.1f}% {len(pages[k]):6}  {k}") for k, n in by.most_common(top)]
print(len({int(r[0], 16) >> 12 for r in rows if want in ('-', r[1])}), 'different pages')
