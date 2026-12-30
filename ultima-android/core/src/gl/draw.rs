//! A draw call: vertices through their shader, triangles into the recording of the place where they are drawn.
use super::code::Code;
use super::exec::*;
use super::math::*;
use super::prog::*;
use super::raster::*;
use super::tex::*;
use super::*;

/// The draw call before, as long as nothing has changed since
#[derive(Clone, Copy)]
pub struct Last { d: u32, solid: bool, prog: u32, gen: u32, shared: usize }
/// Memory that is used again for every call
#[derive(Default)]
pub struct Tmp { elems: Vec<u32>, ids: Vec<u32>, regs: Vec<W>, file: Vec<W>, code: Vec<u8>, clip: Vec<[f32; 4]> }
pub enum Source { Arrays(i32), Elements(u32, u64) }
const G: f32 = 30000.;
const LEFT: u8 = 1; const RIGHT: u8 = 2; const LOW: u8 = 4; const HIGH: u8 = 8; const NEAR: u8 = 16; const FAR: u8 = 32; const BEHIND: u8 = 64; const WIDE: u8 = 128;
const OUTSIDE: u8 = LEFT | RIGHT | LOW | HIGH | NEAR | FAR;
const CUT: u8 = NEAR | FAR | BEHIND | WIDE;

pub fn type_size(t: u32) -> usize { match t { 0x1400 | 0x1401 => 1, 0x1402 | 0x1403 | 0x140b | 0x8d61 => 2, _ => 4 } }
/// Part `c` of an attribute for some vertices
#[inline(never)]
unsafe fn fetch(a: &Attrib, base: *const u8, len: usize, c: usize, ids: &[u32], out: *mut u32) {
    if c >= a.n as usize && !matches!(a.ty, 0x8d9f | 0x8368) { let v = if c == 3 { if a.int { 1 } else { b(1.) } } else { 0 }; for k in 0..ids.len() { *out.add(k) = v; } return; }
    let z = type_size(a.ty);
    let packed = matches!(a.ty, 0x8d9f | 0x8368);
    let stride = if a.stride == 0 { if packed { 4 } else { z * a.n as usize } } else { a.stride as usize };
    let off = if packed { 0 } else { c * z };
    macro_rules! each_id { ($t:ty, $v:ident => $e:expr) => { for (k, i) in ids.iter().enumerate() { let at = *i as usize * stride + off; *out.add(k) = if at + std::mem::size_of::<$t>() <= len { let $v = (base.add(at) as *const $t).read_unaligned(); $e } else { 0 }; } } }
    if a.int { match a.ty { 0x1400 => each_id!(i8, v => v as i32 as u32), 0x1401 => each_id!(u8, v => v as u32), 0x1402 => each_id!(i16, v => v as i32 as u32), 0x1403 => each_id!(u16, v => v as u32), _ => each_id!(u32, v => v) } return; }
    match (a.ty, a.norm) {
        (0x1406, _) => each_id!(u32, v => v),
        (0x1401, true) => each_id!(u8, v => b(v as f32 / 255.)), (0x1401, _) => each_id!(u8, v => b(v as f32)),
        (0x1400, true) => each_id!(i8, v => b((v as f32 / 127.).max(-1.))), (0x1400, _) => each_id!(i8, v => b(v as f32)),
        (0x1403, true) => each_id!(u16, v => b(v as f32 / 65535.)), (0x1403, _) => each_id!(u16, v => b(v as f32)),
        (0x1402, true) => each_id!(i16, v => b((v as f32 / 32767.).max(-1.))), (0x1402, _) => each_id!(i16, v => b(v as f32)),
        (0x1404, true) => each_id!(i32, v => b((v as f64 / 2_147_483_647.).max(-1.) as f32)), (0x1404, _) => each_id!(i32, v => b(v as f32)),
        (0x1405, true) => each_id!(u32, v => b((v as f64 / 4_294_967_295.) as f32)), (0x1405, _) => each_id!(u32, v => b(v as f32)),
        (0x140c, _) => each_id!(i32, v => b(v as f32 / 65536.)), (0x140b | 0x8d61, _) => each_id!(u16, v => b(half(v as u32))),
        (0x8d9f, n) => each_id!(u32, v => { let x = if c == 3 { v as i32 >> 30 } else { ((v << (22 - c * 10)) as i32) >> 22 } as f32; b(if n { (x / if c == 3 { 1. } else { 511. }).max(-1.) } else { x }) }),
        (0x8368, n) => each_id!(u32, v => { let x = if c == 3 { v >> 30 } else { v >> (c * 10) & 1023 } as f32; b(if n { x / if c == 3 { 3. } else { 1023. } } else { x }) }),
        _ => for k in 0..ids.len() { *out.add(k) = 0; },
    }
}
/// The part of a shader that is the same for all lanes. The values stay in `file`.
fn once(c: &Code, vals: &[u32], env: &Env, file: &mut Vec<W>) {
    if file.len() < c.nall { file.resize(c.nall, ZERO); }
    for (k, v) in &c.known { file[*k as usize] = W([*v; 8]); }
    for (k, s) in &c.uni { file[*k as usize] = W([vals[*s as usize]; 8]); }
    let mut live = [W([!0; 8]); 1];
    if !c.pre.is_empty() { unsafe { let p = file.as_mut_ptr(); run(&c.pre, &[], p, p, 1, 1, 0, live.as_mut_ptr(), env, &mut none()); } }
}
fn none() -> &'static mut Blocks { thread_local! { static B: std::cell::UnsafeCell<Blocks> = std::cell::UnsafeCell::new(Blocks::new()); } B.with(|b| unsafe { &mut *b.get() }) }

/// Blending with colours that cover everything is no blending.
fn covers(m: &Mix) -> bool { m.on && m.eq == [0, 0] && matches!(m.c, [4 | 1, 5]) && matches!(m.a, [4 | 1, 5] | [1, 0]) }

pub fn draw(c: &mut Context, mode: u32, src: Source, count: i32, inst: i32, first_inst: i32, base: i32) {
    if super::api::watch() & 8 == 0 { record(c, mode, src, count, inst, first_inst, base); relieve(c, count); return; }
    let t = super::show::now();
    record(c, mode, src, count, inst, first_inst, base);
    relieve(c, count);
    c.dns += super::show::now() - t;
    c.draws += 1;
    c.prims += match mode { 0 => count, 1 => count / 2, 2 | 3 => count, 4 => count / 3, _ => count - 2 }.max(0) as u64 * inst.max(0) as u64;
}
/// A frame with very many triangles is drawn in parts: this much written down costs more memory than pixels do.
pub static MOST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(12 << 20);
fn relieve(c: &mut Context, count: i32) {
    c.since += count.max(0) as u32 / 256 + 1;
    if c.since < 32 { return; }
    c.since = 0;
    let p = if c.fd == 0 { c.draw.as_ref().and_then(|s| super::surf(s).pass.as_ref()) } else { c.pass.as_ref() };
    if p.map_or(true, |p| p.bytes() < MOST.load(std::sync::atomic::Ordering::Relaxed)) { return; }
    if c.fd == 0 { if let Some(s) = &c.draw { super::surf(s).real(true); } } else { c.flush(); }
    c.last = None;
    c.dirty = true;
}
fn record(c: &mut Context, mode: u32, src: Source, count: i32, inst: i32, first_inst: i32, base: i32) {
    if mode > 6 { c.fail(INVALID_ENUM); return; }
    if count < 0 || inst < 0 { c.fail(INVALID_VALUE); return; }
    let n = count as usize;
    if n == 0 || inst == 0 { return; }
    // sixteen million vertices at once are a mistake
    if n > 1 << 24 { c.fail(OUT_OF_MEMORY); return; }
    // ---- the program and its values ----
    let (ln, vals, prog, gen): (Rc<Linked>, &'static [u32], u32, u32) = if c.fixed.is_some() { match one::program(c) { Some(p) => p, None => return } } else {
        let p = match c.s().pr.get(&c.prog) { Some(p) => p, None => return };
        match &p.linked { Some(l) => (l.clone(), &p.vals, c.prog, p.gen), None => { c.fail(INVALID_OPERATION); return; } }
    };
    let flushed = c.fd != 0 && ln.samps.iter().any(|(slot, _)| { let u = vals[*slot as usize] as usize % UNITS; (0..5).any(|k| c.units[u][k] != 0 && c.being(c.units[u][k])) });
    // reading from what is being drawn: what was drawn before has to be there
    if flushed { c.flush(); }
    let pass = match c.target() { Some(p) => p, None => return };
    let same = !c.dirty && c.last.is_some();
    // ---- pictures and blocks ----
    let (mut tex, mut blk) = (vec![], vec![]);
    // textureSize() needs them, too, although it reads nothing
    let asks = |c: &super::code::Code| c.pre.iter().chain(&c.run).any(|i| i.o == super::ir::O::TexSize);
    if !same || !ln.vert.tx.is_empty() || !ln.blocks.is_empty() || asks(&ln.vert) || asks(&ln.frag.code) {
        for (slot, kind) in &ln.samps {
            let u = vals[*slot as usize] as usize % UNITS;
            let k = match kind.dim { Dim::D2 => 0, Dim::Cube => 1, Dim::D3 => 2, Dim::Array => 3, Dim::Ext => 4 };
            let n = c.units[u][k];
            let t = c.known(n, k);
            let s = c.s();
            let own = s.samp.get(&c.usamp[u]).copied();
            tex.push(s.tex.get_mut(&t).unwrap().look(own.as_ref()));
        }
        let s = c.s();
        for b in &ln.blocks { let r = c.ubind[b.binding.get() as usize % 36]; blk.push(match s.buf.get(&r.buf) { Some(b) => { let len = if r.len == 0 { b.d.len().saturating_sub(r.off) } else { r.len }; (b.d.clone(), r.off, len) } None => (Rc::new(vec![]), 0, 0) }); }
    }
    let tp: Vec<*const Snap> = tex.iter().map(|t| &**t as *const Snap).collect();
    let bp: Vec<(*const u8, usize)> = blk.iter().map(|(d, o, n)| (d.as_ptr().wrapping_add(*o), (*n).min(d.len().saturating_sub(*o)))).collect();
    let env = Env { uni: vals, blk: &bp, tex: &tp, up: 1. };
    // ---- which vertices ----
    let mut t = std::mem::take(&mut c.tmp);
    t.elems.clear();
    let (mut lo, mut hi) = (u32::MAX, 0u32);
    let mut cuts = false;
    let direct = match src {
        Source::Arrays(first) => { lo = first.max(0) as u32; hi = lo + n as u32 - 1; true }
        Source::Elements(ty, ptr) => {
            let (z, none) = match ty { 0x1401 => (1, 0xff), 0x1403 => (2, 0xffff), 0x1405 => (4, u32::MAX), _ => { c.tmp = t; c.fail(INVALID_ENUM); return; } };
            let elem = c.v().elem;
            let (p, len) = if elem != 0 { match c.s().buf.get(&elem) { Some(b) => (b.d.as_ptr().wrapping_add(ptr as usize), b.d.len().saturating_sub(ptr as usize)), None => (std::ptr::null(), 0) } } else { (ptr as usize as *const u8, usize::MAX) };
            if p.is_null() || (p as usize) < 4096 { c.tmp = t; if elem == 0 { c.fail(INVALID_OPERATION); } return; }
            let m = n.min(len / z);
            unsafe { match z { 1 => t.elems.extend((0..m).map(|i| *p.add(i) as u32)), 2 => t.elems.extend((0..m).map(|i| (p as *const u16).add(i).read_unaligned() as u32)), _ => t.elems.extend((0..m).map(|i| (p as *const u32).add(i).read_unaligned())) } }
            let on = c.restart;
            for i in &t.elems { if on && *i == none { cuts = true; } else { lo = lo.min(*i); hi = hi.max(*i); } }
            if cuts { for i in t.elems.iter_mut() { if *i == none { *i = u32::MAX; } } }
            false
        }
    };
    if lo > hi { c.tmp = t; return; }
    // few of many: then one after the other, as they come
    let sparse = !direct && (hi - lo) as usize > n * 3 + 256;
    let each = if direct { n } else if sparse { t.elems.len() } else { (hi - lo + 1) as usize };
    // ---- vertex shader ----
    let v = c.v().clone();
    let bufs = c.s();
    let arrays: [(*const u8, usize); ATTRS] = std::array::from_fn(|i| { let a = &v.at[i]; if a.buf != 0 { match bufs.buf.get(&a.buf) { Some(b) => (b.d.as_ptr().wrapping_add(a.ptr as usize), b.d.len().saturating_sub(a.ptr as usize)), None => (std::ptr::null(), 0) } } else if a.ptr < 4096 { (std::ptr::null(), 0) } else { (a.ptr as usize as *const u8, usize::MAX) } });
    let code = &ln.vert;
    let keep = matches!(&c.vsh, Some((p, g, _)) if *p == prog && *g == gen) && ln.blocks.is_empty() && !code.pre.iter().any(|i| i.o == super::ir::O::TexSize);
    if !keep { let mut f = c.vsh.take().map_or(vec![], |x| x.2); once(code, vals, &env, &mut f); c.vsh = Some((prog, gen, f)); }
    let file = c.vsh.as_ref().unwrap().2.as_ptr();
    if t.regs.len() < code.nreg * STRIDE { t.regs.resize(code.nreg * STRIDE, ZERO); }
    let nv = ln.frag.nv;
    let rec = HEAD + nv;
    let view = c.view;
    let (hw, hh) = (view[2] as f32 * 0.5, view[3] as f32 * 0.5);
    let (cx, cy) = (view[0] as f32 + hw, view[1] as f32 + hh);
    let (za, zb) = ((c.far - c.near) * 0.5, (c.far + c.near) * 0.5);
    let up = if pass.flip { -1. } else { 1. };
    let cyy = if pass.flip { pass.h as f32 - cy } else { cy };
    let xfb = c.xfbs.get(&c.xfb).map_or(false, |x| x.on && !x.stop);
    let mut solid = None;
    for k in 0..inst {
        let from = pass.vtx.len();
        if from + each * rec > 1 << 28 { c.fail(OUT_OF_MEMORY); break; }
        pass.vtx.resize(from + each * rec, 0);
        t.code.clear();
        t.code.resize(each, 0);
        t.clip.clear();
        t.clip.resize(each, [0.; 4]);
        let mut at = 0;
        while at < each {
            let m = (each - at).min(128);
            let chunks = m.div_ceil(8);
            t.ids.clear();
            t.ids.extend((at..at + m).map(|i| if sparse { let e = t.elems[i]; if e == u32::MAX { lo } else { e.wrapping_add(base as u32) } } else { (lo + i as u32).wrapping_add(base as u32) }));
            let last = *t.ids.last().unwrap();
            t.ids.resize(chunks * 8, last);
            let regs = t.regs.as_mut_ptr();
            for (i, reg) in &ln.vin {
                let o = unsafe { regs.add(*reg as usize * STRIDE) as *mut u32 };
                match i {
                    Vin::Vertex => for (k, i) in t.ids.iter().enumerate() { unsafe { *o.add(k) = *i; } },
                    Vin::Instance => for i in 0..chunks * 8 { unsafe { *o.add(i) = k as u32; } },
                    Vin::Attr(l, part) => {
                        let (a, l) = (&v.at[*l as usize], *l as usize);
                        if !a.on { let x = c.cur[l][*part as usize]; for i in 0..chunks * 8 { unsafe { *o.add(i) = x; } } continue; }
                        let (p, len) = arrays[l];
                        if p.is_null() { for i in 0..chunks * 8 { unsafe { *o.add(i) = 0; } } continue; }
                        if a.div > 0 { let i = [(k + first_inst) as u32 / a.div]; let mut x = 0; unsafe { fetch(a, p, len, *part as usize, &i, &mut x); for i in 0..chunks * 8 { *o.add(i) = x; } } } else { unsafe { fetch(a, p, len, *part as usize, &t.ids, o); } }
                    }
                }
            }
            let mut live = [W([!0; 8]); 16];
            unsafe { run(&code.run, &code.tx, regs, file, chunks, STRIDE, 0, live.as_mut_ptr(), &env, none()); }
            let get = |o: u16, j: usize| -> W { unsafe { if o == NOWHERE { ZERO } else if o & SHARED != 0 { *file.add((o & !SHARED) as usize) } else { *regs.add(o as usize * STRIDE + j) } } };
            for j in 0..chunks {
                let p: [Fl; 4] = std::array::from_fn(|i| fl(&get(code.out[i], j)));
                let iw: Fl = each!(k, 1. / p[3][k]);
                let x: Fl = each!(k, p[0][k] * iw[k] * hw + cx);
                let y: Fl = each!(k, p[1][k] * iw[k] * hh * up + cyy);
                let z: Fl = each!(k, p[2][k] * iw[k] * za + zb);
                let n = (m - j * 8).min(8);
                for k in 0..n {
                    let (px, py, pz, w) = (p[0][k], p[1][k], p[2][k], p[3][k]);
                    let mut e = 0;
                    if px < -w { e |= LEFT; } if px > w { e |= RIGHT; } if py < -w { e |= LOW; } if py > w { e |= HIGH; } if pz < -w { e |= NEAR; } if pz > w { e |= FAR; }
                    if !(w > 1e-7) { e |= BEHIND; } else if !(x[k].abs() < G && y[k].abs() < G) { e |= WIDE; }
                    let i = at + j * 8 + k;
                    t.code[i] = e;
                    t.clip[i] = [px, py, pz, w];
                    if e & CUT == 0 { let o = &mut pass.vtx[from + i * rec..][..HEAD]; o[0] = fix(x[k]); o[1] = fix(y[k]); o[2] = b(z[k]); o[3] = b(iw[k]); }
                }
                if mode == 0 { let z = fl(&get(code.out[4], j)); SIZES.with(|s| { let mut s = s.borrow_mut(); s.resize(each, 1.); for k in 0..n { s[at + j * 8 + k] = z[k]; } }); }
                for q in 0..nv { let w = get(code.out[ln.first + q], j); for k in 0..n { pass.vtx[from + (at + j * 8 + k) * rec + HEAD + q] = w.0[k]; } }
            }
            if xfb { feed(c, &ln, &get, m); }
            at += m;
        }
        if c.nodraw { pass.vtx.truncate(from); continue; }
        // ---- how the triangles are drawn; the vertices have a say in that ----
        if solid.is_none() {
            let s = c.mix[0].on && covers(&c.mix[0]) && pass.bufs.len() == 1 && match &ln.frag.quick {
                Some(q) if q.vz[3] == NOWHERE && (ln.frag.nv > 0 || q.samp != NOWHERE || q.vy[3] == NOWHERE) => {
                    let tx = if same { pass.draws[c.last.unwrap().d as usize].tex.clone() } else { vec![] };
                    let tx = if same { &tx } else { &tex };
                    let t = q.t[3] == 4 || q.samp != NOWHERE && q.t[3] == 3 && tx[q.samp as usize].opaque;
                    t && (q.vy[3] == NOWHERE || (0..each).all(|i| pass.vtx[from + i * rec + HEAD + q.vy[3] as usize] == b(1.)))
                }
                _ => false,
            };
            solid = Some(s);
            let old = c.last;
            if !(same && old.unwrap().solid == s) {
                let shared = match old { Some(l) if l.prog == prog && l.gen == gen && ln.blocks.is_empty() && !ln.frag.code.pre.iter().any(|i| i.o == super::ir::O::TexSize) => l.shared, _ => { once(&ln.frag.code, vals, &env, &mut t.file); let at = pass.shared.len(); pass.shared.extend(t.file[..ln.frag.code.nsh].iter().map(|w| w.0[0])); at } };
                if same && tex.is_empty() { tex = pass.draws[old.unwrap().d as usize].tex.clone(); }
                let mut d = state(c, pass, &ln);
                d.shared = shared;
                d.tex = std::mem::take(&mut tex);
                if ln.frag.code.looks { d.uni = Some(Rc::new(vals.to_vec())); d.blk = blk.clone(); }
                // is the last factor of alpha one?
                let one = ln.frag.quick.map_or(true, |q| pass.shared[shared + q.sh[3] as usize] == b(1.) && pass.shared[shared + q.ad[3] as usize] & 0x7fff_ffff == 0);
                if s && one { for m in d.mix.iter_mut() { m.on = false; } }
                pass.draws.push(d);
                c.last = Some(Last { d: pass.draws.len() as u32 - 1, solid: s, prog, gen, shared });
                c.dirty = false;
            }
        }
        let di = c.last.unwrap().d;
        let d = &pass.draws[di as usize];
        let hides = d.ztest.is_none() && d.stencil.is_none() && !pass.deep && d.query.is_none() && pass.bufs.len() == 1 && !ln.frag.code.kills && !d.mix[0].on && (d.mix[0].mask == 15 || !pass.bufs[0].f.alpha() && d.mix[0].mask & 7 == 7);
        // ---- triangles ----
        let mut a = Asm { c, pass, d: di, from, rec, nv, flat: ln.frag.flat, code: &t.code, clip: &t.clip, hides, hw, hh, cx, cyy, up, za, zb };
        let ix = |i: usize| -> usize { if direct || sparse { i } else { (t.elems[i] - lo) as usize } };
        let total = if direct { n } else { t.elems.len() };
        if !cuts { a.list(mode, 0, total, &ix, &ln); } else { let mut s = 0; for e in 0..=total { if e == total || t.elems[e] == u32::MAX { a.list(mode, s, e - s, &ix, &ln); s = e + 1; } } }
    }
    if c.query[0] | c.query[1] != 0 { for q in c.query { if let Some(q) = c.queries.get_mut(&q) { q.0 = 1; } } }
    c.tmp = t;
    if pass.vtx.capacity() > 1 << 20 && pass.vtx.len() * 2 < pass.vtx.capacity() { pass.vtx.shrink_to(pass.vtx.len() * 3 / 2); }
}
#[inline(always)] fn fix(v: f32) -> u32 { (v * SUB).round_ties_even() as i32 as u32 }

/// The state of the context as a draw call needs it
fn state(c: &Context, p: &mut Pass, ln: &Linked) -> Draw {
    let (v, s) = (c.view, c.scis);
    let mut r = [v[0], v[1], v[0].saturating_add(v[2]), v[1].saturating_add(v[3])];
    if c.sci { r = [r[0].max(s[0]), r[1].max(s[1]), r[2].min(s[0].saturating_add(s[2])), r[3].min(s[1].saturating_add(s[3]))]; }
    let clip = place(p, r);
    let ztest = if c.ztest && p.z.is_some() && !(c.zfunc == 7 && !c.zmask) { Some(c.zfunc) } else { None };
    let stencil = if c.sttest && p.st.is_some() { Some(c.sten) } else { None };
    if ztest.is_some() || stencil.is_some() { p.deep = true; }
    let to = if c.fd == 0 { vec![Some(0)] } else { c.fbos[&c.fd].to.clone() };
    let mix = (0..p.bufs.len().max(1)).map(|i| { let mut m = c.mix[i.min(DRAWS - 1)]; if to.get(i).copied().flatten().is_none() { m.mask = 0; } if !m.on { m = Mix { mask: m.mask, ..Mix::default() }; } m }).collect();
    Draw { frag: ln.frag.clone(), clip, ztest, zwrite: c.zmask, offset: if c.poff { Some(c.poly) } else { None }, stencil, mix, ..Default::default() }
}
/// A rectangle of the window in pixels of the target
pub fn place(p: &Pass, r: [i32; 4]) -> [i32; 4] { let r = if p.flip { [r[0], p.h - r[3], r[2], p.h - r[1]] } else { r }; [r[0].max(0), r[1].max(0), r[2].min(p.w), r[3].min(p.h)] }

/// glClear and its relatives. What is drawn before can be forgotten if all of it goes.
pub fn clear(c: &mut Context, col: Vec<(u8, [u32; 4])>, z: Option<f32>, st: Option<u8>) {
    let p = match c.target() { Some(p) => p, None => return };
    if c.nodraw { return; }
    let z = z.filter(|_| p.z.is_some() && c.zmask);
    let wm = c.sten[0].wmask;
    let st = st.filter(|_| p.st.is_some() && wm != 0);
    let whole = place(p, [0, 0, i32::MAX, i32::MAX]);
    let s = c.scis;
    let r = if c.sci { place(p, [s[0], s[1], s[0].saturating_add(s[2]), s[1].saturating_add(s[3])]) } else { place(p, [0, 0, p.w, p.h]) };
    let full = r == [0, 0, p.w, p.h] || r == whole;
    let to = if c.fd == 0 { vec![Some(0)] } else { c.fbos[&c.fd].to.clone() };
    let col: Vec<_> = col.into_iter().filter(|k| (k.0 as usize) < p.bufs.len() && to.get(k.0 as usize).copied().flatten().is_some()).collect();
    let plain = |i: usize, p: &Pass| { let m = c.mix[i.min(DRAWS - 1)].mask; m == 15 || m & 7 == 7 && !p.bufs[i].f.alpha() };
    let all = full && (0..p.bufs.len()).all(|i| plain(i, p) && col.iter().any(|k| k.0 as usize == i)) && (!p.deep || (p.z.is_none() || z.is_some()) && (p.st.is_none() || st.is_some() && wm == 255));
    if all && !p.empty() { for b in &mut p.bins { b.clear(); } p.prims.clear(); p.vtx.clear(); p.draws.clear(); p.shared.clear(); c.last = None; c.dirty = true; if p.deep { p.deep = c.fd != 0; } }
    // textures and renderbuffers have to get the depth, windows only if somebody asks for it
    if (z.is_some() || st.is_some()) && c.fd != 0 { p.deep = true; }
    let mut w = Wipe::default();
    for (i, v) in col { if full && p.empty() && plain(i as usize, p) { p.bufs[i as usize].start = Start::Value(v); } else { w.col.push((i, v)); } }
    if let Some(z) = z { if full && (p.empty() || !p.deep) { p.z = Some(Start::Value([b(z), 0, 0, 0])); } else { w.z = Some(z); } }
    if let Some(v) = st { if full && wm == 255 && (p.empty() || !p.deep) { p.st = Some(Start::Value([v as u32, 0, 0, 0])); } else { w.st = Some((v, wm)); } }
    if w.col.is_empty() && w.z.is_none() && w.st.is_none() { return; }
    if w.z.is_some() || w.st.is_some() { p.deep = true; }
    let mix = c.mix.to_vec();
    p.draws.push(Draw { clip: r, mix, wipe: Some(w), ..Default::default() });
    p.wipe(p.draws.len() as u32 - 1, false);
    c.last = None;
    c.dirty = true;
}
/// Transform feedback: write what the vertex shader gave to buffers.
fn feed(c: &mut Context, ln: &Linked, get: &impl Fn(u16, usize) -> W, m: usize) {
    let sep = c.s().pr.get(&c.prog).map_or(false, |p| p.sep);
    let x = c.xfbs.get_mut(&c.xfb).unwrap();
    let n = x.n;
    let bind = x.bind;
    x.n += m;
    let total: usize = ln.xfb.iter().map(|v| v.2.len() * 4).sum();
    let mut at = 0;
    for (i, (_, _, o)) in ln.xfb.iter().enumerate() {
        let r = bind[if sep { i.min(3) } else { 0 }];
        let (stride, off) = if sep { (o.len() * 4, 0) } else { (total, at) };
        at += o.len() * 4;
        let b = match c.s().buf.get_mut(&r.buf) { Some(b) => Rc::make_mut(&mut b.d), None => continue };
        let end = if r.len == 0 { b.len() } else { (r.off + r.len).min(b.len()) };
        for (k, o) in o.iter().enumerate() { for v in 0..m { let p = r.off + (n + v) * stride + off + k * 4; if p + 4 <= end { b[p..p + 4].copy_from_slice(&get(*o, v / 8).0[v % 8].to_le_bytes()); } } }
    }
}

struct Asm<'a> { c: &'a Context, pass: &'a mut Pass, d: u32, from: usize, rec: usize, nv: usize, flat: usize, code: &'a [u8], clip: &'a [[f32; 4]], hides: bool, hw: f32, hh: f32, cx: f32, cyy: f32, up: f32, za: f32, zb: f32 }
impl Asm<'_> {
    fn list(&mut self, mode: u32, s: usize, n: usize, ix: &impl Fn(usize) -> usize, ln: &Linked) {
        let i = |k: usize| ix(s + k);
        match mode {
            0 => for k in 0..n { self.point(i(k), ln); },
            1 => for k in 0..n / 2 { self.segment(i(k * 2), i(k * 2 + 1)); },
            2 | 3 => { if n < 2 { return; } for k in 0..n - 1 { self.segment(i(k), i(k + 1)); } if mode == 2 && n > 2 { self.segment(i(n - 1), i(0)); } }
            4 => for k in 0..n / 3 { self.tri(i(k * 3), i(k * 3 + 1), i(k * 3 + 2)); },
            5 => for k in 0..n.saturating_sub(2) { if k & 1 == 0 { self.tri(i(k), i(k + 1), i(k + 2)); } else { self.tri(i(k + 1), i(k), i(k + 2)); } },
            _ => for k in 1..n.saturating_sub(1) { self.tri(i(0), i(k), i(k + 1)); },
        }
    }
    #[inline]
    fn tri(&mut self, a: usize, b: usize, c: usize) {
        let (x, y, z) = (self.code[a], self.code[b], self.code[c]);
        if x & y & z & OUTSIDE != 0 { return; }
        if (x | y | z) & CUT != 0 { return self.cut(a, b, c); }
        let v = [a, b, c].map(|i| (self.from + i * self.rec) as u32);
        self.push(v);
    }
    fn push(&mut self, v: [u32; 3]) {
        let p = |i: u32| (self.pass.vtx[i as usize] as i32 as i64, self.pass.vtx[i as usize + 1] as i32 as i64);
        let (a, b, c) = (p(v[0]), p(v[1]), p(v[2]));
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if area == 0 { return; }
        let front = ((area > 0) != self.pass.flip) == self.c.ccw;
        if self.c.cull && (self.c.cullf == 0x408 || (self.c.cullf == 0x404) == front) { return; }
        self.pass.tri(v, self.d, front, self.hides);
    }
    /// A vertex that was not there before
    fn add(&mut self, p: [f32; 4], v: &[u32]) -> u32 {
        let at = self.pass.vtx.len() as u32;
        let iw = 1. / p[3];
        let (x, y) = (p[0] * iw * self.hw + self.cx, p[1] * iw * self.hh * self.up + self.cyy);
        self.pass.vtx.extend([fix(clamp(x, -G - 100., G + 100.)), fix(clamp(y, -G - 100., G + 100.)), b(p[2] * iw * self.za + self.zb), b(iw)]);
        self.pass.vtx.extend(v);
        at
    }
    fn vals(&self, i: usize) -> Vec<u32> { let o = self.from + i * self.rec + HEAD; self.pass.vtx[o..o + self.nv].to_vec() }
    /// How far a point is on the right side of each plane
    fn sides(&self) -> [[f32; 4]; 7] { let (gx, gy) = (2. * (G - 1000.) / self.hw.max(1.) * 0.5, 2. * (G - 1000.) / self.hh.max(1.) * 0.5); [[0., 0., 0., 1.], [0., 0., 1., 1.], [0., 0., -1., 1.], [1., 0., 0., gx], [-1., 0., 0., gx], [0., 1., 0., gy], [0., -1., 0., gy]] }
    fn cut(&mut self, a: usize, b: usize, c: usize) {
        let mut poly: Vec<([f32; 4], Vec<u32>)> = [a, b, c].iter().map(|i| (self.clip[*i], self.vals(*i))).collect();
        let last = poly[2].1.clone();
        for (k, s) in self.sides().iter().enumerate() {
            let e = if k == 0 { 1e-6 } else { 0. };
            let d = |p: &[f32; 4]| p[0] * s[0] + p[1] * s[1] + p[2] * s[2] + p[3] * s[3] - e;
            if poly.iter().all(|p| d(&p.0) >= 0.) { continue; }
            let mut o = vec![];
            for i in 0..poly.len() {
                let (p, q) = (&poly[i], &poly[(i + 1) % poly.len()]);
                let (x, y) = (d(&p.0), d(&q.0));
                if x >= 0. { o.push(p.clone()); }
                if (x >= 0.) != (y >= 0.) {
                    // from the inside out, so that neighbours get the same place
                    let (p, q, x, y) = if x >= 0. { (p, q, x, y) } else { (q, p, y, x) };
                    let t = x / (x - y);
                    if !t.is_finite() { continue; }
                    o.push((std::array::from_fn(|j| p.0[j] + (q.0[j] - p.0[j]) * t), p.1.iter().zip(&q.1).map(|(a, b)| super::math::b(f(*a) + (f(*b) - f(*a)) * t)).collect()));
                }
            }
            poly = o;
            if poly.len() < 3 { return; }
        }
        for p in poly.iter_mut() { p.1[self.flat..].copy_from_slice(&last[self.flat..]); }
        let v: Vec<u32> = poly.iter().map(|p| self.add(p.0, &p.1)).collect();
        for k in 1..v.len() - 1 { self.push([v[0], v[k], v[k + 1]]); }
    }
    fn point(&mut self, i: usize, ln: &Linked) {
        let e = self.code[i];
        if e & (OUTSIDE | BEHIND) != 0 { return; }
        let o = self.from + i * self.rec;
        let r = &self.pass.vtx[o..o + self.rec].to_vec();
        // the size of a point is among what the shader gave, but not among what goes to fragments
        let size = clamp(self.sizes(i), 1., 1024.);
        let h = (size * SUB * 0.5) as i32;
        let (x, y) = (r[0] as i32, r[1] as i32);
        let mut c = [0u32; 4];
        for (k, (sx, sy)) in [(-1, -1), (1, -1), (1, 1), (-1, 1)].into_iter().enumerate() {
            c[k] = self.pass.vtx.len() as u32;
            let mut v = r.clone();
            v[0] = (x + sx * h) as u32;
            v[1] = (y + sy * h) as u32;
            if let Some(p) = ln.point { v[HEAD + p] = b((sx + 1) as f32 * 0.5); let t = (sy + 1) as f32 * 0.5; v[HEAD + p + 1] = b(if self.pass.flip { t } else { 1. - t }); }
            self.pass.vtx.extend(v);
        }
        self.pass.tri([c[0], c[1], c[2]], self.d, true, false);
        self.pass.tri([c[0], c[2], c[3]], self.d, true, false);
    }
    fn sizes(&self, i: usize) -> f32 { SIZES.with(|s| s.borrow().get(i).copied().unwrap_or(1.)) }
    fn segment(&mut self, a: usize, b: usize) {
        let (x, y) = (self.code[a], self.code[b]);
        if x & y & OUTSIDE != 0 { return; }
        let (mut va, mut vb) = ((self.from + a * self.rec) as u32, (self.from + b * self.rec) as u32);
        if (x | y) & CUT != 0 {
            let (mut p, mut q) = ((self.clip[a], self.vals(a)), (self.clip[b], self.vals(b)));
            for (k, s) in self.sides().iter().enumerate() {
                let e = if k == 0 { 1e-6 } else { 0. };
                let d = |p: &[f32; 4]| p[0] * s[0] + p[1] * s[1] + p[2] * s[2] + p[3] * s[3] - e;
                let (dx, dy) = (d(&p.0), d(&q.0));
                if dx < 0. && dy < 0. || dx.is_nan() || dy.is_nan() { return; }
                if dx >= 0. && dy >= 0. { continue; }
                let t = dx / (dx - dy);
                let m = (std::array::from_fn(|j| p.0[j] + (q.0[j] - p.0[j]) * t), p.1.iter().zip(&q.1).map(|(a, b)| super::math::b(f(*a) + (f(*b) - f(*a)) * t)).collect());
                if dx < 0. { p = m; } else { q = m; }
            }
            va = self.add(p.0, &p.1);
            vb = self.add(q.0, &q.1);
        }
        let at = |v: u32, k: usize| self.pass.vtx[v as usize + k] as i32;
        let (dx, dy) = (at(vb, 0) - at(va, 0), at(vb, 1) - at(va, 1));
        let w = (clamp(self.c.line, 1., 64.).round() * SUB * 0.5) as i32;
        // wide in the direction in which it is not long
        let (ox, oy) = if dx.abs() >= dy.abs() { (0, w) } else { (w, 0) };
        let mut c = [0u32; 4];
        let flat: Vec<u32> = { let o = vb as usize + HEAD; self.pass.vtx[o + self.flat..o + self.nv].to_vec() };
        for (k, (v, s)) in [(va, -1), (vb, -1), (vb, 1), (va, 1)].into_iter().enumerate() {
            c[k] = self.pass.vtx.len() as u32;
            let mut r = self.pass.vtx[v as usize..v as usize + self.rec].to_vec();
            r[0] = (r[0] as i32 + s * ox) as u32;
            r[1] = (r[1] as i32 + s * oy) as u32;
            r[HEAD + self.flat..].copy_from_slice(&flat);
            self.pass.vtx.extend(r);
        }
        self.pass.tri([c[0], c[1], c[2]], self.d, true, false);
        self.pass.tri([c[0], c[2], c[3]], self.d, true, false);
    }
}
thread_local! { static SIZES: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(vec![]) }; }
