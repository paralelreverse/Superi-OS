"""late.py <program> <samples> <log> [ms]: what late pictures are made of. The samples are from TINYDROID_CPU between one `jank on` and one `jank off`, the log is that of the same run with
TINYDROID_JANK=1; the program needs CARGO_PROFILE_QUICK_DEBUG=1. A line `late` for the pictures that the ledger calls late (or that took longer than so many ms of work), and one for all of
them: ms of each kind for each picture. RAW=1: also the functions that took most in each kind, and STACKS=<file from TINYDROID_STACKS> the Java methods. NAME: in front of the lines."""
import bisect, collections, os, re, subprocess, sys
prog, samples, log = sys.argv[1:4]; least = float(sys.argv[4]) if len(sys.argv) > 4 else 0
E = os.environ; name = E.get('NAME', '-')
t = open(log, errors='replace').read()
rows = re.findall(r' jank .*\n([\d./ ]*)\n', t)
if not rows: sys.exit(f'{name}: no pictures in the log')
pics = [[float(v) for v in x.split('/')] for x in rows[0].split()]
late = {i for i, x in enumerate(pics) if (x[0] > least if least else len(x) > 2)}
S = []; each = .3
for l in open(samples):
    w = l.split()
    if w and w[0] == '@': each = int(w[1]) / 1e6
    if len(w) > 3 and w[0][0] == '#':
        p, th, k, at, us = w[0][1:].split('.'); S.append((int(p), int(th), int(k), [at] + w[3:], int(us) / 1000))
        # after `jank off` nobody counts
        if len(S) > 1 and S[-1][0] < S[-2][0]: S.pop(); break
# A picture is done shortly after its last sample. How long it took says the ledger; what was before that is a pause, which is long if somebody has just touched the screen
if not least:
    took = [sum(float(x) for x in re.findall(r'(?:main works|but waits|another thread|GC) ([\d.]+)', l)) for l in re.findall(r' one: (.*?, GC [\d.]+)', t)]
    if len(took) == len(late):
        took = dict(zip(sorted(late), took)); end = {}
        # (a sample inside the packer has only its own place and who came for a page, and the number of the picture before it: the clock says which one it is of)
        for s in S:
            if len(s[3]) > 3: end[s[0]] = s[4]
        of = sorted((v, k) for k, v in end.items()); at = [v for v, _ in of]; new = []
        for s in S:
            k = bisect.bisect_left(at, s[4]); i = of[k][1] if k < len(of) else len(pics)
            new.append((i if i not in took or s[4] >= end[i] - took[i] else -1,) + s[1:])
        S = new
        for i in late: pics[i][2] = took[i]
    else: print(f'{name}: {len(took)} late pictures in the log and {len(late)} in its list, so pauses before them count, too')
adr = sorted({a for s in S for a in s[3][1:] if len(a) < 9}); names = {}
if adr:
    r = subprocess.run(['llvm-symbolizer', '--obj=' + prog, '--inlines', '--demangle', '--output-style=GNU', '--addresses'], input='\n'.join('0x' + a for a in adr), capture_output=True, text=True).stdout.split('\n')
    cur = None; i = 0
    while i < len(r):
        if r[i].startswith('0x'): cur = names.setdefault('%x' % int(r[i], 16), []); i += 1; continue
        if r[i] and cur is not None and i + 1 < len(r): cur.append((re.sub(r'::h[0-9a-f]{16}$', '', r[i]), r[i + 1])); i += 2; continue
        i += 1
# the first kind that any function of the stack belongs to: part of the path, or of the function's name
KINDS = [('packer', r'host/src/cold\.rs|src/pack/|unix/page\.rs|core/src/ghost\.rs'),
    ('collector', r'core/src/(heap|steps|seeds|moves|visits)\.rs|Vm::(gc|collect|minor|full_gc)'),
    ('hands, locks', r'core/src/(hands|front)\.rs'),
    ('translator', r'core/src/dj/(gen|kept|warm)\.rs|dj::translate|dj::sample'),
    ('classes', r'core/src/(class|loader|near|dex)\.rs'),
    ('ARM64', r'core/src/a64/(?!trap)|core/src/fiber\.rs'),
    ('text', r'gfx/(font|breaks|text|shape)\S*\.rs|fw/(text|hyph)\S*\.rs'),
    ('photos', r'gfx/image\.rs|fw/decoder\.rs|core/src/(inflate|jpeg|webp|png)|image.webp|zune|gfx/again\.rs'),
    ('video', r'core/src/(h264|h265|video|sound)'),
    ('disk, sql', r'natives/(sqlite|io)\.rs|core/src/vfs\.rs|unix/fs\.rs|sqlite'),
    ('resources', r'fw/(res|assets)\.rs|natives/expat\.rs'),
    ('drawing', r'core/src/gfx/|core/src/fw/(view|graphics|pict|anim)\.rs|core/src/gl/'),
    ('natives', r'core/src/natives/|core/src/fw/|core/src/regex\.rs|core/src/crypto\.rs|core/src/proxy'),
    ('interpreted', r'core/src/interp\.rs'), ('machine', r'core/src/|host/src/')]
KINDS = [(k, re.compile(x)) for k, x in KINDS]
low = re.compile(r'prof\.rs|/rustc/|/library/|signal|sigaction|backtrace|a64/trap\.rs')
def kind(fr):
    if fr[0] == 'J': return 'translated', '-'
    if fr[0] == 'A': return 'ARM64', 'translated'
    f = [x for a in fr[1:] for x in names.get('%x' % int(a, 16), []) if not low.search(x[1])]
    # packing and unpacking on the way of somebody else is theirs, too, but it is the packer that takes the time
    for k, x in KINDS:
        for n, p in f:
            if x.search(p) or x.search(n):
                g = next((n for n, p in f if x.search(p) or x.search(n)), n)
                if k == 'interpreted' and E.get('SPLIT'): g = f[0][0]
                return k, g
    return 'other', '-'
java = {}
if E.get('STACKS'):
    for l in open(E['STACKS'], errors='replace'):
        w = l.rstrip('\n').split('\t'); java[int(w[0].rsplit('.', 1)[1])] = w[1:]
def tell(what, of):
    c, own, jv, th = collections.Counter(), collections.defaultdict(collections.Counter), collections.defaultdict(collections.Counter), collections.Counter()
    for p, h, k, fr, _ in S:
        if p not in of: continue
        q, g = kind(fr); c[q] += 1; own[q][g] += 1; th[h] += 1
        if java.get(k): jv[q][java[k][0]] += 1
    n = sum(c.values()); m = max(len(of), 1); long = sum(pics[i][2] if len(pics[i]) > 2 else 0 for i in of if i < len(pics))
    if what == 'late' and not least: c['no work'] = max(0, round(long / each) - n)
    print(f'{name:11} {what:4} {len(of):5} of {len(pics)}; ms for each: work {n * each / m:.1f}' + (f', {long / m:.1f} by the clock' if what == 'late' and not least else '') + ' | ' + ', '.join(f'{k} {v * each / m:.2f}' for k, v in c.most_common()))
    if E.get('CSV'): open(E['CSV'], 'a').write('\t'.join([name, what, str(len(of)), f'{long:.1f}'] + [f'{k}={v * each:.1f}' for k, v in c.items()]) + '\n')
    if E.get('RAW'):
        top = int(E['RAW']) if int(E['RAW']) > 1 else 8
        print('   threads: ' + ', '.join(f'{k} {v * 100 // max(n, 1)}%' for k, v in th.most_common(5)))
        for k, v in c.most_common(12):
            print(f'   {k} {v * 100 / max(n, 1):.1f}%: ' + '; '.join(f'{re.sub(r"tinydroid_core::|tinydroid::|core::|alloc::", "", g)[:70]} {x * 100 / max(n, 1):.1f}' for g, x in own[k].most_common(top)))
            if jv[k]: print('      Java: ' + '; '.join(f'{g[:90]} {x * 100 / max(n, 1):.1f}' for g, x in jv[k].most_common(top)))
tell('late', late); tell('all', set(range(len(pics))))
