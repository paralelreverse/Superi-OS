// Parts follow Android (Apache-2.0), see NOTICE
//! android.content.res natives on top of `res`.
use super::res::*;
use crate::free;
use crate::heap::*;
use crate::natives::lang::err;
use crate::vm::*;
use std::borrow::Cow;
use std::rc::Rc;

/// An open asset. Compressed ones are inflated as they are read.
pub struct Asset { pub src: &'static [u8], pub comp: bool, pub size: u64, pub pos: u64, inf: Option<(crate::natives::io::Inf, usize, u64)>, pub whole: Option<Vec<u8>>, /* where native code finds it: the APK and the place in it, unless it is compressed */ pub file: Option<(String, u64)> }
impl Asset {
    pub fn new(z: &crate::zip::Zip, name: &str) -> Option<Asset> {
        let e = z.entry(name)?;
        let src = z.raw(&e);
        let mut a = Asset { src, comp: e.method != 0, size: e.size as u64, pos: 0, inf: None, whole: None, file: None };
        if a.comp && e.size < 32 << 10 { crate::mem::all(src); a.whole = miniz_oxide::inflate::decompress_to_vec(src).ok(); }
        Some(a)
    }
    pub fn read(&mut self, b: &mut [u8]) -> usize {
        let n = b.len().min((self.size - self.pos) as usize);
        let b = &mut b[..n];
        if let Some(w) = &self.whole { b.copy_from_slice(&w[self.pos as usize..self.pos as usize + n]); self.pos += n as u64; return n; }
        if !self.comp { crate::mem::at(self.src, self.pos as usize, n); b.copy_from_slice(&self.src[self.pos as usize..self.pos as usize + n]); self.pos += n as u64; return n; }
        if self.inf.as_ref().map_or(true, |i| i.2 > self.pos) { self.inf = Some((crate::natives::io::Inf::new(true), 0, 0)); }
        // skip forward to pos
        let mut junk = [0u8; 4096];
        while self.inf.as_ref().unwrap().2 < self.pos { let k = ((self.pos - self.inf.as_ref().unwrap().2) as usize).min(4096); if self.pull(&mut junk[..k]) == 0 { return 0; } }
        let mut got = 0;
        while got < n { let k = self.pull(&mut b[got..]); if k == 0 { break; } got += k; }
        self.pos += got as u64;
        if self.pos == self.size { self.inf = None; }
        got
    }
    fn pull(&mut self, b: &mut [u8]) -> usize {
        let (i, at, out) = self.inf.as_mut().unwrap();
        match i.run(&self.src[*at..], b) { Ok((c, p, _)) => { *at += c; *out += p as u64; p } Err(_) => 0 }
    }
    pub fn all(mut self) -> Vec<u8> { if let Some(w) = self.whole.take() { return w; } let mut v = vec![0; self.size as usize]; self.pos = 0; let n = self.read(&mut v); v.truncate(n); v }
}

fn am(p: i64) -> &'static mut Assets { unsafe { &mut *(p as usize as *mut Assets) } }
pub fn config_of(p: u64) -> Config { am(p as i64).cfg }
fn th(p: i64) -> &'static mut Theme { unsafe { &mut *(p as usize as *mut Theme) } }
fn apk(p: i64) -> &'static Rc<Apk> { unsafe { &*(p as usize as *const Rc<Apk>) } }
fn ps(p: i64) -> &'static mut Parser { unsafe { &mut *(p as usize as *mut Parser) } }
fn asset(p: i64) -> &'static mut Asset { unsafe { &mut *(p as usize as *mut Asset) } }
/// What lies in a folder of the assets, and whether it is a file
fn names(m: &Assets, dir: &str) -> std::collections::BTreeMap<String, bool> {
    let dir = dir.trim_matches('/');
    let pre = if dir.is_empty() { "assets/".to_string() } else { format!("assets/{dir}/") };
    let mut s = std::collections::BTreeMap::new();
    for x in &m.apks { for i in 0..x.zip.count { let e = crate::zip::Entry::at(x.zip.nth(i)); if let Some(r) = e.name.strip_prefix(pre.as_bytes()) { let k = r.iter().position(|c| *c == b'/').unwrap_or(r.len()); if k > 0 { s.insert(String::from_utf8_lossy(&r[..k]).into_owned(), k == r.len()); } } } }
    s
}
/// The files in a folder of the assets, for native code
pub fn files_in(m: u64, dir: &str) -> Vec<String> { names(am(m as i64), dir).into_iter().filter(|x| x.1).map(|x| x.0).collect() }
pub fn open_native(_vm: &mut Vm, m: u64, name: &str) -> Option<Asset> {
    let m = am(m as i64);
    let (i, mut x) = open_file(m, name)?;
    let z = &m.apks[i].zip;
    if !x.comp { x.file = Some((z.path.clone(), (x.src.as_ptr() as usize - z.data.as_ptr() as usize) as u64)); }
    Some(x)
}
fn jc(c: i32) -> u32 { if c < 0 { u32::MAX } else { c as u32 + 1 } }
fn iget(vm: &Vm, r: Ref, i: u32) -> u32 { vm.heap.r32(r, 8 + i * 4) }

fn typed(vm: &mut Vm, out: Ref, c: i32, v: Value, res: u32, flags: u32, density: u16) -> NRes {
    let o = vm.ext.fw.tv_offs;
    let o = match o { Some(o) => o, None => { let c = vm.heap.class_of(out); let f = |n: &str| vm.field_off(c, n); let o = [f("type"), f("assetCookie"), f("data"), f("string"), f("resourceId"), f("changingConfigurations"), f("density")]; vm.ext.fw.tv_offs = Some(o); o } };
    for (k, x) in [(0, v.ty as u32), (1, jc(c)), (2, v.data), (3, 0), (4, res), (5, flags), (6, density as u32)] { vm.heap.w32(out, o[k], x); }
    Ok(jc(c) as u64)
}
/// Seven ints per attribute, as TypedArray lays them out.
fn style_out(vm: &Vm, p: &mut dyn FnMut(&Vm, u32, u32), i: u32, v: Value, c: i32, res: u32, fl: u32, den: u16, src: u32) { for (k, x) in [v.ty as u32, v.data, jc(c), res, fl, den as u32, src].iter().enumerate() { p(vm, i * 7 + k as u32, *x); } }

fn bag_get<'a>(b: &'a Option<Rc<Bag>>, k: u32) -> Option<&'a BagItem> { b.as_ref().and_then(|b| b.items.binary_search_by_key(&k, |x| x.key).ok().map(|i| &b.items[i])) }

fn apply_style(vm: &mut Vm, a: A) -> NRes {
    // (am J, theme J, defAttr, defRes, parser J, int[] attrs, values J, indices J)
    let t = th(a.j(2));
    let m = am(a.j(0));
    let (da, mut dr) = (a.u(4), a.u(5));
    let px = if a.j(6) != 0 { Some(ps(a.j(6))) } else { None };
    let (attrs, ov, oi) = (a.r(8), a.j(9) as usize as *mut u32, a.j(11) as usize as *mut u32);
    let mut def_fl = 0;
    if da != 0 { if let Some((v, _)) = t.attr(da, &mut def_fl) { if v.ty == T_REF { dr = v.data; } } }
    let def = if dr != 0 { m.bag(dr) } else { None };
    if let Some(b) = &def { def_fl |= b.flags; }
    let mut st_fl = 0;
    let mut sr = 0;
    if let Some(p) = &px {
        let i = p.special(2);
        if i >= 0 {
            let mut v = p.a_val(i as u32);
            if v.ty == T_ATTR { v = t.attr(v.data, &mut st_fl).map_or(Value::default(), |x| x.0); }
            if v.ty == T_REF { sr = v.data; }
        }
    }
    let xb = if sr != 0 { m.bag(sr) } else { None };
    if let Some(b) = &xb { st_fl |= b.flags; }
    let xa: Vec<(u32, u32)> = px.as_ref().map_or(vec![], |p| (0..p.count()).map(|i| (p.a_res(i), i)).filter(|x| x.0 != 0).collect());
    let n = vm.heap.len(attrs);
    let mut cnt = 0u32;
    for ii in 0..n {
        let id = iget(vm, attrs, ii);
        let (mut c, mut fl, mut v, mut den, mut src) = (-1, 0, Value::default(), 0u16, 0);
        if let Some(x) = xa.iter().find(|x| x.0 == id) { let p = px.as_ref().unwrap(); v = p.a_val(x.1); fl = st_fl; src = p.src; }
        let none = |v: &Value| v.ty == T_NULL && v.data != EMPTY;
        if none(&v) { if let Some(e) = bag_get(&xb, id) { c = e.cookie; fl = st_fl; v = e.val; src = e.style; } }
        if none(&v) { if let Some(e) = bag_get(&def, id) { c = e.cookie; fl = def_fl; v = e.val; src = e.style; } }
        let mut res = 0;
        if v.ty != T_NULL { let k = t.resolve(c, &mut v, &mut den, &mut fl, &mut res); if k != -1 { c = k; } else if v.ty == T_ATTR { v = Value::default(); c = -1; } }
        else if v.data != EMPTY { if let Some((x, k)) = t.attr(id, &mut fl) { v = x; let k = m.resolve(k, &mut v, &mut den, &mut fl, &mut res); if k != -1 { c = k; } } }
        if v.ty == T_REF && v.data == 0 { v = Value::default(); c = -1; }
        style_out(vm, &mut |_, i, x| unsafe { ov.add(i as usize).write_unaligned(x) }, ii, v, c, res, fl, den, src);
        if v.ty != T_NULL || v.data == EMPTY { cnt += 1; unsafe { oi.add(cnt as usize).write_unaligned(ii) } }
    }
    unsafe { oi.write_unaligned(cnt) }
    Ok(0)
}
fn resolve_attrs(vm: &mut Vm, a: A, themed: bool) -> NRes {
    // themed: (am, theme, defAttr, defRes, int[] in, attrs, outV, outI); else (am, parser, attrs, outV, outI)
    let m = am(a.j(0));
    let (attrs, ov, oi) = if themed { (a.r(7), a.r(8), a.r(9)) } else { (a.r(4), a.r(5), a.r(6)) };
    let n = vm.heap.len(attrs);
    let mut cnt = 0;
    let t = if themed { Some(th(a.j(2))) } else { None };
    let (mut fl0, mut dr) = (0, if themed { a.u(5) } else { 0 });
    if themed && a.u(4) != 0 { if let Some((v, _)) = t.as_ref().unwrap().attr(a.u(4), &mut fl0) { if v.ty == T_REF { dr = v.data; } } }
    let def = if dr != 0 { m.bag(dr) } else { None };
    let inv = if themed { a.r(6) } else { 0 };
    let p = if themed { None } else { Some(ps(a.j(2))) };
    for ii in 0..n {
        let id = iget(vm, attrs, ii);
        let (mut c, mut fl, mut v, mut den, mut res) = (-1, 0, Value::default(), 0u16, 0);
        if let Some(p) = &p { if let Some(i) = (0..p.count()).find(|&i| p.a_res(i) == id) { v = p.a_val(i); } }
        if inv != 0 && ii < vm.heap.len(inv) { let x = iget(vm, inv, ii); if x != 0 { v = Value { ty: T_ATTR, data: x }; } }
        if v.ty == T_NULL && v.data != EMPTY { if let Some(e) = bag_get(&def, id) { c = e.cookie; v = e.val; fl = fl0; } }
        if v.ty != T_NULL { let k = match &t { Some(t) => t.resolve(c, &mut v, &mut den, &mut fl, &mut res), None => m.resolve(c, &mut v, &mut den, &mut fl, &mut res) }; if k != -1 { c = k; } }
        else if let (Some(t), true) = (&t, v.data != EMPTY) { if let Some((x, k)) = t.attr(id, &mut fl) { v = x; let k = m.resolve(k, &mut v, &mut den, &mut fl, &mut res); if k != -1 { c = k; } } }
        if v.ty == T_REF && v.data == 0 { v = Value::default(); c = -1; }
        style_out(vm, &mut |vm, i, x| vm.heap.w32(ov, 8 + i * 4, x), ii, v, c, res, fl, den, 0);
        if oi != 0 && (v.ty != T_NULL || v.data == EMPTY) { cnt += 1; vm.heap.w32(oi, 8 + cnt * 4, ii); }
    }
    if oi != 0 { vm.heap.w32(oi, 8, cnt); }
    Ok(1)
}
fn open_file(m: &Assets, name: &str) -> Option<(usize, Asset)> { m.apks.iter().enumerate().rev().find_map(|(i, a)| Asset::new(&a.zip, name).map(|x| (i, x))) }
fn fnf<T>(n: &str) -> Result<T, Trap> { err("Ljava/io/FileNotFoundException;", n) }
fn open_xml(m: &Assets, cookie: i32, name: &str) -> Option<Xml> {
    let z = if cookie > 0 { &m.apks.get(cookie as usize - 1)?.zip } else { &m.apks.iter().rev().find(|a| a.zip.entry(name).is_some())?.zip };
    Xml::new(z.read(name)?)
}
fn pfd(vm: &mut Vm, m: &Assets, c: usize, name: &str, off: Ref) -> NRes {
    let Some(z) = m.apks.get(c).map(|a| &a.zip) else { return fnf(name) };
    let e = match z.entry(name) { Some(e) if e.method == 0 => e, Some(_) => return err("Ljava/io/FileNotFoundException;", format!("{name}: this file can not be opened as a file descriptor; it is probably compressed")), None => return fnf(name) };
    vm.heap.w64(off, 8, z.offset(&e) as u64);
    vm.heap.w64(off, 16, e.size as u64);
    let p = z.path.clone();
    let fd = match vm.ext.files.open(&p, 0, 0) { Ok(f) => f, Err(_) => return fnf(name) };
    let f = crate::natives::io::new_fd(vm, fd);
    let k = vm.boot("Landroid/os/ParcelFileDescriptor;");
    let o = vm.heap.new_obj(k);
    let i = vm.method(k, "<init>", "(Ljava/io/FileDescriptor;)V");
    Err(Trap::call(i, &[o, f]).then(|_, st, _| Ok(st[0] as u64), &[o], 1))
}

fn from_fd(vm: &mut Vm, format: u32, fd: Ref, name: Ref, part: Option<(u64, u64)>, flags: u32) -> NRes {
    let name = if name == 0 { String::new() } else { vm.str_get(name) };
    let fd = crate::natives::io::fd_int(vm, fd);
    let size = vm.ext.files.fstat(fd).map_or(0, |s| s.size);
    let (at, n) = part.unwrap_or((0, size));
    let mut b = vec![0; if at > size { 0 } else { n.min(size - at) as usize }];
    let mut got = 0;
    while got < b.len() { match vm.ext.files.read(fd, &mut b[got..], Some(at + got as u64), &mut |_| {}) { Ok(Some(k)) if k > 0 => got += k, _ => break } }
    if b.is_empty() || got < b.len() { return err("Ljava/io/IOException;", format!("Failed to load asset path {name} from fd {fd}")); }
    // tables are looked at for as long as the process lives. Apps make the same one again for every page, and there it is already.
    let d = match vm.ext.fw.made.iter().find(|d| ***d == *b) { Some(d) => *d, None => { let d: &'static [u8] = Box::leak(b.into_boxed_slice()); vm.ext.fw.made.push(d); d } };
    match (format, Apk::made(d, format == 2, &name, flags)) { (0 | 2, Some(x)) => Ok(crate::handle(Rc::new(x))), _ => err("Ljava/io/IOException;", format!("Failed to load asset path {name} from fd {fd}")) }
}

pub fn register(n: &mut Nats) {
    n.class("Landroid/content/res/ApkAssets;");
    n.n("nativeLoad", |vm, a| {
        // (format, path, flags, provider)
        let p = vm.str_get(a.r(1));
        // one parsed table per file, shared by every AssetManager
        let mt = vm.ext.files.stat(&p, true).map_or(0, |s| s.mtime);
        if let Some(x) = vm.ext.fw.apks.iter().find_map(|(q, t, w)| if *q == p && *t == mt { w.upgrade() } else { None }) { return Ok(crate::handle(x)); }
        match Apk::load(vm, &p, a.u(2)) {
            Some(x) => { vm.ext.fw.apks.retain(|w| w.2.strong_count() > 0); vm.ext.fw.apks.push((p, mt, Rc::downgrade(&x))); Ok(crate::handle(x)) }
            None => err("Ljava/io/IOException;", format!("Failed to load asset path {p}")),
        }
    });
    n.n("nativeDestroy", |_, a| { free::<Rc<Apk>>(a.j(0)); Ok(0) });
    // (format, descriptor, name, flags, provider), and in the other one the place in the file before the flags. The descriptor may be gone right afterwards.
    n.n("nativeLoadFd", |vm, a| from_fd(vm, a.u(0), a.r(1), a.r(2), None, a.u(3)));
    n.n("nativeLoadFdOffsets", |vm, a| from_fd(vm, a.u(0), a.r(1), a.r(2), Some((a.j(3) as u64, a.j(5) as u64)), a.u(7)));
    n.n("nativeLoadEmpty", |_, a| Ok(crate::handle(Rc::new(Apk::made(&[], true, "", a.u(0)).unwrap()))));
    n.n("nativeGetAssetPath", |vm, a| { let s = apk(a.j(0)).path.clone(); Ok(vm.str_new(&s) as u64) });
    n.n("nativeGetStringBlock", |_, a| Ok(crate::handle(apk(a.j(0)).pool)));
    n.n("nativeIsUpToDate", |_, _| Ok(1));
    n.n("nativeDefinesOverlayable", |_, _| Ok(0));
    n.n("nativeOpenXml", |vm, a| { let s = vm.str_get(a.r(2)); match apk(a.j(0)).zip.read(&s).and_then(Xml::new) { Some(x) => Ok(crate::handle(Rc::new(x))), None => fnf(&s) } });

    n.class("Landroid/content/res/StringBlock;");
    fn pool(p: i64) -> Pool { unsafe { *(p as usize as *const Pool) } }
    n.n("nativeGetSize", |_, a| Ok(pool(a.j(0)).n as u64));
    // Java keeps the texts of the framework's own table. The words of the other languages stand behind them (Apk::speak).
    n.n("nativeGetString", |vm, a| { let (p, i) = (pool(a.j(0)), a.u(2)); let p = if i < p.n { p } else { vm.ext.fw.words.as_ref().map_or(p, |w| w.pool) }; Ok(p.java(vm, i) as u64) });
    n.n("nativeGetStyle", |vm, a| { let v = pool(a.j(0)).style(a.u(2)); if v.is_empty() { Ok(0) } else { Ok(vm.arr_ints(&v) as u64) } });
    n.n("nativeDestroy", |_, a| { free::<Pool>(a.j(0)); Ok(0) });

    // a parser that has been closed has nothing left to tell
    const NONE: u64 = u32::MAX as u64;
    n.class("Landroid/content/res/XmlBlock;");
    n.n("nativeCreate", |vm, a| { let b = vm.cut(a.r(0), a.u(1), a.u(2))?.to_vec(); match Xml::new(Cow::Owned(b)) { Some(x) => Ok(crate::handle(Rc::new(x))), None => err("Ljava/lang/IllegalArgumentException;", "Bad XML block") } });
    fn xml(p: i64) -> &'static Rc<Xml> { unsafe { &*(p as usize as *const Rc<Xml>) } }
    n.n("nativeGetStringBlock", |_, a| Ok(crate::handle(xml(a.j(0)).pool)));
    n.n("nativeCreateParseState", |_, a| Ok(crate::handle(Parser::new(xml(a.j(0)).clone(), a.u(2)))));
    n.n("nativeDestroyParseState", |_, a| { if a.j(0) != 0 { unsafe { drop(Box::from_raw(ps(a.j(0)))) } } Ok(0) });
    n.n("nativeDestroy", |_, a| { free::<Rc<Xml>>(a.j(0)); Ok(0) });
    n.n("nativeNext", |_, a| { if a.j(0) == 0 { return Ok(1); } Ok(ps(a.j(0)).next() as u64) });
    n.n("nativeGetNamespace", |_, a| { if a.j(0) == 0 { return Ok(NONE); } Ok(ps(a.j(0)).word(0) as u32 as u64) });
    n.n("nativeGetName", |_, a| { if a.j(0) == 0 { return Ok(NONE); } Ok(ps(a.j(0)).word(1) as u32 as u64) });
    n.n("nativeGetText", |_, a| { if a.j(0) == 0 { return Ok(NONE); } Ok(ps(a.j(0)).word(0) as u32 as u64) });
    n.n("nativeGetLineNumber", |_, a| { if a.j(0) == 0 { return Ok(0); } Ok(ps(a.j(0)).line() as u32 as u64) });
    n.n("nativeGetAttributeCount", |_, a| { if a.j(0) == 0 { return Ok(0); } Ok(ps(a.j(0)).count() as u64) });
    n.n("nativeGetAttributeNamespace", |_, a| { if a.j(0) == 0 { return Ok(NONE); } Ok(ps(a.j(0)).a_ns(a.u(2)) as u32 as u64) });
    n.n("nativeGetAttributeName", |_, a| { if a.j(0) == 0 { return Ok(NONE); } Ok(ps(a.j(0)).a_name(a.u(2)) as u32 as u64) });
    n.n("nativeGetAttributeResource", |_, a| { if a.j(0) == 0 { return Ok(0); } Ok(ps(a.j(0)).a_res(a.u(2)) as u64) });
    n.n("nativeGetAttributeDataType", |_, a| { if a.j(0) == 0 { return Ok(0); } Ok(ps(a.j(0)).a_val(a.u(2)).ty as u64) });
    n.n("nativeGetAttributeData", |_, a| { if a.j(0) == 0 { return Ok(0); } Ok(ps(a.j(0)).a_val(a.u(2)).data as u64) });
    n.n("nativeGetAttributeStringValue", |_, a| { if a.j(0) == 0 { return Ok(NONE); } Ok(ps(a.j(0)).a_raw(a.u(2)) as u32 as u64) });
    n.n("nativeGetAttributeIndex", |vm, a| { if a.j(0) == 0 { return Ok(NONE); }
        let p = ps(a.j(0));
        let ns = if a.r(2) == 0 { None } else { Some(vm.str_get(a.r(2))) };
        let nm = vm.str_get(a.r(3));
        for i in 0..p.count() {
            if !p.x.pool.eq(p.a_name(i) as u32, &nm) { continue; }
            let k = p.a_ns(i);
            if match &ns { None => k == -1, Some(s) => k >= 0 && p.x.pool.eq(k as u32, s) } { return Ok(i as u64); }
        }
        Ok(u32::MAX as u64)
    });
    n.n("nativeGetIdAttribute", |_, a| { if a.j(0) == 0 { return Ok(NONE); } let p = ps(a.j(0)); let i = p.special(0); Ok(if i >= 0 { p.a_raw(i as u32) } else { -1 } as u32 as u64) });
    n.n("nativeGetClassAttribute", |_, a| { if a.j(0) == 0 { return Ok(NONE); } let p = ps(a.j(0)); let i = p.special(1); Ok(if i >= 0 { p.a_raw(i as u32) } else { -1 } as u32 as u64) });
    n.n("nativeGetStyleAttribute", |_, a| { if a.j(0) == 0 { return Ok(0); } let p = ps(a.j(0)); let i = p.special(2); if i < 0 { return Ok(0); } let v = p.a_val(i as u32); Ok(if v.ty == T_REF || v.ty == T_ATTR { v.data } else { 0 } as u64) });
    n.n("nativeGetSourceResId", |_, a| { if a.j(0) == 0 { return Ok(0); } Ok(ps(a.j(0)).src as u64) });

    n.class("Landroid/content/res/AssetManager;");
    n.n("nativeCreateIdmapsForStaticOverlaysTargetingAndroid", |_, _| Ok(0));
    n.n("nativeCreate", |_, _| Ok(crate::handle(Assets::default())));
    n.n("nativeDestroy", |_, a| { if a.j(0) != 0 { unsafe { drop(Box::from_raw(am(a.j(0)))) } } Ok(0) });
    n.n("nativeSetApkAssets", |vm, a| {
        let mut v: Vec<_> = (0..vm.heap.len(a.r(2))).map(|i| { let x = vm.heap.aget(a.r(2), i); apk(vm.get_field(x, "mNativePtr") as i64).clone() }).collect();
        let m = am(a.j(0)); Apk::speak(vm, &mut v, &m.cfg); m.set_apks(v);
        Ok(0)
    });
    n.n("nativeSetConfiguration", |vm, a| {
        // am J, mcc, mnc, locale, orientation, touchscreen, density, keyboard, keyboardHidden, navigation,
        // screenWidth, screenHeight, smallestWidthDp, widthDp, heightDp, screenLayout, uiMode, colorMode, sdk
        let mut c = Config { mcc: a.u(2) as u16, mnc: a.u(3) as u16, orient: a.u(5) as u8, touch: a.u(6) as u8, density: a.u(7) as u16, kbd: a.u(8) as u8, iflags: a.u(9) as u8, nav: a.u(10) as u8, sw: a.u(11) as u16, sh: a.u(12) as u16, smallest: a.u(13) as u16, wdp: a.u(14) as u16, hdp: a.u(15) as u16, layout: a.u(16) as u8, layout2: (a.u(16) >> 8) as u8, uimode: a.u(17) as u8, color: a.u(18) as u8, sdk: a.u(19) as u16, ..Default::default() };
        if a.r(4) != 0 {
            let l = vm.str_get(a.r(4));
            for (i, p) in l.split('-').enumerate() {
                let b = p.as_bytes();
                match (i, b.len()) { (0, 2) => { c.lang = [b[0], b[1]]; } (0, 3) => { c.lang = pack3(b); } (_, 2) => c.country = [b[0], b[1]], (_, 3) if b.iter().all(|c| c.is_ascii_digit()) => c.country = super::res::digits(b.try_into().unwrap()), (_, 4) => c.script = b.try_into().unwrap(), _ => {} }
            }
            match &c.lang { b"id" => c.lang = *b"in", b"he" => c.lang = *b"iw", b"yi" => c.lang = *b"ji", _ => {} }
        }
        let m = am(a.j(0));
        if m.cfg != c { m.cfg = c; Apk::speak(vm, &mut m.apks, &c); m.invalidate(); }
        Ok(0)
    });
    n.n("nativeGetAssignedPackageIdentifiers", |vm, a| {
        let k = vm.boot("Landroid/util/SparseArray;");
        let o = vm.heap.new_obj(k);
        let mut v: Vec<(u32, String)> = am(a.j(0)).apks.iter().flat_map(|x| x.pkgs.iter().map(|p| (p.id as u32, p.name.clone()))).collect();
        v.sort();
        let ks = vm.arr_ints(&v.iter().map(|x| x.0 as i32).collect::<Vec<_>>());
        let ss: Vec<Ref> = v.iter().map(|x| vm.str_new(&x.1)).collect();
        let vs = vm.arr_refs(vm.k.object_arr, &ss);
        vm.set_field(o, "mKeys", ks as u64);
        vm.set_field(o, "mValues", vs as u64);
        vm.set_field(o, "mSize", v.len() as u64);
        Ok(o as u64)
    });
    n.n("nativeContainsAllocatedTable", |_, _| Ok(0));
    n.n("nativeList", |vm, a| { let p = vm.str_get(a.r(2)); let v: Vec<String> = names(am(a.j(0)), &p).into_iter().map(|x| x.0).collect(); Ok(vm.arr_strs(&v) as u64) });
    n.n("nativeOpenAsset", |vm, a| { let s = vm.str_get(a.r(2)); match open_file(am(a.j(0)), &format!("assets/{s}")) { Some(x) => Ok(crate::handle(x.1)), None => fnf(&s) } });
    n.n("nativeOpenNonAsset", |vm, a| { let s = vm.str_get(a.r(3)); let m = am(a.j(0)); let c = a.i(2); let r = if c > 0 { m.apks.get(c as usize - 1).and_then(|x| Asset::new(&x.zip, &s)) } else { open_file(m, &s).map(|x| x.1) }; match r { Some(x) => Ok(crate::handle(x)), None => fnf(&s) } });
    n.n("nativeOpenAssetFd", |vm, a| { let s = format!("assets/{}", vm.str_get(a.r(2))); let m = am(a.j(0)); match open_file(m, &s) { Some(x) => pfd(vm, m, x.0, &s, a.r(3)), None => fnf(&s) } });
    n.n("nativeOpenNonAssetFd", |vm, a| { let s = vm.str_get(a.r(3)); let m = am(a.j(0)); let c = if a.i(2) > 0 { a.i(2) as usize - 1 } else { match open_file(m, &s) { Some(x) => x.0, None => return fnf(&s) } }; pfd(vm, m, c, &s, a.r(4)) });
    n.n("nativeOpenXmlAsset", |vm, a| { let s = vm.str_get(a.r(3)); match open_xml(am(a.j(0)), a.i(2), &s) { Some(x) => Ok(crate::handle(Rc::new(x))), None => fnf(&s) } });
    n.n("nativeAssetDestroy", |_, a| { free::<Asset>(a.j(0)); Ok(0) });
    n.n("nativeAssetReadChar", |_, a| { let mut b = [0]; Ok(if asset(a.j(0)).read(&mut b) == 1 { b[0] as u64 } else { u32::MAX as u64 }) });
    n.n("nativeAssetRead", |vm, a| { let b = vm.cut(a.r(2), a.u(3), a.u(4))?; if b.is_empty() { return Ok(0); } let k = asset(a.j(0)).read(b); Ok(if k == 0 { u32::MAX as u64 } else { k as u64 }) });
    n.n("nativeAssetSeek", |_, a| {
        // whence: negative = start, zero = current, positive = end
        let x = asset(a.j(0));
        let base = match a.i(4).signum() { -1 => 0, 0 => x.pos as i64, _ => x.size as i64 };
        x.pos = (base + a.j(2)).clamp(0, x.size as i64) as u64;
        Ok(x.pos)
    });
    n.n("nativeAssetGetLength", |_, a| Ok(asset(a.j(0)).size));
    n.n("nativeAssetGetRemainingLength", |_, a| { let x = asset(a.j(0)); Ok(x.size - x.pos) });

    n.n("nativeGetResourceValue", |vm, a| {
        let m = am(a.j(0));
        let id = a.u(2);
        match m.get(id, a.u(3) as u16) {
            None => Ok(0),
            Some((mut v, f)) => {
                let (mut c, mut den, mut fl, mut last) = (f.cookie, f.cfg.density, f.flags, id);
                if a.z(5) { c = m.resolve(c, &mut v, &mut den, &mut fl, &mut last); }
                typed(vm, a.r(4), c, v, last, fl, den)
            }
        }
    });
    n.n("nativeGetResourceBagValue", |vm, a| {
        let m = am(a.j(0));
        let b = m.bag(a.u(2));
        match bag_get(&b, a.u(3)) {
            None => Ok(0),
            Some(e) => { let (mut v, mut den, mut fl, mut last) = (e.val, 0, b.as_ref().unwrap().flags, a.u(2)); let c = m.resolve(e.cookie, &mut v, &mut den, &mut fl, &mut last); typed(vm, a.r(4), c, v, last, fl, den) }
        }
    });
    n.n("nativeGetStyleAttributes", |vm, a| Ok(match am(a.j(0)).bag(a.u(2)) { Some(b) => vm.arr_ints(&b.items.iter().map(|x| x.key as i32).collect::<Vec<_>>()) as u64, None => 0 }));
    n.n("nativeGetResourceStringArray", |vm, a| {
        let m = am(a.j(0));
        let b = match m.bag(a.u(2)) { Some(b) => b, None => return Ok(0) };
        let mut r = Vec::new();
        for e in &b.items { let (mut v, mut d, mut f, mut l) = (e.val, 0, 0, 0); let c = m.resolve(e.cookie, &mut v, &mut d, &mut f, &mut l); r.push(if v.ty == T_STR && c >= 0 { m.apks[c as usize].pool.java(vm, v.data) } else { 0 }); }
        Ok(vm.arr_refs(vm.k.string_arr, &r) as u64)
    });
    n.n("nativeGetResourceStringArrayInfo", |vm, a| {
        let m = am(a.j(0));
        let b = match m.bag(a.u(2)) { Some(b) => b, None => return Ok(0) };
        let mut r = Vec::new();
        for e in &b.items { let (mut v, mut d, mut f, mut l) = (e.val, 0, 0, 0); let c = m.resolve(e.cookie, &mut v, &mut d, &mut f, &mut l); r.push(jc(c) as i32); r.push(if v.ty == T_STR { v.data as i32 } else { -1 }); }
        Ok(vm.arr_ints(&r) as u64)
    });
    n.n("nativeGetResourceIntArray", |vm, a| {
        let m = am(a.j(0));
        let b = match m.bag(a.u(2)) { Some(b) => b, None => return Ok(0) };
        let r: Vec<i32> = b.items.iter().map(|e| { let (mut v, mut d, mut f, mut l) = (e.val, 0, 0, 0); m.resolve(e.cookie, &mut v, &mut d, &mut f, &mut l); if (0x10..=0x1f).contains(&v.ty) { v.data as i32 } else { 0 } }).collect();
        Ok(vm.arr_ints(&r) as u64)
    });
    n.n("nativeGetResourceArraySize", |_, a| Ok(match am(a.j(0)).bag(a.u(2)) { Some(b) => b.items.len() as u64, None => u32::MAX as u64 }));
    n.n("nativeGetResourceArray", |vm, a| {
        let m = am(a.j(0));
        let b = match m.bag(a.u(2)) { Some(b) => b, None => return Ok(u32::MAX as u64) };
        let out = a.r(3);
        let cap = vm.heap.len(out) / 7;
        for (i, e) in b.items.iter().take(cap as usize).enumerate() {
            let (mut v, mut d, mut f, mut l) = (e.val, 0, b.flags, 0);
            let mut c = m.resolve(e.cookie, &mut v, &mut d, &mut f, &mut l);
            if v.ty == T_REF && v.data == 0 { v = Value::default(); c = -1; }
            style_out(vm, &mut |vm, i, x| vm.heap.w32(out, 8 + i * 4, x), i as u32, v, c, l, f, d, 0);
        }
        Ok(b.items.len().min(cap as usize) as u64)
    });
    n.n("nativeGetResourceIdentifier", |vm, a| {
        let nm = vm.str_get(a.r(2));
        let mut nm: String = nm.strip_prefix('@').unwrap_or(&nm).into();
        let mut ty = if a.r(3) == 0 { String::new() } else { vm.str_get(a.r(3)) };
        let mut pk = if a.r(4) == 0 { String::new() } else { vm.str_get(a.r(4)) };
        if let Some((p, r)) = nm.clone().split_once(':') { pk = p.into(); nm = r.into(); }
        if let Some((t, r)) = nm.clone().split_once('/') { ty = t.into(); nm = r.into(); }
        Ok(am(a.j(0)).ident(&nm, &ty, &pk) as u64)
    });
    n.n("nativeGetResourceName", |vm, a| Ok(match am(a.j(0)).name(a.u(2)) { Some(x) => vm.str_new(&format!("{}:{}/{}", x.0, x.1, x.2)) as u64, None => 0 }));
    n.n("nativeGetResourcePackageName", |vm, a| Ok(match am(a.j(0)).name(a.u(2)) { Some(x) => vm.str_new(&x.0) as u64, None => 0 }));
    n.n("nativeGetResourceTypeName", |vm, a| Ok(match am(a.j(0)).name(a.u(2)) { Some(x) => vm.str_new(&x.1) as u64, None => 0 }));
    n.n("nativeGetResourceEntryName", |vm, a| Ok(match am(a.j(0)).name(a.u(2)) { Some(x) => vm.str_new(&x.2) as u64, None => 0 }));
    n.n("nativeSetResourceResolutionLoggingEnabled", |_, _| Ok(0));
    n.n("nativeGetLastResourceResolution", |vm, _| Ok(vm.str_new("") as u64));
    n.n("nativeGetLocales", |vm, a| { let v = am(a.j(0)).locales(a.z(2)); Ok(vm.arr_strs(&v) as u64) });
    n.n("nativeGetSizeConfigurations", |vm, _| { let c = vm.boot("Landroid/content/res/Configuration;"); let c = vm.array_of(c); Ok(vm.heap.new_arr(c, 0) as u64) });
    n.n("nativeAttributeResolutionStack", |vm, _| Ok(vm.arr_ints(&[]) as u64));
    n.n("nativeApplyStyle", apply_style);
    n.n("nativeResolveAttrs", |vm, a| resolve_attrs(vm, a, true));
    n.n("nativeRetrieveAttributes", |vm, a| resolve_attrs(vm, a, false));

    n.n("nativeThemeCreate", |_, a| Ok(crate::handle(Theme::new(a.j(0) as usize))));
    n.n("nativeThemeDestroy", |_, a| { free::<Theme>(a.j(0)); Ok(0) });
    n.n("nativeThemeApplyStyle", |_, a| { let t = th(a.j(2)); t.am = a.j(0) as usize; t.apply(a.u(4), a.z(5)); Ok(0) });
    n.n("nativeThemeCopy", |_, a| { if a.j(2) != a.j(6) { th(a.j(2)).copy(th(a.j(6))); } Ok(0) });
    n.n("nativeThemeClear", |_, a| { th(a.j(0)).clear(); Ok(0) });
    n.n("nativeThemeGetAttributeValue", |vm, a| {
        let t = th(a.j(2));
        let m = am(a.j(0));
        let mut fl = 0;
        match t.attr(a.u(4), &mut fl) {
            None => Ok(0),
            Some((mut v, mut c)) => { let (mut d, mut last) = (0, 0); if a.z(6) { c = m.resolve(c, &mut v, &mut d, &mut fl, &mut last); } typed(vm, a.r(5), c, v, last, fl, d) }
        }
    });
    n.n("nativeThemeGetChangingConfigurations", |_, a| Ok(th(a.j(0)).flags as u64));
    n.n("getGlobalAssetCount", |_, _| Ok(0));
    n.n("getGlobalAssetManagerCount", |_, _| Ok(0));
}
/// Three letter language codes are packed into two bytes.
fn pack3(b: &[u8]) -> [u8; 2] { let f = |c: u8| (c - b'a') & 0x7f; let (x, y, z) = (f(b[0]), f(b[1]), f(b[2])); [0x80 | z << 2 | y >> 3, y << 5 | x] }
