#!/usr/bin/env python3
"""charset.py <icudt66l.dat> <out>: core/src/natives/charset.bin, the characters of old encodings. The names are those of ICU, as on a phone
(cnvalias.icu; its tables are not in the image), the characters come from Python. First a line for each: name|ICU name|kind|offset of the table|aliases, then a zero, then the tables."""
import struct, sys
D = open(sys.argv[1], 'rb').read()
h = struct.unpack_from('<H', D)[0]; n = struct.unpack_from('<I', D, h)[0]
toc = [struct.unpack_from('<II', D, h + 4 + i * 8) for i in range(n)]
at = next(h + d for s, d in toc if D[h + s:D.index(b'\0', h + s)].endswith(b'cnvalias.icu'))
at += struct.unpack_from('<H', D, at)[0]
k = struct.unpack_from('<I', D, at)[0]; size = struct.unpack_from('<%dI' % k, D, at + 4); p = at + 4 * (k + 1); part = []
for s in size: part.append(struct.unpack_from('<%dH' % s, D, p)); strs = p; p += 2 * s
conv, tags, _, _, arr, lists = part[:6]; table = at + 4 * (k + 1) + 2 * sum(size[:7])
def text(i): o = table + 2 * i; return D[o:D.index(b'\0', o)].decode()
T = [text(t) for t in tags]
def names(c, t): o = arr[t * len(conv) + c]; return [text(i) if i else '' for i in lists[o + 1:o + 1 + lists[o]]] if o else []
ICU = {}
for c in range(len(conv)):
    al = names(c, len(tags) - 1); std = lambda s: next(iter(names(c, T.index(s))), '')
    ICU[text(conv[c])] = (std('MIME') or std('IANA') or next((a for a in al if a.startswith('x-')), 'x-' + text(conv[c])), [a for a in al if a])
def find(a): return next(c for c, (_, l) in ICU.items() if a.lower() in (x.lower() for x in l))

out, head, at = b'', [], {}
def add(kind, key, make):
    global out
    if key not in at: at[key] = len(out); out += make()
    return at[key]
def one(b, codec):
    try: s = b.decode(codec)
    except UnicodeDecodeError: return 0
    return ord(s) if len(s) == 1 and ord(s) < 0x10000 else 0
def pack(v): return struct.pack('<%dH' % len(v), *v)
def square(leads, codec, fix={}): return lambda: pack([fix.get(l << 8 | t, one(bytes([l, t]), codec)) for l in leads for t in range(0x40, 0xff)])
def line(kind, alias, off, name=None):
    c = find(alias); j, al = ICU[c]; al = [a for a in al if ',' not in a]; head.append('|'.join([name or j, c, kind, str(off), ','.join(al)]))
single = ['iso-8859-%d' % i for i in (2, 3, 4, 5, 6, 7, 8, 9, 10, 13, 14, 15)] + ['cp125%d' % i for i in range(9)] + ['cp874'] + \
    ['cp%d' % i for i in (437, 737, 775, 850, 852, 855, 857, 858, 860, 861, 862, 863, 864, 865, 866, 869)] + ['koi8-r', 'koi8-u', 'macintosh', 'x-mac-cyrillic', 'x-mac-greek', 'x-mac-turkish', 'x-mac-centraleurroman', 'tis-620']
for a in single:
    codec = {'macintosh': 'mac_roman', 'x-mac-cyrillic': 'mac_cyrillic', 'x-mac-greek': 'mac_greek', 'x-mac-turkish': 'mac_turkish', 'x-mac-centraleurroman': 'mac_latin2', 'tis-620': 'tis_620'}.get(a, a)
    ask = a
    if a.startswith('cp125'): ask = 'windows-' + a[2:]
    # what Windows does not define stays the control character that it is
    keep = a.startswith('cp125') and a != 'cp1255'
    try: line('1', ask, add('1', a, lambda: pack([one(bytes([b]), codec) or (b if keep and b < 0xa0 else 0) for b in range(128, 256)])))
    except StopIteration: print('ICU does not know', a, file=sys.stderr)
gb = square(range(0x81, 0xff), 'gb18030')
line('G', 'GBK', add('G', 'gb', gb)); line('F', 'gb18030', at['gb'])
def gaps():
    # characters below U+10000 that take four bytes: where each run begins, as its number and as a character
    v, last = [], None
    for x in range(39420):
        c = one(bytes([0x81 + x // 12600, 0x30 + x // 1260 % 10, 0x81 + x // 10 % 126, 0x30 + x % 10]), 'gb18030')
        if c - x != last: v += [x, c]; last = c - x
    return pack([len(v) // 2] + v)
add('F', 'gaps', gaps)
line('B', 'Big5', add('B', 'big5', square(range(0xa1, 0xfa), 'cp950')))
line('K', 'EUC-KR', add('K', 'kr', square(range(0x81, 0xfe), 'cp949')))
# Shift_JIS of ICU keeps the characters of the Japanese standard where Windows has others
jp = {0x8160: 0x301c, 0x8161: 0x2016, 0x817c: 0x2212, 0x8191: 0xa2, 0x8192: 0xa3, 0x81ca: 0xac}
line('S', 'Shift_JIS', add('S', 'jp', square(list(range(0x81, 0xa0)) + list(range(0xe0, 0xfd)), 'cp932', jp)))
line('E', 'EUC-JP', at['jp']); line('J', 'ISO-2022-JP', at['jp'])
seen = set()
for i, l in enumerate(head):   # a name belongs to the first who has it
    f = l.split('|'); al = [a for a in f[4].split(',') if a.lower() not in seen]; seen |= {a.lower() for a in al}; f[4] = ','.join(al); head[i] = '|'.join(f)
h = ('gaps||%s|%d|\n' % ('-', at['gaps']) + '\n'.join(head)).encode() + b'\0'
open(sys.argv[2], 'wb').write(h + b'\0' * (len(h) & 1) + out); print(len(head), 'encodings,', len(h), 'bytes of names,', len(out), 'of characters')
