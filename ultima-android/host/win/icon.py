#!/usr/bin/env python3
"""icon.py <folder with 16.png ... 256.png> <out.ico>: one icon file; needs Pillow"""
import io, struct, sys
from PIL import Image
S = [16, 20, 24, 32, 40, 48, 64, 128, 256]
out = []
for n in S:
    i = Image.open(f'{sys.argv[1]}/{n}.png').convert('RGBA')
    if n >= 64:
        b = io.BytesIO(); i.save(b, 'PNG'); out.append(b.getvalue()); continue
    # 32-bit picture, bottom up, with the old mask behind it
    px = i.tobytes('raw', 'BGRA'); rows = [px[y * n * 4:(y + 1) * n * 4] for y in range(n)][::-1]
    out.append(struct.pack('<IiiHHIIiiII', 40, n, n * 2, 1, 32, 0, 0, 0, 0, 0, 0) + b''.join(rows) + bytes((n + 31) // 32 * 4 * n))
o = 6 + 16 * len(S); e = struct.pack('<HHH', 0, 1, len(S))
for n, d in zip(S, out): e += struct.pack('<BBBBHHII', n % 256, n % 256, 0, 0, 1, 32, len(d), o); o += len(d)
open(sys.argv[2], 'wb').write(e + b''.join(out))
