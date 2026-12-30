# unit.py <library.so> <folder> [n | function]: which functions of a native library take the time in translated code, how many instructions of this machine stand for
# one of ARM64 there, and, with a function's name, both side by side with the samples. The folder: TINYDROID_UNITS=<folder> and the script commands "cpu on" and "cpu off".
# The library has to have its symbols (tests/neon.sh: target/neon.src/app/lib/arm64-v8a/libneon.so). Needs llvm-nm and llvm-objdump.
import sys, subprocess, collections, bisect, glob, re
so, d = sys.argv[1], sys.argv[2]; what = sys.argv[3] if len(sys.argv) > 3 else '40'
tool = lambda n: (glob.glob(f'/usr/bin/{n}') + sorted(glob.glob(f'/usr/bin/{n}-*')))[0]
sy = sorted((int(l[0], 16), l[2]) for l in (x.split() for x in subprocess.run([tool('llvm-nm'), '-n', so], capture_output=True, text=True).stdout.split('\n')) if len(l) == 3 and l[1] in 'tT' and l[2][0] != '$')
U = sorted([int(x, 16) for x in l.split()[:3]] + [int(l.split()[3])] for l in open(d + '/units.txt'))
low = collections.defaultdict(list)
for a, _ in sy: low[a & 4095].append(a)
votes = collections.Counter(u[0] - a for u in U for a in low[u[0] & 4095]); base = votes.most_common(1)[0][0]
at = [a for a, _ in sy]
def name(p): k = bisect.bisect_right(at, p - base) - 1; return (sy[k][1], p - base - sy[k][0]) if k >= 0 and p - base < at[-1] + 65536 else ('?', 0)
R = sorted(U, key=lambda u: u[2]); runs = [u[2] for u in R]; S = collections.Counter(int(x, 16) for x in open(d + '/samples.txt')); per = collections.Counter(); out = 0; hits = collections.defaultdict(collections.Counter)
for ip, n in S.items():
    k = bisect.bisect_right(runs, ip) - 1
    if k >= 0 and ip < R[k][2] + R[k][3]: per[R[k][2]] += n; hits[R[k][2]][ip] = n
    else: out += n
tot = sum(S.values()); fn = collections.Counter()
for u in R: fn[name(u[0])[0]] += per[u[2]]
if what.isdigit():
    print(f'{tot} samples, {out * 100 / tot:.1f} % not in units; base {base:x}')
    for u in sorted(R, key=lambda u: -per[u[2]])[:int(what)]: n, o = name(u[0]); print(f'{per[u[2]] * 100 / tot:5.1f} % {n}+{o:x} {(u[1] - u[0]) // 4} instructions, {u[3]} bytes')
    print('functions:', ', '.join(f'{n} {c * 100 / tot:.1f}' for n, c in fn.most_common(int(what)) if c))
else:
    for u in sorted(R, key=lambda u: -per[u[2]]):
        n, o = name(u[0])
        if not re.fullmatch(what, n) or not per[u[2]]: continue
        print(f'==== {n}+{o:x}: {per[u[2]] * 100 / tot:.1f} %')
        print(subprocess.run([tool('llvm-objdump'), '-d', '--no-show-raw-insn', f'--start-address={u[0] - base}', f'--stop-address={u[1] - base}', so], capture_output=True, text=True).stdout.split('\n\n', 2)[-1])
        t = subprocess.run(['objdump', '-D', '-b', 'binary', '-mi386:x86-64', '-Mintel', '--no-show-raw-insn', f'--adjust-vma={u[2]}', f'{d}/{u[2]:x}'], capture_output=True, text=True).stdout
        for l in t.split('\n')[7:]:
            m = re.match(r'\s*([0-9a-f]+):', l); c = hits[u[2]].get(int(m[1], 16), 0) if m else 0; print(f'{c or "":>5} {l}')
