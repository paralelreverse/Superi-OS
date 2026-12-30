#!/usr/bin/env python3
"""ppm2.py a.ppm b.ppm out.png [scale]: two pictures and where they differ"""
import sys
from PIL import Image, ImageChops
a, b = (Image.open(p).convert('RGB') for p in sys.argv[1:3]); k = float(sys.argv[4]) if len(sys.argv) > 4 else 1.8
d = ImageChops.difference(a, b).point(lambda v: min(255, v * 8))
s = Image.new('RGB', (a.width * 3 + 20, a.height), (128, 128, 128)); s.paste(a, (0, 0)); s.paste(b, (a.width + 10, 0)); s.paste(d, (2 * a.width + 20, 0))
s.resize((int(s.width / k), int(s.height / k)), Image.BOX).save(sys.argv[3])
bb = d.getbbox(); print('differences in', bb)
