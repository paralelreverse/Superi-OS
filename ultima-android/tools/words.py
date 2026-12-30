#!/usr/bin/env python3
"""words.py: Android's own words (Cancel, Copy, Paste ...) in every language.
  words.py --collect <folder with strings.xml of the languages as de.xml, pt-rBR.xml ..., and en.xml> java/words/words.txt
      The files are those of the source code of Android (core/res/res/values-*/strings.xml, Apache 2.0). Only words that apps show are taken, not those of the settings, of telephony and the like.
  words.py <image>
      A second table of resources beside framework-res.apk: the image's own one with these words in it. The runtime opens it instead if the device speaks one of these languages (core/src/fw/res.rs)."""
import sys, os, re, struct, zipfile, xml.etree.ElementTree as E
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
WANTED = r"""ok|cancel|yes|no|close|copy|cut|paste|paste_as_plain_text|selectAll|copyUrl|undo|redo|delete|replace|textSelectionCABTitle|editTextMenuTitle|selectTextMode|share|browse|email|dial|map|sms|add_contact|view_calendar|add_calendar_event|view_flight|translate|define|untitled|unknownName|emptyPhoneNumber|defaultMsisdnAlphaTag|defaultVoiceMailAlphaTag
|(email|phone|im|postal|organization|event|relation|sip)Type\w*|imProtocolCustom|orgType\w*|\w*(Byte|byte)Short|fileSizeSuffix|now_string_shortest|duration_\w+|date_time\w*|time_of_day|relative_time|yesterday|today|tomorrow|last_month|older|preposition_for_\w+|weeks?|days?|hours?|minutes?|seconds?|years?|dialog_alert_title|loading|capital_(on|off)|more_item_label|prepend_shortcut_label|menu_\w+_shortcut_label
|search_go|search_hint|search_language_title|searchview_description_\w+|action_bar_\w+|action_menu_overflow_description|activitychooserview_\w+|activity_chooser\w*|shareactionprovider_\w+|date_picker_\w+|time_picker_\w+|number_picker_\w+|day_picker_\w+|datepicker_\w+|time_placeholder|deleted_key|sending|reset|submit|progress_\w+|font_family\w*|whichApplication\w*|whichViewApplication\w*|whichSendApplication\w*|noApplications|chooseActivity|activity_resolver_\w+
|js_dialog_\w+|ssl_\w+|save_password_\w+|double_tap_toast|httpError\w*|serviceEnabled|input_method|editTextMenuTitle|extract_edit_menu_button|ime_action_\w+|VideoView_\w+|media_route_\w+|lockscreen_transport_\w+|fingerprint_(acquired|error|authenticated|name)\w*|biometric_\w+|mime_type_\w+|permgrouplab_\w+|chooser_wallpaper|wallpaper_binding_label|language_picker_\w+|language_selection_title|country_selection_title|locale_search_menu|search_\w+|global_actions|pin_target|unpin_target|app_info|SetupCallDefault|fast_scroll_\w+|description_\w+|default_\w*error|tooltip_\w+|expand_\w+|collapse_\w+"""
WANTED = re.compile('(' + WANTED.replace('\n', '') + r')\Z')
QUANTITY = ['other', 'zero', 'one', 'two', 'few', 'many']

def plain(e):
    """The text of an element as aapt reads it; None: it has styles"""
    if any(c.tag in ('b', 'i', 'u', 'a', 'font', 'big', 'small', 'annotation') for c in e.iter()): return None
    s = ''.join(e.itertext()); out = []; quoted = False; i = 0
    while i < len(s):
        c = s[i]; i += 1
        if c == '"': quoted = not quoted
        elif c == '\\' and i < len(s):
            c = s[i]; i += 1
            if c == 'u': out.append(('k', chr(int(s[i:i + 4], 16)))); i += 4
            else: out.append(('k', {'n': '\n', 't': '\t'}.get(c, c)))
        elif c.isspace() and c in ' \t\r\n' and not quoted: out.append(('s', ' '))
        else: out.append(('k', c))
    r = ''; last = 's'
    for k, c in out:
        if k == 's' and last == 's': continue
        r += c; last = k
    return r[:-1] if last == 's' and r.endswith(' ') else r
def read(f):
    r = {}
    for e in E.parse(f).getroot():
        n = e.get('name')
        if e.tag not in ('string', 'plurals') or e.get('translatable') == 'false' or not WANTED.match(n): continue
        if e.tag == 'string': v = plain(e); r[n] = {None: v} if v is not None else None
        else: v = {i.get('quantity'): plain(i) for i in e}; r[n] = v if all(x is not None for x in v.values()) else None
    return {k: v for k, v in r.items() if v}
def collect(d, out):
    en = read(os.path.join(d, 'en.xml')); o = []
    for f in sorted(os.listdir(d)):
        # the image has these two
        if not f.endswith('.xml') or f in ('en.xml', 'in.xml'): continue
        o.append('=' + f[:-4])
        for n, v in sorted(read(os.path.join(d, f)).items()):
            if n in en and v != en[n]:
                for q, t in v.items(): o.append(n + ('' if q is None else ':' + q) + '\t' + t.replace('\\', '\\\\').replace('\n', '\\n').replace('\t', '\\t'))
    o.insert(0, "# Android's own words in other languages, from its source code (Apache-2.0), see NOTICE. Made by tools/words.py")
    open(out, 'w', encoding='utf8').write('\n'.join(o) + '\n'); print(f'{len(o)} lines, {os.path.getsize(out) >> 10} KiB')

def build(image, src):
    from mkimage import Pool, u16, u32
    fw = os.path.join(image, 'system/framework'); d = zipfile.ZipFile(os.path.join(fw, 'framework-res.apk')).read('resources.arsc')
    pool = Pool(d, 12); o = 12 + pool.size
    assert u32(d, 8) == 1 and u16(d, o) == 0x200
    hs, end = u16(d, o + 2), o + u32(d, o + 4)
    types, keys = Pool(d, o + u32(d, o + 268)), Pool(d, o + u32(d, o + 276))
    kind = {types.text(i): i + 1 for i in range(types.n)}; key = {keys.text(i): i for i in range(keys.n)}
    # which number a name has within its type, and where new languages go: behind the last chunk of each type
    at, last, count = {}, {}, {}
    p = o + hs
    while p < end:
        t, z = u16(d, p), u32(d, p + 4)
        if t == 0x201:
            i, fl, n, start, h = d[p + 8], d[p + 9], u32(d, p + 12), u32(d, p + 16), u16(d, p + 2); last[i] = p + z; count[i] = max(n, count.get(i, 0))
            for e in range(n):
                if fl & 1: k, q = u16(d, p + h + e * 4), u16(d, p + h + e * 4 + 2) * 4
                else:
                    k, q = e, u32(d, p + h + e * 4)
                    if q == 0xffffffff: continue
                at.setdefault((i, u32(d, p + start + q + 4)), k)
        p += z
    langs = {}; cur = None
    for l in open(src, encoding='utf8').read().split('\n'):
        if l.startswith('='): cur = langs[l[1:]] = {}
        elif l and l[0] != '#': n, t = l.split('\t'); n, _, q = n.partition(':'); cur.setdefault(n, {})[q] = re.sub(r'\\(.)', lambda m: {'n': '\n', 't': '\t'}.get(m[1], m[1]), t)
    known = {}
    def string(t):
        if t not in known:
            known[t] = len(pool.raw); u = len(t.encode('utf-16le')) // 2
            if pool.utf8:
                b = t.encode('utf8'); size = lambda n: bytes([n >> 8 | 0x80, n & 255]) if n > 127 else bytes([n]); pool.raw.append(size(u) + size(len(b)) + b + b'\0')
            else: pool.raw.append(struct.pack('<H', u) + t.encode('utf-16le') + b'\0\0')
        return known[t]
    new = {}
    for l, words in sorted(langs.items()):
        m = re.fullmatch(r'b\+(\w+)\+(\w{4})', l); lang, script = (m[1], m[2]) if m else (l.split('-r')[0], ''); region = '' if m else l.partition('-r')[2]
        cfg = bytearray(64); cfg[0] = 64; cfg[8:10] = lang.encode(); cfg[10:10 + len(region)] = region.encode(); cfg[36:36 + len(script)] = script.encode()
        for name in ('string', 'plurals'):
            i = kind[name]; es = []
            for n, v in words.items():
                k = key.get(n); e = at.get((i, k)) if k is not None else None
                if e is None or ('' in v) != (name == 'string'): continue
                if name == 'string': b = struct.pack('<HHIHBBI', 8, 0, k, 8, 0, 3, string(v['']))
                else: b = struct.pack('<HHIII', 16, 1, k, 0, len(v)) + b''.join(struct.pack('<IHBBI', 0x1000004 + QUANTITY.index(q), 8, 0, 3, string(t)) for q, t in sorted(v.items(), key=lambda x: QUANTITY.index(x[0])))
                es.append((e, b))
            es.sort(); ix = b''; body = b''
            for e, b in es: ix += struct.pack('<HH', e, len(body) // 4); body += b
            if len(body) >= 1 << 18: sys.exit('too many words for one language')
            # 1: only the entries that are there
            if es: new.setdefault(i, []).append(struct.pack('<HHIBBHII', 0x201, 84, 84 + len(ix) + len(body), i, 1, 0, len(es), 84 + len(ix)) + bytes(cfg) + ix + body)
    pool.n = len(pool.raw)
    got, m = pool.cut(range(pool.n))
    assert all(a == b for a, b in m.items())
    out = b''; p = o + hs
    for i, e in sorted(last.items(), key=lambda x: x[1]): out += d[p:e] + b''.join(new.get(i, [])); p = e
    out += d[p:end]
    h = bytearray(d[o:o + hs]); struct.pack_into('<I', h, 4, hs + len(out))
    r = struct.pack('<HHII', 2, 12, 12 + len(got) + len(h) + len(out), 1) + got + bytes(h) + out
    f = os.path.join(fw, 'words.arsc')
    if not os.path.exists(f) or open(f, 'rb').read() != r: open(f + '.new', 'wb').write(r); os.replace(f + '.new', f)
    print(f'words.arsc: {len(r) >> 10} KiB, {len(langs)} languages')
if __name__ == '__main__':
    if sys.argv[1] == '--collect': collect(sys.argv[2], sys.argv[3])
    else: build(sys.argv[1], os.path.join(os.path.dirname(os.path.abspath(__file__)), '../java/words/words.txt'))
