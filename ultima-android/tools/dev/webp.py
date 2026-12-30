#!/usr/bin/env python3
"""webp.py <file>: makes core/src/gfx/vp8.test, WebP pictures one behind the other: rings, stripes, boxes and noise, drawn here, in sizes that are no whole
blocks, without a loop filter and with both of them, all sharpnesses, 1 to 8 parts and 1 to 4 segments. Needs the library of WebP (package libwebp7)."""
import ctypes as C, math, sys

INTS = 'segments sns filter sharpness strong auto alpha_compression alpha_filtering alpha_quality passes show preprocessing partitions limit jpeg threads memory near exact palette sharp qmin qmax'.split()
class Config(C.Structure): _fields_ = [('lossless', C.c_int), ('quality', C.c_float), ('method', C.c_int), ('hint', C.c_int), ('size', C.c_int), ('psnr', C.c_float)] + [(n, C.c_int) for n in INTS] + [('more', C.c_int * 16)]
class Memory(C.Structure): _fields_ = [('d', C.c_void_p), ('n', C.c_size_t), ('room', C.c_size_t), ('pad', C.c_uint32 * 4)]
class Picture(C.Structure): _fields_ = [('argb', C.c_int), ('space', C.c_int), ('w', C.c_int), ('h', C.c_int), ('yuv', C.c_void_p * 3), ('strides', C.c_int * 2), ('a', C.c_void_p), ('astride', C.c_int),
    ('pad1', C.c_uint32 * 2), ('pixels', C.c_void_p), ('stride', C.c_int), ('pad2', C.c_uint32 * 3), ('writer', C.c_void_p), ('to', C.c_void_p), ('more', C.c_uint64 * 32)]
L = C.CDLL('libwebp.so.7'); ABI = 0x0200

def encode(w, h, dot, quality, **more):
    c, p, m = Config(), Picture(), Memory()
    assert L.WebPConfigInitInternal(C.byref(c), 0, C.c_float(quality), ABI) and L.WebPPictureInitInternal(C.byref(p), ABI)
    for k, v in more.items(): setattr(c, k, v)
    L.WebPMemoryWriterInit(C.byref(m)); p.w, p.h, p.writer, p.to = w, h, C.cast(L.WebPMemoryWrite, C.c_void_p), C.addressof(m)
    rgb = bytes(max(0, min(255, int(v))) for y in range(h) for x in range(w) for v in dot(x, y))
    assert L.WebPValidateConfig(C.byref(c)) and L.WebPPictureImportRGB(C.byref(p), rgb, w * 3) and L.WebPEncode(C.byref(c), C.byref(p))
    return C.string_at(m.d, m.n)

def rings(x, y): a = ((x - 60) ** 2 + (y - 45) ** 2) / 90; return 128 + 120 * math.sin(a), 128 + 90 * math.sin(x / 17), 128 - 120 * math.cos(a)
def stripes(x, y): a = 230 if (x * 3 - y * 5) % 47 < 19 else 30; return a, (x * 2 + y) % 256, 255 - a if (x + y) % 31 < 9 else a
def boxes(x, y): k = (x // 21 * 7 + y // 13 * 11) % 16; return k * 17, 255 - (k * 53) % 256, (x + y) // 3 % 256
def noise(x, y): k = (x * 7919 ^ y * 104729) * 2654435761 >> 7; return k & 255, k >> 8 & 255, k >> 16 & 255
def slopes(x, y): k = x // 80 + y // 60 * 4; a, b = [(x, x), (y, y), (x + y, x - y), (x // 40 * 30, y // 30 * 40)][(k + k // 4) % 4]; return a % 256, b % 256, 200 - y / 2

if len(sys.argv) != 2: sys.exit(__doc__)
SIZES = [(1, 1), (2, 3), (16, 16), (15, 17), (17, 33), (31, 8), (64, 1), (1, 70), (97, 80), (72, 91), (130, 50)]
out = [encode(320, 240, slopes, 25, filter=0)]
for i, (w, h) in enumerate(SIZES * 3):
    k = i + i // 11
    out.append(encode(w, h, [rings, stripes, boxes, noise][k % 4], [30, 12, 45][i % 3] if w * h > 5000 else [100, 75, 20, 90, 60][i % 5], method=2 + i % 5, memory=1, partitions=(i + 1) % 4,
        segments=1 + k % 4, sns=[50, 100, 0][i % 3], filter=[60, 25, 100][i % 3], sharpness=i // 2 % 8, strong=i % 2))
open(sys.argv[1], 'wb').write(b''.join(out)); print(len(out), 'pictures,', sum(map(len, out)), 'bytes')
