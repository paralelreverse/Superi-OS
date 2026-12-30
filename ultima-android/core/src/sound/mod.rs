//! Sound files: what is in them comes out as 16-bit samples, a piece at a time. The file is read where
//! it is, so a long piece of music takes no more memory than a short one.
pub mod flac;
pub mod mp3;
mod mp3tab;
pub mod ogg;
pub mod opus;
pub mod vorbis;
pub mod wav;

/// Where the bytes come from. Fewer than asked for: that is where the file ends, for now.
pub trait Src { fn read(&mut self, at: u64, b: &mut [u8]) -> usize; }
impl Src for &[u8] { fn read(&mut self, at: u64, b: &mut [u8]) -> usize { let a = (at as usize).min(self.len()); let n = b.len().min(self.len() - a); b[..n].copy_from_slice(&self[a..a + n]); n } }

/// `frames`: how long it is in samples of one channel, 0 if nobody knows. `from`: where a loop begins that goes to the end
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Info { pub rate: u32, pub ch: u32, pub frames: u64, pub bits: u32, pub mime: &'static str }
pub trait Decoder {
    fn info(&self) -> Info;
    /// The next samples, channel by channel for each moment, are added to `out`. False: that was all.
    fn next(&mut self, s: &mut dyn Src, out: &mut Vec<i16>) -> bool;
    /// Go to a sample; answers where it really goes on.
    fn seek(&mut self, s: &mut dyn Src, frame: u64) -> u64;
    /// Up to here the file has been read. The next piece is not longer than 64 KiB.
    fn place(&self) -> u64;
    /// Instead of samples the next packet as it lies in the file, and at which sample it is heard. None: no more, or this kind has none.
    fn packet(&mut self, _s: &mut dyn Src, _out: &mut Vec<u8>) -> Option<u64> { None }
    /// What a decoder for these packets wants to know first; None: there are no packets, only samples
    fn setup(&self, _s: &mut dyn Src) -> Option<Vec<Vec<u8>>> { None }
}

pub fn le16(b: &[u8], o: usize) -> u32 { b.get(o..o + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as u32) }
pub fn le32(b: &[u8], o: usize) -> u32 { b.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())) }
pub fn be32(b: &[u8], o: usize) -> u32 { b.get(o..o + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap())) }
pub fn pcm(v: f32) -> i16 { (v * 32768.).round_ties_even().clamp(-32768., 32767.) as i16 }

/// `len`: size of the file
pub fn open(s: &mut dyn Src, len: u64) -> Option<Box<dyn Decoder>> {
    let mut h = [0u8; 12];
    if s.read(0, &mut h) < 12 { return None; }
    match &h[..4] {
        b"RIFF" | b"RF64" if &h[8..] == b"WAVE" => wav::Wav::open(s, len).map(|d| Box::new(d) as Box<dyn Decoder>),
        b"fLaC" => flac::Flac::open(s, len).map(|d| Box::new(d) as Box<dyn Decoder>),
        b"OggS" => vorbis::Vorbis::open(s, len).map(|d| Box::new(d) as Box<dyn Decoder>).or_else(|| opus::Opus::open(s, len).map(|d| Box::new(d) as Box<dyn Decoder>)),
        _ => mp3::Mp3::open(s, len).map(|d| Box::new(d) as Box<dyn Decoder>),
    }
}

/// A source read in pieces of some size, for formats that look at a few bytes at a time
#[derive(Default)]
pub struct Near { at: u64, b: Vec<u8> }
impl Near {
    /// Up to `n` bytes at a place
    pub fn get<'a>(&'a mut self, s: &mut dyn Src, at: u64, n: usize) -> &'a [u8] {
        if at < self.at || at + n as u64 > self.at + self.b.len() as u64 {
            self.b.resize(n.max(4096), 0);
            let k = s.read(at, &mut self.b);
            self.b.truncate(k);
            self.at = at;
        }
        let o = (at - self.at) as usize;
        &self.b[o..(o + n).min(self.b.len())]
    }
}
