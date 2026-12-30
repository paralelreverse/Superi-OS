//! Who keeps the Java heap of an app alive, for whoever wants it smaller. A walk from the roots, the nearest objects first, so that each one belongs to what leads to
//! it on the shortest way, and counts for that. Objects of one class below the same ones are one line, and so is a list or a tree of one class. What only a
//! `Reference` leads to comes last. Script command `pemilik [KiB from which on something is said] [levels]`.
use crate::heap::*;
use crate::vm::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Root { Static(crate::class::Field), Thread(u32), Other(&'static str), /* a Reference of this class */ Ref(u32) }
struct Walk { /* each object, and which of them was the first to lead there */ all: Vec<(Ref, u32)>, /* where those begin that this one was the first to lead to */ first: Vec<u32>, seen: Vec<u64>, roots: Vec<(Root, u32)> }
const NOBODY: u32 = u32::MAX;

impl Walk {
    fn add(&mut self, o: Ref, by: u32) -> bool {
        if o == 0 { return false; }
        let (w, b) = ((o >> 8) as usize, 1u64 << (o >> 2 & 63));
        if self.seen[w] & b != 0 { return false; }
        self.seen[w] |= b;
        self.all.push((o, by));
        true
    }
    fn root(&mut self, o: Ref, r: Root) { if self.add(o, NOBODY) { self.roots.push((r, self.all.len() as u32 - 1)); } }
    /// Everything that can be reached from what nobody has looked at yet
    fn go(&mut self, h: &Heap) {
        while self.first.len() < self.all.len() {
            let me = self.first.len() as u32;
            let o = self.all[me as usize].0;
            self.first.push(self.all.len() as u32);
            let l = h.layouts[h.class_of(o) as usize];
            match l.kind {
                K_PRIM | K_STR => {}
                K_ARR => for i in 0..h.len(o) { self.add(h.aget(o, i), me); },
                _ => for i in 0..l.nrefs as usize { self.add(h.r32(o, unsafe { *l.refs.add(i) } as u32), me); },
            }
        }
    }
}

impl Vm {
    pub fn keepers(&mut self, least: u64, levels: usize) -> String {
        let mut w = Walk { all: vec![], first: vec![], seen: vec![0; self.heap.regions.len() * RSIZE as usize / 256 + 1], roots: vec![] };
        for c in 1..self.classes.len() {
            let k = self.cls(c);
            if !k.placed() || k.dex() == u32::MAX { continue; }
            for f in self.fields_of(c).into_iter().take(k.nsf as usize) { if f.is_ref() { w.root(self.static_get(f) as Ref, Root::Static(f)); } }
        }
        for i in 1..self.threads.len() { let mut l = vec![]; self.thread_roots(i, true, &mut |r| l.push(*r)); for r in l { w.root(r, Root::Thread(i as u32)); } }
        let mut l = vec![];
        self.few_roots(&mut |r| l.push((*r, "class loaders and thread groups")));
        crate::ext_roots(self, true, &mut |r| l.push((*r, "windows, bitmaps and the rest of the runtime")));
        l.extend(self.globals.iter().map(|r| (*r, "global references of native code")));
        for c in 0..self.mirrors.len() { l.push((*self.mirrors.get(c), "objects of classes")); }
        for d in &self.dexes { d.r_strings.for_each(|r| l.push((*r, "strings in the code"))); }
        for (r, n) in l { w.root(r, Root::Other(n)); }
        w.go(&self.heap);
        // what only references lead to; those among it may lead on
        let mut from = 0;
        while from < w.all.len() {
            let to = w.all.len();
            for i in from..to { let o = w.all[i].0; let c = self.heap.class_of(o); if self.heap.layouts[c as usize].kind == K_REF { let r = self.heap.r32(o, self.heap.referent_off); w.root(r, Root::Ref(c)); } }
            from = to;
            w.go(&self.heap);
        }
        let mut sum: Vec<u64> = w.all.iter().map(|x| self.heap.full_size(x.0) as u64).collect();
        for i in (0..sum.len()).rev() { let by = w.all[i].1; if by != NOBODY { sum[by as usize] += sum[i]; } }
        w.first.push(w.all.len() as u32);
        let mut g: HashMap<Root, (u64, Vec<u32>)> = HashMap::new();
        for (r, i) in &w.roots { let e = g.entry(*r).or_default(); e.0 += sum[*i as usize]; e.1.push(*i); }
        let mut g: Vec<_> = g.into_iter().collect();
        g.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
        let mut o = format!("{} KiB of {} KiB can be reached, {} objects from {} roots\n", w.roots.iter().map(|r| sum[r.1 as usize]).sum::<u64>() >> 10, self.heap.used_bytes() >> 10, w.all.len(), w.roots.len());
        for (r, (n, l)) in g {
            if n < least { continue; }
            let who = match r {
                Root::Static(f) => format!("{}.{}", self.cls(f.class()).name(), String::from_utf8_lossy(self.fname(f))),
                Root::Thread(i) => format!("thread {}", self.threads[i as usize].as_ref().map_or("", |t| t.name.as_str())),
                Root::Other(n) => n.into(),
                Root::Ref(c) => format!("only by {}", self.cls(c).name()),
            };
            o.push_str(&format!("{:>7} KiB {who}\n", n >> 10));
            self.below(&w, &sum, l, None, 1, levels, least, &mut o);
        }
        o
    }
    /// One line for each class of `l`, and then what is below those
    #[allow(clippy::too_many_arguments)]
    fn below(&self, w: &Walk, sum: &[u64], l: Vec<u32>, of: Option<u32>, at: usize, levels: usize, least: u64, o: &mut String) {
        let mut g: HashMap<u32, (u64, Vec<u32>)> = HashMap::new();
        for i in l { let c = self.heap.class_of(w.all[i as usize].0); let e = g.entry(c).or_default(); e.0 += sum[i as usize]; e.1.push(i); }
        let mut g: Vec<_> = g.into_iter().filter(|x| x.1 .0 >= least).collect();
        g.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
        for (c, (n, mut l)) in g {
            // a list, or a tree: those of the same class that these lead to belong to them
            let (mut k, mut kids, mut own) = (0, vec![], 0);
            while k < l.len() {
                let i = l[k] as usize;
                k += 1;
                own += self.heap.full_size(w.all[i].0) as u64;
                // (roots that were found later may lie in between)
                for j in (w.first[i]..w.first[i + 1]).filter(|j| w.all[*j as usize].1 == i as u32) { if self.heap.class_of(w.all[j as usize].0) == c { l.push(j); } else { kids.push(j); } }
            }
            if of != Some(c) { o.push_str(&format!("{:>7} KiB {}{} x {}, {} bytes each\n", n >> 10, "  ".repeat(at), self.cls(c).name(), l.len(), own / l.len() as u64)); }
            if at < levels { self.below(w, sum, kids, Some(c), at + 1, levels, least, o); }
        }
    }
}
