#!/usr/bin/env python3
# x.py <commands>: look at and use an X display (DISPLAY=, default :77) -- shot f.png | tap x y | swipe x y x y ms | key name | type text | wait ms | move x y | wheel x y n | list. Needs: pip install python-xlib pillow
import sys, time, os
from Xlib import X, XK, display
from Xlib.ext import xtest
from PIL import Image
d = display.Display(os.environ.get('DISPLAY') or ':77'); r = d.screen().root
def move(x, y): xtest.fake_input(d, X.MotionNotify, x=int(x), y=int(y)); d.sync()
def btn(b, on): xtest.fake_input(d, X.ButtonPress if on else X.ButtonRelease, b); d.sync()
def key(k, on): xtest.fake_input(d, X.KeyPress if on else X.KeyRelease, d.keysym_to_keycode(k)); d.sync()
def tree(w, n=0):
    for c in w.query_tree().children:
        try:
            g = c.get_geometry(); a = c.get_attributes()
            if a.map_state == 2 and g.width > 5: print(' ' * n, hex(c.id), c.get_wm_name(), g.x, g.y, g.width, g.height); tree(c, n + 2)
        except Exception as e: pass
a = sys.argv[1:]
while a:
    c = a.pop(0)
    if c == 'shot':
        g = r.get_geometry(); i = r.get_image(0, 0, g.width, g.height, X.ZPixmap, 0xffffffff)
        Image.frombytes('RGB', (g.width, g.height), i.data, 'raw', 'BGRX').save(a.pop(0))
    elif c == 'tap': move(a.pop(0), a.pop(0)); time.sleep(.05); btn(1, 1); time.sleep(.06); btn(1, 0)
    elif c == 'rtap': move(a.pop(0), a.pop(0)); time.sleep(.05); btn(3, 1); time.sleep(.06); btn(3, 0)
    elif c == 'move': move(a.pop(0), a.pop(0))
    elif c == 'down': btn(1, 1)
    elif c == 'up': btn(1, 0)
    elif c == 'swipe':
        x, y, u, v, ms = [float(a.pop(0)) for _ in range(5)]; move(x, y); btn(1, 1); n = max(3, int(ms / 16))
        for i in range(1, n + 1): time.sleep(.016); move(x + (u - x) * i / n, y + (v - y) * i / n)
        btn(1, 0)
    elif c == 'wheel':
        x, y, n = [int(a.pop(0)) for _ in range(3)]; move(x, y)
        for i in range(abs(n)): btn(5 if n > 0 else 4, 1); btn(5 if n > 0 else 4, 0); time.sleep(.03)
    elif c == 'key': k = XK.string_to_keysym(a.pop(0)); key(k, 1); time.sleep(.03); key(k, 0)
    elif c == 'type':
        for ch in a.pop(0):
            k = XK.string_to_keysym({' ': 'space', '.': 'period', '-': 'minus', ':': 'colon', '\\': 'backslash', '+': 'plus', '/': 'slash', '_': 'underscore', '@': 'at', '!': 'exclam', '*': 'asterisk'}.get(ch, ch)); up = any(i & 1 for c, i in list(d.keysym_to_keycodes(k))[:1])
            if up: key(XK.XK_Shift_L, 1)
            key(k, 1); key(k, 0)
            if up: key(XK.XK_Shift_L, 0)
            time.sleep(.03)
    elif c == 'wait': time.sleep(float(a.pop(0)) / 1000)
    elif c == 'list': tree(r)
