// Parts follow Android (Apache-2.0), see NOTICE
//! The keyboard: the names of the keys, what they write, and what a key stands for when nobody wanted it.
//! There is one layout, the one that Android has for its virtual keyboard.
use super::os::pc;
use crate::heap::*;
use crate::vm::*;

const SHIFT: i32 = 1;
const ALT: i32 = 2;
const CTRL: i32 = 0x1000;
const META: i32 = 0x10000;
const CAPS: i32 = 0x100000;
const NUM: i32 = 0x200000;

/// While `held` is down, a key writes `c`, and stands for the key `other` if nobody took it.
struct Does { held: i32, c: u16, other: i32 }

/// The sign on a key and what it does. Of the rules, the first that fits counts.
fn does(k: i32) -> Option<(u16, Vec<Does>)> {
    let w = |held: i32, c: char| Does { held, c: c as u16, other: 0 };
    let f = |held: i32, other: i32| Does { held, c: 0, other };
    let one = |a: char| (a as u16, vec![w(0, a)]);
    let two = |a: char, b: char| (a as u16, vec![w(SHIFT, b), w(0, a)]);
    Some(match k {
        7..=16 => { let mut r = two((b'0' + (k - 7) as u8) as char, b")!@#$%^&*("[k as usize - 7] as char); if k == 13 { r.1.insert(0, w(ALT | SHIFT, '\u{302}')); } r }
        29..=54 => {
            let c = (b'a' + (k - 29) as u8) as char;
            let u = c.to_ascii_uppercase();
            let mut v = vec![w(CAPS, u), w(SHIFT, u), w(0, c)];
            if let Some(x) = match c { 'c' => Some('ç'), 'e' => Some('\u{301}'), 'i' => Some('\u{302}'), 'n' => Some('\u{303}'), 's' => Some('ß'), 'u' => Some('\u{308}'), _ => None } { v.insert(0, w(ALT, x)); }
            if c == 'c' { v.insert(0, w(ALT | SHIFT, 'Ç')); }
            (u as u16, v)
        }
        17 | 155 => one('*'), 18 => one('#'), 77 => one('@'), 81 | 157 => one('+'), 154 => one('/'), 156 => one('-'), 159 => one(','), 161 => one('='), 162 => one('('), 163 => one(')'), 61 => one('\t'), 66 => one('\n'),
        55 => two(',', '<'), 56 => two('.', '>'), 69 => two('-', '_'), 70 => two('=', '+'), 71 => two('[', '{'), 72 => two(']', '}'), 73 => two('\\', '|'), 74 => two(';', ':'), 75 => two('\'', '"'), 76 => two('/', '?'),
        62 => (32, vec![f(CTRL, 204), f(META, 84), f(ALT, 84), w(0, ' ')]),
        67 => (0, vec![f(CTRL | ALT, 4)]),
        68 => { let mut r = two('`', '~'); r.1.insert(0, w(ALT, '\u{300}')); r.1.insert(0, w(ALT | SHIFT, '\u{303}')); r }
        111 => (0, vec![f(CTRL, 82), f(META, 3), f(ALT, 3), f(0, 0)]),
        144..=153 => { let i = (k - 144) as usize; let c = (b'0' + i as u8) as char; (c as u16, vec![w(NUM, c), f(0, [124, 123, 20, 93, 21, 23, 22, 122, 19, 92][i])]) }
        158 => (b'.' as u16, vec![w(NUM, '.'), f(0, 112)]),
        160 => (10, vec![f(META, 66), f(ALT, 66), f(CTRL, 66), Does { held: 0, c: 10, other: 66 }]),
        96 | 98 | 99 | 101 | 106..=108 | 188..=203 => (0, vec![f(0, 23)]),
        97 | 100 => (0, vec![f(0, 4)]),
        102..=105 => (0, vec![f(0, 0)]),
        109 | 110 => (0, vec![f(0, 82)]),
        _ => return None,
    })
}
/// Is `now` what a rule for `held` asks for? Of ctrl, alt and meta it has to be exactly those.
fn fits(now: i32, held: i32) -> bool {
    if now & held != held { return false; }
    let mut more = now & !held & (0x7000 | 0x32 | 0x70000);
    for (any, sides) in [(CTRL, 0x6000), (ALT, 0x30), (META, 0x60000)] { if held & any != 0 { more &= !sides; } else if held & sides != 0 { more &= !any; } }
    more == 0
}
fn rule(k: i32, now: i32) -> Option<Does> { does(k)?.1.into_iter().find(|d| fits(now, d.held)) }
/// The number or sign that the keypad of a telephone would have here
fn number(k: i32) -> u16 {
    let (mut digit, mut sign) = (0, 0);
    for d in does(k).map_or(vec![], |d| d.1) {
        if (48..58).contains(&d.c) { digit = d.c; } else if d.c < 128 && b"()#*-+,.':;/".contains(&(d.c as u8)) { sign = d.c; }
    }
    if digit != 0 { digit } else { sign }
}
/// The first key that writes a character, and what is held for it
fn find(c: u16) -> Option<(i32, i32)> { if c == 0 { return None; } (7..=203).find_map(|k| Some((k, does(k)?.1.iter().rev().find(|d| d.c == c)?.held))) }
/// The strokes that write a text: up or down, the key, and what is held at that moment
fn strokes(s: &[u16]) -> Option<Vec<i32>> {
    let mut v = vec![];
    let with = [(SHIFT, 59, 0x41), (ALT, 57, 0x12)];
    for c in s {
        let (k, held) = find(*c)?;
        let mut now = 0;
        for (m, key, bits) in with { if held & m != 0 { now |= bits; v.extend([0, key, now]); } }
        v.extend([0, k, now, 1, k, now]);
        for (m, key, bits) in with.into_iter().rev() { if held & m != 0 { now &= !bits; v.extend([1, key, now]); } }
    }
    Some(v)
}

/// The names of the keys are those in the class of key events, there is no second list.
fn named(vm: &mut Vm, mut f: impl FnMut(&str, i32) -> bool) -> Result<(), Trap> {
    let c = vm.boot("Landroid/view/KeyEvent;");
    let t = vm.t();
    vm.ensure_init(t, c)?;
    let k = vm.cls(c);
    for i in vm.fields_of(c).into_iter().take(k.nsf as usize) {
        if i.ty() != b'I' { continue; }
        let Some(n) = std::str::from_utf8(vm.fname(i)).ok().and_then(|n| n.strip_prefix("KEYCODE_")) else { continue };
        if f(n, vm.static_get(i) as i32) { break; }
    }
    Ok(())
}

pub fn register(n: &mut Nats) {
    n.class("Landroid/view/KeyEvent;");
    n.n("nativeKeyCodeToString", |vm, a| { let mut s = String::new(); named(vm, |n, k| { if k == a.i(0) { s = n.into(); } !s.is_empty() })?; Ok(if s.is_empty() { 0 } else { vm.str_new(&s) as u64 }) });
    n.n("nativeKeyCodeFromString", |vm, a| { let s = vm.str_get(a.r(0)); let mut r = 0; named(vm, |n, k| { if n == s { r = k; } r != 0 })?; Ok(r as u32 as u64) });
    n.n("nativeNextId", |vm, _| { vm.ext.fw.seq += 1; Ok(vm.ext.fw.seq as u64) });
    // the number of a map is two more than that of its device
    n.class("Landroid/view/KeyCharacterMap;");
    n.n("nativeDispose", |_, _| Ok(0));
    n.n("nativeWriteToParcel", |vm, a| { let p = pc(vm.get_field(a.r(2), "mNativePtr") as i64); for v in [a.j(0) as i32 - 2, 4, 0, 0, 0] { p.put(&v.to_le_bytes()); } Ok(0) });
    n.n("nativeReadFromParcel", |vm, a| { let p = pc(vm.get_field(a.r(0), "mNativePtr") as i64); let d = p.i32(); for _ in 0..4 { p.i32(); } Ok((d + 2).max(1) as u64) });
    n.n("nativeGetKeyboardType", |_, _| Ok(4));
    n.n("nativeGetCharacter", |_, a| Ok(rule(a.i(2), a.i(3)).map_or(0, |d| d.c) as u64));
    n.n("nativeGetDisplayLabel", |_, a| Ok(does(a.i(2)).map_or(0, |d| d.0) as u64));
    n.n("nativeGetNumber", |_, a| Ok(number(a.i(2)) as u64));
    n.n("nativeGetMatch", |vm, a| {
        let mut r = 0;
        for d in does(a.i(2)).map_or(vec![], |d| d.1) {
            if d.c == 0 || !(0..vm.heap.len(a.r(3))).any(|i| vm.heap.r16(a.r(3), 8 + i * 2) as u16 == d.c) { continue; }
            r = d.c;
            if d.held & a.i(4) == d.held { break; }
        }
        Ok(r as u64)
    });
    n.n("nativeGetFallbackAction", |vm, a| match rule(a.i(2), a.i(3)) {
        Some(d) if d.other != 0 => { vm.set_field(a.r(4), "keyCode", d.other as u64); vm.set_field(a.r(4), "metaState", (a.i(3) & !d.held) as u32 as u64); Ok(1) }
        _ => Ok(0),
    });
    n.n("nativeGetEvents", |vm, a| {
        let s: Vec<u16> = (0..vm.heap.len(a.r(2))).map(|i| vm.heap.r16(a.r(2), 8 + i * 2) as u16).collect();
        let Some(v) = strokes(&s) else { return Ok(0) };
        let c = vm.boot("Ltinydroid/Wm;");
        let m = vm.method(c, "strokes", "([II)[Landroid/view/KeyEvent;");
        let v = vm.arr_ints(&v);
        Err(Trap::call(m, &[v, (a.j(0) as i32 - 2) as u32]))
    });
}

#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn keys() {
        let c = |k, now| rule(k, now).map_or(0, |d| d.c) as u8 as char;
        assert_eq!((c(29, 0), c(29, 0x41), c(29, CAPS), c(9, 0x41), c(29, 0x3000)), ('a', 'A', 'A', '@', '\0'));
        assert_eq!((rule(31, 0x12).unwrap().c, rule(31, 0x53).unwrap().c), (0xe7, 0xc7));
        assert_eq!((number(15), number(17), number(29), number(146), number(161)), (b'8' as u16, b'*' as u16, 0, b'2' as u16, 0));
        assert_eq!((rule(146, 0).unwrap().other, c(146, NUM), rule(111, 0x12).unwrap().other), (20, '2', 3));
        // a capital letter: shift goes down first and comes up last
        assert_eq!(strokes(&[b'a' as u16, b'B' as u16]).unwrap(), [0, 29, 0, 1, 29, 0, 0, 59, 0x41, 0, 30, 0x41, 1, 30, 0x41, 1, 59, 0]);
        assert!(strokes(&[0x4e2d]).is_none());
    }
}
