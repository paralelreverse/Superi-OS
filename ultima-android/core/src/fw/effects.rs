// Parts follow Android (Apache-2.0), see NOTICE
//! Effects on the sound of a session: equalizer, bass boost, more loudness (android.media.audiofx). What a phone would do in its audio server happens in
//! the mixer (audio.rs), and only for tracks of a session that has one switched on. Others can be made and asked, but change nothing.
use super::audio::RATE;
use crate::vm::*;
use std::cell::RefCell;
use std::rc::Rc;

/// The bands of the equalizer that Android brings along: middle, in Hz, and where each ends
const MID: [u32; 5] = [60, 230, 910, 3600, 14000];
const EDGE: [u32; 6] = [30, 120, 460, 1800, 7000, 20000];
const PRESETS: [(&str, [i16; 5]); 10] = [("Normal", [300, 0, 0, 0, 300]), ("Classical", [500, 300, -200, 400, 400]), ("Dance", [600, 0, 200, 400, 100]), ("Flat", [0; 5]), ("Folk", [300, 0, 0, 200, -100]),
    ("Heavy Metal", [400, 100, 900, 300, 0]), ("Hip Hop", [500, 300, 0, 100, 300]), ("Jazz", [400, 200, -200, 200, 500]), ("Pop", [-100, 200, 500, 100, -200]), ("Rock", [500, 300, -100, 300, 500])];
#[derive(Clone, Copy, PartialEq, Debug)]
enum What { Equalizer, Bass, Loud, Dynamics, Other }
struct Effect { what: What, session: u32, on: bool, level: [i16; 5], preset: i16, strength: i16, gain: i32, me: u32, /* all that DynamicsProcessing was told, by question */ told: Vec<([i32; 3], Vec<u8>)> }
/// How a sample becomes another one, and what came before it, for both sides
#[derive(Clone, Copy, Default)]
struct Filter { b: [f32; 3], a: [f32; 2], z: [[f32; 2]; 2] }
impl Filter {
    /// `shelf`: everything below (-1) or above (1) that frequency, otherwise what is around it
    fn new(hz: f32, db: f32, shelf: i32) -> Filter {
        let (a, w) = (10f32.powf(db / 40.), std::f32::consts::TAU * hz / RATE as f32);
        let (s, c) = w.sin_cos();
        let (b, d) = if shelf == 0 { let q = s / 2.; ([1. + q * a, -2. * c, 1. - q * a], [1. + q / a, -2. * c, 1. - q / a]) } else {
            let (k, r) = (shelf as f32, 2. * a.sqrt() * s / 2. * std::f32::consts::SQRT_2);
            ([a * ((a + 1.) + k * (a - 1.) * c + r), -2. * k * a * ((a - 1.) + k * (a + 1.) * c), a * ((a + 1.) + k * (a - 1.) * c - r)], [(a + 1.) - k * (a - 1.) * c + r, 2. * k * ((a - 1.) - k * (a + 1.) * c), (a + 1.) - k * (a - 1.) * c - r])
        };
        Filter { b: b.map(|v| v / d[0]), a: [d[1] / d[0], d[2] / d[0]], z: [[0.; 2]; 2] }
    }
    fn step(&mut self, c: usize, x: f32) -> f32 {
        let z = &mut self.z[c];
        let y = self.b[0] * x + z[0];
        *z = [self.b[1] * x - self.a[0] * y + z[1], self.b[2] * x - self.a[1] * y];
        y
    }
}
/// The questions of DynamicsProcessing: how many channels, how loud it comes in, and its two equalizers, each with its bands. Its compressor and its limiter are kept and given
/// back, but change nothing: what gets too loud bends in any case.
const CHANNELS: i32 = 0x10;
const LOUDNESS: i32 = 0x20;
const EQUALIZERS: [i32; 2] = [0x40, 0x60];
/// From the question about an equalizer to the one about its bands
const BAND: i32 = 5;
/// What a track goes through
#[derive(Default)]
pub struct Chain { of: u32, f: Vec<Filter>, gain: f32 }
impl Chain {
    pub fn pass(&mut self, v: [f32; 2]) -> [f32; 2] {
        let mut v = v;
        for c in 0..2 {
            for f in &mut self.f { v[c] = f.step(c, v[c]); }
            v[c] *= self.gain;
            // what gets louder than there is room for bends instead of being cut off
            let x = v[c].abs();
            if x > 24000. { v[c] = v[c].signum() * (24000. + 8767. * ((x - 24000.) / 8767.).tanh()); }
        }
        v
    }
}
/// All effects, and a number that grows when one of them changes
#[derive(Default)]
pub struct Effects { l: Vec<Rc<RefCell<Effect>>>, pub turn: u32 }
impl Effects {
    /// Makes the chain of a track what it has to be; None: it goes as it is
    pub fn chain(&self, session: u32, c: &mut Option<Box<Chain>>) {
        if c.as_ref().map_or(0, |c| c.of) == self.turn { return; }
        let mut n = Chain { of: self.turn, f: vec![], gain: 1. };
        for e in &self.l {
            let e = e.borrow();
            if !e.on || e.session != session && e.session != 0 { continue; }
            match e.what {
                What::Equalizer => for (i, l) in e.level.iter().enumerate() { if *l != 0 { n.f.push(Filter::new([90., MID[1] as f32, MID[2] as f32, MID[3] as f32, 9000.][i], *l as f32 / 100., [-1, 0, 0, 0, 1][i])); } },
                What::Bass => if e.strength > 0 { n.f.push(Filter::new(120., e.strength as f32 * 0.012, -1)); },
                What::Loud => n.gain *= 10f32.powf(e.gain as f32 / 2000.),
                What::Dynamics => {
                    n.gain *= 10f32.powf(e.number([LOUDNESS, 0, 0], 0).map_or(0., f32::from_bits) / 20.);
                    for q in EQUALIZERS {
                        let on = |k: [i32; 3], i| e.number(k, i).is_some_and(|v| v != 0);
                        if !on([q, 0, 0], 0) || !on([q, 0, 0], 1) { continue; }
                        // a band ends at its frequency, and there it goes up or down to the next one
                        let mut was = None;
                        for b in 0..e.number([q, 0, 0], 2).unwrap_or(0).min(256) as i32 {
                            let k = [q + BAND, 0, b];
                            let (Some(end), Some(db)) = (e.number(k, 1), e.number(k, 2)) else { break };
                            let (end, db) = (f32::from_bits(end), if on(k, 0) { f32::from_bits(db).clamp(-60., 30.) } else { 0. });
                            match was { None => n.gain *= 10f32.powf(db / 20.), Some((hz, l)) => if db != l && (10. ..RATE as f32 * 0.45).contains(&hz) { n.f.push(Filter::new(hz, db - l, 1)); } }
                            was = Some((end, db));
                        }
                    }
                }
                What::Other => {}
            }
        }
        // what a filter remembers goes on in the new one, if it is the same kind of chain: without that it cracks
        if let Some(o) = c { if o.f.len() == n.f.len() { for (a, b) in n.f.iter_mut().zip(&o.f) { a.z = b.z; } } }
        // also one that does nothing is kept: it knows which turn it is of
        *c = Some(Box::new(n));
    }
    pub fn any(&self) -> bool { self.l.iter().any(|e| { let e = e.borrow(); e.on && e.what != What::Other }) }
}
fn of(vm: &Vm, a: A) -> Option<Rc<RefCell<Effect>>> { let h = vm.get_field(a.r(0), "mNativeAudioEffect"); if h == 0 { None } else { Some(unsafe { &*(h as usize as *const Rc<RefCell<Effect>>) }.clone()) } }
fn ints(b: &[u8]) -> Vec<i32> { let mut v: Vec<i32> = b.chunks_exact(4).map(|b| i32::from_le_bytes(b.try_into().unwrap())).collect(); v.resize(3, 0); v }
impl Effect {
    /// One of the numbers that belong to a question of DynamicsProcessing
    fn number(&self, k: [i32; 3], i: usize) -> Option<u32> { self.told.iter().find(|x| x.0 == k).and_then(|x| x.1.get(i * 4..i * 4 + 4)).map(|b| u32::from_le_bytes(b.try_into().unwrap())) }
    /// The answer to a question; None: it does not know that
    fn get(&self, p: &[i32]) -> Option<Vec<u8>> {
        let s = |v: &[i16]| Some(v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        let i = |v: &[i32]| Some(v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        let band = p[1] as usize;
        match (self.what, p[0]) {
            (What::Equalizer, 0) => s(&[5]),
            (What::Equalizer, 1) => s(&[-1500, 1500]),
            (What::Equalizer, 2) if band < 5 => s(&[self.level[band]]),
            (What::Equalizer, 3) if band < 5 => i(&[MID[band] as i32 * 1000]),
            (What::Equalizer, 4) if band < 5 => i(&[EDGE[band] as i32 * 1000, EDGE[band + 1] as i32 * 1000]),
            (What::Equalizer, 5) => s(&[EDGE.windows(2).position(|e| (e[0] as i64 * 1000..=e[1] as i64 * 1000).contains(&(p[1] as i64))).map_or(-1, |i| i as i16)]),
            (What::Equalizer, 6) => s(&[self.preset]),
            (What::Equalizer, 7) => s(&[PRESETS.len() as i16]),
            (What::Equalizer, 8) if band < PRESETS.len() => { let mut v = PRESETS[band].0.as_bytes().to_vec(); v.push(0); Some(v) }
            (What::Equalizer, 9) => { let mut v = vec![self.preset, 5]; v.extend(self.level); s(&v) }
            (What::Bass, 0) => i(&[1]),
            (What::Bass, 1) => s(&[self.strength]),
            (What::Loud, 0) => i(&[self.gain]),
            (What::Dynamics, CHANNELS) => i(&[2]),
            (What::Dynamics, _) => self.told.iter().find(|x| x.0 == p[..3]).map(|x| x.1.clone()),
            // zeros, as many as there is room for
            (What::Other, _) => Some(vec![]),
            _ => None,
        }
    }
    fn set(&mut self, p: &[i32], v: &[u8]) -> bool {
        let s = |i: usize| v.get(i * 2..i * 2 + 2).map_or(0, |b| i16::from_le_bytes([b[0], b[1]]));
        let band = p[1] as usize;
        match (self.what, p[0]) {
            (What::Equalizer, 2) if band < 5 && (-1500..=1500).contains(&s(0)) => { self.level[band] = s(0); self.preset = -1; }
            (What::Equalizer, 6) if (0..PRESETS.len() as i16).contains(&s(0)) => { self.preset = s(0); self.level = PRESETS[s(0) as usize].1; }
            (What::Equalizer, 9) => if (0..PRESETS.len() as i16).contains(&s(0)) { self.preset = s(0); self.level = PRESETS[s(0) as usize].1; } else if s(1) == 5 { self.preset = -1; for i in 0..5 { self.level[i] = s(2 + i).clamp(-1500, 1500); } } else { return false; },
            (What::Bass, 1) if (0..=1000).contains(&s(0)) => self.strength = s(0),
            (What::Loud, 0) if v.len() >= 4 => self.gain = i32::from_le_bytes(v[..4].try_into().unwrap()),
            (What::Dynamics, _) => { let k = [p[0], p[1], p[2]]; match self.told.iter_mut().find(|x| x.0 == k) { Some(x) => x.1 = v.to_vec(), None => self.told.push((k, v.to_vec())) } }
            (What::Other, _) => {}
            _ => return false,
        }
        true
    }
}
const WRONG: u64 = -4i32 as u32 as u64;
pub fn register(n: &mut Nats) {
    n.class("Landroid/media/audiofx/AudioEffect;");
    n.n("native_init", |_, _| Ok(0));
    // (weak this, kind, which one, priority, session, device, its address, int[] number, Object[] description, package, only a try)
    n.n("native_setup", |vm, a| {
        let kind = vm.str_get(a.r(2)).to_ascii_lowercase();
        let what = match kind.split('-').next().unwrap_or("") { "0bed4300" => What::Equalizer, "0634f220" => What::Bass, "fe3199be" => What::Loud, "7261676f" => What::Dynamics, _ => What::Other };
        let fx = &mut vm.ext.fw.audio.effects;
        let e = Rc::new(RefCell::new(Effect { what, session: a.u(5), on: false, level: [0; 5], preset: 3, strength: 0, gain: 0, me: 0, told: vec![] }));
        fx.l.push(e.clone());
        fx.turn += 1;
        let id = fx.turn;
        e.borrow_mut().me = id;
        if a.r(8) != 0 { vm.heap.w32(a.r(8), 8, id); }
        vm.set_field(a.r(0), "mNativeAudioEffect", crate::handle(e));
        // its description: a list of what there is has the same
        if a.r(9) == 0 || vm.heap.len(a.r(9)) == 0 { return Ok(0); }
        let c = vm.boot("Ltinydroid/Small;");
        let m = vm.method(c, "effect", "(Ljava/lang/String;[Ljava/lang/Object;)I");
        Err(Trap::call(m, &[a.r(2), a.r(9)]))
    });
    fn end(vm: &mut Vm, a: A) -> NRes {
        let h = vm.get_field(a.r(0), "mNativeAudioEffect");
        if h == 0 { return Ok(0); }
        vm.set_field(a.r(0), "mNativeAudioEffect", 0);
        let e = *unsafe { Box::from_raw(h as usize as *mut Rc<RefCell<Effect>>) };
        let fx = &mut vm.ext.fw.audio.effects;
        fx.l.retain(|x| !Rc::ptr_eq(x, &e));
        fx.turn += 1;
        Ok(0)
    }
    n.n("native_release", end);
    n.n("native_finalize", end);
    n.n("native_setEnabled", |vm, a| { let Some(e) = of(vm, a) else { return Ok(WRONG) }; e.borrow_mut().on = a.z(1); vm.ext.fw.audio.effects.turn += 1; Ok(0) });
    n.n("native_getEnabled", |vm, a| Ok(of(vm, a).is_some_and(|e| e.borrow().on) as u64));
    n.n("native_hasControl", |vm, a| Ok(of(vm, a).is_some() as u64));
    // (length, question, length, answer): how long the answer is
    n.n("native_getParameter", |vm, a| {
        let Some(e) = of(vm, a) else { return Ok(WRONG) };
        let p = ints(vm.heap.bytes(a.r(2)));
        let Some(mut v) = e.borrow().get(&p) else { return Ok(WRONG) };
        let o = vm.heap.bytes(a.r(4));
        if e.borrow().what == What::Other { v.resize(o.len(), 0); }
        let k = v.len().min(o.len());
        o[..k].copy_from_slice(&v[..k]);
        Ok(k as u64)
    });
    n.n("native_setParameter", |vm, a| {
        let Some(e) = of(vm, a) else { return Ok(WRONG) };
        let (p, v) = (ints(vm.heap.bytes(a.r(2))), vm.heap.bytes(a.r(4)).to_vec());
        if !e.borrow_mut().set(&p, &v) { return Ok(WRONG); }
        vm.ext.fw.audio.effects.turn += 1;
        Ok(0)
    });
    n.n("native_command", |_, _| Ok(0));
    n.n("native_query_effects", |vm, _| { let c = vm.boot("Ltinydroid/Small;"); let m = vm.method(c, "effects", "()[Ljava/lang/Object;"); Err(Trap::call(m, &[])) });
    n.n("native_query_pre_processing", |_, _| Ok(0));

    // To see what is played takes the permission for the microphone, and nobody gets that here: as on a phone without it there is no Visualizer. What it could do can be asked all the same.
    n.class("Landroid/media/audiofx/Visualizer;");
    for s in ["native_init", "native_release", "native_finalize"] { n.n(s, |_, _| Ok(0)); }
    n.n("native_setup", |_, _| Ok(-3i32 as u32 as u64));
    n.n("getCaptureSizeRange", |vm, _| Ok(vm.arr_ints(&[128, 1024]) as u64));
    n.n("getMaxCaptureRate", |_, _| Ok(20000));

    n.class("Landroid/media/AudioSystem;");
    n.n("getParameters", |vm, _| Ok(vm.str_new("") as u64));
    for s in ["setParameters", "native_is_offload_supported", "getDeviceConnectionState"] { n.n(s, |_, _| Ok(0)); }
    n.class("Landroid/media/AudioTrack;");
    for s in ["native_enableDeviceCallback", "native_disableDeviceCallback"] { n.n(s, |_, _| Ok(0)); }
}
#[cfg(test)]
mod tests {
    use super::*;
    /// How much louder a tone gets, in dB
    fn gain(f: &mut Filter, hz: f32) -> f32 { let mut m = 0f32; for i in 0..RATE { let y = f.step(0, (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin()); if i > RATE / 2 { m = m.max(y.abs()); } } 20. * m.log10() }
    #[test]
    fn dynamics() {
        let mut e = Effect { what: What::Dynamics, session: 7, on: true, level: [0; 5], preset: 0, strength: 0, gain: 0, me: 0, told: vec![] };
        let f = |v: f32| v.to_bits() as i32;
        let mut set = |k: [i32; 3], v: &[i32]| assert!(e.set(&k, &v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()));
        set([0x20, 0, 0], &[f(0.)]); set([0x60, 0, 0], &[1, 1, 3]);
        for (b, (hz, db)) in [(200., 0.), (2000., 9.), (20000., -6.)].into_iter().enumerate() { set([0x65, 0, b as i32], &[1, f(hz), f(db)]); }
        assert_eq!((e.get(&[0x10, 0, 0]), e.get(&[0x60, 0, 0]).map(|v| v.len()), e.get(&[0x40, 0, 0])), (Some(vec![2, 0, 0, 0]), Some(12), None));
        let mut c = None;
        Effects { l: vec![Rc::new(RefCell::new(e))], turn: 1 }.chain(7, &mut c);
        let c = c.unwrap();
        for (hz, db) in [(30., 0.), (630., 9.), (12000., -6.)] {
            let g: f32 = c.f.iter().map(|f| gain(&mut Filter { z: Default::default(), ..*f }, hz)).sum();
            assert!((g + 20. * c.gain.log10() - db).abs() < 1., "{hz}: {g}");
        }
    }
    #[test]
    fn filters() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.6, "{a} {b}");
        near(gain(&mut Filter::new(910., 10., 0), 910.), 10.); near(gain(&mut Filter::new(910., 10., 0), 15000.), 0.); near(gain(&mut Filter::new(910., -12., 0), 910.), -12.);
        near(gain(&mut Filter::new(120., 12., -1), 25.), 12.); near(gain(&mut Filter::new(120., 12., -1), 4000.), 0.);
        near(gain(&mut Filter::new(9000., 9., 1), 20000.), 9.); near(gain(&mut Filter::new(9000., 9., 1), 300.), 0.);
    }
}
