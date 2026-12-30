#!/usr/bin/env python3
"""isi.py <log> [phases]: what the script commands `isi`, `cold`, and `jank` said in the log of a run with a script, one line each. `phases`: the mean of each part of the
run between two `say <name>`, parts of the same name together, so that two settings can take turns within one run (`pacu 16`, `pacu 0`)."""
import re, sys
t = open(sys.argv[1], errors='replace').read()
how = sys.argv[2] if len(sys.argv) > 2 else 'each'
items, name = [], ''
for m in re.finditer(r'^== (.*)$|([\d.]+) isi: rss ([\d.]+), files ([\d.]+)\n((?:.*\n){1,20}?store ([\d.]+) [^\n]*\n[^\n]*What it has: ([^\n]*))|([\d.]+) pages open.*?; Count \{([^}]*)\}, (\d+) ms(?:, loop (\d+) ms, all (\d+) ms)?| jank \S+: (\d+) pictures, .*? together (\d+) ms.*?; seen ([\d.]+) a second, (\d+)% uneven, ([\d.]+) ms off', t, re.M):
    if m.group(1) is not None: name = m.group(1); continue
    if m.group(13): items.append(('jank', name, tuple(float(x) for x in m.groups()[12:]))); continue
    if m.group(2):
        p = {}
        for k in re.finditer(r'^(\w+): hot ([\d.]+) cool ([\d.]+) lent ([\d.]+) locked ([\d.]+), packed ([\d.]+)(?: zero [\d.]+, takes ([\d.]+))?', m.group(5), re.M): v = [float(x or 0) for x in k.groups()[1:]]; p[k.group(1)] = (sum(v[:4]), v[0], v[4], v[5])
        rss, fi, st = float(m.group(3)), float(m.group(4)), float(m.group(6))
        items.append(('isi', name, float(m.group(2)), rss, fi, p, st, m.group(7)))
    else:
        c = dict((a, float(b)) for a, b in re.findall(r'(\w+): (\d+)', m.group(9))); c['main'] = float(m.group(10)); c['loop'] = float(m.group(11) or 0); c['all'] = float(m.group(12) or 0)
        items.append(('cold', name, float(m.group(8)), c))
def show(at, rss, fi, p, st, more=''):
    rest = rss - fi - st - sum(v[0] for v in p.values())
    print(f"{at} rss {rss:5.1f} files {fi:4.1f} | " + ' | '.join(f"{k} {v[0]:5.1f} (hot {v[1]:4.1f}) +{v[2]:5.1f}{f' in {v[3]:4.1f}' if v[3] else ''}" for k, v in p.items() if v[0] + v[2] > 0.05) + f" | store {st:4.1f} | rest {rest:4.1f} | {more[:110]}")
def rate(at, a, b, d):
    r = lambda k: (b.get(k, 0) - a.get(k, 0)) / d
    print(f"{at} per second: faults {r('faults'):5.0f} packed {r('packed'):5.0f} unpacked {r('unpacked'):5.0f} scanned {r('scanned'):5.0f} lent {r('lent'):5.0f} hard {r('hard'):4.0f} pressed {r('pressed'):4.0f} apart {r('apart'):4.0f}; slow {b.get('slow', 0):.1f}; hands {r('main')/10:4.1f}%, cost {r('pain')/1e4:4.1f}% of the time, loop {r('loop')/10:5.1f}%, all threads {r('all')/10:5.1f}%, packer {r('toil')/10:4.1f}% (pressing {r('pressing')/1e4:4.1f}%)")
if how == 'each':
    for i in items:
        if i[0] == 'isi': show(f"{i[2]:6.1f}s", *i[3:])
    q = None
    for i in items:
        if i[0] == 'cold':
            if q: rate(f"{i[2]:6.1f}s", q[3], i[3], i[2] - q[2])
            q = i
else:
    names = []
    for i in items:
        if i[1] not in names: names.append(i[1])
    for n in names:
        l = [i for i in items if i[0] == 'isi' and i[1] == n]
        if not l: continue
        ks = list(l[0][5]); k = len(l)
        show(f"{n:18s} ({k})", sum(i[3] for i in l) / k, sum(i[4] for i in l) / k, {x: tuple(sum(i[5].get(x, (0, 0, 0, 0))[j] for i in l) / k for j in range(4)) for x in ks}, sum(i[6] for i in l) / k)
        # from the first to the last of each part, not over what was between two parts of the same name
        d, sec, q, slow = {}, 0, None, []
        for i in items:
            if i[0] != 'cold': continue
            if i[1] == n: slow.append(i[3].get('slow', 0))
            if q and q[1] == n and i[1] == n and i[2] - q[2] < 20:
                sec += i[2] - q[2]
                for x in i[3]: d[x] = d.get(x, 0) + i[3][x] - q[3].get(x, 0)
            q = i
        if sec: d['slow'] = sum(slow) / len(slow); rate(f"{n:18s}", {}, d, sec)
        j = [i[2] for i in items if i[0] == 'jank' and i[1] == n]
        if j: w = sum(x[0] for x in j); f = lambda k: sum(x[k] * x[0] for x in j) / w; print(f"{n:18s} {w:.0f} pictures, {f(2):.1f} a second, {f(3):.1f}% uneven, {f(4):.1f} ms off, {sum(x[1] for x in j) / w:.2f} ms of work for each")
