#!/usr/bin/env bash
# One small file of every common kind, in www/samples, for test-apps.py. Runs on Ubuntu (GitHub's machines).
set -euo pipefail
again() { for _ in 1 2 3; do timeout -k 5 100 "$@" < /dev/null && return; done; return 1; }   # a download sometimes hangs
set -x
again sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq ffmpeg pandoc p7zip-full fonts-dejavu-core libheif-examples libheif-plugin-x265 > /dev/null
again pip install -q --break-system-packages reportlab openpyxl python-pptx pillow distlib
mkdir -p www/samples && cd www/samples
printf '# Holiday plan\n\nWe leave on **Friday**.\n\n- passports\n- sun cream\n\n| Day | Place |\n|---|---|\n| 1 | Vienna |\n| 2 | Graz |\n' > notes.md
pandoc notes.md -o letter.docx; pandoc notes.md -o letter.odt; pandoc notes.md -o book.epub --metadata title="A small book"; pandoc -s notes.md -o page.html --metadata title="A page"; pandoc notes.md -o old.rtf -s
printf 'Buy milk.\nCall the dentist.\n' > todo.txt
printf 'Name;City\nAna;Praha\nPeter;Bratislava\n' > table.csv
printf '{"name": "ProtOS", "version": 0.1}\n' > data.json
printf '#!/bin/bash\necho hello\n' > script.sh
printf 'BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t//t//EN\r\nBEGIN:VEVENT\r\nUID:1@t\r\nDTSTAMP:20261220T100000Z\r\nDTSTART:20261224T170000Z\r\nDTEND:20261224T190000Z\r\nSUMMARY:Christmas dinner\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n' > dinner.ics
python3 - <<'P'
from reportlab.pdfgen import canvas
c = canvas.Canvas("invoice.pdf")
for page in 1, 2, 3:
    c.setFont("Helvetica", 24); c.drawString(72, 760, f"Invoice, page {page}"); c.setFont("Helvetica", 12); c.drawString(72, 730, "Total 84,20 EUR"); c.showPage()
c.save()
import openpyxl
b = openpyxl.Workbook(); b.active.append(["Rent", 520]); b.active.append(["Power", 84.2]); b.active["B3"] = "=SUM(B1:B2)"; b.save("budget.xlsx")
import pptx
p = pptx.Presentation(); s = p.slides.add_slide(p.slide_layouts[0]); s.shapes.title.text = "Hello"; p.save("talk.pptx")
from PIL import Image, ImageDraw
im = Image.new("RGB", (1200, 800), "#4a7ba6"); d = ImageDraw.Draw(im); d.ellipse((400, 200, 800, 600), fill="#f0c040")
for f in "picture.png", "picture.jpg", "picture.webp", "picture.gif", "picture.bmp", "picture.tiff": im.save(f)
turned = Image.Exif(); turned[0x0112] = 6; im.save("sideways.jpg", exif=turned)
open("drawing.svg", "w").write('<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300"><rect width="400" height="300" fill="#4a7ba6"/><circle cx="200" cy="150" r="90" fill="#f0c040"/></svg>')
import shutil, distlib, os
shutil.copy(os.path.join(os.path.dirname(distlib.__file__), "t64.exe"), "program.exe")
shutil.copy("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "font.ttf")
P
heif-enc -q 80 picture.jpg -o iphone.heic
V="-y -loglevel error -f lavfi -i testsrc2=size=1280x720:rate=30 -f lavfi -i sine=frequency=440 -t 20"
ffmpeg $V -c:v libx264 -pix_fmt yuv420p -c:a aac video-h264.mp4
ffmpeg $V -c:v libx265 -pix_fmt yuv420p -preset ultrafast -c:a aac video-h265.mkv
ffmpeg $V -c:v libvpx-vp9 -deadline realtime -c:a libopus video-vp9.webm
ffmpeg $V -c:v mpeg4 -c:a mp3 video-old.avi
for f in song.mp3 song.flac song.ogg song.wav song.m4a; do ffmpeg -y -loglevel error -f lavfi -i sine=frequency=330 -t 20 -metadata title="A long tone" -metadata artist="The Testers" $f; done
zip -q archive.zip todo.txt notes.md; tar czf archive.tar.gz todo.txt notes.md; 7z a -bso0 archive.7z todo.txt notes.md
# Real Windows programs, for test-use.py windows: an installer, a second one, and a program without one.
get() { curl -sSfL --retry 3 --max-time 60 -o "$1" "$2" || echo "could not get $1"; }
mkdir -p windows && cd windows
get npp.exe https://github.com/notepad-plus-plus/notepad-plus-plus/releases/download/v8.7.5/npp.8.7.5.Installer.x64.exe
get 7z.exe https://github.com/ip7z/7zip/releases/download/24.09/7z2409.exe
get putty.exe https://the.earth.li/~sgtatham/putty/0.83/w64/putty.exe
cd ..
ls -p | grep -v / > /tmp/list; mv /tmp/list list.txt; sed -i '/^list.txt$/d' list.txt; ls -l
