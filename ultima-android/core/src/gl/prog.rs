//! Shaders and programs as the application knows them: names, places, values.
use super::code::*;
use super::exec::*;
use super::ir::*;
use super::lex;
use super::lower::{lower, Limits};
use super::parse::{parse, Dim, Smp, Ty, B};
use super::raster::{Frag, Inp, Picked, Quick};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
pub struct Shader { pub frag: bool, pub src: String, pub stage: Option<Rc<Stage>>, pub log: String, pub ok: bool, pub gone: bool, pub refs: u32 }
pub fn compile_shader(src: &str, frag: bool, draw_bufs: u32) -> Result<Stage, String> {
    let r = lex::read(src).and_then(|s| { let es3 = s.version >= 300; parse(s).and_then(|t| lower(&t, es3, frag, &Limits { draw_bufs })) });
    r.map_err(|(l, m)| format!("ERROR: 0:{l}: {m}\n"))
}
/// What `glGetActiveAttrib` and others call a type
pub fn enum_of(t: &Ty) -> u32 {
    match (&t.b, t.c, t.r) {
        (B::F, 1, 1) => 0x1406, (B::F, 1, n) => 0x8b50 + n as u32 - 2, (B::I, _, 1) => 0x1404, (B::I, _, n) => 0x8b53 + n as u32 - 2, (B::Z, _, 1) => 0x8b56, (B::Z, _, n) => 0x8b57 + n as u32 - 2, (B::U, _, 1) => 0x1405, (B::U, _, n) => 0x8dc6 + n as u32 - 2,
        (B::F, 2, 2) => 0x8b5a, (B::F, 3, 3) => 0x8b5b, (B::F, 4, 4) => 0x8b5c, (B::F, 2, 3) => 0x8b65, (B::F, 2, 4) => 0x8b66, (B::F, 3, 2) => 0x8b67, (B::F, 3, 4) => 0x8b68, (B::F, 4, 2) => 0x8b69, (B::F, 4, 3) => 0x8b6a,
        (B::Smp(s), ..) => match (s.dim, s.shadow, s.out) { (Dim::D2, true, _) => 0x8b62, (Dim::Cube, true, _) => 0x8dc5, (Dim::Array, true, _) => 0x8dc4, (Dim::Ext, ..) => 0x8d66, (Dim::D2, _, b'i') => 0x8dca, (Dim::D3, _, b'i') => 0x8dcb, (Dim::Cube, _, b'i') => 0x8dcc, (Dim::Array, _, b'i') => 0x8dcf, (Dim::D2, _, b'u') => 0x8dd2, (Dim::D3, _, b'u') => 0x8dd3, (Dim::Cube, _, b'u') => 0x8dd4, (Dim::Array, _, b'u') => 0x8dd7, (Dim::D2, ..) => 0x8b5e, (Dim::D3, ..) => 0x8b5f, (Dim::Cube, ..) => 0x8b60, (Dim::Array, ..) => 0x8dc1 },
        _ => 0,
    }
}
pub struct Attr { pub name: String, pub ty: Ty, pub loc: i32 }
/// `at`: slot in the values, or for members of a block its number, the byte and the distances
pub struct Uni { pub name: String, pub ty: Ty, pub at: u32, pub loc: i32, pub block: Option<(u32, u32, u32, u32, bool)> }
pub struct Block { pub name: String, pub size: u32, pub binding: std::cell::Cell<u32>, pub vert: bool, pub frag: bool, pub members: Vec<u32> }
/// Where a value for a vertex comes from: attribute and part of it, or a number
#[derive(Clone, Copy, Debug)]
pub enum Vin { Attr(u8, u8), Vertex, Instance }
pub struct Linked {
    pub vert: Code, pub vin: Vec<(Vin, u16)>, pub frag: Rc<Frag>,
    pub attrs: Vec<Attr>, pub unis: Vec<Uni>, /* what a location means: uniform and element */ pub locs: Vec<(u32, u32)>, pub nuni: usize, pub samps: Vec<(u32, Smp)>, pub blocks: Vec<Block>,
    /// transform feedback: name, type, places among the values of a vertex (as `vert.out`)
    pub xfb: Vec<(String, Ty, Vec<u16>)>, pub outs: Vec<(String, i32)>, pub point: Option<usize>, /* first of the values that go to fragments */ pub first: usize, pub mask: u32,
}
#[derive(Default)]
pub struct Program { pub sh: Vec<u32>, pub bound: HashMap<String, i32>, pub linked: Option<Rc<Linked>>, pub log: String, pub vals: Vec<u32>, /* the same for draw calls that are waiting */ pub snap: Option<Rc<Vec<u32>>>, pub gen: u32, pub gone: bool, pub used: u32, pub xfb: Vec<String>, pub sep: bool, pub binds: Vec<u32> }

fn io<'a>(v: &'a [Io], k: u32) -> &'a Io { v.iter().find(|i| k >= i.at && k < i.at + i.ty.size() as u32).unwrap() }
pub fn link(vs: &Stage, fs: &Stage, bound: &HashMap<String, i32>, xfb: &[String]) -> Result<Linked, String> {
    if vs.es3 != fs.es3 { return Err("versions of the linked shaders have to match".into()); }
    // ---- uniforms: one slot per name for both halves ----
    let mut unis: Vec<Uni> = vec![];
    let mut nuni = 0u32;
    let mut locs = vec![];
    let mut maps = [vec![0u32; vs.nuni as usize + 1], vec![0u32; fs.nuni as usize + 1]];
    for (s, m) in [vs, fs].into_iter().zip(maps.iter_mut()) {
        for u in &s.uniforms {
            let at = match unis.iter().find(|x| x.name == u.name) {
                Some(x) => { if x.ty != u.ty { return Err(format!("types of uniform '{}' differ between vertex and fragment shaders", u.name)); } x.at }
                None => { let at = nuni; nuni += u.ty.size() as u32; let loc = locs.len() as i32; for e in 0..u.ty.n.max(1) { locs.push((unis.len() as u32, e)); } unis.push(Uni { name: u.name.clone(), ty: u.ty.clone(), at, loc, block: None }); at }
            };
            for i in 0..u.ty.size() { m[u.at as usize + i] = at + i as u32; }
        }
    }
    // ---- samplers ----
    let mut samps: Vec<(u32, Smp)> = vec![];
    let mut smap = [vec![], vec![]];
    for (k, s) in [vs, fs].into_iter().enumerate() { for (slot, kind) in &s.samplers { let at = maps[k][*slot as usize]; let i = samps.iter().position(|x| x.0 == at).unwrap_or_else(|| { samps.push((at, *kind)); samps.len() - 1 }); smap[k].push(i as u16); } }
    if samps.len() > 32 { return Err("too many samplers".into()); }
    // ---- blocks ----
    let mut blocks: Vec<Block> = vec![];
    let mut bmap = [vec![], vec![]];
    for (k, s) in [vs, fs].into_iter().enumerate() {
        for b in &s.blocks {
            let i = match blocks.iter().position(|x| x.name == b.name) { Some(i) => { if blocks[i].size != b.size { return Err(format!("definitions of uniform block '{}' do not match", b.name)); } i } None => {
                let i = blocks.len();
                let mut members = vec![];
                // blocks of an array share the names of their members
                for f in &b.f { let known = unis.iter().position(|u| u.name == f.name && u.block.is_some()); let u = known.unwrap_or_else(|| { unis.push(Uni { name: f.name.clone(), ty: f.ty.clone(), at: 0, loc: -1, block: Some((i as u32, f.off, f.stride, f.mstride, f.row)) }); unis.len() - 1 }); members.push(u as u32); }
                blocks.push(Block { name: b.name.clone(), size: b.size, binding: std::cell::Cell::new(b.binding), vert: false, frag: false, members });
                i
            } };
            if k == 0 { blocks[i].vert = true; } else { blocks[i].frag = true; }
            bmap[k].push(i as u8);
        }
    }
    if blocks.len() > 24 { return Err("too many uniform blocks".into()); }
    // ---- the fragment shader, and what it wants to know ----
    let ncol = fs.outs.iter().map(|o| o.ty.size().div_ceil(4)).sum::<usize>();
    let mut outs: Vec<V> = vec![];
    let mut col = vec![];
    let mut names = vec![];
    let many = fs.outs.len() > 1;
    let mut next = 0;
    for o in &fs.outs {
        let loc = if o.loc >= 0 { o.loc } else if many { while fs.outs.iter().any(|x| x.loc == next) { next += 1; } next += 1; next - 1 } else { 0 };
        names.push((o.name.to_string(), loc));
        for e in 0..o.ty.n.max(1) { let z = o.ty.one(); col.push(((loc + e as i32) as u8, outs.len(), z)); outs.extend((0..z).map(|k| fs.out[o.at as usize + e as usize * z + k])); }
    }
    let _ = ncol;
    let depth_at = outs.len();
    outs.push(fs.depth);
    let form = fs.form;
    let forms: Vec<super::ir::Form> = form.iter().chain(fs.picks.iter().flat_map(|p| p.form.iter().flatten())).copied().collect();
    for f in &forms { outs.extend(f.sh); outs.extend(f.ad); outs.push(f.bias); }
    let code = compile(fs, &outs, &Names { uni: &maps[1], samp: &smap[1], blk: &bmap[1] });
    // values from vertices: first those that are interpolated
    let mut need: Vec<(u32, bool)> = code.ins.iter().filter(|i| i.0 < SPECIAL).map(|i| (i.0, io(&fs.ins, i.0).flat)).collect();
    for f in &forms { for v in [f.u, f.v].into_iter().chain(f.vy).chain(f.vz) { if v != NO { let k = fs.n[v as usize].k; if !need.iter().any(|n| n.0 == k) { need.push((k, io(&fs.ins, k).flat)); } } } }
    if code.ins.iter().any(|i| i.0 == POINT_X || i.0 == POINT_X + 1) { need.push((POINT_X, false)); need.push((POINT_X + 1, false)); }
    need.sort_by_key(|n| (n.1, n.0));
    let mut vouts: Vec<V> = vs.pos.to_vec();
    vouts.push(vs.psize);
    let first = vouts.len();
    let flat = need.iter().filter(|n| !n.1).count();
    for (k, _) in &need {
        // the place inside of a point is worked out later
        if *k >= SPECIAL { vouts.push(NO); continue; }
        let i = io(&fs.ins, *k);
        let o = vs.outs.iter().find(|o| o.name == i.name).or_else(|| if i.loc >= 0 { vs.outs.iter().find(|o| o.loc == i.loc) } else { None });
        match o { Some(o) if o.ty == i.ty => vouts.push(vs.out[(o.at + k - i.at) as usize]), Some(_) => return Err(format!("varying '{}' has different types in the two shaders", i.name)), None => return Err(format!("varying '{}' is not declared in the vertex shader", i.name)) }
    }
    let nv = need.len();
    let var = |k: u32| need.iter().position(|n| n.0 == k).unwrap() as u16;
    let point = need.iter().position(|n| n.0 == POINT_X);
    let inp = code.ins.iter().map(|(k, reg)| (match *k { FRAG_X => Inp::X, k if k == FRAG_X + 1 => Inp::Y, k if k == FRAG_X + 2 => Inp::Z, k if k == FRAG_X + 3 => Inp::W, FRONT => Inp::Front, k => Inp::Var(var(k)) }, *reg)).collect();
    let depth = code.out[depth_at];
    let mut at = depth_at + 1;
    let mut quickly = |f: &super::ir::Form| { let of = |v: V| if v == NO { NOWHERE } else { var(fs.n[v as usize].k) }; let q = Quick { samp: if f.tx == NO { NOWHERE } else { smap[1][fs.tx[f.tx as usize].samp as usize] }, u: of(f.u), v: of(f.v), t: f.t, vy: f.vy.map(of), vz: f.vz.map(of), sh: std::array::from_fn(|i| code.out[at + i] & !SHARED), ad: std::array::from_fn(|i| code.out[at + 4 + i] & !SHARED), bias: if f.bias == NO { NOWHERE } else { code.out[at + 8] & !SHARED } }; at += 9; q };
    let quick = form.as_ref().map(&mut quickly);
    let picks = fs.picks.as_ref().map(|p| Box::new(Picked { by: var(p.by), int: p.int, quick: p.form.iter().map(|f| f.as_ref().map(&mut quickly)).collect() }));
    let col = col.into_iter().map(|(loc, at, z)| (loc, std::array::from_fn(|k| if k < z { code.out[at + k] } else { NOWHERE }))).collect();
    // three pictures, and what comes out depends on nothing else: planes of a video, maybe
    let three = {
        let t: Vec<&Tx> = fs.order.iter().filter_map(|i| match i { It::N(v) if fs.n[*v as usize].o == O::Tex => Some(&fs.tx[fs.n[*v as usize].k as usize]), _ => None }).collect();
        let place = |v: V| if v != NO && fs.n[v as usize].o == O::In && need.iter().any(|n| n.0 == fs.n[v as usize].k) { Some(var(fs.n[v as usize].k)) } else { None };
        let plain = t.len() == 3 && code.tx.len() == 3 && !code.quads && !code.kills && !code.looks && depth == NOWHERE && code.ins.iter().all(|i| i.0 < SPECIAL) && t.iter().all(|t| !t.texel && t.lod == Lod::Auto && t.off == [0; 3]);
        let v: Vec<(u16, u16, u16)> = if plain { t.iter().filter_map(|t| Some((smap[1][t.samp as usize], place(t.c[0])?, place(t.c[1])?))).collect() } else { vec![] };
        <[_; 3]>::try_from(v).ok()
    };
    let frag = Frag { flat, code, nv, inp, col, depth, quick, picks, three };
    // ---- the vertex shader ----
    let mut xf = vec![];
    for n in xfb {
        let v = if n == "gl_Position" { (Ty::new(B::F, 4), vs.pos.to_vec()) } else if n == "gl_PointSize" { (Ty::new(B::F, 1), vec![vs.psize]) } else { let (base, ix) = match n.split_once('[') { Some((b, r)) => (b, r.trim_end_matches(']').parse::<usize>().ok()), None => (n.as_str(), None) }; match vs.outs.iter().find(|o| &*o.name == base) { Some(o) => { let z = o.ty.one(); match ix { Some(i) => (o.ty.of(), vs.out[o.at as usize + i * z..][..z].to_vec()), None => (o.ty.clone(), vs.out[o.at as usize..][..o.ty.size()].to_vec()) } } None => return Err(format!("transform feedback varying '{n}' undeclared")) } };
        xf.push((n.clone(), v.0, vouts.len(), v.1.len()));
        vouts.extend(v.1);
    }
    let vert = compile(vs, &vouts, &Names { uni: &maps[0], samp: &smap[0], blk: &bmap[0] });
    let mut attrs: Vec<Attr> = vec![];
    let mut used = 0u32;
    let mut wait = vec![];
    for i in &vs.ins {
        if !vert.ins.iter().any(|k| k.0 >= i.at && k.0 < i.at + i.ty.size() as u32) { continue; }
        let n = i.ty.c as u32 * i.ty.n.max(1);
        if n > 16 { return Err("too many attributes".into()); }
        let loc = if i.loc >= 0 { i.loc } else { bound.get(&*i.name).copied().unwrap_or(-1) };
        if loc >= 0 { if loc as u32 + n > 16 { return Err(format!("attribute '{}' does not fit", i.name)); } used |= ((1u32 << n) - 1) << loc; } else { wait.push((attrs.len(), n)); }
        attrs.push(Attr { name: i.name.to_string(), ty: i.ty.clone(), loc });
    }
    for (a, n) in wait { let m = (1u32 << n) - 1; match (0..=16 - n).find(|l| used & m << l == 0) { Some(l) => { used |= m << l; attrs[a].loc = l as i32; } None => return Err("too many attributes".into()) } }
    let vin = vert.ins.iter().map(|(k, reg)| (match *k { VERTEX_ID => Vin::Vertex, INSTANCE_ID => Vin::Instance, k => { let i = io(&vs.ins, k); let l = attrs.iter().find(|a| a.name == *i.name).unwrap().loc as u32; let c = k - i.at; Vin::Attr((l + c / i.ty.r as u32) as u8, (c % i.ty.r as u32) as u8) } }, *reg)).collect();
    let xfb = xf.into_iter().map(|(n, t, at, z)| (n, t, vert.out[at..at + z].to_vec())).collect();
    let mask = attrs.iter().fold(0u32, |m, a| m | ((1u32 << (a.ty.c as u32 * a.ty.n.max(1))) - 1) << a.loc);
    Ok(Linked { vert, vin, frag: Rc::new(frag), attrs, unis, locs, nuni: nuni as usize, samps, blocks, xfb, outs: names, point, first, mask })
}
