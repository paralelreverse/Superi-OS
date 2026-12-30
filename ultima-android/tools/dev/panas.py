#!/usr/bin/env python3
# panas.py <program> <trail> <heap file (.blok beside it)> <log with "places"> [share of the moments 0.5] [how many] [frames]: which blocks lie on the pages that are used all the time
import struct, collections, bisect, re, subprocess, sys
prog, trail, heap, log = sys.argv[1:5]; share = float(sys.argv[5]) if len(sys.argv) > 5 else 0.5; top = int(sys.argv[6]) if len(sys.argv) > 6 else 40; deep = int(sys.argv[7]) if len(sys.argv) > 7 else 5
lo = int(re.search(r"places heap (\w+)", open(log, errors="replace").read())[1], 16)
d = open(trail, "rb").read(); w = struct.unpack(f"<{len(d)//8}Q", d); n = w[0]; uses = w[1+n:]
at = collections.defaultdict(set); wr = collections.defaultdict(set); ms = set()
for u in uses:
    m = u >> 32; ms.add(m); p = u & 0x3fffffff
    if p >> 18 == 0: at[p].add(m); (wr[p].add(m) if u >> 30 & 1 else None)
N = len(ms); print(N, "moments;", len(at), "pages of the program's heap used at all;", *(f"in {s:.0%} of the moments and more: {sum(len(v) >= s*N for v in at.values())/256:.1f} MB;" for s in (0.02, 0.1, 0.25, 0.5, 0.75, 0.95)))
syms = []
for l in subprocess.run(["nm", "-C", "--defined-only", prog], capture_output=True, text=True).stdout.splitlines():
    p = l.split(" ", 2)
    if len(p) == 3 and p[1] in "tTwW": syms.append((int(p[0], 16), p[2]))
syms.sort(); sat = [s[0] for s in syms]; end = sat[-1] + 65536
def name(a):
    i = bisect.bisect_right(sat, a) - 1
    return "" if i < 0 or a > end else re.sub(r"tinydroid_core::|alloc::|core::|std::", "", re.sub(r"::h[0-9a-f]{16}$", "", syms[i][1]))[:70]
stacks = [[int(x, 16) for x in l.split()[2:]] for l in open(heap)]
def text(k):
    o = []
    for a in stacks[k]:
        x = name(a)
        if x and not re.search(r"prof::|__rust|__rdl|finish_grow|do_reserve|RawVec|raw_vec|try_allocate|Global", x) and (not o or o[-1] != x): o.append(x)
    return " < ".join(o[:deep])
got = collections.Counter(); cold = collections.Counter(); hotpages = {p for p, v in at.items() if len(v) >= share * N}; seen = set()
for l in open(heap + ".blok"):
    a, b, k = l.split(); a = int(a, 16) - lo; b = int(b); k = int(k)
    if a < 0: continue
    if b <= 4096: q = a >> 12; (got if q in hotpages else cold)[k] += b; seen.add(q)
    else:
        for q in range(a >> 12, (a + b - 1 >> 12) + 1): (got if q in hotpages else cold)[k] += 4096; seen.add(q)
print(f"{len(hotpages)/256:.1f} MB of pages are used in {share:.0%} of the moments; {len(hotpages & seen)/256:.1f} MB of them have a known block")
for k, b in got.most_common(top): print(f"{b/1048576:7.2f} MB on such pages, {cold[k]/1048576:7.2f} on others  {text(k)}")
