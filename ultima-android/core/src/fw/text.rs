// Parts follow Android (Apache-2.0), see NOTICE
//! Typefaces, measuring and line breaking.
use super::graphics::*;
use crate::gfx::breaks::*;
use crate::gfx::canvas::Op;
use crate::gfx::font::*;
use crate::gfx::forms::{language, LANGUAGES};
use crate::gfx::geom::*;
use crate::gfx::paint::*;
use crate::gfx::words::{which, Words, FILES};
use crate::heap::*;
use crate::vm::*;
use std::rc::Rc;

fn face(h: i64) -> Rc<Face> { unsafe { &*(h as usize as *const Rc<Face>) }.clone() }
/// The face a paint draws with; falls back to the default family.
pub fn face_of(vm: &mut Vm, p: &Paint) -> Rc<Face> {
    if let Some(f) = &p.face { return f.clone(); }
    if let Some(f) = &vm.ext.fw.face { return f.clone(); }
    let fonts: Vec<Rc<Font>> = ["/system/fonts/Roboto-Regular.ttf"].iter().filter_map(|p| open(vm, p, 0, None, None)).collect();
    let f = Rc::new(Face { fams: if fonts.is_empty() { vec![] } else { vec![Rc::new(Family { fonts })] }, weight: 400, italic: false });
    vm.ext.fw.face = Some(f.clone());
    f
}
/// Open a font once; every typeface shares the mapping.
pub fn open(vm: &mut Vm, path: &str, ttc: usize, w: Option<u16>, it: Option<bool>) -> Option<Rc<Font>> {
    let d = vm.ext.files.map_file(path)?;
    font(vm, d, ttc, path, w, it)
}
fn font(vm: &mut Vm, d: &'static [u8], ttc: usize, path: &str, w: Option<u16>, it: Option<bool>) -> Option<Rc<Font>> {
    let key = (d.as_ptr() as usize, ttc);
    if let Some((_, f)) = vm.ext.fw.fonts.iter().find(|x| x.0 == key && w.map_or(true, |w| w == x.1.weight) && it.map_or(true, |i| i == x.1.italic)) { return Some(f.clone()); }
    vm.ext.fw.font_id += 1;
    let mut f = Font::open(d, ttc, path, vm.ext.fw.font_id)?;
    if let Some(w) = w { f.weight = w; }
    if let Some(i) = it { f.italic = i; }
    let f = Rc::new(f);
    vm.ext.fw.fonts.push((key, f.clone()));
    Some(f)
}
/// Axis values of a font under construction.
type Axes = Vec<(u32, f32)>;
/// The font at other axis values, or as it is if it has no axes.
fn varied(vm: &mut Vm, f: Rc<Font>, axes: &Axes) -> Rc<Font> {
    if axes.is_empty() { return f; }
    vm.ext.fw.font_id += 1;
    match f.vary(axes, vm.ext.fw.font_id) {
        Some(mut g) => { if !axes.iter().any(|a| a.0 == u32::from_be_bytes(*b"wght")) { g.weight = f.weight; } g.italic = f.italic; Rc::new(g) }
        None => f,
    }
}
/// Fonts of this computer under the names that Android 11 has for them: script, file, language. The image does not have them, but toolkits that draw their text themselves
/// (Qt, Godot, Skia) look into /system/fonts and fonts.xml.
pub const LENT: &[(&str, &str, &str)] = &[
    ("arabic", "NotoNaskhArabic-Regular.ttf", "und-Arab"), ("ethiopic", "NotoSansEthiopic-Regular.ttf", "und-Ethi"), ("hebrew", "NotoSansHebrew-Regular.ttf", "und-Hebr"), ("thai", "NotoSansThai-Regular.ttf", "und-Thai"),
    ("devanagari", "NotoSansDevanagari-Regular.otf", "und-Deva"), ("gujarati", "NotoSansGujarati-Regular.ttf", "und-Gujr"), ("gurmukhi", "NotoSansGurmukhi-Regular.ttf", "und-Guru"), ("tamil", "NotoSansTamil-Regular.otf", "und-Taml"),
    ("malayalam", "NotoSansMalayalam-Regular.otf", "und-Mlym"), ("bengali", "NotoSansBengali-Regular.otf", "und-Beng"), ("telugu", "NotoSansTelugu-Regular.ttf", "und-Telu"), ("kannada", "NotoSansKannada-Regular.ttf", "und-Knda"),
    ("oriya", "NotoSansOriya-Regular.ttf", "und-Orya"), ("sinhala", "NotoSansSinhala-Regular.otf", "und-Sinh"), ("khmer", "NotoSansKhmer-VF.ttf", "und-Khmr"), ("lao", "NotoSansLao-Regular.ttf", "und-Laoo"), ("myanmar", "NotoSansMyanmar-Regular.otf", "und-Mymr"),
    ("han", "NotoSansCJK-Regular.ttc", "zh-Hans"), ("hant", "NotoSansCJKtc-Regular.otf", "zh-Hant"), ("kana", "NotoSansCJKjp-Regular.otf", "ja"), ("hangul", "NotoSansCJKkr-Regular.otf", "ko"), ("emoji", "NotoColorEmoji.ttf", "und-Zsye"),
];
/// Those of them that are there: file, which font of it, language. Traditional Chinese, Japanese and Korean may lie in the file for Chinese.
pub fn lent(vm: &mut Vm) -> Vec<(&'static str, usize, &'static str)> {
    let han = vm.host.font("han").map(|f| f.0.as_ptr());
    LENT.iter().filter_map(|(s, n, l)| { let (d, i) = vm.host.font(s)?; Some((if Some(d.as_ptr()) == han { "NotoSansCJK-Regular.ttc" } else { *n }, i, *l)) }).collect()
}
pub const XML: &str = "/system/etc/fonts.xml";
/// The list of all fonts for native code. The platform's own code reads the one of the image and asks for the others when a text needs them.
pub fn xml(vm: &mut Vm) -> Option<Vec<u8>> {
    let s = String::from_utf8(vm.ext.files.slurp(XML)?).ok()?;
    let more: String = lent(vm).iter().map(|(n, i, l)| format!("    <family lang=\"{l}\">\n        <font weight=\"400\" style=\"normal\"{}>{n}</font>\n    </family>\n", if *i > 0 { format!(" index=\"{i}\"") } else { String::new() })).collect();
    Some(s.replace("</familyset>", &(more + "</familyset>")).into_bytes())
}
type Span = std::ops::Range<usize>;
/// What a caller of Paint and Canvas says about the direction
fn way(flags: i32) -> Way { match flags { 0 => Way::Look(Base::Left), 1 => Way::Look(Base::Right), 3 => Way::Look(Base::Ask(true)), 4 => Way::One(false), 5 => Way::One(true), _ => Way::Look(Base::Ask(false)) } }
pub fn shape(vm: &mut Vm, t: &[u16], p: &Paint, adv: Option<&mut Vec<f32>>) -> Run { shape_as(vm, t, 0..t.len(), p, adv, way(2)) }
/// `r`: the part of the text that is wanted; the rest is there for letters that join
fn shape_as(vm: &mut Vm, t: &[u16], r: Span, p: &Paint, adv: Option<&mut Vec<f32>>, way: Way) -> Run {
    if p.hyphen != (0, 0) && !r.is_empty() { return hyphened(vm, &t[r], p, adv, way); }
    let f = face_of(vm, p);
    if vm.ext.fw.shaper.load.is_none() {
        let v = vm as *mut Vm;
        vm.ext.fw.shaper.load = Some(Box::new(move |p, script| unsafe {
            let vm = &mut *v;
            // (under the name that Android has for it, too, but then nobody says which font of a collection it is)
            if !script.is_empty() { if let Some((d, i)) = vm.host.font(script) { return font(vm, d, i, script, None, None); } }
            if p.is_empty() { None } else { open(vm, p, 0, None, None) }
        }));
    }
    let s = &mut vm.ext.fw.shaper as *mut Shaper;
    unsafe { (*s).shape(t, r, p, &f, adv, way) }
}
fn written(vm: &mut Vm, p: &Paint, e: (u8, u8)) -> (&'static [u16], &'static [u16], bool) {
    let f = face_of(vm, p);
    crate::gfx::hyphen::written(crate::gfx::hyphen::Edit { end: e.1, start: e.0 }, &|c| f.fams.first().is_some_and(|m| m.pick(f.weight, f.italic).0.glyph(c) != 0))
}
fn hyphen(vm: &mut Vm, p: &Paint) -> f32 { let s = written(vm, p, (0, 2)).1; shape(vm, s, p, None).width }
/// A line that begins or ends in the middle of a word: what is written there has its width added to that of the letter beside it.
fn hyphened(vm: &mut Vm, t: &[u16], p: &Paint, adv: Option<&mut Vec<f32>>, way: Way) -> Run {
    let (a, b, instead) = written(vm, p, p.hyphen);
    let keep = if instead { t.len() - if t.len() > 1 && t[t.len() - 1] & 0xfc00 == 0xdc00 { 2 } else { 1 } } else { t.len() };
    let s = [a, &t[..keep], b].concat();
    let mut q = p.clone();
    q.hyphen = (0, 0);
    let mut v = vec![];
    let r = shape_as(vm, &s, 0..s.len(), &q, Some(&mut v), way);
    if let Some(o) = adv {
        o.clear();
        o.extend_from_slice(&v[a.len()..a.len() + keep]);
        o.resize(t.len(), 0.);
        o[0] += v[..a.len()].iter().sum::<f32>();
        let last = if instead { keep } else { (0..t.len()).rev().find(|k| o[*k] != 0.).unwrap_or(t.len() - 1) };
        o[last] += v[a.len() + keep..].iter().sum::<f32>();
    }
    r
}
fn chars(vm: &Vm, r: Ref) -> &'static [u16] { let n = vm.heap.len(r); unsafe { std::slice::from_raw_parts(vm.heap.ptr(r).add(8) as *const u16, n as usize) } }
/// (ascent, descent, top, bottom, leading) in pixels.
fn metrics(vm: &mut Vm, p: &Paint) -> (f32, f32, f32, f32, f32) {
    if p.tall { let e = p.size / 2048.; return (-1900. * e, 500. * e, -2500. * e, 1000. * e, 0.); }
    let f = face_of(vm, p);
    match f.fams.first() { Some(fm) => { let f = fm.pick(f.weight, f.italic).0; let s = p.size; (f.asc * s, f.desc * s, f.top.min(f.asc) * s, f.bottom.max(f.desc) * s, f.gap * s) } None => (-p.size, p.size * 0.25, -p.size, p.size * 0.25, 0.) }
}
fn inked(r: &Run, p: &Paint) -> Rect {
    let mut b = Rect::new(0., 0., 0., 0.);
    for g in &r.gs { let mut o = r.fonts[g.f()].0.outline(g.g); if o.p.is_empty() { continue; } o.transform(&Matrix::translate(g.x, g.y() * p.size).mul(&Matrix::scale(p.size * p.sx, p.size))); b = b.union(&o.bounds()); }
    b
}
fn bounds(r: &Run, p: &Paint) -> IRect { let b = inked(r, p); if b.empty() { IRect::default() } else { IRect::of(&b) } }
fn draw(vm: &mut Vm, c: i64, t: &[u16], part: Span, mut x: f32, y: f32, ph: i64, way: Way) {
    if part.is_empty() { return; }
    let p = snap(ph);
    let r = shape_as(vm, t, part, &p, None, way);
    match p.align { 1 => x -= r.width / 2., 2 => x -= r.width, _ => {} }
    if r.gs.is_empty() && p.flags & (F_UNDER | F_STRIKE) == 0 { return; }
    cv(c).emit(Op::Text(Rc::new(r), x, y, p));
}
fn on_path(vm: &mut Vm, c: i64, t: &[u16], pth: i64, h: f32, v: f32, ph: i64, flags: i32) {
    let p = snap(ph);
    let ms = path(pth).measure(false);
    let r = shape_as(vm, t, 0..t.len(), &p, None, way(flags));
    let Some(m) = ms.first() else { return };
    let mut x0 = h;
    match p.align { 1 => x0 += (m.total() - r.width) / 2., 2 => x0 += m.total() - r.width, _ => {} }
    let mut out = Path::default();
    for g in &r.gs {
        let f = &r.fonts[g.f()].0;
        let half = f.advance(g.g) * p.size * p.sx / 2.;
        let at = x0 + g.x + half;
        if at < 0. || at > m.total() { continue; }
        let (q, d) = m.at(at);
        out.add(&f.outline(g.g), &Matrix([d.0, -d.1, q.0, d.1, d.0, q.1, 0., 0., 1.]).mul(&Matrix::translate(-half, v + g.y() * p.size)).mul(&Matrix::scale(p.size * p.sx, p.size)));
    }
    cv(c).emit(Op::Path(Rc::new(out), p));
}
fn text_ops(n: &mut Nats, cls: &'static str) {
    n.class(cls);
    n.n("nDrawText(JLjava/lang/String;IIFFIJ)V", |vm, a| { let s = vm.str_to16(a.r(2)); let t = &s[a.u(3) as usize..a.u(4) as usize]; draw(vm, a.j(0), t, 0..t.len(), a.f(5), a.f(6), a.j(8), way(a.i(7))); Ok(0) });
    n.n("nDrawText(J[CIIFFIJ)V", |vm, a| { let s = chars(vm, a.r(2)); let o = a.u(3) as usize; draw(vm, a.j(0), &s[o..o + a.u(4) as usize], 0..a.u(4) as usize, a.f(5), a.f(6), a.j(8), way(a.i(7))); Ok(0) });
    n.n("nDrawTextRun(JLjava/lang/String;IIIIFFZJ)V", |vm, a| { let s = vm.str_to16(a.r(2)); let c = a.u(5) as usize; draw(vm, a.j(0), &s[c..a.u(6) as usize], a.u(3) as usize - c..a.u(4) as usize - c, a.f(7), a.f(8), a.j(10), Way::One(a.z(9))); Ok(0) });
    n.n("nDrawTextRun(J[CIIIIFFZJJ)V", |vm, a| { let s = chars(vm, a.r(2)); let o = a.u(3) as usize; let c = a.u(5) as usize; draw(vm, a.j(0), &s[c..c + a.u(6) as usize], o - c..o - c + a.u(4) as usize, a.f(7), a.f(8), a.j(10), Way::One(a.z(9))); Ok(0) });
    n.n("nDrawTextOnPath(JLjava/lang/String;JFFIJ)V", |vm, a| { let s = vm.str_to16(a.r(2)); on_path(vm, a.j(0), &s, a.j(3), a.f(5), a.f(6), a.j(8), a.i(7)); Ok(0) });
    n.n("nDrawTextOnPath(J[CIIJFFIJ)V", |vm, a| { let s = chars(vm, a.r(2)); let o = a.u(3) as usize; on_path(vm, a.j(0), &s[o..o + a.u(4) as usize], a.j(5), a.f(7), a.f(8), a.j(10), a.i(9)); Ok(0) });
}

/// A part of a measured text: one paint, something else that has a width (None), or letters that came from another font
struct Mp { from: u32, to: u32, asc: f32, desc: f32, paint: Option<Rc<Paint>>, rtl: bool, other: bool }
/// How wide every unit of a text is
struct Mt { adv: Vec<f32>, parts: Vec<Mp> }
struct Mb { runs: Vec<(Option<Rc<Paint>>, u32, u32, f32, bool)> }
struct Lines { v: Vec<(u32, f32, f32, f32, u32)> }
struct Lb { indents: Vec<i32>, plan: i32, full: i32, just: bool }

/// Features of a font by their names, as in "tnum, 'liga' off, -kern, ss01=1"
fn features(s: &str) -> Vec<([u8; 4], u32)> {
    s.split(',').filter_map(|x| {
        let x = x.trim();
        let (off, x) = match x.strip_prefix('-') { Some(x) => (true, x), None => (false, x.strip_prefix('+').unwrap_or(x)) };
        let q = x.starts_with(['\'', '"']) as usize;
        let tag: [u8; 4] = x.as_bytes().get(q..q + 4)?.try_into().ok()?;
        let v = x[q..].get(4 + q..)?.trim_start_matches([' ', '=']);
        Some((tag, match v { "" => !off as u32, "on" => 1, "off" => 0, v => v.parse().ok()? }))
    }).collect()
}
/// Its words may be cut in the middle.
const ENGLISH: u8 = 8;
/// Where lines end depends on the language and on how strict somebody wants to be: 1 for Chinese and Japanese, plus 2 for normal and 4 for loose rules
fn rules_for(tags: &str) -> u8 {
    let t = tags.split(',').next().unwrap_or("").to_ascii_lowercase();
    let l = t.split('-').next().unwrap_or("");
    (l == "ja" || l == "zh") as u8 | if l == "en" { ENGLISH } else { 0 } | if t.contains("-lb-normal") { 2 } else if t.contains("-lb-loose") { 4 } else { 0 }
}
fn rules(vm: &mut Vm, k: u8) -> Option<Rules> {
    let at = k.min(6) as usize;
    if let Some(r) = vm.ext.fw.cuts[at] { return r; }
    let name = ["line", "line_cj", "line_normal", "line_normal_cj", "line_loose", "line_loose_cj", "char"][at];
    let r = crate::natives::bundle::icu(vm).and_then(|d| crate::natives::bundle::item(d, &format!("brkitr/{name}.brk"))).and_then(Rules::open);
    vm.ext.fw.cuts[at] = Some(r);
    r
}
/// The dictionaries that a text needs, if there are any
fn books(vm: &mut Vm, t: &[u16]) -> Books {
    let mut b: Books = Default::default();
    for c in t { if *c < 0xe01 { continue; } if let Some(k) = which(*c).filter(|k| b[*k].is_none()) { b[k] = crate::natives::bundle::data(vm).and_then(|d| d.item(&format!("brkitr/{}.dict", FILES[k]))).and_then(Words::open); if b[k].is_none() { return b; } } }
    b
}
fn clusters(vm: &mut Vm) -> Option<Clusters> { if vm.ext.fw.clusters.is_none() { vm.ext.fw.clusters = rules(vm, 6).map(Clusters::new); } vm.ext.fw.clusters }

pub fn register(n: &mut Nats) {
    text_ops(n, "Landroid/graphics/BaseCanvas;");
    text_ops(n, "Landroid/graphics/BaseRecordingCanvas;");
    n.class("Landroid/graphics/Paint;");
    macro_rules! fl { ($g:expr, $s:expr, $f:ident) => { n.n($g, |_, a| Ok(pt(a.j(0)).p.$f.to_bits() as u64)); n.n($s, |_, a| { setp(a.j(0)).$f = a.f(2); Ok(0) }); } }
    // what is less than nothing changes nothing
    n.n("nGetTextSize", |_, a| Ok(pt(a.j(0)).p.size.to_bits() as u64)); n.n("nSetTextSize", |_, a| { if a.f(2) >= 0. { setp(a.j(0)).size = a.f(2); } Ok(0) });
    fl!("nGetTextScaleX", "nSetTextScaleX", sx); fl!("nGetTextSkewX", "nSetTextSkewX", skew); fl!("nGetLetterSpacing", "nSetLetterSpacing", letter); fl!("nGetWordSpacing", "nSetWordSpacing", word);
    n.n("nGetTextAlign", |_, a| Ok(pt(a.j(0)).p.align as u64));
    n.n("nSetTextAlign", |_, a| { setp(a.j(0)).align = a.i(2) as u8; Ok(0) });
    n.n("nSetTypeface", |_, a| { setp(a.j(0)).face = if a.j(2) == 0 { None } else { Some(face(a.j(2))) }; Ok(0) });
    n.n("nSetTextLocales", |vm, a| { let s = vm.str_get(a.r(2)); let k = (rules_for(&s), language(s.split(',').next().unwrap_or(""))); { let p = setp(a.j(0)); (p.rules, p.lang) = k; } Ok(k.0 as u64 | (k.1 as u64) << 8) });
    n.n("nSetTextLocalesByMinikinLocaleListId", |_, a| { let p = setp(a.j(0)); (p.rules, p.lang) = (a.u(2) as u8, ((a.u(2) >> 8) as usize % LANGUAGES.len()) as u8); Ok(0) });
    n.n("nSetElegantTextHeight", |_, a| { setp(a.j(0)).tall = a.z(2); Ok(0) });
    n.n("nIsElegantTextHeight", |_, a| Ok(pt(a.j(0)).p.tall as u64));
    n.n("nSetHinting", |_, a| { setp(a.j(0)).loose = a.i(2) == 0; Ok(0) });
    n.n("nGetHinting", |_, a| Ok(!pt(a.j(0)).p.loose as u64));
    n.n("nSetFontFeatureSettings", |vm, a| { let v = if a.r(2) == 0 { vec![] } else { features(&vm.str_get(a.r(2))) }; setp(a.j(0)).features = if v.is_empty() { None } else { Some(Rc::new(v)) }; Ok(0) });
    n.n("nSetStartHyphenEdit", |_, a| { setp(a.j(0)).hyphen.0 = a.u(2) as u8; Ok(0) });
    n.n("nSetEndHyphenEdit", |_, a| { setp(a.j(0)).hyphen.1 = a.u(2) as u8; Ok(0) });
    n.n("nGetStartHyphenEdit", |_, a| Ok(pt(a.j(0)).p.hyphen.0 as u64));
    n.n("nGetEndHyphenEdit", |_, a| Ok(pt(a.j(0)).p.hyphen.1 as u64));
    n.n("nAscent", |vm, a| Ok(metrics(vm, &pt(a.j(0)).p).0.to_bits() as u64));
    n.n("nDescent", |vm, a| Ok(metrics(vm, &pt(a.j(0)).p).1.to_bits() as u64));
    n.n("nGetFontMetrics", |vm, a| { let m = metrics(vm, &pt(a.j(0)).p); if a.r(2) != 0 { for (k, v) in [("top", m.2), ("ascent", m.0), ("descent", m.1), ("bottom", m.3), ("leading", m.4)] { vm.set_field(a.r(2), k, v.to_bits() as u64); } } Ok((m.1 - m.0 + m.4).to_bits() as u64) });
    n.n("nGetFontMetricsInt", |vm, a| {
        let m = metrics(vm, &pt(a.j(0)).p);
        let r = |v: f32| (v + 0.5).floor() as i32;
        let v = (m.2.floor() as i32, r(m.0), r(m.1), m.3.ceil() as i32, r(m.4));
        if a.r(2) != 0 { for (k, v) in [("top", v.0), ("ascent", v.1), ("descent", v.2), ("bottom", v.3), ("leading", v.4)] { vm.set_field(a.r(2), k, v as u32 as u64); } }
        Ok((v.2 - v.1 + v.4) as u32 as u64)
    });
    fn und(vm: &mut Vm, a: A) -> (f32, f32, f32) { let p = &pt(a.j(0)).p; let f = face_of(vm, p); let u = f.fams.first().map_or((0.1, 0.05), |x| x.pick(400, false).0.underline()); (u.0 * p.size, u.1.max(0.05) * p.size, p.size) }
    n.n("nGetUnderlinePosition", |vm, a| Ok(und(vm, a).0.to_bits() as u64));
    n.n("nGetUnderlineThickness", |vm, a| Ok(und(vm, a).1.to_bits() as u64));
    n.n("nGetStrikeThruPosition", |vm, a| Ok((-0.28 * und(vm, a).2).to_bits() as u64));
    n.n("nGetStrikeThruThickness", |vm, a| Ok((0.05 * und(vm, a).2).to_bits() as u64));
    n.n("nGetStringBounds", |vm, a| { let s = vm.str_to16(a.r(2)); let p = &pt(a.j(0)).p; let r = shape_as(vm, &s[a.u(3) as usize..a.u(4) as usize], 0..(a.u(4) - a.u(3)) as usize, p, None, way(a.i(5))); let b = bounds(&r, p); set_recti(vm, a.r(6), &b); Ok(0) });
    n.n("nGetCharArrayBounds", |vm, a| { let s = chars(vm, a.r(2)); let p = &pt(a.j(0)).p; let o = a.u(3) as usize; let r = shape_as(vm, &s[o..o + a.u(4) as usize], 0..a.u(4) as usize, p, None, way(a.i(5))); let b = bounds(&r, p); set_recti(vm, a.r(6), &b); Ok(0) });
    fn advances(vm: &mut Vm, p: i64, t: &[u16], part: Span, flags: i32, out: Ref, oi: u32) -> NRes {
        let mut v = Vec::new();
        let r = shape_as(vm, t, part, &pt(p).p, if out != 0 { Some(&mut v) } else { None }, way(flags));
        if out != 0 { for (i, x) in v.iter().enumerate() { vm.heap.w32(out, 8 + (oi + i as u32) * 4, x.to_bits()); } }
        Ok(r.width.to_bits() as u64)
    }
    n.n("nGetTextAdvances(JLjava/lang/String;IIIII[FI)F", |vm, a| { let s = vm.str_to16(a.r(2)); let c = a.u(5) as usize; advances(vm, a.j(0), &s[c..a.u(6) as usize], a.u(3) as usize - c..a.u(4) as usize - c, a.i(7), a.r(8), a.u(9)) });
    n.n("nGetTextAdvances(J[CIIIII[FI)F", |vm, a| { let s = chars(vm, a.r(2)); let o = a.u(3) as usize; let c = a.u(5) as usize; advances(vm, a.j(0), &s[c..c + a.u(6) as usize], o - c..o - c + a.u(4) as usize, a.i(7), a.r(8), a.u(9)) });
    fn brk(vm: &mut Vm, p: i64, t: &[u16], fwd: bool, max: f32, flags: i32, out: Ref) -> NRes {
        let mut v = Vec::new();
        shape_as(vm, t, 0..t.len(), &pt(p).p, Some(&mut v), way(flags));
        let (mut w, mut k) = (0f32, 0);
        let n = t.len();
        // from behind, a letter is only there with all that belongs to it
        for j in 0..n { let i = if fwd { j } else { n - 1 - j }; if w + v[i] > max { break; } w += v[i]; if fwd || v[i] != 0. { k = j + 1; } }
        if out != 0 && vm.heap.len(out) > 0 { vm.heap.w32(out, 8, w.to_bits()); }
        Ok(k as u64)
    }
    n.n("nBreakText(JLjava/lang/String;ZFI[F)I", |vm, a| { let s = vm.str_to16(a.r(2)); brk(vm, a.j(0), &s, a.z(3), a.f(4), a.i(5), a.r(6)) });
    n.n("nBreakText(J[CIIFI[F)I", |vm, a| { let s = chars(vm, a.r(2)); let (i, c) = (a.u(3) as usize, a.i(4)); let k = c.unsigned_abs() as usize; brk(vm, a.j(0), &s[i..i + k], c >= 0, a.f(5), a.i(6), a.r(7)) });
    n.n("nGetRunAdvance", |vm, a| {
        // paint, text, start, end, ctxStart, ctxEnd, isRtl, offset
        let s = chars(vm, a.r(2));
        let (b, e, c, o) = (a.u(3) as usize, a.u(4) as usize, a.u(5) as usize, a.u(8) as usize);
        let mut v = Vec::new();
        let r = shape_as(vm, &s[c..a.u(6) as usize], b - c..e - c, &pt(a.j(0)).p, Some(&mut v), Way::One(a.z(7)));
        if o >= e { return Ok(r.width.to_bits() as u64); }
        Ok(match clusters(vm) { Some(k) => k.caret(s, &v, b, e, o.max(b)), None => v[..o.max(b) - b].iter().sum::<f32>() }.to_bits() as u64)
    });
    n.n("nGetOffsetForAdvance", |vm, a| {
        let s = chars(vm, a.r(2));
        let (b, e, c, want) = (a.u(3) as usize, a.u(4) as usize, a.u(5) as usize, a.f(8));
        let mut v = Vec::new();
        shape_as(vm, &s[c..a.u(6) as usize], b - c..e - c, &pt(a.j(0)).p, Some(&mut v), Way::One(a.z(7)));
        if let Some(k) = clusters(vm) { return Ok(k.nearest(s, &v, b, e, want) as u64); }
        let mut w = 0.;
        for (i, x) in v.iter().enumerate() { if want < w + x / 2. { return Ok((b + i) as u64); } w += x; }
        Ok(e as u64)
    });
    /// `s` and `e`: the text around the caret; what the font makes one glyph of stays one
    fn cursor(vm: &mut Vm, p: i64, t: &[u16], s: usize, e: usize, rtl: bool, off: i32, op: i32) -> NRes {
        let mut v = Vec::new();
        shape_as(vm, t, s..e, &pt(p).p, Some(&mut v), Way::One(rtl));
        Ok(match clusters(vm) { Some(k) => k.cursor(t, Some(&v), s, e, off as usize, op), None => off } as u32 as u64)
    }
    // instance methods: `this` comes first
    n.n("nGetTextRunCursor(JLjava/lang/String;IIIII)I", |vm, a| { let s = vm.str_to16(a.r(3)); cursor(vm, a.j(1), &s, a.u(4) as usize, a.u(5) as usize, a.i(6) == 1, a.i(7), a.i(8)) });
    n.n("nGetTextRunCursor(J[CIIIII)I", |vm, a| { let s = chars(vm, a.r(3)); cursor(vm, a.j(1), s, a.u(4) as usize, (a.i(4) + a.i(5)) as usize, a.i(6) == 1, a.i(7), a.i(8)) });
    n.n("nHasGlyph", |vm, a| { let s = vm.str_to16(a.r(3)); if s[..] == [32] || s[..] == [0xa0] { return Ok(1); } let r = shape(vm, &s, &pt(a.j(0)).p, None); Ok((r.gs.len() == 1 && r.gs[0].g != 0) as u64) });
    fn tpath(vm: &mut Vm, p: i64, flags: i32, t: &[u16], x: f32, y: f32, out: i64) { let q = pt(p).p.clone(); let r = shape_as(vm, t, 0..t.len(), &q, None, way(flags)); let x = match q.align { 1 => x - r.width / 2., 2 => x - r.width, _ => x }; let mut o = Path::default(); for g in &r.gs { o.add(&r.fonts[g.f()].0.outline(g.g), &Matrix::translate(x + g.x, y + g.y() * q.size).mul(&Matrix([q.size * q.sx, q.skew * -q.size, 0., 0., q.size, 0., 0., 0., 1.]))); } *path(out) = o; }
    n.n("nGetTextPath(JILjava/lang/String;IIFFJ)V", |vm, a| { let s = vm.str_to16(a.r(3)); tpath(vm, a.j(0), a.i(2), &s[a.u(4) as usize..a.u(5) as usize], a.f(6), a.f(7), a.j(8)); Ok(0) });
    n.n("nGetTextPath(JI[CIIFFJ)V", |vm, a| { let s = chars(vm, a.r(3)); let o = a.u(4) as usize; tpath(vm, a.j(0), a.i(2), &s[o..o + a.u(5) as usize], a.f(6), a.f(7), a.j(8)); Ok(0) });
    n.n("nEqualsForTextMeasurement", |_, a| { let (x, y) = (&pt(a.j(0)).p, &pt(a.j(2)).p); Ok((x.size == y.size && x.sx == y.sx && x.skew == y.skew && x.letter == y.letter && x.word == y.word && x.rules == y.rules && x.lang == y.lang && x.tall == y.tall && x.loose == y.loose && x.features == y.features && x.flags & F_LINEAR == y.flags & F_LINEAR && x.flags & F_BOLD == y.flags & F_BOLD && match (&x.face, &y.face) { (Some(a), Some(b)) => Rc::ptr_eq(a, b), (None, None) => true, _ => false }) as u64) });

    // ---- typefaces ----
    n.class("Landroid/graphics/Typeface;");
    n.n("nativeCreateFromArray", |vm, a| {
        let mut fams: Vec<Rc<Family>> = (0..vm.heap.len(a.r(0))).map(|i| unsafe { &*(vm.heap.r64(a.r(0), 8 + i * 8) as usize as *const Rc<Family>) }.clone()).collect();
        fams.retain(|f| !f.fonts.is_empty());
        let (mut w, mut it) = (a.i(1), a.i(2));
        if let Some(f) = fams.first().map(|f| f.pick(400, false).0) { if w < 0 { w = f.weight as i32; } if it < 0 { it = f.italic as i32; } }
        Ok(crate::handle(Rc::new(Face { fams, weight: w.max(1) as u16, italic: it > 0 })))
    });
    fn sty(vm: &mut Vm, h: i64, f: impl Fn(&Face) -> (u16, bool)) -> u64 { let b = if h == 0 { let p = Paint::default(); face_of(vm, &p) } else { face(h) }; let (w, i) = f(&b); crate::handle(Rc::new(Face { fams: b.fams.clone(), weight: w, italic: i })) }
    n.n("nativeCreateFromTypeface", |vm, a| { let s = a.i(2); Ok(sty(vm, a.j(0), |b| (if s & 1 != 0 { if b.weight < 600 { 700 } else { 900 } } else if b.weight >= 600 { 400 } else { b.weight }, s & 2 != 0))) });
    n.n("nativeCreateFromTypefaceWithExactStyle", |vm, a| Ok(sty(vm, a.j(0), |_| (a.i(2) as u16, a.z(3)))));
    n.n("nativeCreateFromTypefaceWithVariation", |vm, a| {
        // the list is an ArrayList or what Arrays.asList returns
        let l = a.r(2);
        let c = vm.heap.class_of(l);
        let (arr, n) = if vm.find_field(c, b"elementData", None).is_some() { let e = vm.get_field(l, "elementData") as Ref; (e, vm.get_field(l, "size") as u32) } else if vm.find_field(c, b"a", None).is_some() { let e = vm.get_field(l, "a") as Ref; (e, vm.heap.len(e)) } else { (0, 0) };
        let ax: Axes = (0..n).map(|i| { let x = vm.heap.aget(arr, i); (vm.get_field(x, "mTag") as u32, f32::from_bits(vm.get_field(x, "mStyleValue") as u32)) }).collect();
        let b = if a.j(0) == 0 { let p = Paint::default(); face_of(vm, &p) } else { face(a.j(0)) };
        let mut weight = b.weight;
        if let Some(w) = ax.iter().find(|a| a.0 == u32::from_be_bytes(*b"wght")) { weight = w.1 as u16; }
        let fams = b.fams.iter().map(|f| Rc::new(Family { fonts: f.fonts.iter().map(|x| varied(vm, x.clone(), &ax)).collect() })).collect();
        Ok(crate::handle(Rc::new(Face { fams, weight, italic: b.italic })))
    });
    n.n("nativeCreateWeightAlias", |vm, a| Ok(sty(vm, a.j(0), |b| (a.i(2) as u16, b.italic))));
    n.n("nativeGetReleaseFunc", |_, _| Ok(crate::finalizer::<Rc<Face>>()));
    n.n("nativeGetStyle", |_, a| { let f = face(a.j(0)); Ok((f.weight >= 600) as u64 | (f.italic as u64) << 1) });
    n.n("nativeGetWeight", |_, a| Ok(face(a.j(0)).weight as u64));
    n.n("nativeGetSupportedAxes", |vm, a| {
        let mut v: Vec<i32> = face(a.j(0)).fams.iter().flat_map(|f| f.fonts.iter()).flat_map(|f| f.axes()).map(|t| t as i32).collect();
        v.sort(); v.dedup();
        Ok(if v.is_empty() { 0 } else { vm.arr_ints(&v) as u64 })
    });
    n.n("nativeRegisterGenericFamily", |_, _| Ok(0));
    n.n("nativeSetDefault", |vm, a| { vm.ext.fw.face = Some(face(a.j(0))); Ok(0) });

    fn fams(h: i64) -> &'static mut Vec<Rc<Font>> { unsafe { &mut *(h as usize as *mut Vec<Rc<Font>>) } }
    /// Builder of an old style family: its fonts, and axes for the next one.
    fn next(vm: &mut Vm, b: i64) -> Axes { vm.ext.fw.axes.remove(&(b as u64)).unwrap_or_default() }
    fn add(vm: &mut Vm, b: i64, buf: Ref, ttc: i32, w: i32, it: i32) -> u64 {
        let p = crate::natives::io::buf_ptr(vm, buf);
        let n = vm.get_field(buf, "capacity") as usize;
        let d: &'static [u8] = unsafe { std::slice::from_raw_parts(p, n) };
        // app fonts may live in a buffer that is garbage collected: keep it alive
        vm.global(buf);
        match font(vm, d, ttc.max(0) as usize, "", if w >= 0 { Some(w as u16) } else { None }, if it >= 0 { Some(it > 0) } else { None }) { Some(f) => { let ax = next(vm, b); let f = varied(vm, f, &ax); fams(b).push(f); 1 } None => 0 }
    }
    n.class("Landroid/graphics/FontFamily;");
    n.n("nInitBuilder", |_, _| Ok(crate::handle(Vec::<Rc<Font>>::new())));
    n.n("nCreateFamily", |_, a| { let v = std::mem::take(fams(a.j(0))); if v.is_empty() { return Ok(0); } Ok(crate::handle(Rc::new(Family { fonts: v }))) });
    n.n("nGetBuilderReleaseFunc", |_, _| Ok(crate::finalizer::<Vec<Rc<Font>>>()));
    n.n("nGetFamilyReleaseFunc", |_, _| Ok(crate::finalizer::<Rc<Family>>()));
    n.n("nAddFont", |vm, a| Ok(add(vm, a.j(0), a.r(2), a.i(3), a.i(4), a.i(5))));
    n.n("nAddFontWeightStyle", |vm, a| Ok(add(vm, a.j(0), a.r(2), a.i(3), a.i(4), a.i(5))));
    n.n("nAddAxisValue", |vm, a| { vm.ext.fw.axes.entry(a.j(0) as u64).or_default().push((a.u(2), a.f(3))); Ok(0) });
    n.class("Landroid/graphics/fonts/Font$Builder;");
    n.n("nInitBuilder", |_, _| Ok(crate::handle(Axes::new())));
    n.n("nAddAxis", |_, a| { unsafe { &mut *(a.j(0) as usize as *mut Axes) }.push((a.u(2), a.f(3))); Ok(0) });
    n.n("nBuild", |vm, a| {
        // builder, buffer, path, weight, italic, ttcIndex
        let p = crate::natives::io::buf_ptr(vm, a.r(2));
        let n = vm.get_field(a.r(2), "capacity") as usize;
        let d: &'static [u8] = unsafe { std::slice::from_raw_parts(p, n) };
        vm.global(a.r(2));
        let s = if a.r(3) == 0 { String::new() } else { vm.str_get(a.r(3)) };
        let ax = *unsafe { Box::from_raw(a.j(0) as usize as *mut Axes) };
        match font(vm, d, a.i(6).max(0) as usize, &s, Some(a.i(4) as u16), Some(a.z(5))) { Some(f) => { let mut f = varied(vm, f, &ax); if let Some(g) = Rc::get_mut(&mut f) { g.weight = a.i(4) as u16; } Ok(crate::handle(f)) } None => crate::natives::lang::err("Ljava/lang/IllegalArgumentException;", "Failed to create internal object. maybe invalid font data.") }
    });
    n.n("nGetReleaseNativeFont", |_, _| Ok(crate::finalizer::<Rc<Font>>()));
    n.class("Landroid/graphics/fonts/FontFamily$Builder;");
    n.n("nInitBuilder", |_, _| Ok(crate::handle(Vec::<Rc<Font>>::new())));
    n.n("nAddFont", |_, a| { fams(a.j(0)).push(unsafe { &*(a.j(2) as usize as *const Rc<Font>) }.clone()); Ok(0) });
    n.n("nBuild", |_, a| { let v = *unsafe { Box::from_raw(fams(a.j(0))) }; Ok(crate::handle(Rc::new(Family { fonts: v }))) });
    n.n("nGetReleaseNativeFamily", |_, _| Ok(crate::finalizer::<Rc<Family>>()));

    // ---- measured text and line breaking ----
    n.class("Landroid/graphics/text/MeasuredText$Builder;");
    fn mb(h: i64) -> &'static mut Mb { unsafe { &mut *(h as usize as *mut Mb) } }
    n.n("nInitBuilder", |_, _| Ok(crate::handle(Mb { runs: vec![] })));
    n.n("nFreeBuilder", |_, a| { unsafe { drop(Box::from_raw(mb(a.j(0)))) } Ok(0) });
    n.n("nAddStyleRun", |_, a| { mb(a.j(0)).runs.push((Some(snap(a.j(2))), a.u(4), a.u(5), 0., a.z(6))); Ok(0) });
    n.n("nAddReplacementRun", |_, a| { mb(a.j(0)).runs.push((None, a.u(4), a.u(5), a.f(6), false)); Ok(0) });
    n.n("nBuildMeasuredText", |vm, a| {
        let t = chars(vm, a.r(4));
        let mut m = Mt { adv: vec![0.; t.len()], parts: vec![] };
        for (p, s, e, w, rtl) in std::mem::take(&mut mb(a.j(0)).runs) {
            let Some(p) = p else { if (s as usize) < m.adv.len() { m.adv[s as usize] = w; } m.parts.push(Mp { from: s, to: e, asc: 0., desc: 0., paint: None, rtl, other: false }); continue };
            let mut v = Vec::with_capacity((e - s) as usize);
            let r = shape_as(vm, t, s as usize..e as usize, &p, Some(&mut v), Way::One(rtl));
            m.adv[s as usize..e as usize].copy_from_slice(&v);
            let k = metrics(vm, &p);
            // letters of other fonts may be higher than the ones of the text
            for o in &vm.ext.fw.shaper.other { let f = &r.fonts[o.2 as usize].0; m.parts.push(Mp { from: s + o.0, to: s + o.1, asc: f.asc * p.size, desc: f.desc * p.size, paint: None, rtl, other: true }); }
            m.parts.push(Mp { from: s, to: e, asc: k.0, desc: k.1, paint: Some(p), rtl, other: false });
        }
        Ok(crate::handle(m))
    });
    n.class("Landroid/graphics/text/MeasuredText;");
    fn mt(h: i64) -> &'static mut Mt { unsafe { &mut *(h as usize as *mut Mt) } }
    n.n("nGetReleaseFunc", |_, _| Ok(crate::finalizer::<Mt>()));
    n.n("nGetWidth", |_, a| Ok(mt(a.j(0)).adv[a.u(2) as usize..a.u(3) as usize].iter().sum::<f32>().to_bits() as u64));
    n.n("nGetCharWidthAt", |_, a| Ok(mt(a.j(0)).adv[a.u(2) as usize].to_bits() as u64));
    n.n("nGetMemoryUsage", |_, a| Ok(mt(a.j(0)).adv.len() as u64 * 4));
    n.n("nGetBounds", |vm, a| {
        let t = chars(vm, a.r(2));
        let (s, e) = (a.u(3), a.u(4));
        let (mut b, mut x) = (Rect::new(0., 0., 0., 0.), 0f32);
        for q in mt(a.j(0)).parts.iter().filter(|q| !q.other && q.from < e && q.to > s) {
            let Some(p) = &q.paint else { x += mt(a.j(0)).adv[q.from.max(s) as usize..q.to.min(e) as usize].iter().sum::<f32>(); continue };
            let r = shape_as(vm, t, q.from.max(s) as usize..q.to.min(e) as usize, p, None, Way::One(q.rtl));
            let mut o = inked(&r, p);
            o.l += x;
            o.r += x;
            b = b.union(&o);
            x += r.width;
        }
        let b = if b.empty() { IRect::default() } else { IRect::of(&b) };
        set_recti(vm, a.r(5), &b);
        Ok(0)
    });
    n.class("Landroid/graphics/text/LineBreaker;");
    fn ln(h: i64) -> &'static Lines { unsafe { &*(h as usize as *const Lines) } }
    n.n("nInit", |vm, a| { let ind = if a.r(3) == 0 { vec![] } else { (0..vm.heap.len(a.r(3))).map(|i| vm.heap.r32(a.r(3), 8 + i * 4) as i32).collect() }; Ok(crate::handle(Lb { indents: ind, plan: a.i(0), full: a.i(1), just: a.z(2) })) });
    n.n("nGetReleaseFunc", |_, _| Ok(crate::finalizer::<Lb>()));
    n.n("nGetReleaseResultFunc", |_, _| Ok(crate::finalizer::<Lines>()));
    n.n("nComputeLineBreaks", |vm, a| {
        // self, text, measured, length, firstWidth, firstCount, restWidth, tabStops, defaultTab, indentsOffset
        let lb = unsafe { &*(a.j(0) as usize as *const Lb) };
        let t = &chars(vm, a.r(2))[..a.u(5) as usize];
        let tabs: Vec<f32> = if a.r(9) == 0 { vec![] } else { (0..vm.heap.len(a.r(9))).map(|i| f32::from_bits(vm.heap.r32(a.r(9), 8 + i * 4))).collect() };
        let m = mt(a.j(3));
        let (first, many, rest, step, off) = (a.f(6), a.i(7).max(0) as usize, a.f(8), a.f(10), a.i(11).max(0) as usize);
        let ind = &lb.indents;
        let width = |l: usize| (if l < many { first } else { rest } - if ind.is_empty() { 0 } else { ind[(l + off).min(ind.len() - 1)] } as f32).max(0.);
        let min = (1..ind.len().saturating_sub(off)).fold(width(0).min(width(many)), |m, l| m.min(width(l)));
        let tab = |x: f32| tabs.iter().copied().find(|t| *t > x).unwrap_or(if step > 0. { ((x / step).floor() + 1.) * step } else { x });
        let mut parts: Vec<Part> = m.parts.iter().filter(|p| !p.other && (p.from as usize) < t.len()).map(|p| Part { from: p.from as usize, to: (p.to as usize).min(t.len()), cut: p.paint.is_some(), size: p.paint.as_ref().map_or(0., |p| p.size * p.sx), rules: p.paint.as_ref().map_or(0, |p| p.rules & 7), hyphen: 0., lang: p.paint.as_ref().map_or(0, |p| (p.rules & ENGLISH != 0) as u8) }).collect();
        // (how wide a hyphen is where words may be cut)
        if lb.full != 0 { for p in &mut parts { if let Some(q) = m.parts.iter().find(|q| !q.other && q.from as usize == p.from).and_then(|q| q.paint.clone()) { p.hyphen = hyphen(vm, &q); } } }
        // what stands between letters goes by their rules
        for i in 1..parts.len() { if !parts[i].cut { parts[i].rules = parts[i - 1].rules; } }
        let mut known = [None; 6];
        for p in &mut parts { p.rules = p.rules.min(5); known[p.rules as usize] = rules(vm, p.rules); }
        let books = books(vm, t);
        let v = Para { t, adv: &m.adv, parts: &parts, width: &width, min, tab: &tab, rules: &|k| known[k as usize], books, full: lb.full, just: lb.just }.lines(lb.plan);
        let mut s = 0;
        let mut start = 0;
        Ok(crate::handle(Lines { v: v.iter().map(|l| {
            let (mut up, mut down) = (0f32, 0f32);
            for p in &m.parts { if (p.from as usize) < l.end && p.to as usize > s { up = up.min(p.asc); down = down.max(p.desc); } }
            let tab = if t[s..l.end].contains(&9) { 1 << 29 } else { 0 };
            s = l.end;
            let e = l.edit.map_or(0, |e| e.end as u32) | start << 3;
            start = l.edit.map_or(0, |e| e.start as u32);
            (l.end as u32, l.width, up, down, tab | e)
        }).collect() }))
    });
    n.n("nGetLineCount", |_, a| Ok(ln(a.j(0)).v.len() as u64));
    n.n("nGetLineBreakOffset", |_, a| Ok(ln(a.j(0)).v[a.u(2) as usize].0 as u64));
    n.n("nGetLineWidth", |_, a| Ok(ln(a.j(0)).v[a.u(2) as usize].1.to_bits() as u64));
    n.n("nGetLineAscent", |_, a| Ok(ln(a.j(0)).v[a.u(2) as usize].2.to_bits() as u64));
    n.n("nGetLineDescent", |_, a| Ok(ln(a.j(0)).v[a.u(2) as usize].3.to_bits() as u64));
    n.n("nGetLineFlag", |_, a| Ok(ln(a.j(0)).v[a.u(2) as usize].4 as u64));
    n.class("Landroid/text/Hyphenator;");
    n.n("nInit", |_, _| Ok(0));
    n.class("Landroid/text/AndroidCharacter;");
    /// The characters of a text and how many units each takes; an error if it is not long enough
    fn each(vm: &mut Vm, t: Ref, from: u32, n: u32, out: Ref) -> Result<Vec<(u32, usize)>, Trap> {
        if from as u64 + n as u64 > vm.heap.len(t) as u64 || out != 0 && n > vm.heap.len(out) { return Err(Trap::New("Ljava/lang/ArrayIndexOutOfBoundsException;", String::new())); }
        let t = &chars(vm, t)[from as usize..(from + n) as usize];
        let (mut v, mut i) = (vec![], 0);
        while i < t.len() { let u = unit(t, i); v.push(u); i += u.1; }
        Ok(v)
    }
    n.n("getDirectionalities", |vm, a| { let v = each(vm, a.r(0), 0, a.u(2), a.r(1))?; let b = vm.heap.bytes(a.r(1)); let mut i = 0; for (c, k) in v { b[i..i + k].fill(crate::uchar::way(c)); i += k; } Ok(0) });
    n.n("getEastAsianWidth", |_, a| Ok(crate::uchar::wide(a.u(0) & 0xffff) as u64));
    n.n("getEastAsianWidths", |vm, a| { let v = each(vm, a.r(0), a.u(1), a.u(2), a.r(3))?; let mut i = 0; for (c, k) in v { vm.heap.bytes(a.r(3))[i..i + k].fill(crate::uchar::wide(c) as u8); i += k; } Ok(0) });
    n.n("getMirror", |_, a| Ok(crate::uchar::mirror(a.u(0) & 0xffff) as u64));
    n.n("mirror", |vm, a| { let v = each(vm, a.r(0), a.u(1), a.u(2), 0)?; let (mut i, mut any) = (a.u(1), 0); for (c, k) in v { let m = crate::uchar::mirror(c); if m != c { let p = vm.heap.ptr(a.r(0)); unsafe { (p.add(8 + i as usize * 2) as *mut u16).write_unaligned(m as u16) } any = 1; } i += k as u32; } Ok(any) });
}
