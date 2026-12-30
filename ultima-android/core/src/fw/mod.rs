//! The Android layer: what zygote, system_server, SurfaceFlinger, InputFlinger
//! and libhwui do elsewhere, as plain functions in one process.
pub mod anim;
pub mod assets;
pub mod audio;
pub mod bits;
pub mod codec;
pub mod decoder;
pub mod device;
pub mod effects;
pub mod gl;
pub mod glmath;
pub mod media;
pub mod graphics;
pub mod ledger;
pub mod input;
pub mod keys;
pub mod os;
pub mod pdf;
pub mod pict;
pub mod proof;
pub mod proxy;
pub mod hard;
pub mod pulse;
pub mod res;
pub mod script;
pub mod sysui;
pub mod text;
pub mod tunes;
pub mod view;
pub mod web;
use crate::class::*;
use crate::gfx::font::{Face, Font, Shaper};
use crate::gfx::geom::IRect;
use crate::heap::*;
use crate::vm::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

pub struct Fw {
    pub tv_offs: Option<[u32; 7]>, pub lanes: Vec<Rc<proxy::Lane>>, pub copies: Vec<proxy::Copy>, pub apks: Vec<(String, i64, Weak<res::Apk>)>, /* the framework with its words in all languages */ pub words: Option<Rc<res::Apk>>, /* resources that apps have made at run time */ pub made: Vec<&'static [u8]>, /* folders in APKs from which libraries are loaded */ pub inside: Vec<String>, pub loopers: Vec<os::Looper>, pub receivers: Vec<(u32, u32)>, pub frames: u32, /* handed to a SurfaceTexture: video */ pub pictures: u32,
    pub auto_seen: Set<MethodId>, /* threads that call in the name of another user */ pub callers: Vec<(u32, i32)>, pub synth: Map<ClassId, ClassId>, /* our own DEX file, and in it the class with all services */ pub own: (u32, ClassId), pub trim: bool, pub log_min: i32, pub ram_mb: u32, /* mode for games: no limit for memory */ pub game: bool, /* the picture whose parts were wanted last */ pub look: Option<pict::Look>, pub ledger: ledger::Ledger, pub held: ledger::Held, /* pictures of OpenGL that filled the screen */ pub big: u32,
    pub audio: audio::Audio, pub java: Map<MethodId, MethodId>, pub main_looper: u32, pub rt_at: u64, pub anims: anim::Anims, pub bmp565: bool, /* big pictures that are not on the screen are packed or let go */ pub photos: Vec<graphics::Seen>, /* colour spaces of pictures that have no name */ pub spaces: Vec<crate::gfx::space::Space>, /* 1 + the thread that has just asked a picture for its format that is smaller than what the app wanted */ pub lean: u32,
    pub face: Option<Rc<Face>>, /* pictures whose pixels native code works with, by the handle that Java has of them */ pub locked: Vec<(u64, Rc<crate::gfx::paint::Bmp>)>, pub fonts: Vec<((usize, usize), Rc<Font>)>, pub font_id: u32, pub axes: std::collections::HashMap<u64, Vec<(u32, f32)>>, pub shaper: Shaper, pub cuts: [Option<Option<crate::gfx::breaks::Rules>>; 7], pub clusters: Option<crate::gfx::breaks::Clusters>,
    pub screen: view::Screen, pub crew: view::Crew, pub surfs: Vec<Weak<RefCell<view::Surf>>>, /* released handles of Surfaces, and the thread that did it */ pub gone: Vec<(u32, i64)>, pub surf_id: u64, pub boards: Vec<view::Board>, pub stack: Vec<view::Shown>, pub draw_ops: u64,
    pub chans: Vec<u32>, /* key events that a window has and has not answered yet */ pub keys: Vec<(u32, u32)>, pub seq: u32, pub cache_dir: String, pub ui: sysui::Ui, pub pulse: pulse::Pulse, pub web: web::Web, pub cmds: Vec<String>, pub pkg: String, /* a program may use the app in front (robot.rs) */ pub robot: bool, pub app_loader: u32, /* names that have no answer yet, see io::resolve */ pub asked: Vec<(String, u64)>, /* the network that the process chose */ pub bound: u32, pub zone: crate::zone::Zone, inflated: Map<(usize, u32), &'static [u8]>,
}
impl Default for Fw {
    fn default() -> Fw {
        Fw { crew: Default::default(), tv_offs: None, lanes: vec![], copies: vec![], apks: vec![], words: None, made: vec![], inside: vec![], photos: vec![], loopers: vec![], receivers: vec![], frames: 0, pictures: 0, auto_seen: Default::default(), callers: vec![], synth: Default::default(), own: (0, 0), trim: false, log_min: 0, ram_mb: 512, game: false, look: None, ledger: Default::default(), held: Default::default(), big: 0, audio: Default::default(), java: Default::default(), main_looper: 0, rt_at: 0, anims: Default::default(), bmp565: true, spaces: vec![], lean: 0,
            face: None, locked: vec![], fonts: vec![], font_id: 0, axes: Default::default(), shaper: Shaper::default(), cuts: [None; 7], clusters: None, screen: Default::default(), surfs: vec![], gone: vec![], surf_id: 0, boards: vec![], stack: vec![], draw_ops: 0, chans: vec![], keys: vec![], seq: 0, cache_dir: String::new(), ui: Default::default(), pulse: Default::default(), web: Default::default(), cmds: vec![], pkg: String::new(), robot: false, app_loader: 0, asked: vec![], bound: 0, zone: Default::default(), inflated: Default::default() }
    }
}
/// Address of a Buffer's current position (direct) or its backing array.
pub fn buf_at(vm: &Vm, b: Ref) -> *mut u8 {
    let pos = vm.get_field(b, "position") as usize;
    let sh = vm.get_field(b, "_elementSizeShift") as usize;
    let ad = vm.get_field(b, "address");
    if ad != 0 { return unsafe { (ad as usize as *mut u8).add(pos << sh) }; }
    let arr = vm.get_field(b, "hb") as Ref;
    let off = vm.get_field(b, "offset") as usize;
    unsafe { vm.heap.ptr(arr).add(8 + (off + pos << sh)) }
}
/// A zip entry as a mapped slice. Stored entries need nothing; deflated ones are
/// inflated once into a cache file, so the pages belong to the page cache.
pub fn inflate_cached(vm: &mut Vm, z: &crate::zip::Zip, name: &str) -> Option<&'static [u8]> {
    let e = z.entry(name)?;
    if e.method == 0 { return Some(z.raw(&e)); }
    let key = (z.data.as_ptr() as usize, e.lho);
    if let Some(d) = vm.ext.fw.inflated.get(&key) { return Some(d); }
    let mut out: Option<&'static [u8]> = None;
    if !vm.ext.fw.cache_dir.is_empty() && e.size > 65536 {
        let p = format!("{}/{:08x}-{:x}.bin", vm.ext.fw.cache_dir, e.crc, e.size);
        // a file that was cut off when the power went can have the right size and zeros in it
        let good = |vm: &mut Vm| vm.ext.files.map_file(&p).filter(|m| m.len() == e.size as usize && (!name.ends_with(".dex") || crate::dex::Dex::ended(m)));
        out = good(vm);
        if out.is_none() {
            // stream it out, 256 KiB at a time
            let part = format!("{p}.new");
            if let Ok(fd) = vm.ext.files.open(&part, 0o1101, 0o600) {
                let src = z.raw(&e);
                // what was read is not needed again: big apps bring more than a hundred megabytes of it
                let mut gone = 0;
                crate::inflate::inflate(src, |b, at| { if at > gone + (1 << 20) { vm.host.forget(&src[gone..at]); gone = at; } vm.ext.files.write(fd, b, None) == Ok(b.len()) });
                vm.host.forget(&src[gone..]);
                vm.ext.files.fsync(fd);
                let _ = vm.ext.files.close(fd);
                // under its name only when all of it is there
                if vm.ext.files.stat(&part, true).map_or(true, |s| s.size != e.size as u64) || vm.ext.files.fs.rename(&part, &p).is_err() { let _ = vm.ext.files.fs.remove(&part, Some(false)); }
                out = good(vm);
            }
        }
    }
    let r = match out { Some(m) => m, None => Box::leak(z.read(name)?.into_owned().into_boxed_slice()) };
    vm.ext.fw.inflated.insert(key, r);
    Some(r)
}
pub fn register(n: &mut Nats) {
    os::register(n);
    web::register(n);
    assets::register(n);
    graphics::register(n);
    pict::register(n);
    pdf::register(n);
    proxy::register(n);
    decoder::register(n);
    hard::register(n);
    text::register(n);
    view::register(n);
    anim::register(n);
    input::register(n);
    audio::register(n);
    tunes::register(n);
    codec::register(n);
    script::register(n);
    effects::register(n);
    crate::a64::mediandk::register(n);
    gl::register(n); glmath::register(n); crate::a64::activity::register(n);
    media::register(n);
    device::register(n);
    bits::register(n);
}
