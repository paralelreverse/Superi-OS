//! What a player needs apart from pictures: the tables of an MP4 file and AAC sound. The
//! player itself is java/tinydroid/Player.java.
use crate::{h264, h265};
use crate::video::{start_codes, Decoder};
use crate::vm::*;
use symphonia_core::audio::{AudioBufferRef, Signal};
use symphonia_core::codecs::{CodecParameters, Decoder as _, DecoderOptions, CODEC_TYPE_AAC};
use symphonia_core::formats::Packet;

// ---- MP4 ----
struct Sample { at: u64, size: u32, late: i32, time: i64, key: bool }
struct Track { video: bool, codec: [u8; 4], w: u32, h: u32, turn: u32, rate: u32, ch: u32, config: Vec<u8>, s: Vec<Sample> }
struct Movie { tracks: Vec<Track>, us: i64 }

fn be32(d: &[u8], o: usize) -> u32 { d.get(o..o + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap())) }
fn be64(d: &[u8], o: usize) -> u64 { (be32(d, o) as u64) << 32 | be32(d, o + 4) as u64 }
fn be16(d: &[u8], o: usize) -> u32 { be32(d, o) >> 16 }
/// The boxes inside of d
fn boxes(d: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut o = 0;
    std::iter::from_fn(move || {
        if o + 8 > d.len() { return None; }
        let (mut n, mut h) = (be32(d, o) as u64, 8);
        if n == 1 { n = be64(d, o + 8); h = 16; } else if n == 0 { n = (d.len() - o) as u64; }
        if n < h as u64 || o as u64 + n > d.len() as u64 { return None; }
        let r = (&d[o + 4..o + 8], &d[o + h..o + n as usize]);
        o += n as usize;
        Some(r)
    })
}
fn find<'a>(d: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> { let mut d = d; for p in path { d = boxes(d).find(|b| b.0 == &p[..])?.1; } Some(d) }
/// Ticks to microseconds
fn us(t: i64, scale: u32) -> i64 { (t as i128 * 1_000_000 / scale.max(1) as i128) as i64 }
/// Length of an MPEG-4 descriptor: seven bits a byte
fn desc(d: &[u8], o: &mut usize) -> Option<(u8, usize)> { let t = *d.get(*o)?; *o += 1; let mut n = 0usize; for _ in 0..4 { let b = *d.get(*o)?; *o += 1; n = n << 7 | (b & 127) as usize; if b & 128 == 0 { break; } } Some((t, n)) }
fn esds(d: &[u8]) -> Option<Vec<u8>> {
    let mut o = 4;
    if desc(d, &mut o)?.0 != 3 { return None; }
    let f = *d.get(o + 2)?;
    o += 3 + if f & 128 != 0 { 2 } else { 0 } + if f & 64 != 0 { 1 + *d.get(o + 3)? as usize } else { 0 } + if f & 32 != 0 { 2 } else { 0 };
    if desc(d, &mut o)?.0 != 4 { return None; }
    if *d.get(o)? != 0x40 { return None; } // MPEG-4 audio
    o += 13;
    let (t, n) = desc(d, &mut o)?;
    if t != 5 { return None; }
    d.get(o..o + n).map(|x| x.to_vec())
}
fn track(d: &[u8], scale: u32) -> Option<Track> {
    let md = find(d, &[b"mdia"])?;
    let kind = find(md, &[b"hdlr"])?.get(8..12)?;
    let video = match kind { b"vide" => true, b"soun" => false, _ => return None };
    let mh = find(md, &[b"mdhd"])?;
    let ts = if *mh.first()? == 1 { be32(mh, 20) } else { be32(mh, 12) };
    let st = find(md, &[b"minf", b"stbl"])?;
    let (codec, e) = boxes(find(st, &[b"stsd"])?.get(8..)?).next()?;
    let mut t = Track { video, codec: codec.try_into().unwrap(), w: 0, h: 0, turn: 0, rate: 0, ch: 0, config: vec![], s: vec![] };
    if video {
        t.w = be16(e, 24); t.h = be16(e, 26);
        for c in [b"avcC", b"hvcC", b"bvcC"] { if let Some(c) = e.get(78..).and_then(|x| find(x, &[c])) { t.config = c.to_vec(); } }
        let th = find(d, &[b"tkhd"])?;
        let m = if *th.first()? == 1 { 52 } else { 40 };
        t.turn = match (be32(th, m) as i32 >> 16, be32(th, m + 4) as i32 >> 16) { (0, 1) => 90, (-1, 0) => 180, (0, -1) => 270, _ => 0 };
    } else {
        t.ch = be16(e, 16); t.rate = be32(e, 24) >> 16;
        // QuickTime's version 1 has 16 bytes more, and may wrap the descriptor
        let skip = 28 + if be16(e, 8) == 1 { 16 } else { 0 };
        let x = e.get(skip..)?;
        t.config = find(x, &[b"esds"]).or_else(|| find(x, &[b"wave", b"esds"])).and_then(esds).unwrap_or_default();
    }
    // where time starts
    let mut shift = 0;
    if let Some(l) = find(d, &[b"edts", b"elst"]) {
        let v1 = l.first() == Some(&1);
        for i in 0..(be32(l, 4) as usize).min(l.len() / 12) {
            let o = 8 + i * if v1 { 20 } else { 12 };
            let (n, at) = if v1 { (be64(l, o) as i64, be64(l, o + 8) as i64) } else { (be32(l, o) as i64, be32(l, o + 4) as i32 as i64) };
            if at < 0 { shift += us(n, scale); } else { shift -= us(at, ts); break; }
        }
    }
    let sz = find(st, &[b"stsz"])?;
    let n = be32(sz, 8) as usize;
    if n > 4_000_000 || (be32(sz, 4) == 0 && sz.len() < 12 + n * 4) { return None; }
    t.s.reserve_exact(n);
    let (co, wide) = match find(st, &[b"stco"]) { Some(c) => (c, false), None => (find(st, &[b"co64"])?, true) };
    let sc = find(st, &[b"stsc"])?;
    let runs = (be32(sc, 4) as usize).min(sc.len() / 12);
    let mut i = 0;
    for r in 0..runs {
        let (first, per) = (be32(sc, 8 + r * 12), be32(sc, 12 + r * 12));
        let end = if r + 1 < runs { be32(sc, 20 + r * 12) } else { be32(co, 4) + 1 };
        for c in first.max(1)..end {
            let k = c as usize - 1;
            if i >= n || k > co.len() / 4 { break; }
            let mut at = if wide { be64(co, 8 + k * 8) } else { be32(co, 8 + k * 4) as u64 };
            for _ in 0..per { if i >= n { break; } let size = match be32(sz, 4) { 0 => be32(sz, 12 + i * 4), s => s }; t.s.push(Sample { at, size, late: 0, time: 0, key: true }); at += size as u64; i += 1; }
        }
    }
    let tt = find(st, &[b"stts"])?;
    let (mut i, mut time) = (0, 0i64);
    for r in 0..(be32(tt, 4) as usize).min(tt.len() / 8) { let (k, d) = (be32(tt, 8 + r * 8), be32(tt, 12 + r * 8)); for _ in 0..k { if i >= t.s.len() { break; } t.s[i].time = us(time, ts) + shift; time += d as i64; i += 1; } }
    if let Some(c) = find(st, &[b"ctts"]) { let mut i = 0; for r in 0..(be32(c, 4) as usize).min(c.len() / 8) { let (k, d) = (be32(c, 8 + r * 8), be32(c, 12 + r * 8) as i32); for _ in 0..k { if i >= t.s.len() { break; } t.s[i].late = us(d as i64, ts) as i32; i += 1; } } }
    if let Some(k) = find(st, &[b"stss"]) { for s in &mut t.s { s.key = false; } for r in 0..(be32(k, 4) as usize).min(k.len() / 4) { let i = be32(k, 8 + r * 4) as usize; if i > 0 && i <= t.s.len() { t.s[i - 1].key = true; } } }
    Some(t)
}
fn movie(d: &[u8]) -> Option<Movie> {
    let h = find(d, &[b"mvhd"])?;
    let (scale, n) = if *h.first()? == 1 { (be32(h, 20), be64(h, 24) as i64) } else { (be32(h, 12), be32(h, 16) as i64) };
    let tracks: Vec<Track> = boxes(d).filter(|b| b.0 == b"trak").filter_map(|b| track(b.1, scale)).filter(|t| !t.s.is_empty()).collect();
    if tracks.is_empty() { return None; }
    Some(Movie { tracks, us: us(n, scale) })
}

// ---- AAC ----
pub struct Aac { d: symphonia_codec_aac::AacDecoder, pub rate: u32, pub ch: u32 }
const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
impl Aac {
    /// `c`: AudioSpecificConfig. Of the high efficiency kinds only the base layer is decoded: the
    /// same sound at half the rate, without the highest tones.
    pub fn new(c: &[u8]) -> Option<Aac> {
        let v = c.iter().chain([0u8; 8].iter()).take(8).fold(0u64, |a, b| a << 8 | *b as u64);
        let mut at = 0;
        let mut u = |n: u32| { at += n; (v >> (64 - at) & ((1 << n) - 1)) as u32 };
        let kind = u(5);
        let i = u(4);
        let rate = if i == 15 { u(24) } else { *RATES.get(i as usize)? };
        let ch = u(4);
        if !matches!(kind, 2 | 5 | 29) || !(1..=7).contains(&ch) { return None; }
        let i = RATES.iter().position(|r| *r == rate).unwrap_or(4) as u16;
        let plain = (2u16 << 11 | i << 7 | (ch as u16) << 3).to_be_bytes();
        let mut p = CodecParameters::new();
        p.for_codec(CODEC_TYPE_AAC).with_sample_rate(rate).with_extra_data(plain.to_vec().into_boxed_slice());
        Some(Aac { d: symphonia_codec_aac::AacDecoder::try_new(&p, &DecoderOptions::default()).ok()?, rate, ch: ch.min(2) })
    }
    pub fn reset(&mut self) { self.d.reset(); }
    pub fn decode(&mut self, p: &[u8], out: &mut [i16]) -> usize {
        let b = match self.d.decode(&Packet::new_from_slice(0, 0, 1024, p)) { Ok(AudioBufferRef::F32(b)) => b, _ => return 0 };
        let n = b.frames().min(out.len() / self.ch as usize);
        let k = b.spec().channels.count();
        for c in 0..self.ch as usize { let s = b.chan(c.min(k - 1)); for i in 0..n { out[i * self.ch as usize + c] = (s[i] * 32768.).round().clamp(-32768., 32767.) as i16; } }
        n * self.ch as usize
    }
}

fn mv(h: i64) -> &'static Movie { unsafe { &*(h as usize as *const Movie) } }
fn aac(h: i64) -> &'static mut Aac { unsafe { &mut *(h as usize as *mut Aac) } }
fn vid(h: i64) -> &'static mut Decoder { unsafe { &mut *(h as usize as *mut Decoder) } }
impl Track {
    /// H.265; some files call it `bvc1`
    fn hevc(&self) -> bool { matches!(&self.codec, b"hvc1" | b"hev1" | b"bvc1") && self.config.len() > 22 }
    /// Is there a decoder for these pictures? For H.265 only with 8 bits, and colours for every second sample.
    fn known(&self) -> bool { matches!(&self.codec, b"avc1" | b"avc3") && self.config.len() > 6 || self.hevc() && self.config[16] & 3 == 1 && (self.config[17] | self.config[18]) & 7 == 0 }
    /// Bytes that hold the length of a unit, and the parameter sets with start codes
    fn sets(&self) -> (usize, Vec<u8>) { if self.hevc() { h265::config(&self.config) } else { h264::config(&self.config) } }
}
fn bytes(vm: &Vm, r: u32, n: usize) -> &'static [u8] { let b = vm.heap.bytes(r); &b[..n.min(b.len())] }
pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Player;");
    n.n("movie", |vm, a| Ok(movie(bytes(vm, a.r(0), a.u(1) as usize)).map_or(0, crate::handle)));
    n.n("closeMovie", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Movie)) } Ok(0) });
    n.n("duration", |_, a| Ok(mv(a.j(0)).us as u64));
    n.n("track", |vm, a| {
        let m = mv(a.j(0));
        let i = match m.tracks.iter().position(|t| t.video == a.z(2)) { Some(i) => i, None => return Ok(0) };
        let t = &m.tracks[i];
        let ok = if t.video { t.known() } else { &t.codec == b"mp4a" && !t.config.is_empty() };
        Ok(vm.arr_ints(&[i as i32, t.s.len() as i32, t.w as i32, t.h as i32, t.turn as i32, ok as i32, t.rate as i32, t.ch as i32]) as u64)
    });
    // place in the file, size, time, whether decoding can start here
    n.n("sample", |vm, a| {
        let s = &mv(a.j(0)).tracks[a.u(2) as usize].s[a.u(3) as usize];
        for (i, v) in [s.at as i64, s.size as i64, s.time + s.late as i64, s.key as i64].iter().enumerate() { vm.heap.w64(a.r(4), 8 + i as u32 * 8, *v as u64); }
        Ok(0)
    });
    // the sample from which decoding has to start to show the time asked for
    n.n("find", |_, a| {
        let t = &mv(a.j(0)).tracks[a.u(2) as usize];
        let us = a.j(3);
        let i = t.s.partition_point(|s| s.time <= us).saturating_sub(1);
        // what comes later in the file than it is seen would show something after that time
        Ok((0..=i).rev().find(|k| t.s[*k].key && t.s[*k].time + t.s[*k].late as i64 <= us).unwrap_or(0) as u64)
    });
    n.n("codec", |vm, a| { let s = String::from_utf8_lossy(&mv(a.j(0)).tracks[a.u(2) as usize].codec).into_owned(); Ok(vm.str_new(&s) as u64) });
    n.n("configure", |_, a| { let (_, c) = mv(a.j(2)).tracks[a.u(4) as usize].sets(); let d = vid(a.j(0)); d.push(&c, 0); d.work(1); Ok(0) });
    n.n("picture", |vm, a| {
        let t = &mv(a.j(2)).tracks[a.u(4) as usize];
        let b = bytes(vm, a.r(5), a.u(6) as usize);
        vid(a.j(0)).push(&start_codes(b, (t.config[if t.hevc() { 21 } else { 4 }] & 3) as usize + 1), a.j(7));
        Ok(0)
    });
    n.n("config", |vm, a| { let c = &mv(a.j(0)).tracks[a.u(2) as usize].config; Ok(vm.arr_bytes(c) as u64) });
    n.n("sort", |_, a| Ok(mv(a.j(0)).tracks[a.u(2) as usize].hevc() as u64));
    n.n("sets", |vm, a| { let c = mv(a.j(0)).tracks[a.u(2) as usize].sets().1; Ok(vm.arr_bytes(&c) as u64) });
    n.n("sound", |_, a| Ok(Aac::new(&mv(a.j(0)).tracks[a.u(2) as usize].config).map_or(0, crate::handle)));
    n.n("rate", |_, a| Ok(aac(a.j(0)).rate as u64));
    n.n("channels", |_, a| Ok(aac(a.j(0)).ch as u64));
    n.n("closeSound", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Aac)) } Ok(0) });
    n.n("resetSound", |_, a| { aac(a.j(0)).d.reset(); Ok(0) });
    n.n("decode", |vm, a| {
        let p = bytes(vm, a.r(2), a.u(3) as usize);
        let o = vm.heap.bytes(a.r(4));
        let o = unsafe { std::slice::from_raw_parts_mut(o.as_mut_ptr() as *mut i16, o.len() / 2) };
        Ok(aac(a.j(0)).decode(p, o) as u64)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    /// MP4=file cargo test sound_of_a_file: writes the sound next to it, for a comparison
    #[test]
    fn sound_of_a_file() {
        let p = match std::env::var("MP4") { Ok(p) => p, Err(_) => return };
        let d = std::fs::read(&p).unwrap();
        let m = movie(find(&d, &[b"moov"]).unwrap()).unwrap();
        for t in &m.tracks { println!("{} {}x{} turn {} {} Hz {} ch, {} samples, {} key, {} us", String::from_utf8_lossy(&t.codec), t.w, t.h, t.turn, t.rate, t.ch, t.s.len(), t.s.iter().filter(|s| s.key).count(), m.us); }
        let t = m.tracks.iter().find(|t| !t.video).unwrap();
        let mut a = Aac::new(&t.config).unwrap();
        let (mut o, mut all) = ([0i16; 4096], vec![]);
        for s in &t.s { let n = a.decode(&d[s.at as usize..][..s.size as usize], &mut o); all.extend(o[..n].iter().flat_map(|v| v.to_le_bytes())); }
        println!("{} Hz {} ch, {} bytes, first time {} us", a.rate, a.ch, all.len(), t.s[0].time);
        std::fs::write(p + ".pcm", all).unwrap();
    }
}
