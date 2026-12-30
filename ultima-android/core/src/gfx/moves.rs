//! Trees at random that are changed at random: what is copied and what is painted has to give the same picture as painting everything.
//! TINYDROID_SEEDS=<first>,<how many> looks at others than usual, TINYDROID_LOUD=1..3 says what happens.
use super::{canvas::*, damage::{plan, replaced, shift, Walk}, font::*, geom::*, paint::*};
use std::{cell::RefCell, rc::Rc};
const W: i32 = 360;
const H: i32 = 640;
type N = Rc<RefCell<Node>>;
fn node(l: i32, t: i32, w: i32, h: i32, ops: Vec<Op>) -> N { let mut n = Node::new("n"); (n.l, n.t, n.r, n.b) = (l, t, l + w, t + h); n.ops = Rc::new(ops); n.valid = true; n.ver = 1; n.seen.set((IRect::new(-9999, -9999, 9999, 9999), 0, 0)); Rc::new(RefCell::new(n)) }
fn noise(w: i32, h: i32, f: Fmt) -> Rc<Bmp> { let mut r = 0x1234_5678_9abc_def1u64; let mut d = Vec::with_capacity((w * h) as usize * f.bpp()); while d.len() < (w * h) as usize * f.bpp() { r ^= r << 13; r ^= r >> 7; r ^= r << 17; if f == Fmt::Rgba { d.extend_from_slice(&((r as u32) | 0xff00_0000).to_le_bytes()); } else { d.extend_from_slice(&(r as u16).to_le_bytes()); } } let b = Bmp::with(w, h, f, d); b.opaque.set(true); Rc::new(b) }
/// As view::paint does it: bands of so many lines, or only a part
fn picture(root: &N, px: &mut [u32], band: i32, part: IRect) { let mut t = part.t; while t < part.b { let p = IRect::new(part.l, t, part.r, (t + band).min(part.b)); let mut r = Ren::new(Target { p: px.as_mut_ptr() as *mut u8, w: W, h: H, stride: W as usize * 4, fmt: Fmt::Rgba }, p).part(p, Some(0)); r.node(root); while r.restore() {} r.settle(); t = p.b; } done(); }

fn ink(c: u32) -> Rc<Paint> { Rc::new(Paint { color: c, flags: F_AA | F_FILTER, ..Default::default() }) }
struct R(u64);
impl R { fn n(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 } fn to(&mut self, n: u64) -> u64 { self.n() % n } fn f(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * (self.to(1 << 20) as f32 / (1 << 20) as f32) } }

/// The same command once more, with other memory
fn dup(o: &Op) -> Op {
    let q = |p: &Rc<Paint>| Rc::new((**p).clone());
    match o {
        Op::Save => Op::Save, Op::Restore => Op::Restore, Op::Layer(b, a, p) => Op::Layer(*b, *a, p.as_ref().map(q)),
        Op::Concat(m) => Op::Concat(m.clone()), Op::SetMatrix(m) => Op::SetMatrix(m.clone()), Op::Translate(x, y) => Op::Translate(*x, *y), Op::Scale(x, y) => Op::Scale(*x, *y),
        Op::ClipRect(r, k) => Op::ClipRect(*r, *k), Op::ClipPath(p, k) => Op::ClipPath(Rc::new((**p).clone()), *k),
        Op::Color(c, m) => Op::Color(*c, *m), Op::Paint(p) => Op::Paint(q(p)), Op::Rect(r, p) => Op::Rect(*r, q(p)), Op::RRect(r, x, y, p) => Op::RRect(*r, *x, *y, q(p)), Op::Oval(r, p) => Op::Oval(*r, q(p)), Op::Path(w, p) => Op::Path(Rc::new((**w).clone()), q(p)),
        Op::Line(l, p) => Op::Line(*l, q(p)), Op::Lines(l, p) => Op::Lines(l.clone(), q(p)), Op::Points(l, p) => Op::Points(l.clone(), q(p)),
        Op::Image(b, s, d, p) => Op::Image(b.clone(), *s, *d, p.as_ref().map(q)), Op::ImageM(b, m, p) => Op::ImageM(b.clone(), m.clone(), p.as_ref().map(q)),
        Op::Text(r, x, y, p) => Op::Text(r.clone(), *x, *y, q(p)), Op::Node(n) => Op::Node(n.clone()), Op::Barrier(b) => Op::Barrier(*b), Op::Tex(t) => Op::Tex(t.clone()), Op::Custom(d) => Op::Custom(d.clone()),
    }
}
thread_local! { static ROUND: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
fn record(n: &N, ops: Vec<Op>) { replaced(&mut n.borrow_mut(), Rc::new(ops), ROUND.with(|r| r.get())); }
fn again(n: &N) -> Vec<Op> { n.borrow().ops.iter().map(dup).collect() }
fn all(n: &N, out: &mut Vec<N>) { out.push(n.clone()); for o in n.borrow().ops.iter() { if let Op::Node(c) = o { all(c, out); } } }
fn tell(n: &N, deep: usize) { let n = n.borrow(); let pad = "  ".repeat(deep); println!("{pad}node {} {},{} {}x{} clip {} alpha {:.2} layer {} lpaint {:?} t {:.2},{:.2} s {:.2},{:.2} rot {:.1} elev {:.1} outline {} {} seen {:?}", n.id, n.l, n.t, n.r - n.l, n.b - n.t, n.clip, n.alpha, n.layer, n.lpaint.as_ref().map(|p| (p.mode, p.color >> 24)), n.tx, n.ty, n.sx, n.sy, n.rot, n.elev, match &n.outline { Outline::Round(r, k, _) => format!("{r:?} {k:.1}"), _ => String::new() }, n.clip_outline, n.seen.get().0);
    for o in n.ops.iter() { let p = |p: &Rc<Paint>| format!("mode {} style {} width {:.1} cap {} join {} color {:x} shader {} filter {}", p.mode, p.style, p.width, p.cap, p.join, p.color, p.shader.is_some(), p.filter.is_some()); match o { Op::Node(c) => tell(c, deep + 1), Op::Rect(r, q) => println!("{pad}  rect {r:?} {}", p(q)), Op::RRect(r, a, _, q) => println!("{pad}  rrect {r:?} {a:.1} {}", p(q)), Op::Oval(r, q) => println!("{pad}  oval {r:?} {}", p(q)), Op::Text(_, x, y, q) => println!("{pad}  text {x:.1},{y:.1} {}", p(q)), Op::Image(b, _, d, q) => println!("{pad}  image {}x{} {:?} to {d:?} {}", b.w, b.h, b.fmt, q.as_ref().map_or(String::new(), p)), Op::Color(c, m) => println!("{pad}  colour {c:x} mode {m}"), Op::Translate(x, y) => println!("{pad}  translate {x},{y}"), Op::ClipRect(r, _) => println!("{pad}  clip {r:?}"), Op::Save => println!("{pad}  save"), Op::Restore => println!("{pad}  restore"), _ => {} } } }
/// Trees at random that are changed at random: what is copied and what is painted must give the same picture as painting everything.
#[test]
fn as_if_painted() {
    // letters only with a system image: TINYDROID_SYS=<image>
    let f = std::env::var("TINYDROID_SYS").ok().map(|p| { let d: &'static [u8] = Box::leak(std::fs::read(format!("{p}/system/fonts/Roboto-Regular.ttf")).unwrap().into_boxed_slice()); Rc::new(Font::open(d, 0, "f", 1).unwrap()) });
    let run = |s: &str, size: f32| -> Rc<Run> { let Some(f) = &f else { return Rc::new(Run { gs: vec![], fonts: vec![], width: 0., size, sx: 1., skew: 0. }) }; let mut x = 0.; let gs = s.chars().map(|c| { let g = f.glyph(c as u32); let r = G::new(g, 0, x, 0.); x += (f.advance(g) * size).round(); r }).collect(); Rc::new(Run { gs, fonts: vec![(f.clone(), false, false)], width: x, size, sx: 1., skew: 0. }) };
    let soft;
    { let b = Bmp::with(90, 70, Fmt::Rgba, vec![0; 90 * 70 * 4]); let mut r = R(77); { let mut p = b.px.borrow_mut(); for q in p.chunks_exact_mut(4) { let a = r.to(256) as u32; q[3] = a as u8; for k in 0..3 { q[k] = (r.to(256) as u32 * a / 255) as u8; } } } soft = Rc::new(b); }
    let pics = [noise(64, 64, Fmt::Rgb565), noise(150, 110, Fmt::Rgba), soft, noise(48, 48, Fmt::A8)];
    let modes: Vec<u8> = (0..=17).collect();
    let (from, n) = std::env::var("TINYDROID_SEEDS").ok().and_then(|v| { let (a, b) = v.split_once(',')?; Some((a.parse().ok()?, b.parse().ok()?)) }).unwrap_or((1u64, 60u64));
    let (steps, loud) = (12, std::env::var("TINYDROID_LOUD").map_or(0, |v| v.parse().unwrap_or(0)));
    let full = IRect::new(0, 0, W, H);
    let mut px = vec![0u32; (W * H) as usize];
    let mut q = px.clone();
    let (mut bad, mut count, mut moves, mut painted, mut copied, mut most, mut time) = (0, 0u64, 0u64, 0i64, 0i64, 0usize, 0f64);
    fn paint(r: &mut R, modes: &[u8]) -> Rc<Paint> {
        let mut p = Paint { color: if r.to(2) == 0 { r.n() as u32 | 0xff00_0000 } else { r.n() as u32 }, flags: F_AA | if r.to(4) > 0 { F_FILTER } else { 0 }, ..Default::default() };
        if r.to(3) == 0 { p.mode = modes[r.to(modes.len() as u64) as usize]; } else { p.mode = SRC_OVER; }
        if r.to(4) == 0 { p.style = 1; p.width = r.f(0.5, 12.); p.cap = r.to(3) as u8; p.join = r.to(3) as u8; }
        if r.to(3) == 0 { let cs: Vec<u32> = (0..2 + r.to(3)).map(|_| if r.to(2) == 0 { r.n() as u32 } else { r.n() as u32 | 0xff00_0000 }).collect(); let kind = match r.to(6) { 0 => Kind::Sweep((r.f(0., 400.), r.f(0., 400.))), 1 => Kind::Radial((r.f(0., 400.), r.f(0., 400.)), r.f(10., 500.)), _ => Kind::Linear((r.f(0., 200.), r.f(0., 200.)), (r.f(200., 700.), r.f(0., 700.))) }; p.shader = Some(Rc::new(Shader { kind, local: if r.to(2) == 0 { Matrix::ID } else { Matrix::translate(r.f(-50., 50.), r.f(-50., 50.)).mul(&Matrix::rotate(r.f(0., 90.))) }, lut: ramp(&cs, None), tile: if r.to(3) == 0 { r.to(4) as _ } else { 0 } })); }
        if r.to(12) == 0 { p.filter = Some(Rc::new(Filter::Blend(r.n() as u32 | 0xff00_0000, 5))); }
        Rc::new(p)
    }
    fn list(r: &mut R, depth: u32, run: &dyn Fn(&str, f32) -> Rc<Run>, pics: &[Rc<Bmp>], modes: &[u8]) -> Vec<Op> {
        let mut o = vec![];
        for _ in 0..1 + r.to(6) {
            let (l, t) = (r.f(-60., 320.), r.f(-60., 560.));
            let mut q = Rect::new(l, t, l + r.f(1., 500.), t + r.f(1., 400.));
            if r.to(2) == 0 { q = Rect::new(q.l.round(), q.t.round(), q.r.round() + 1., q.b.round() + 1.); }
            // lines, points and letters filled with a picture, whose pixels may change, too
            if r.to(12) == 0 {
                let p = Rc::new(Paint { style: 1, width: r.f(4., 40.), flags: F_AA | F_FILTER, shader: Some(Rc::new(Shader { kind: Kind::Image(pics[r.to(3) as usize].clone(), 1, 1), local: Matrix::ID, lut: vec![], tile: 0 })), ..Default::default() });
                o.push(match r.to(4) { 0 => Op::Line([q.l, q.t, q.r, q.b], p), 1 => Op::Lines(Rc::new([q.l, q.t, q.r, q.b]), p), 2 => Op::Points(Rc::new([q.l, q.t, q.r, q.b]), p), _ => Op::Text(run("Tinydroid", 60.), q.l, q.t, p) });
                continue;
            }
            match r.to(10) {
                0 | 1 => o.push(Op::Rect(q, paint(r, modes))),
                2 | 3 => { let k = r.f(1., 60.); o.push(Op::RRect(q, k, k, paint(r, modes))) }
                4 => o.push(Op::Oval(q, paint(r, modes))),
                5 => o.push(Op::Text(run("Tinydroid 123", r.f(12., 50.)), q.l, q.t, paint(r, modes))),
                6 | 7 => { let b = &pics[r.to(pics.len() as u64) as usize]; let s = Rect::new(0., 0., b.w as f32, b.h as f32); let q = if r.to(3) == 0 { Rect::new(q.l, q.t, q.l + b.w as f32, q.t + b.h as f32) } else { q }; o.push(Op::Image(b.clone(), s, q, if r.to(4) == 0 { None } else { Some(paint(r, modes)) })) }
                _ if depth > 0 => {
                    let c = list(r, depth - 1, run, pics, modes);
                    let n = node(q.l as i32, q.t as i32, q.w() as i32 + 1, q.h() as i32 + 1, c);
                    { let mut m = n.borrow_mut(); m.clip = r.to(2) == 0; if r.to(3) == 0 { m.outline = Outline::Round(IRect::new(0, 0, q.w() as i32 + 1, q.h() as i32 + 1), r.f(0., 40.), 1.); m.clip_outline = r.to(3) > 0; m.elev = if r.to(2) == 0 { r.f(0., 20.) } else { 0. }; }
                      if r.to(3) == 0 { m.alpha = r.f(0., 1.); } if r.to(4) == 0 { m.layer = 2; } if r.to(6) == 0 { m.layer = 2; m.lpaint = Some(paint(r, modes)); } }
                    o.push(Op::Node(n));
                }
                _ => o.push(Op::Color(r.n() as u32, SRC_OVER)),
            }
        }
        o
    }

    for seed in from..from + n {
        let mut r = R(seed * 0x9e37_79b9_7f4a_7c15 | 1);
        for _ in 0..8 { r.n(); }
        let mut round = 1;
        // a window: something behind, a list with a clip, bars on top of it
        let post = |r: &mut R, t: i32, h: i32| -> N { let mut o = vec![]; if r.to(2) == 0 { o.push(Op::Rect(Rect::new(0., 0., W as f32, h as f32), Rc::new(Paint { color: 0xffff_ffff, flags: F_AA, ..Default::default() }))); } o.extend(list(r, 2, &run, &pics, &modes)); let n = node(0, t, W, h, o); if r.to(3) > 0 { n.borrow_mut().clip = false; } n };
        let mut posts: Vec<N> = vec![];
        let mut end = 100 - r.to(200) as i32;
        while end < H { let h = 100 + r.to(500) as i32; posts.push(post(&mut r, end, h)); end += h; }
        let mut scroll = 0;
        let lines = |posts: &[N], scroll: i32, inside: bool| -> Vec<Op> { let mut o = vec![]; if inside { o.push(Op::Save); o.push(Op::ClipRect(Rect::new(0., 20., W as f32, 500.), 1)); o.push(Op::Translate(0., -scroll as f32)); } for p in posts { o.push(Op::Node(p.clone())); } if inside { o.push(Op::Restore); } o };
        let inside = r.to(3) == 0;
        let flow = node(0, 60 + r.to(100) as i32, W, 500, lines(&posts, 0, inside));
        { let mut m = flow.borrow_mut(); m.clip = r.to(4) > 0; if r.to(4) == 0 { m.layer = 2; } if r.to(5) == 0 { m.outline = Outline::Round(IRect::new(0, 0, W, 500), 40., 1.); m.clip_outline = true; } }
        let top = node(0, 0, W, 110, vec![Op::Color(if r.to(2) == 0 { 0xffff_ffff } else { 0xc0ff_ffff }, SRC_OVER), Op::Text(run("For you", 30.), 60., 70., ink(0xff00_0000))]);
        if r.to(2) == 0 { let mut m = top.borrow_mut(); m.elev = 8.; m.outline = Outline::Round(IRect::new(0, 0, W, 110), 0., 1.); }
        let over = node(210, 450, 120, 120, vec![Op::Color(0xff30_60f0, SRC_OVER), Op::Text(run("+", 60.), 40., 80., ink(!0))]);
        { let mut m = over.borrow_mut(); m.elev = 12.; m.outline = Outline::Round(IRect::new(0, 0, 120, 120), 60., 1.); m.clip_outline = true; }
        let mut o = vec![Op::Color(0xfffa_faff, SRC_OVER)];
        if r.to(6) == 0 { o.extend(list(&mut r, 1, &run, &pics, &modes)); }
        o.push(Op::Barrier(true)); for n in [&flow, &top, &over] { o.push(Op::Node(n.clone())); } o.push(Op::Barrier(false));
        let root = node(0, 0, W, H, o);
        root.borrow_mut().clip = r.to(2) == 0;
        for step in 0..=steps {
            let mut what = String::new();
            if step > 0 { for _ in 0..1 + r.to(3) {
                let mut nodes = vec![]; all(&root, &mut nodes);
                let n = nodes[r.to(nodes.len() as u64) as usize].clone();
                match r.to(16) {
                    0..=5 => { // the list goes on, and what has gone out of sight makes room for what comes
                        let dy = r.to(181) as i32 - 90;
                        what += &format!("scroll {dy}; ");
                        if inside && r.to(2) == 0 { scroll -= dy; } else { for p in &posts { let mut m = p.borrow_mut(); m.t += dy; m.b += dy; } }
                        let mut other = inside;
                        while posts.len() > 1 && posts[0].borrow().b < scroll - 40 { posts.remove(0); other = true; }
                        while posts.last().unwrap().borrow().b < scroll + H { let t = posts.last().unwrap().borrow().b; let h = 100 + r.to(500) as i32; let p = post(&mut r, t, h); posts.push(p); other = true; }
                        if other || r.to(4) == 0 { record(&flow, lines(&posts, scroll, inside)); }
                    }
                    6 => { what += "new content; "; let o = list(&mut r, 1, &run, &pics, &modes); if !Rc::ptr_eq(&n, &root) && !Rc::ptr_eq(&n, &flow) { record(&n, o); } }
                    7 => { what += "one command else; "; let mut o = again(&n); if !o.is_empty() && !Rc::ptr_eq(&n, &flow) { let i = r.to(o.len() as u64) as usize; if !matches!(o[i], Op::Node(_) | Op::Save | Op::Restore | Op::Barrier(_)) { o[i] = Op::Rect(Rect::new(r.f(0., 100.), r.f(0., 100.), r.f(100., 300.), r.f(100., 300.)), paint(&mut r, &modes)); record(&n, o); } } }
                    8 => { what += "one more or less; "; let mut o = again(&n); if !Rc::ptr_eq(&n, &flow) && !o.iter().any(|o| matches!(o, Op::Save | Op::Barrier(_))) { let i = r.to(o.len() as u64 + 1) as usize; if r.to(2) == 0 { let mut l = list(&mut r, 0, &run, &pics, &modes); o.insert(i, l.pop().unwrap()); } else if i < o.len() { o.remove(i); } record(&n, o); } }
                    9 => { what += "recorded again; "; let o = again(&n); record(&n, o); }
                    10 => { let (x, y) = (r.to(41) as i32 - 20, r.to(41) as i32 - 20); what += &format!("{} goes {x},{y}; ", n.borrow().id); let mut m = n.borrow_mut(); m.l += x; m.r += x; m.t += y; m.b += y; }
                    11 => { what += "alpha; "; n.borrow_mut().alpha = if r.to(2) == 0 { 1. } else { r.f(0., 1.) }; }
                    12 => { what += "fraction; "; let mut m = n.borrow_mut(); m.tx = r.f(-9., 9.); m.ty = if r.to(2) == 0 { m.ty + 7. } else { r.f(-9., 9.) }; }
                    13 => { what += "shape; "; let k = r.f(0., 40.); let e = r.f(0., 20.); let c = r.to(2) == 0; let t = r.to(2) == 0; let mut m = n.borrow_mut(); m.outline = Outline::Round(IRect::new(0, 0, m.r - m.l, m.b - m.t), k, 1.); m.elev = e; m.clip_outline = c; m.clip = t; }
                    14 => { what += "scale; "; let mut m = n.borrow_mut(); (m.sx, m.sy) = if m.sx != 1. { (1., 1.) } else { (r.f(0.8, 1.2), r.f(0.8, 1.2)) }; if r.to(4) == 0 { m.rot = r.f(-10., 10.); } }
                    _ => { what += "other order; "; let mut o = again(&n); if !o.iter().any(|o| matches!(o, Op::Save | Op::Restore | Op::Barrier(_) | Op::Layer(..))) && o.len() > 1 { let k = r.to(o.len() as u64) as usize; let x = o.remove(k); let k = r.to(o.len() as u64 + 1) as usize; o.insert(k, x); record(&n, o); } }
                }
            } }
            // sometimes a picture gets other pixels, and nobody records it again
            if step > 0 && r.to(4) == 0 { let b = &pics[r.to(pics.len() as u64) as usize]; { let mut p = b.px.borrow_mut(); let n = p.len(); for _ in 0..200 { let i = r.to(n as u64 / 4) as usize * 4; p[i] = p[i + 3] / 2; } } b.dirty(); }
            round += 1;
            ROUND.with(|r| r.set(round));
            let t = std::time::Instant::now();
            let mut w = Walk::new(round);
            w.node(&root, &Place::ZERO, full, None);
            w.end();
            let p = plan(&w.items, &full, &if step == 0 { vec![full] } else { vec![] }, true);
            if step > 0 { time += t.elapsed().as_secs_f64(); }
            unsafe { shift(px.as_mut_ptr() as *mut u8, W as usize * 4, 4, p.v, &p.copy); }
            // written down once for all that is to be painted, then painted from that by three threads, straight into the picture that is kept
            if !p.paint.is_empty() {
                let b = p.paint.iter().fold(IRect::default(), |a, r| a.union(r));
                let mut w = Ren::new(Target { p: std::ptr::null_mut(), w: W, h: H, stride: W as usize * 4, fmt: Fmt::Rgba }, b).part(b, None).taped();
                w.node(&root); while w.restore() {}
                let tape = w.tape();
                let mut jobs = vec![];
                for x in &p.paint { let mut t = x.t; while t < x.b { let e = (t / 64 * 64 + 64).min(x.b); jobs.push(IRect::new(x.l, t, x.r, e)); t = e; } }
                let (at, next, t, jobs) = (px.as_mut_ptr() as usize, std::sync::atomic::AtomicUsize::new(0), &tape, &jobs);
                let work = || { while let Some(j) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) { let mut r = Ren::new(Target { p: at as *mut u8, w: W, h: H, stride: W as usize * 4, fmt: Fmt::Rgba }, *j).part(*j, Some(0)); r.follow(t); r.settle(); } done(); };
                if jobs.len() > 2 { std::thread::scope(|s| { for _ in 0..2 { s.spawn(work); } work(); }); } else { work(); }
            }
            picture(&root, &mut q, 1280, full);
            if step > 0 { count += 1; moves += !p.copy.is_empty() as u64; painted += p.paint.iter().map(|r| r.w() as i64 * r.h() as i64).sum::<i64>(); copied += p.copy.iter().map(|r| r.w() as i64 * r.h() as i64).sum::<i64>(); most = most.max(w.items.len()); }
            if loud > 0 { println!("{seed}.{step}: {what} {} items, v {:?}, copy {:?}, paint {:?}", w.items.len(), p.v, p.copy, p.paint); if loud > 1 { for i in &w.items { println!("    {i:?}"); } } }
            if px != q {
                let (mut k, mut b, mut worst) = (0, IRect::new(9999, 9999, 0, 0), 0);
                for y in 0..H { for x in 0..W { let i = (y * W + x) as usize; if px[i] != q[i] { k += 1; b = IRect::new(b.l.min(x), b.t.min(y), b.r.max(x + 1), b.b.max(y + 1)); for s in [0, 8, 16] { worst = worst.max((px[i] >> s & 255).abs_diff(q[i] >> s & 255)); } } } }
                bad += 1;
                if loud > 2 { tell(&root, 0); }
                if bad < 12 { println!("{seed}.{step}: {k} pixels are wrong (by up to {worst}) in {b:?} after: {what} v {:?} copy {:?} paint {:?}", p.v, p.copy, p.paint); }
                px.copy_from_slice(&q);
            }
        }
    }
    let f = count as f64 * (W * H) as f64 / 100.;
    eprintln!("{count} pictures, {bad} wrong; {moves} of them with something copied; painted {:.0}% of the screen, copied {:.0}%; at most {most} items, diff and plan {:.0} us each", painted as f64 / f, copied as f64 / f, time * 1e6 / count as f64);
    assert_eq!(bad, 0);
    assert!(moves * 4 > count);
}
/// Which photos are about to be seen: those on the screen and a little beside it, but not those below a page that hides all of it.
#[test]
fn photos_that_are_near() {
    let full = IRect::new(0, 0, 720, 1280);
    let photo = || { let b = Bmp::new(400, 400, Fmt::Rgba); b.px.from(vec![0; 9], Box::new(|_| None)); Rc::new(b) };
    // a feed: one photo each 1000 lines, from the line `y` on
    let feed = |l: &[Rc<Bmp>], y: i32| node(0, 0, 720, 1280, l.iter().enumerate().map(|(k, b)| Op::Node(node(0, y + k as i32 * 1000, 720, 500, vec![Op::Image(b.clone(), Rect::new(0., 0., 400., 400.), Rect::new(0., 0., 720., 500.), None)]))).collect());
    let seen = |l: Vec<Op>, of: &[Rc<Bmp>]| {
        let mut w = Walk::new(1);
        w.photos(&full);
        w.node(&node(0, 0, 720, 1280, l), &Place::ZERO, full, None);
        let has = |l: &[Rc<Bmp>], b| l.iter().any(|n| Rc::ptr_eq(n, b));
        of.iter().map(|b| if has(&w.near, b) { 'n' } else if has(&w.under, b) { 'u' } else { '-' }).collect::<String>()
    };
    let l: Vec<_> = (0..4).map(|_| photo()).collect();
    // the first one is gone by 100 lines, the second is there, the third comes in 100 lines, the last is far away
    assert_eq!(seen(vec![Op::Node(feed(&l, -600))], &l), "nnn-");
    assert_eq!(seen(vec![Op::Node(feed(&l, -900))], &l), "-nn-");
    let page = |c: u32, x: i32, alpha: f32| { let n = node(x, 0, 720, 1280, vec![Op::Node(node(0, 0, 720, 1280, vec![Op::Rect(Rect::new(0., 0., 720., 1280.), Rc::new(Paint { color: c, ..Default::default() }))]))]); n.borrow_mut().alpha = alpha; Op::Node(n) };
    let under = |p: Op, o: &[Rc<Bmp>]| { let mut v = vec![Op::Node(feed(&l, -600)), p]; v.push(Op::Node(feed(o, 0))); seen(v, &[&l[..], o].concat()) };
    let over = [photo()];
    // what lies above the page counts in any case
    assert_eq!(under(page(0xffff_ffff, 0, 1.), &over), "uuu-n");
    // of two pages one after the other only the photos between them come when the upper one goes
    assert_eq!(seen(vec![Op::Node(feed(&l, -600)), page(0xff00_ff00, 0, 1.), Op::Node(feed(&over, 0)), page(0xffff_ffff, 0, 1.)], &[&l[..], &over].concat()), "----u");
    // one can see through it, it is pushed aside, or it comes slowly
    for p in [page(0x80ff_ffff, 0, 1.), page(0xffff_ffff, 1, 1.), page(0xffff_ffff, 0, 0.9)] { assert_eq!(under(p, &over), "nnn-n"); }
}
