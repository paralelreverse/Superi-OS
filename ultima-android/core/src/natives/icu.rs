//! Character sets and regular expressions: what libcore asks ICU4C for besides the languages (world.rs).
use super::charset;
use crate::heap::*;
use crate::regex::*;
use crate::vm::*;

struct Conv { cs: u8, pend: Vec<u8>, hi: u16, name: String, /* UTF-16 that says at its beginning that it is little endian */ swap: bool, set: Option<charset::Set>, /* what to do with a malformed and an unmappable one (0 report, 1 leave out, 2 replace), and what to put there */ act: [u8; 2], put: Vec<u16> }
fn canon(n: &str) -> Option<(&'static str, &'static str, u8, &'static [&'static str])> {
    let k = n.to_ascii_uppercase().replace('_', "-");
    Some(match k.as_str() {
        "UTF-8" | "UTF8" | "CP1208" => ("UTF-8", "UTF-8", 0, &["UTF8", "unicode-1-1-utf-8", "cp1208"]),
        "ISO-8859-1" | "ISO8859-1" | "LATIN1" | "L1" | "ISO-LATIN-1" | "CP819" | "IBM819" | "8859-1" => ("ISO-8859-1", "ISO-8859-1", 1, &["latin1", "l1", "ISO8859_1", "8859_1", "ISO_8859-1"]),
        "US-ASCII" | "ASCII" | "ISO646-US" | "ANSI-X3.4-1968" | "646" => ("US-ASCII", "US-ASCII", 2, &["ASCII", "ISO646-US", "646"]),
        "UTF-16" | "UTF16" | "UNICODE" => ("UTF-16", "UTF-16", 3, &["UTF16", "unicode"]),
        "UTF-16BE" | "UTF16BE" | "X-UTF-16BE" => ("UTF-16BE", "UTF-16BE", 4, &["UTF_16BE"]),
        "UTF-16LE" | "UTF16LE" | "X-UTF-16LE" => ("UTF-16LE", "UTF-16LE", 5, &["UTF_16LE"]),
        "UTF-32" | "UTF-32BE" => ("UTF-32", "UTF-32", 6, &["UTF32"]),
        "UTF-32LE" => ("UTF-32LE", "UTF-32LE", 7, &[]),
        _ => return None,
    })
}
fn iarr(vm: &mut Vm, r: Ref, i: u32, v: i32) { vm.heap.w32(r, 8 + i * 4, v as u32) }

pub fn register(n: &mut Nats) {
    n.class("Lcom/android/icu/util/Icu4cMetadata;");
    n.n("getCldrVersion", |vm, _| Ok(vm.str_new("36.0") as u64));
    n.n("getIcuVersion", |vm, _| Ok(vm.str_new("66.1") as u64));
    n.n("getUnicodeVersion", |vm, _| Ok(vm.str_new("13.0") as u64));
    n.n("getTzdbVersion", |vm, _| Ok(vm.str_new("2020a") as u64));
    n.class("Lcom/android/icu/util/CaseMapperNative;");
    fn turned(vm: &mut Vm, a: A, up: bool) -> NRes { let (s, l) = (vm.str_to16(a.r(0)), super::world::Tag::parse(&vm.str_get(a.r(1))).lang); let v = crate::casing::turn(&s, up, &l); if v == s { return Ok(a.r(0) as u64); } Ok(vm.str_utf16(&v) as u64) }
    n.n("toLowerCase(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", |vm, a| turned(vm, a, false));
    n.n("toUpperCase(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", |vm, a| turned(vm, a, true));

    // Thai, Chinese and so on have no spaces between their words, and the lists of their words lie in the second file. In an image without it (docs/building.md) a run of such letters is one word.
    n.class("Landroid/icu/text/RuleBasedBreakIterator;");
    n.hook("getLanguageBreakEngine", |vm, a| {
        if super::bundle::data(vm).is_none_or(|d| d.whole()) { return Ok(0); }
        let c = vm.boot("Landroid/icu/text/RuleBasedBreakIterator;"); let e = vm.static_get(vm.static_by_name(c, "gUnhandledBreakEngine")) as Ref;
        let c = vm.boot("Landroid/icu/text/UnhandledBreakEngine;"); let m = vm.method(c, "handleChar", "(I)V");
        Err(Trap::call(m, &[e, a.u(1)]).then(|_, st, _| Ok(st[0] as u64), &[e], 1))
    });
    // ---- charsets ----
    n.class("Lcom/android/icu/charset/NativeConverter;");
    n.n("charsetForName", |vm, a| {
        let s = vm.str_get(a.r(0));
        let (name, icu, al) = match canon(&s) { Some(x) => (x.0, x.1, x.3.to_vec()), None => match charset::find(&s) { Some(x) => x, None => return Ok(0) } };
        let c = vm.boot("Lcom/android/icu/charset/CharsetICU;");
        let o = vm.heap.new_obj(c);
        let (x, y) = (vm.str_new(name), vm.str_new(icu));
        let v = vm.arr_strs(&al.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let m = vm.method(c, "<init>", "(Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;)V");
        Err(Trap::call(m, &[o, x, y, v]).then(|_, st, _| Ok(st[0] as u64), &[o], 1))
    });
    n.n("getAvailableCharsetNames", |vm, _| Ok(vm.arr_strs(&["UTF-8".to_string(), "ISO-8859-1".into(), "US-ASCII".into(), "UTF-16".into(), "UTF-16BE".into(), "UTF-16LE".into(), "UTF-32".into(), "UTF-32LE".into()].into_iter().chain(charset::all()).collect::<Vec<_>>()) as u64));
    n.n("contains", |_, _| Ok(0));
    n.n("openConverter", |vm, a| {
        let s = vm.str_get(a.r(0));
        let set = if canon(&s).is_none() { charset::Set::new(&s) } else { None };
        let cs = if set.is_some() { 8 } else { canon(&s).map_or(0, |c| c.2) };
        Ok(crate::handle(Conv { cs, pend: vec![], hi: 0, name: s, swap: false, set, act: [0; 2], put: vec![] }))
    });
    fn cv(a: A) -> &'static mut Conv { unsafe { &mut *(a.j(0) as usize as *mut Conv) } }
    n.n("closeConverter", |_, a| { unsafe { drop(Box::from_raw(cv(a))) } Ok(0) });
    n.n("getNativeFinalizer", |_, _| Ok(crate::finalizer::<Conv>()));
    n.n("resetByteToChar", |_, a| { let c = cv(a); c.pend.clear(); c.swap = false; if let Some(s) = &mut c.set { s.again(); } Ok(0) });
    n.n("resetCharToByte", |_, a| { cv(a).hi = 0; if let Some(s) = &mut cv(a).set { s.wrote = 0; } Ok(0) });
    n.n("getMaxBytesPerChar", |_, a| Ok(match cv(a).cs { 0 => 3, 1 | 2 => 1, 6 | 7 => 4, 8 => cv(a).set.as_ref().map_or(1, |s| s.most()), _ => 2 }));
    n.n("getAveBytesPerChar", |_, a| Ok((match cv(a).cs { 0 => 1.1f32, 1 | 2 => 1.0, 6 | 7 => 4.0, 8 => cv(a).set.as_ref().map_or(1., |s| s.most().min(2) as f32), _ => 2.0 }).to_bits() as u64));
    n.n("getAveCharsPerByte", |_, a| Ok((match cv(a).cs { 3..=5 => 0.5f32, 6 | 7 => 0.25, _ => 1.0 }).to_bits() as u64));
    n.n("getSubstitutionBytes", |vm, a| { let v: &[u8] = match cv(a).cs { 0 => &[0xef, 0xbf, 0xbd], 3 | 4 => &[0xff, 0xfd], 5 => &[0xfd, 0xff], _ => &[0x3f] }; let _ = &cv(a).name; Ok(vm.arr_bytes(v) as u64) });
    n.n("setCallbackDecode(JIILjava/lang/String;)V", |vm, a| { let c = cv(a); c.act = [a.i(2) as u8, a.i(3) as u8]; c.put = if a.r(4) == 0 { vec![] } else { vm.str_to16(a.r(4)) }; Ok(0) });
    n.n("setCallbackEncode(JII[B)V", |vm, a| { let c = cv(a); c.act = [a.i(2) as u8, a.i(3) as u8]; c.put = if a.r(4) == 0 { vec![] } else { vm.heap.bytes(a.r(4)).iter().map(|b| *b as u16).collect() }; Ok(0) });
    n.n("encode", |vm, a| {
        // (addr, char[] in, inEnd, byte[] out, outEnd, int[] data{inOff,outOff,..}, flush) -> UErrorCode
        let c = cv(a);
        let (inp, ie, out, oe, d) = (a.r(2), a.u(3), a.r(4), a.u(5), a.r(6));
        let (mut i, mut o) = (vm.heap.r32(d, 8), vm.heap.r32(d, 12));
        // data[0]=input offset, data[1]=output offset, data[2]=invalid chars
        let i0 = i;
        let mut rc = 0;
        let ob = vm.heap.bytes(out);
        // a character that cannot be written: true when that was dealt with here, as the native side of a phone does
        fn odd(c: &mut Conv, ob: &mut [u8], o: &mut u32, oe: u32, k: usize, rc: &mut u64) -> bool {
            if c.act[k] == 0 { return false; }
            if c.act[k] == 2 {
                let back: &[u8] = if c.set.as_ref().map_or(false, |s| s.wrote != 0) { b"\x1b(B" } else { b"" };
                let n = back.len() + c.put.len();
                if *o as usize + n > oe as usize { *rc = 15; return false; }
                for (x, b) in ob[*o as usize..].iter_mut().zip(back.iter().copied().chain(c.put.iter().map(|b| *b as u8))) { *x = b; }
                *o += n as u32;
                if let Some(s) = &mut c.set { s.wrote = 0; }
            }
            true
        }
        while i < ie {
            let mut ch = vm.heap.r16(inp, 8 + i * 2) as u32;
            let mut n = 1;
            if ch & 0xfc00 == 0xd800 {
                if i + 1 >= ie { if a.z(7) { iarr(vm, d, 2, 1); rc = 11; } break; }
                let l = vm.heap.r16(inp, 8 + (i + 1) * 2) as u32;
                if l & 0xfc00 == 0xdc00 { ch = 0x10000 + ((ch - 0xd800) << 10) + (l - 0xdc00); n = 2; } else { if odd(c, ob, &mut o, oe, 0, &mut rc) { i += 1; continue; } if rc == 15 { break; } iarr(vm, d, 2, 1); rc = 12; i += 1; break; }
            } else if ch & 0xfc00 == 0xdc00 { if odd(c, ob, &mut o, oe, 0, &mut rc) { i += 1; continue; } if rc == 15 { break; } iarr(vm, d, 2, 1); rc = 12; i += 1; break; }
            let mut b = [0u8; 8]; let mut then = 0;
            let old = match &mut c.set { Some(s) => s.write(ch, &mut b), None => None };
            let e: &[u8] = match c.cs {
                8 if old.is_some() => { let (n, t) = old.unwrap(); then = t; &b[..n] }
                0 => char::from_u32(ch).unwrap().encode_utf8(&mut b).as_bytes(),
                1 if ch < 256 => { b[0] = ch as u8; &b[..1] }
                2 if ch < 128 => { b[0] = ch as u8; &b[..1] }
                3 | 4 if ch < 0x10000 => { b[..2].copy_from_slice(&(ch as u16).to_be_bytes()); &b[..2] }
                3 | 4 => { let v = ch - 0x10000; b[..2].copy_from_slice(&(0xd800 | (v >> 10) as u16).to_be_bytes()); b[2..4].copy_from_slice(&(0xdc00 | (v & 0x3ff) as u16).to_be_bytes()); &b[..4] }
                5 if ch < 0x10000 => { b[..2].copy_from_slice(&(ch as u16).to_le_bytes()); &b[..2] }
                5 => { let v = ch - 0x10000; b[..2].copy_from_slice(&(0xd800 | (v >> 10) as u16).to_le_bytes()); b[2..4].copy_from_slice(&(0xdc00 | (v & 0x3ff) as u16).to_le_bytes()); &b[..4] }
                6 => { b[..4].copy_from_slice(&ch.to_be_bytes()); &b[..4] }
                7 => { b[..4].copy_from_slice(&ch.to_le_bytes()); &b[..4] }
                _ => { if odd(c, ob, &mut o, oe, 1, &mut rc) { i += n; continue; } if rc == 15 { break; } iarr(vm, d, 2, n as i32); rc = 10; i += n; break; } // unmappable
            };
            if o as usize + e.len() > oe as usize { rc = 15; break; } // overflow
            ob[o as usize..o as usize + e.len()].copy_from_slice(e);
            o += e.len() as u32;
            i += n;
            if let Some(s) = &mut c.set { s.wrote = then; }
        }
        // ISO-2022-JP ends in ASCII
        if let Some(s) = &mut c.set { if s.wrote != 0 && rc == 0 && i >= ie && a.z(7) { if o + 3 > oe { rc = 15; } else { ob[o as usize..o as usize + 3].copy_from_slice(b"\x1b(B"); o += 3; s.wrote = 0; } } }
        iarr(vm, d, 0, (i - i0) as i32);
        iarr(vm, d, 1, o as i32); // absolute, unlike decode
        Ok(rc)
    });
    n.n("decode", |vm, a| {
        let c = cv(a);
        let (inp, ie, out, oe, d) = (a.r(2), a.u(3), a.r(4), a.u(5), a.r(6));
        let (mut i, mut o) = (vm.heap.r32(d, 8), vm.heap.r32(d, 12));
        let (i0, o0) = (i, o);
        let ib = vm.heap.bytes(inp);
        let mut rc = 0;
        let flush = a.z(7);
        while i < ie || (!c.pend.is_empty() && flush) {
            // letters that are one byte everywhere
            if c.pend.is_empty() && i < ie && ib[i as usize] < 0x80 && (c.cs < 3 || c.cs == 8 && c.set.as_ref().unwrap().most() != 8) {
                if o >= oe { rc = 15; break; }
                vm.heap.w16(out, 8 + o * 2, ib[i as usize] as u16); o += 1; i += 1; continue;
            }
            // assemble one character, starting with bytes left over from before
            let have = c.pend.len();
            let mut b: Vec<u8> = c.pend.clone();
            let need = |b: &[u8]| -> usize { match c.cs { 0 => match b[0] { 0..=0x7f => 1, 0xc2..=0xdf => 2, 0xe0..=0xef => 3, 0xf0..=0xf4 => 4, _ => 1 }, 1 | 2 => 1, 6 | 7 => 4, 8 => c.set.as_ref().unwrap().need(b), _ => { let u = if c.cs == 5 || c.swap { (b.get(1).copied().unwrap_or(0) as u16) << 8 } else { (b[0] as u16) << 8 }; if b.len() >= 2 && u & 0xfc00 == 0xd800 { 4 } else { 2 } } } };
            let mut k = i as usize;
            if b.is_empty() { b.push(ib[k]); k += 1; }
            loop { let n = need(&b); if b.len() >= n || k >= ie as usize { break; } if c.cs == 0 && ib[k] & 0xc0 != 0x80 { break; } b.push(ib[k]); k += 1; }
            let n = need(&b);
            let mut u = [0u16; 2];
            let mut none = false;
            let r: Option<&[u16]> = if b.len() < n && (k >= ie as usize && !flush) && c.cs != 1 {
                c.pend = b; i = k as u32; break;
            } else if b.len() < n { None } else {
                match c.cs {
                    8 => match c.set.as_mut().unwrap().read(&b[..n]) { Some(u32::MAX) => Some(&u[..0]), Some(x) => char::from_u32(x).map(|ch| &*ch.encode_utf16(&mut u)), None => { none = true; None } },
                    0 => std::str::from_utf8(&b).ok().and_then(|s| s.chars().next()).map(|ch| &*ch.encode_utf16(&mut u)),
                    1 => { u[0] = b[0] as u16; Some(&u[..1]) }
                    2 => if b[0] < 128 { u[0] = b[0] as u16; Some(&u[..1]) } else { None },
                    3 | 4 if !c.swap => { for (j, p) in b.chunks(2).enumerate() { u[j] = (p[0] as u16) << 8 | p[1] as u16; } Some(&u[..b.len() / 2]) }
                    3..=5 => { for (j, p) in b.chunks(2).enumerate() { u[j] = (p[1] as u16) << 8 | p[0] as u16; } Some(&u[..b.len() / 2]) }
                    _ => { let v = if c.cs == 6 { u32::from_be_bytes(b[..4].try_into().unwrap()) } else { u32::from_le_bytes(b[..4].try_into().unwrap()) }; char::from_u32(v).map(|ch| &*ch.encode_utf16(&mut u)) }
                }
            };
            match r {
                Some(r) => {
                    let turn = c.cs == 3 && !c.swap && o == 0 && r == [0xfffe];
                    let bom = turn || c.cs == 3 && o == 0 && r == [0xfeff];
                    if turn { c.swap = true; }
                    if !bom {
                        if o as usize + r.len() > oe as usize { rc = 15; break; }
                        for x in r { vm.heap.w16(out, 8 + o * 2, *x); o += 1; }
                    }
                    c.pend.clear();
                    i = k as u32;
                }
                // the second byte of a character that is none may be a letter of its own
                None => {
                    if none && have == 0 && b.len() > 1 && b[1] < 0x80 { none = false; b.truncate(1); k = i as usize + 1; }
                    // of UTF-8 only as much as can begin a character is bad
                    if c.cs == 0 && have == 0 { if let Err(e) = std::str::from_utf8(&b) { let l = e.error_len().unwrap_or(b.len()); b.truncate(l); k = i as usize + l; } }
                    let short = b.len() < n && flush && k >= ie as usize;
                    let act = c.act[none as usize];
                    if act != 0 {
                        if act == 2 { if o as usize + c.put.len() > oe as usize { rc = 15; break; } for x in &c.put { vm.heap.w16(out, 8 + o * 2, *x); o += 1; } }
                        c.pend.clear(); i = k as u32; continue;
                    }
                    c.pend.clear(); i = k as u32;
                    iarr(vm, d, 2, if short { b.len() - have.min(b.len()) } else { b.len() } as i32); rc = if short { 11 } else if none { 10 } else { 12 };
                    break;
                }
            }
        }
        iarr(vm, d, 0, (i - i0) as i32);
        iarr(vm, d, 1, (o - o0) as i32);
        Ok(rc)
    });
    n.class("Llibcore/util/CharsetUtils;");
    n.n("toUtf8Bytes", |vm, a| { let s = a.r(0); let (o, l) = (a.u(1), a.u(2)); let u: Vec<u16> = (o..o + l).map(|i| vm.str_at(s, i)).collect(); let v: Vec<u8> = char::decode_utf16(u).flat_map(|c| { let mut b = [0; 4]; c.unwrap_or('?').encode_utf8(&mut b).as_bytes().to_vec() }).collect(); Ok(vm.arr_bytes(&v) as u64) });
    n.n("toIsoLatin1Bytes", |vm, a| { let v: Vec<u8> = (a.u(1)..a.u(1) + a.u(2)).map(|i| { let c = vm.str_at(a.r(0), i); if c < 256 { c as u8 } else { b'?' } }).collect(); Ok(vm.arr_bytes(&v) as u64) });
    n.n("toAsciiBytes", |vm, a| { let v: Vec<u8> = (a.u(1)..a.u(1) + a.u(2)).map(|i| { let c = vm.str_at(a.r(0), i); if c < 128 { c as u8 } else { b'?' } }).collect(); Ok(vm.arr_bytes(&v) as u64) });
    n.n("asciiBytesToChars", |vm, a| { let b = vm.heap.bytes(a.r(0)); for i in 0..a.u(2) { let c = b[(a.u(1) + i) as usize]; vm.heap.w16(a.r(3), 8 + i * 2, if c < 128 { c as u16 } else { 0xfffd }); } Ok(0) });
    n.n("isoLatin1BytesToChars", |vm, a| { let b = vm.heap.bytes(a.r(0)); for i in 0..a.u(2) { vm.heap.w16(a.r(3), 8 + i * 2, b[(a.u(1) + i) as usize] as u16); } Ok(0) });

    // ---- regular expressions ----
    n.class("Lcom/android/icu/util/regex/PatternNative;");
    n.n("compileImpl", |vm, a| {
        let p = vm.str_to16(a.r(0));
        match Pattern::new(&p, a.u(1)) {
            Ok(r) => Ok(crate::handle(r)),
            Err((m, at)) => {
                let c = vm.boot("Ljava/util/regex/PatternSyntaxException;");
                let o = vm.heap.new_obj(c);
                let s = vm.str_new(&m);
                let i = vm.method(c, "<init>", "(Ljava/lang/String;Ljava/lang/String;I)V");
                Err(Trap::call(i, &[o, s, a.r(0), at as u32]).then(|_, st, _| Err(Trap::Throw(st[0])), &[o], 1))
            }
        }
    });
    n.n("getNativeFinalizer", |_, _| Ok(crate::finalizer::<Pattern>()));
    n.n("openMatcherImpl", |_, a| { let r = unsafe { &*(a.j(0) as usize as *const Pattern) }; Ok(crate::handle(Matcher::new(r.get()))) });
    n.n("getMatchedGroupIndexImpl", |vm, a| { let r = unsafe { &*(a.j(0) as usize as *const Pattern) }.get(); let s = vm.str_get(a.r(2)); Ok(r.names.iter().find(|n| n.0 == s).map_or(-1i32 as u32, |n| n.1 as u32) as u64) });
    n.class("Lcom/android/icu/util/regex/MatcherNative;");
    fn mt(a: A) -> &'static mut Matcher { unsafe { &mut *(a.j(0) as usize as *mut Matcher) } }
    fn out(vm: &mut Vm, m: &Matcher, r: Ref, ok: bool) -> NRes { if ok { for i in 0..vm.heap.len(r).min(m.caps.len() as u32) { let mut v = m.caps[i as usize]; if m.caps[i as usize & !1] < 0 || m.caps[i as usize | 1] < 0 { v = -1; } iarr(vm, r, i, v); } } Ok(ok as u64) }
    n.n("getNativeFinalizer", |_, _| Ok(crate::finalizer::<Matcher>()));
    n.n("setInputImpl", |vm, a| { let t = vm.str_to16(a.r(2)); mt(a).set_input(t, a.u(3) as usize, a.u(4) as usize); Ok(0) });
    // it forgets the region, as ICU does
    n.n("findImpl", |vm, a| { let m = mt(a); m.region(0, m.text.len()); let ok = m.find_from(a.i(2).max(0) as usize); out(vm, m, a.r(3), ok) });
    n.n("findNextImpl", |vm, a| { let m = mt(a); let ok = m.find_next(); out(vm, m, a.r(2), ok) });
    n.n("lookingAtImpl", |vm, a| { let m = mt(a); let ok = m.run(false); out(vm, m, a.r(2), ok) });
    n.n("matchesImpl", |vm, a| { let m = mt(a); let ok = m.run(true); out(vm, m, a.r(2), ok) });
    n.n("groupCountImpl", |_, a| Ok(mt(a).re.groups as u64));
    n.n("hitEndImpl", |_, a| Ok(mt(a).hit_end as u64));
    n.n("requireEndImpl", |_, a| Ok(mt(a).need_end as u64));
    n.n("useAnchoringBoundsImpl", |_, a| { mt(a).anchored = a.z(2); Ok(0) });
    n.n("useTransparentBoundsImpl", |_, a| { mt(a).clear = a.z(2); Ok(0) });
    n.class("Ljava/util/TimeZone;");
    n.n("getSystemGMTOffsetID", |vm, _| Ok(vm.str_new("GMT") as u64));
    n.n("getSystemTimeZoneID", |vm, _| Ok(vm.str_new("Asia/Jakarta") as u64));
}
