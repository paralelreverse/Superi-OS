#!/usr/bin/python3
"""Runs in the image build: our picture on the very first login screen.

The login screen shows the wallpaper of the person who logs in, but before the first login there is
none and it takes a picture that is built into the program. This puts ours in its place.
"""
import io, struct
from PIL import Image

PROGRAM, OURS = "/usr/bin/cosmic-greeter", "/usr/share/backgrounds/ultima/ultima-amber-canopy.png"
data = open(PROGRAM, "rb").read()
found, at = [], 0
while (at := data.find(b"\x89PNG\r\n\x1a\n", at)) >= 0:
    if data[at + 12:at + 16] != b"IHDR":        # the program also knows how such pictures begin
        at += 8
        continue
    end = at + 8
    while data[end + 4:end + 8] != b"IEND":
        end += 12 + struct.unpack(">I", data[end:end + 4])[0]
        assert end < len(data)
    found.append((end + 12 - at, at))
    at = end
size, at = max(found)
old = Image.open(io.BytesIO(data[at:at + size]))
assert old.width >= 1280, f"no large picture in {PROGRAM}: {found}"
for width in (3840, 2560, 1920, 1600, 1280):
    out = io.BytesIO()
    Image.open(OURS).convert("RGB").resize((width, width * 9 // 16), Image.LANCZOS).save(out, "PNG", optimize=True)
    if out.tell() <= size:
        break
else:
    raise SystemExit(f"our picture does not fit into {size} bytes")
new = out.getvalue()
with open(PROGRAM, "r+b") as f:
    f.seek(at)
    f.write(new + bytes(size - len(new)))
print(f"login screen: {old.size} with {size} bytes replaced by {width} pixels with {len(new)} bytes")
