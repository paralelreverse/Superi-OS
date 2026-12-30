//! The window of one app on a Wayland desktop. (ProtOS; not a part of the original Tinydroid.)
//!
//! The screen of the device is as big as the window and changes with it. Below it lies a bar with "Back" and "Full screen"; the title and its buttons come from the desktop. Pictures
//! are painted straight into memory that the desktop shares, so nothing here needs a graphics card.
use std::cell::RefCell;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};
use tinydroid_core::gfx::geom::IRect;
use tinydroid_core::machine::Machine;
use tinydroid_core::vm::Sheets;
use wayland_client::protocol::{wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_keyboard, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface, wl_touch};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, EventQueue, QueueHandle, WEnum, Proxy};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1 as shape_dev, wp_cursor_shape_manager_v1 as shape_man};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1 as frac_man, wp_fractional_scale_v1 as frac};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1};
use wayland_protocols::xdg::decoration::zv1::client::{zxdg_decoration_manager_v1 as deco_man, zxdg_toplevel_decoration_v1 as deco};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use xkbcommon::xkb;

/// What somebody wants from the program and not from the app
pub enum Ask { Close, /* the window has another size: width, height, dots per inch */ Size(i32, i32, i32), /* a file from the desktop */ View(String), /* text that was copied elsewhere */ Clip(String) }
enum In { Touch(i32, f32, f32), Wheel(f32, f32, f32, f32, bool), Key(bool, i32, i32), Text(String) }
/// Height of the bar below, in points of the desktop
const BAR: i32 = 36;
const LEAST: (i32, i32) = (320, 320);
/// How long a finger rests until an app opens its menu
const LONG: Duration = Duration::from_millis(650);

struct Buf { wl: wl_buffer::WlBuffer, at: *mut u8, len: usize, busy: bool, dead: bool }
impl Drop for Buf { fn drop(&mut self) { self.wl.destroy(); unsafe { libc::munmap(self.at as *mut _, self.len); } } }

#[derive(Default)]
struct Globals {
    comp: Option<wl_compositor::WlCompositor>, shm: Option<wl_shm::WlShm>, base: Option<xdg_wm_base::XdgWmBase>, seat: Option<wl_seat::WlSeat>, deco: Option<deco_man::ZxdgDecorationManagerV1>,
    view: Option<wp_viewporter::WpViewporter>, frac: Option<frac_man::WpFractionalScaleManagerV1>, act: Option<xdg_activation_v1::XdgActivationV1>, data: Option<wl_data_device_manager::WlDataDeviceManager>,
    shape: Option<shape_man::WpCursorShapeManagerV1>,
}
struct State {
    g: Globals, qh: QueueHandle<State>,
    surf: Option<wl_surface::WlSurface>, top: Option<xdg_toplevel::XdgToplevel>, port: Option<wp_viewport::WpViewport>,
    ptr: Option<wl_pointer::WlPointer>, kb: Option<wl_keyboard::WlKeyboard>, touch: Option<wl_touch::WlTouch>, dev: Option<wl_data_device::WlDataDevice>, cursor: Option<shape_dev::WpCursorShapeDeviceV1>,
    /// size in points of the desktop with the bar, and scale in 1/120
    size: (i32, i32), next: (i32, i32), scale: u32, plain: u32, set: bool,
    /// the desktop has given it a size that it has to keep; it fills the monitor; it is in front
    fixed: bool, full: bool, max: bool, front: bool,
    /// size for the window when it is free again, and the one that it had before an app wanted another shape
    free: (i32, i32), before: Option<(i32, i32)>,
    /// what the device has been told, when, and what its pictures are like now
    told: (i32, i32, i32), when: Option<Instant>, dev_size: (i32, i32),
    bufs: Vec<Buf>, last: Option<usize>, now: Option<usize>, parts: Vec<IRect>, bar: bool, frame: Option<Instant>, moved: Option<Instant>,
    /// pointer: where in the window, held on the bar or on the app, when it went down with the right button
    at: (f64, f64), held: bool, on: i32, over: i32, long: Option<(Instant, f32, f32)>, wheel: (f64, f64, bool), inside: bool, finger: Option<i32>,
    xkb: xkb::Context, keys: Option<(xkb::Keymap, xkb::State)>, compose: Option<xkb::compose::State>, typing: bool, down: Vec<(u32, i32)>, repeat: (i32, i32), again: Option<(u32, Instant)>,
    serial: u32, offers: Vec<(wl_data_offer::WlDataOffer, Vec<String>)>, mine: Option<wl_data_source::WlDataSource>, text: String, reads: Vec<(std::fs::File, Vec<u8>)>, writes: Vec<(std::fs::File, Vec<u8>, usize)>,
    input: Vec<In>, asks: Vec<Ask>, door: Option<UnixListener>, dark: bool, raise: Option<String>, home: String, closed: bool,
}
struct Win { conn: Connection, q: EventQueue<State>, s: State }
thread_local! { static W: RefCell<Option<Win>> = const { RefCell::new(None) }; }
fn with<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> { W.with(|w| w.borrow_mut().as_mut().map(f)) }

/// Is there a desktop?
pub fn there_is() -> bool { std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("WAYLAND_SOCKET").is_some() }
fn door(home: &str) -> String { format!("{home}/window.sock") }
/// This app has a window already: bring that one to the front, with this file if there is one. False: nobody is there.
pub fn meet(home: &str, file: Option<&str>) -> bool {
    let Ok(mut s) = UnixStream::connect(door(home)) else { return false };
    let t = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    s.write_all(format!("raise {t}\n{}", file.map_or(String::new(), |f| format!("view {f}\n"))).as_bytes()).is_ok()
}
/// Open the window. It says how big the device is: width, height, dots per inch. `usual`: its size when it is opened for the first time.
pub fn open(home: &str, id: &str, title: &str, usual: (i32, i32)) -> Result<(i32, i32, i32), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no desktop: {e}"))?;
    let mut q: EventQueue<State> = conn.new_event_queue();
    let qh = q.handle();
    let (mut size, mut max) = (usual, false);
    if let Ok(t) = std::fs::read_to_string(format!("{home}/window")) { let v: Vec<i32> = t.split_whitespace().filter_map(|x| x.parse().ok()).collect(); if let [w, h, m] = v[..] { if (LEAST.0..10000).contains(&w) && (LEAST.1..10000).contains(&h) { size = (w, h); max = m == 1; } } }
    let _ = std::fs::remove_file(door(home));
    let listener = UnixListener::bind(door(home)).ok();
    if let Some(l) = &listener { let _ = l.set_nonblocking(true); }
    let mut s = State {
        g: Globals::default(), qh: qh.clone(), surf: None, top: None, port: None, ptr: None, kb: None, touch: None, dev: None, cursor: None,
        size, next: size, scale: 120, plain: 1, set: false, fixed: false, full: false, max: false, front: false, free: size, before: None, told: (0, 0, 0), when: None, dev_size: (0, 0),
        bufs: vec![], last: None, now: None, parts: vec![], bar: true, frame: None, moved: None,
        at: (0., 0.), held: false, on: 0, over: 0, long: None, wheel: (0., 0., false), inside: false, finger: None,
        xkb: xkb::Context::new(xkb::CONTEXT_NO_FLAGS), keys: None, compose: None, typing: false, down: vec![], repeat: (25, 600), again: None,
        serial: 0, offers: vec![], mine: None, text: String::new(), reads: vec![], writes: vec![], input: vec![], asks: vec![], door: listener,
        dark: std::env::var("ANDROID_DARK").map_or(true, |v| v != "0"), raise: None, home: home.into(), closed: false,
    };
    let lang = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty())).unwrap_or("C.UTF-8".into());
    s.compose = xkb::compose::Table::new_from_locale(&s.xkb, &lang, xkb::compose::COMPILE_NO_FLAGS).ok().map(|t| xkb::compose::State::new(&t, xkb::compose::STATE_NO_FLAGS));
    conn.display().get_registry(&qh, ());
    q.roundtrip(&mut s).map_err(|e| e.to_string())?;
    let (Some(comp), Some(base)) = (s.g.comp.clone(), s.g.base.clone()) else { return Err("this desktop has no windows".into()) };
    if s.g.shm.is_none() { return Err("this desktop shares no memory".into()); }
    let surf = comp.create_surface(&qh, ());
    if let Some(f) = &s.g.frac { f.get_fractional_scale(&surf, &qh, ()); }
    s.port = s.g.view.as_ref().map(|v| v.get_viewport(&surf, &qh, ()));
    let top = base.get_xdg_surface(&surf, &qh, ()).get_toplevel(&qh, ());
    top.set_app_id(id.into()); top.set_title(title.into()); top.set_min_size(LEAST.0, LEAST.1);
    if let Some(d) = &s.g.deco { d.get_toplevel_decoration(&top, &qh, ()).set_mode(deco::Mode::ServerSide); }
    if max { top.set_maximized(); }
    if let (Some(a), Ok(t)) = (&s.g.act, std::env::var("XDG_ACTIVATION_TOKEN")) { a.activate(t, &surf); }
    std::env::remove_var("XDG_ACTIVATION_TOKEN");
    if let (Some(d), Some(seat)) = (&s.g.data, &s.g.seat) { s.dev = Some(d.get_data_device(seat, &qh, ())); }
    surf.commit();
    s.surf = Some(surf); s.top = Some(top);
    let begin = Instant::now();
    while !s.set { q.blocking_dispatch(&mut s).map_err(|e| e.to_string())?; if begin.elapsed() > Duration::from_secs(20) { return Err("the desktop does not answer".into()); } }
    // the first picture tells the desktop on which monitor it is, and with that how big everything has to be
    s.blank();
    let _ = q.roundtrip(&mut s); let _ = q.roundtrip(&mut s);
    s.size = s.next;
    let d = s.device();
    s.told = d; s.dev_size = (d.0, d.1);
    s.asks.retain(|a| !matches!(a, Ask::Size(..)));
    W.with(|w| *w.borrow_mut() = Some(Win { conn, q, s }));
    Ok(d)
}

impl State {
    fn px(&self, v: i32) -> i32 { ((v as i64 * self.scale as i64 + 60) / 120) as i32 }
    fn bar(&self) -> i32 { if self.full { 0 } else { BAR } }
    /// How big the device is in this window
    fn device(&self) -> (i32, i32, i32) { let k = |v| self.px(v).max(64); (k(self.size.0), k(self.size.1 - self.bar()), (160 * self.scale as i32 + 60) / 120) }
    /// The desktop has said how big it is. The device follows, but not faster than its pictures come.
    fn follow(&mut self) {
        if !self.set || self.next == self.size && self.device() == self.told { return; }
        if self.when.is_some_and(|w| w.elapsed() < Duration::from_millis(90)) { return; }
        self.size = self.next;
        let d = self.device();
        if d == self.told { self.bar = true; return; }
        self.told = d; self.when = Some(Instant::now());
        self.asks.push(Ask::Size(d.0, d.1, d.2));
    }
    /// Memory for one more picture with its bar
    fn make(&mut self, w: i32, h: i32) -> Option<usize> {
        let len = w as usize * h as usize * 4;
        unsafe {
            let f = libc::memfd_create(c"android-window".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING);
            if f < 0 { return None; }
            let f = OwnedFd::from_raw_fd(f);
            if libc::ftruncate(f.as_raw_fd(), len as _) != 0 { return None; }
            libc::fcntl(f.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK);
            let a = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, f.as_raw_fd(), 0);
            if a == libc::MAP_FAILED { return None; }
            let pool = self.g.shm.as_ref()?.create_pool(f.as_fd(), len as i32, &self.qh, ());
            let wl = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, &self.qh, ());
            pool.destroy();
            self.bufs.push(Buf { wl, at: a as *mut u8, len, busy: false, dead: false });
        }
        Some(self.bufs.len() - 1)
    }
    fn under(&self) -> i32 { let b = self.bar(); if b == 0 { 0 } else { self.px(b) } }
    /// Somewhere to paint a picture of this size, that nobody looks at
    fn spare(&mut self) -> Option<usize> {
        let (w, h) = self.dev_size;
        let h = h + self.under();
        let len = w as usize * h as usize * 4;
        if self.bufs.iter().any(|b| !b.dead && b.len != len) { for b in &mut self.bufs { b.dead = true; } self.last = None; self.now = None; self.sweep(); }
        if let Some(i) = self.now { return Some(i); }
        let free = (0..self.bufs.len()).find(|i| !self.bufs[*i].busy && !self.bufs[*i].dead && Some(*i) != self.last);
        let i = match free { Some(i) => i, None if self.bufs.iter().filter(|b| !b.dead).count() < 4 => self.make(w, h)?, None => return None };
        self.now = Some(i);
        Some(i)
    }
    /// Let go of what nobody needs
    fn sweep(&mut self) {
        let mut i = 0;
        while i < self.bufs.len() {
            if self.bufs[i].dead && !self.bufs[i].busy {
                self.bufs.remove(i);
                for x in [&mut self.last, &mut self.now] { *x = match *x { Some(k) if k > i => Some(k - 1), Some(k) if k == i => None, k => k }; }
            } else { i += 1; }
        }
    }
    /// An empty window, before the app has drawn anything
    fn blank(&mut self) {
        self.size = self.next;
        let d = self.device();
        self.dev_size = (d.0, d.1);
        let Some(i) = self.spare() else { return };
        let c = if self.dark { 0xff1b1b1bu32 } else { 0xfff4f4f4 };
        let b = &self.bufs[i];
        unsafe { std::slice::from_raw_parts_mut(b.at as *mut u32, b.len / 4).fill(c); }
        self.bar = true;
        self.present(&[IRect::new(0, 0, d.0, d.1)]);
        // nothing of it is a picture of the device
        self.last = None;
    }
    /// The bar below: an arrow to the left of the middle, a frame to the right
    fn paint_bar(&self, i: usize) {
        let (w, h) = self.dev_size;
        let u = self.under();
        if u == 0 { return; }
        let b = &self.bufs[i];
        let px = unsafe { std::slice::from_raw_parts_mut(b.at as *mut u32, b.len / 4) };
        let (back, fore, lit) = if self.dark { (0x1b1b1b, 0xd0d0d0, 0x343434) } else { (0xf4f4f4, 0x3c3c3c, 0xdedede) };
        let start = w as usize * h as usize;
        px[start..start + w as usize * u as usize].fill(0xff00_0000 | back);
        let k = self.scale as f32 / 120.;
        let mix = |a: u32, b: u32, t: f32| (0..3).fold(0xff00_0000u32, |v, s| { let (x, y) = ((a >> (8 * s) & 255) as f32, (b >> (8 * s) & 255) as f32); v | ((x + (y - x) * t + 0.5) as u32) << (8 * s) });
        // how far a point is from a line
        let line = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| { let (d, e) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1)); let t = ((e.0 * d.0 + e.1 * d.1) / (d.0 * d.0 + d.1 * d.1)).clamp(0., 1.); ((e.0 - t * d.0).powi(2) + (e.1 - t * d.1).powi(2)).sqrt() };
        let mid = u as f32 / 2.;
        for (n, cx) in self.buttons().into_iter().enumerate() {
            let cx = cx * k;
            let (hw, hh) = (26. * k, 14. * k);
            for y in 0..u { for x in ((cx - hw).max(0.) as i32)..((cx + hw).min(w as f32 - 1.) as i32) {
                let p = (x as f32 + 0.5 - cx, y as f32 + 0.5 - mid);
                let o = start + (y * w + x) as usize;
                if self.over == n as i32 + 1 {
                    let (dx, dy) = ((p.0.abs() - (hw - hh)).max(0.), p.1);
                    let c = (hh - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0., 1.);
                    px[o] = mix(px[o], lit, c);
                }
                let s = |v: f32| v * k;
                let l = |a: (f32, f32), b: (f32, f32)| line(p, (s(a.0), s(a.1)), (s(b.0), s(b.1)));
                let d = if n == 0 { l((-6., 0.), (6.5, 0.)).min(l((-6., 0.), (-0.5, -5.5))).min(l((-6., 0.), (-0.5, 5.5))) } else {
                    let mut d = f32::MAX;
                    for (sx, sy) in [(-1f32, -1f32), (1., -1.), (-1., 1.), (1., 1.)] { d = d.min(l((sx * 6., sy * 6.), (sx * 2., sy * 6.))).min(l((sx * 6., sy * 6.), (sx * 6., sy * 2.))); }
                    d
                };
                px[o] = mix(px[o], fore, (0.8 * k - d + 0.5).clamp(0., 1.));
            } }
        }
    }
    /// Where the middle of each button is
    fn buttons(&self) -> [f32; 2] { [34., self.size.0 as f32 - 34.] }
    /// Which button is under the mouse: 0 none, 1 back, 2 full screen
    fn hit(&self, x: f64, y: f64) -> i32 {
        let b = self.bar();
        if b == 0 || y < (self.size.1 - b) as f64 { return 0; }
        self.buttons().iter().position(|c| (x as f32 - c).abs() < 26.).map_or(-1, |i| i as i32 + 1)
    }
    /// The picture in `now` is whole: show it.
    fn present(&mut self, changed: &[IRect]) {
        let Some(i) = self.now.take() else { return };
        let Some(surf) = self.surf.clone() else { return };
        self.paint_bar(i);
        let (w, h) = self.dev_size;
        let u = self.under();
        for r in changed { surf.damage_buffer(r.l, r.t, r.w(), r.h()); }
        if u > 0 && std::mem::take(&mut self.bar) { surf.damage_buffer(0, h, w, u); }
        surf.attach(Some(&self.bufs[i].wl), 0, 0);
        self.bufs[i].busy = true;
        if let Some(p) = &self.port { p.set_destination(self.next.0, self.next.1); surf.set_buffer_scale(1); }
        if self.frame.is_none() { surf.frame(&self.qh, ()); self.frame = Some(Instant::now()); }
        surf.commit();
        self.last = Some(i);
        self.moved = Some(Instant::now());
    }
    /// Only the bar is another one
    fn rebar(&mut self) {
        if !self.bar || self.under() == 0 || self.now.is_some() { return; }
        let Some(l) = self.last else { return };
        let Some(i) = self.spare() else { return };
        if self.last != Some(l) { return; }
        unsafe { std::ptr::copy_nonoverlapping(self.bufs[l].at, self.bufs[i].at, self.bufs[l].len); }
        self.present(&[]);
    }
    /// A point of the window on the device
    fn point(&self, x: f64, y: f64) -> (f32, f32) {
        let k = self.scale as f64 / 120.;
        ((x * k).clamp(0., self.dev_size.0 as f64 - 1.) as f32, (y * k).clamp(0., self.dev_size.1 as f64 - 1.) as f32)
    }
    fn press(&mut self, code: i32) { self.input.push(In::Key(true, code, 0)); self.input.push(In::Key(false, code, 0)); }
    fn button(&mut self, n: i32) {
        match n { 1 => self.press(4), 2 => self.fill(!self.full), _ => {} }
    }
    fn fill(&mut self, on: bool) { if let Some(t) = &self.top { if on { t.set_fullscreen(None); } else { t.unset_fullscreen(); } } }
    fn begin(&mut self, x: f64, y: f64) {
        self.on = self.hit(x, y);
        if self.on != 0 { return; }
        self.held = true;
        let p = self.point(x, y);
        self.input.push(In::Touch(0, p.0, p.1));
    }
    fn end(&mut self, x: f64, y: f64) {
        if self.held { self.held = false; let p = self.point(x, y); self.input.push(In::Touch(1, p.0, p.1)); }
        else { let n = std::mem::take(&mut self.on); if n > 0 && self.hit(x, y) == n { self.button(n); } }
        self.on = 0;
    }
    fn meta(&self) -> i32 {
        let Some((_, s)) = &self.keys else { return 0 };
        let on = |n: &str| s.mod_name_is_active(n, xkb::STATE_MODS_EFFECTIVE);
        (if on(xkb::MOD_NAME_SHIFT) { 0x41 } else { 0 }) | (if on(xkb::MOD_NAME_CTRL) { 0x3000 } else { 0 }) | (if on(xkb::MOD_NAME_ALT) { 0x12 } else { 0 }) | (if on(xkb::MOD_NAME_CAPS) { 0x10_0000 } else { 0 })
    }
    /// A key goes down, or comes again because it is held
    fn key_down(&mut self, key: u32, again: bool) {
        let meta = self.meta();
        let ctrl = meta & 0x3000 != 0;
        let alt = meta & 0x12 != 0;
        // F11 and Alt+Left are for the window, wherever one is
        if key == 87 && !again { self.fill(!self.full); return; }
        if key == 105 && alt { if !again { self.press(4); } return; }
        if key == 1 && self.full && !again { self.fill(false); return; }
        let code = android(key);
        if !self.typing || ctrl || special(key) {
            if code != 0 { if !again { self.down.push((key, code)); } self.input.push(In::Key(true, code, meta)); if again { self.input.push(In::Key(false, code, meta)); self.input.push(In::Key(true, code, meta)); } }
            return;
        }
        let Some((_, st)) = &self.keys else { return };
        let k = xkb::Keycode::new(key + 8);
        let sym = st.key_get_one_sym(k);
        let mut t = st.key_get_utf8(k);
        if let Some(c) = &mut self.compose {
            c.feed(sym);
            match c.status() { xkb::compose::Status::Composing => return, xkb::compose::Status::Composed => { t = c.utf8().unwrap_or_default(); c.reset(); } xkb::compose::Status::Cancelled => { c.reset(); return; } _ => {} }
        }
        if !t.is_empty() && !t.chars().any(|c| c.is_control()) { self.input.push(In::Text(t)); }
    }
    fn release(&mut self) { for (_, c) in std::mem::take(&mut self.down) { self.input.push(In::Key(false, c, 0)); } self.again = None; }
    /// Somebody else wants to open it, too
    fn visitors(&mut self) {
        let Some(l) = &self.door else { return };
        while let Ok((mut c, _)) = l.accept() {
            let _ = c.set_read_timeout(Some(Duration::from_millis(200)));
            let mut t = String::new();
            let _ = std::io::Read::by_ref(&mut c).take(8192).read_to_string(&mut t);
            for l in t.lines() { match l.split_once(' ') { Some(("raise", t)) => self.raise = Some(t.into()), Some(("view", f)) => self.asks.push(Ask::View(f.into())), _ => {} } }
        }
        if let (Some(t), Some(a), Some(s)) = (self.raise.take(), &self.g.act, &self.surf) { if !t.is_empty() { a.activate(t, s); } }
    }
    /// Text between this window and others, as far as it goes without waiting
    fn carry(&mut self) {
        let mut i = 0;
        while i < self.reads.len() {
            let mut b = [0u8; 16384];
            let (f, v) = &mut self.reads[i];
            match f.read(&mut b) {
                Ok(n) if n > 0 && v.len() < 4 << 20 => v.extend_from_slice(&b[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => i += 1,
                _ => { let (_, v) = self.reads.remove(i); if let Ok(t) = String::from_utf8(v) { if !t.is_empty() { self.asks.push(Ask::Clip(t)); } } }
            }
        }
        self.writes.retain_mut(|(f, v, at)| loop { match f.write(&v[*at..]) { Ok(0) => return false, Ok(n) => { *at += n; if *at == v.len() { return false; } } Err(e) => return e.kind() == std::io::ErrorKind::WouldBlock } });
    }
    fn remember(&self) {
        let s = if self.fixed || self.full { self.free } else { self.next };
        let _ = std::fs::write(format!("{}/window", self.home), format!("{} {} {}\n", s.0, s.1, self.max as i32));
    }
}
fn quiet(f: OwnedFd) -> std::fs::File { unsafe { let n = libc::fcntl(f.as_raw_fd(), libc::F_GETFL); libc::fcntl(f.as_raw_fd(), libc::F_SETFL, n | libc::O_NONBLOCK); } f.into() }

// ---- what the device wants ----

/// Its pictures have another size from now on.
pub fn turned(w: i32, h: i32) { with(|x| { let s = &mut x.s; if s.dev_size != (w, h) { s.dev_size = (w, h); s.last = None; s.now = None; s.parts.clear(); for b in &mut s.bufs { b.dead = true; } s.sweep(); } }); }
/// Can it take a picture? Nobody needs one that nobody sees: then the desktop does not ask for the next one.
pub fn ready() -> bool { with(|x| x.s.set && !x.s.closed && x.s.frame.is_none()).unwrap_or(false) }
pub fn kept(w: i32, h: i32) -> Option<Sheets> {
    with(|x| {
        let s = &mut x.s;
        if s.dev_size != (w, h) { return None; }
        let i = s.spare()?;
        Some(Sheets { to: s.bufs[i].at, last: s.last.map(|l| s.bufs[l].at as *const u8), stride: w as usize * 4, turned: true })
    }).flatten()
}
pub fn there(changed: &[IRect]) { with(|x| { x.s.present(changed); let _ = x.conn.flush(); }); }
/// Lines of a picture that the device has painted elsewhere: red first, or 16 bits
pub fn show(all: &IRect, part: &IRect, px: &[u8], stride: usize, more: bool) {
    with(|x| {
        let s = &mut x.s;
        let new = s.now.is_none();
        let Some(i) = s.spare() else { return };
        let (w, h) = s.dev_size;
        if new { if let Some(l) = s.last { unsafe { std::ptr::copy_nonoverlapping(s.bufs[l].at, s.bufs[i].at, s.bufs[l].len); } } }
        let wide = stride >= part.w() as usize * 4;
        let to = unsafe { std::slice::from_raw_parts_mut(s.bufs[i].at as *mut u32, s.bufs[i].len / 4) };
        for y in part.t.max(0)..part.b.min(h) {
            let l = &px[(y - part.t) as usize * stride..];
            let o = y as usize * w as usize;
            for x in part.l.max(0)..part.r.min(w) {
                let k = (x - part.l) as usize;
                to[o + x as usize] = if wide { 0xff00_0000 | (l[k * 4] as u32) << 16 | (l[k * 4 + 1] as u32) << 8 | l[k * 4 + 2] as u32 } else { let c = u16::from_le_bytes([l[k * 2], l[k * 2 + 1]]) as u32; let (r, g, b) = (c >> 11, c >> 5 & 63, c & 31); 0xff00_0000 | (r << 3 | r >> 2) << 16 | (g << 2 | g >> 4) << 8 | b << 3 | b >> 2 };
            }
        }
        if part.b < all.b { return; }
        s.parts.push(*all);
        if more { return; }
        let p = std::mem::take(&mut s.parts);
        s.present(&p);
        let _ = x.conn.flush();
    });
}
/// Somebody writes: letters are text and no keys.
pub fn typing(on: bool) { with(|x| { x.s.typing = on; if on { x.s.release(); } }); }
/// The app only works upright (false) or lying (true); None: as it comes, and the window gets its own shape back.
pub fn shape(lies: Option<bool>) {
    with(|x| {
        let s = &mut x.s;
        if s.fixed || s.full || s.max { return; }
        let (w, h) = (s.next.0, s.next.1 - BAR);
        match lies {
            Some(l) if l == (w > h) => return,
            Some(_) => { if s.before.is_none() { s.before = Some(s.next); } s.next = (h.max(LEAST.0), w.max(LEAST.1) + BAR); }
            None => match s.before.take() { Some(b) => s.next = b, None => return },
        }
        s.free = s.next;
        s.when = None;
    });
}
/// The app has a name of its own.
pub fn title(t: &str) { with(|x| if let Some(w) = &x.s.top { w.set_title(t.into()); }); }
/// The app has copied this.
pub fn copied(t: &str) {
    with(|x| {
        let s = &mut x.s;
        if s.text == t { return; }
        s.text = t.into();
        let (Some(m), Some(d)) = (&s.g.data, &s.dev) else { return };
        let src = m.create_data_source(&s.qh, ());
        for k in ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"] { src.offer(k.into()); }
        d.set_selection(Some(&src), s.serial);
        s.mine = Some(src);
        let _ = x.conn.flush();
    });
}
pub fn asks() -> Vec<Ask> { with(|x| std::mem::take(&mut x.s.asks)).unwrap_or_default() }
/// Input in, pictures out. False: the desktop is gone.
pub fn pump(m: &mut Machine) -> bool {
    let r = with(|x| {
        if let Some(g) = x.conn.prepare_read() { let _ = g.read(); }
        let d = x.q.dispatch_pending(&mut x.s);
        if let Some(e) = x.conn.protocol_error() { eprintln!("window: the desktop does not agree: {e:?}"); return None; }
        if let Err(e) = d { eprintln!("window: {e}"); return None; }
        let s = &mut x.s;
        s.visitors();
        s.carry();
        s.follow();
        // the right button is a finger that rests
        if let Some((t, a, b)) = s.long { if t.elapsed() > LONG { s.long = None; s.input.push(In::Touch(1, a, b)); } }
        if let Some((k, t)) = s.again { if Instant::now() >= t { s.key_down(k, true); s.again = Some((k, Instant::now() + Duration::from_millis(1000 / s.repeat.0.max(1) as u64))); } }
        // a desktop that has forgotten to ask for the next picture
        if s.frame.is_some_and(|f| f.elapsed() > Duration::from_secs(1)) && s.front { s.frame = None; }
        if s.frame.is_none() { s.rebar(); }
        // nothing moves any more: the memory for it goes back
        if s.moved.is_some_and(|t| t.elapsed() > Duration::from_millis(1500)) { s.moved = None; for i in 0..s.bufs.len() { if Some(i) != s.last && Some(i) != s.now { s.bufs[i].dead = true; } } s.sweep(); }
        let i = std::mem::take(&mut s.input);
        if let Err(e) = x.conn.flush() { if !matches!(&e, wayland_client::backend::WaylandError::Io(e) if e.kind() == std::io::ErrorKind::WouldBlock) { eprintln!("window: {e}"); return None; } }
        Some(i)
    });
    let Some(Some(i)) = r else { return false };
    for i in i { match i { In::Touch(a, x, y) => m.touch(a, x, y), In::Wheel(x, y, dx, dy, n) => m.wheel(x, y, dx, dy, n), In::Key(d, c, k) => m.key(!d as i32, c, k), In::Text(t) => m.text(&t) } }
    true
}
/// Rest until the desktop, a socket or the time wants something.
pub fn sleep(ns: u64, more: Vec<(super::sock::Sock, bool)>) {
    let mut l = more;
    let mut ns = ns;
    with(|x| {
        l.push((x.conn.as_fd().as_raw_fd(), false));
        if let Some(d) = &x.s.door { l.push((d.as_raw_fd(), false)); }
        for (f, _) in &x.s.reads { l.push((f.as_raw_fd(), false)); }
        let mut until = |t: Instant| ns = ns.min(t.saturating_duration_since(Instant::now()).as_nanos() as u64 + 1_000_000);
        if let Some((t, ..)) = x.s.long { until(t + LONG); }
        if let Some((_, t)) = x.s.again { until(t); }
        if let Some(t) = x.s.moved { until(t + Duration::from_millis(1510)); }
        if x.s.next != x.s.size { if let Some(t) = x.s.when { until(t + Duration::from_millis(91)); } }
        if !x.s.input.is_empty() || !x.s.asks.is_empty() { ns = 0; }
        if !x.s.writes.is_empty() { ns = ns.min(10_000_000); }
        // (what has come already does not ring a second time)
        if x.q.dispatch_pending(&mut x.s).unwrap_or(0) > 0 { ns = 0; }
    });
    if ns > 0 { super::sock::wait(&l, ns); }
}
/// The window goes, and with it the program.
pub fn quit() -> ! {
    with(|x| { x.s.remember(); let _ = std::fs::remove_file(door(&x.s.home)); if let Some(t) = &x.s.top { t.destroy(); } let _ = x.conn.flush(); });
    std::process::exit(0)
}
/// The next process of this app opens a window like this one.
pub fn leave() { with(|x| { x.s.remember(); let _ = std::fs::remove_file(door(&x.s.home)); }); }

// ---- keys: what Linux calls them, and what Android calls them (Generic.kl) ----
fn special(k: u32) -> bool { matches!(k, 1 | 14 | 15 | 28 | 96 | 102..=111 | 59..=68 | 87 | 88 | 29 | 97 | 42 | 54 | 56 | 125 | 126 | 127 | 139 | 158 | 159 | 113..=115 | 163..=166) }
fn android(k: u32) -> i32 {
    match k {
        1 | 158 => 4, 2..=10 => k as i32 + 6, 11 => 7, 12 => 69, 13 => 70, 14 => 67, 15 => 61,
        16 => 45, 17 => 51, 18 => 33, 19 => 46, 20 => 48, 21 => 53, 22 => 49, 23 => 37, 24 => 43, 25 => 44, 26 => 71, 27 => 72, 28 => 66, 29 => 113,
        30 => 29, 31 => 47, 32 => 32, 33 => 34, 34 => 35, 35 => 36, 36 => 38, 37 => 39, 38 => 40, 39 => 74, 40 => 75, 41 => 68, 42 => 59, 43 => 73,
        44 => 54, 45 => 52, 46 => 31, 47 => 50, 48 => 30, 49 => 42, 50 => 41, 51 => 55, 52 => 56, 53 => 76, 54 => 60, 55 => 155, 56 => 57, 57 => 62, 58 => 115,
        59..=68 => k as i32 + 72, 87 => 141, 88 => 142, 71 => 151, 72 => 152, 73 => 153, 74 => 156, 75 => 148, 76 => 149, 77 => 150, 78 => 157, 79 => 145, 80 => 146, 81 => 147, 82 => 144, 83 => 158,
        96 => 160, 97 => 114, 98 => 154, 100 => 58, 102 => 122, 103 => 19, 104 => 92, 105 => 21, 106 => 22, 107 => 123, 108 => 20, 109 => 93, 110 => 124, 111 => 112, 127 | 139 => 82, 159 => 125,
        163 => 87, 164 => 85, 165 => 88, 166 => 86, _ => 0,
    }
}

// ---- what the desktop says ----
impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(s: &mut State, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<State>) {
        let wl_registry::Event::Global { name, interface, version } = e else { return };
        match interface.as_str() {
            "wl_compositor" => s.g.comp = Some(r.bind(name, version.min(5), q, ())),
            "wl_shm" => s.g.shm = Some(r.bind(name, 1, q, ())),
            "xdg_wm_base" => s.g.base = Some(r.bind(name, version.min(3), q, ())),
            "wl_seat" if s.g.seat.is_none() => s.g.seat = Some(r.bind(name, version.min(7), q, ())),
            "zxdg_decoration_manager_v1" => s.g.deco = Some(r.bind(name, 1, q, ())),
            "wp_viewporter" => s.g.view = Some(r.bind(name, 1, q, ())),
            "wp_fractional_scale_manager_v1" => s.g.frac = Some(r.bind(name, 1, q, ())),
            "xdg_activation_v1" => s.g.act = Some(r.bind(name, 1, q, ())),
            "wl_data_device_manager" => s.g.data = Some(r.bind(name, version.min(3), q, ())),
            "wp_cursor_shape_manager_v1" => s.g.shape = Some(r.bind(name, 1, q, ())),
            _ => {}
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State { fn event(_: &mut State, b: &xdg_wm_base::XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<State>) { if let xdg_wm_base::Event::Ping { serial } = e { b.pong(serial); } } }
impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(s: &mut State, x: &xdg_surface::XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        let xdg_surface::Event::Configure { serial } = e else { return };
        x.ack_configure(serial);
        s.set = true;
        // the old picture fills the new size until there is a new one
        if s.last.is_some() && s.next != s.size { if let (Some(p), Some(f)) = (&s.port, &s.surf) { p.set_destination(s.next.0, s.next.1); f.commit(); } }
    }
}
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(s: &mut State, _: &xdg_toplevel::XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match e {
            xdg_toplevel::Event::Configure { width, height, states } => {
                let on = |k: xdg_toplevel::State| states.chunks_exact(4).any(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) == k as u32);
                let was = (s.fixed || s.full, s.full, s.front);
                s.max = on(xdg_toplevel::State::Maximized); s.full = on(xdg_toplevel::State::Fullscreen); s.front = on(xdg_toplevel::State::Activated);
                s.fixed = s.max || [xdg_toplevel::State::TiledLeft, xdg_toplevel::State::TiledRight, xdg_toplevel::State::TiledTop, xdg_toplevel::State::TiledBottom].into_iter().any(on);
                let fixed = s.fixed || s.full;
                if fixed && !was.0 { s.free = s.next; }
                if width > 0 && height > 0 { if (width, height) != s.next && !fixed { s.before = None; } s.next = (width.max(LEAST.0), height.max(LEAST.1)); } else if was.0 && !fixed { s.next = s.free; }
                if was.1 != s.full { s.bar = true; s.when = None; }
            }
            xdg_toplevel::Event::Close => s.asks.push(Ask::Close),
            _ => {}
        }
    }
}
impl Dispatch<frac::WpFractionalScaleV1, ()> for State { fn event(s: &mut State, _: &frac::WpFractionalScaleV1, e: frac::Event, _: &(), _: &Connection, _: &QueueHandle<State>) { if let frac::Event::PreferredScale { scale } = e { if s.port.is_some() { s.scale = scale.clamp(60, 960); } } } }
impl Dispatch<wl_surface::WlSurface, ()> for State { fn event(_: &mut State, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {} }
impl Dispatch<wl_callback::WlCallback, ()> for State { fn event(s: &mut State, _: &wl_callback::WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<State>) { s.frame = None; } }
impl Dispatch<wl_buffer::WlBuffer, ()> for State { fn event(s: &mut State, b: &wl_buffer::WlBuffer, e: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) { if let wl_buffer::Event::Release = e { for x in &mut s.bufs { if x.wl == *b { x.busy = false; } } s.sweep(); } } }
impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(s: &mut State, w: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, q: &QueueHandle<State>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e else { return };
        // Unplugged (or asleep, if it has no cable). What comes back is a new one, the old one stays silent.
        if !c.contains(wl_seat::Capability::Pointer) { if let Some(p) = s.ptr.take() {
            s.cursor = None; s.inside = false; s.over = 0; s.bar = true;
            if s.held { s.held = false; let p = s.point(s.at.0, s.at.1); s.input.push(In::Touch(3, p.0, p.1)); }
            if p.version() >= 3 { p.release(); }
        } }
        if !c.contains(wl_seat::Capability::Keyboard) { if let Some(k) = s.kb.take() { s.release(); if k.version() >= 3 { k.release(); } } }
        if !c.contains(wl_seat::Capability::Touch) { if let Some(t) = s.touch.take() { s.finger = None; if t.version() >= 3 { t.release(); } } }
        if c.contains(wl_seat::Capability::Pointer) && s.ptr.is_none() { let p = w.get_pointer(q, ()); s.cursor = s.g.shape.as_ref().map(|m| m.get_pointer(&p, q, ())); s.ptr = Some(p); }
        if c.contains(wl_seat::Capability::Keyboard) && s.kb.is_none() { s.kb = Some(w.get_keyboard(q, ())); }
        if c.contains(wl_seat::Capability::Touch) && s.touch.is_none() { s.touch = Some(w.get_touch(q, ())); }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(s: &mut State, _: &wl_pointer::WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        let over = |s: &mut State| { let n = if s.inside { s.hit(s.at.0, s.at.1).max(0) } else { 0 }; if n != s.over { s.over = n; s.bar = true; } };
        match e {
            wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => { s.inside = true; s.at = (surface_x, surface_y); if let Some(c) = &s.cursor { c.set_shape(serial, shape_dev::Shape::Default); } over(s); }
            wl_pointer::Event::Leave { .. } => { s.inside = false; over(s); }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => { s.at = (surface_x, surface_y); over(s); if s.held && s.long.is_none() { let p = s.point(surface_x, surface_y); s.input.push(In::Touch(2, p.0, p.1)); } }
            wl_pointer::Event::Button { serial, button, state, .. } => {
                s.serial = serial;
                let down = state == WEnum::Value(wl_pointer::ButtonState::Pressed);
                let (x, y) = s.at;
                match (button, down) {
                    (0x110, true) => if s.long.is_none() { s.begin(x, y) },
                    (0x110, false) => s.end(x, y),
                    (0x111, true) => if !s.held && s.long.is_none() && s.hit(x, y) == 0 { let p = s.point(x, y); s.input.push(In::Touch(0, p.0, p.1)); s.long = Some((Instant::now(), p.0, p.1)); },
                    // the buttons at the side of a mouse
                    (0x113 | 0x116, true) => s.press(4),
                    _ => {}
                }
            }
            wl_pointer::Event::Axis { axis, value, .. } => { if axis == WEnum::Value(wl_pointer::Axis::VerticalScroll) { s.wheel.1 += value; } else { s.wheel.0 += value; } }
            wl_pointer::Event::AxisSource { axis_source } => s.wheel.2 = axis_source == WEnum::Value(wl_pointer::AxisSource::Wheel),
            wl_pointer::Event::Frame => {
                let (dx, dy, notch) = std::mem::take(&mut s.wheel);
                if dx != 0. || dy != 0. { let k = s.scale as f64 / 120. * if notch { 6. } else { 1.5 }; let p = s.point(s.at.0, s.at.1); if s.hit(s.at.0, s.at.1) == 0 { s.input.push(In::Wheel(p.0, p.1, (-dx * k) as f32, (-dy * k) as f32, notch)); } }
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_touch::WlTouch, ()> for State {
    fn event(s: &mut State, _: &wl_touch::WlTouch, e: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        // the device knows one finger
        match e {
            wl_touch::Event::Down { serial, id, x, y, .. } => if s.finger.is_none() { s.serial = serial; s.finger = Some(id); s.at = (x, y); s.begin(x, y); },
            wl_touch::Event::Motion { id, x, y, .. } => if s.finger == Some(id) { s.at = (x, y); if s.held { let p = s.point(x, y); s.input.push(In::Touch(2, p.0, p.1)); } },
            wl_touch::Event::Up { id, .. } => if s.finger == Some(id) { s.finger = None; let (x, y) = s.at; s.end(x, y); },
            wl_touch::Event::Cancel => { s.finger = None; if s.held { s.held = false; let p = s.point(s.at.0, s.at.1); s.input.push(In::Touch(3, p.0, p.1)); } }
            _ => {}
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(s: &mut State, _: &wl_keyboard::WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match e {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                if let Ok(Some(m)) = unsafe { xkb::Keymap::new_from_fd(&s.xkb, fd, size as usize, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS) } { let st = xkb::State::new(&m); s.keys = Some((m, st)); }
            }
            wl_keyboard::Event::Enter { serial, .. } => s.serial = serial,
            wl_keyboard::Event::Leave { .. } => s.release(),
            wl_keyboard::Event::Key { serial, key, state, .. } => {
                s.serial = serial;
                if state == WEnum::Value(wl_keyboard::KeyState::Pressed) {
                    s.key_down(key, false);
                    let again = s.repeat.0 > 0 && s.keys.as_ref().is_some_and(|(m, _)| m.key_repeats(xkb::Keycode::new(key + 8)));
                    if again { s.again = Some((key, Instant::now() + Duration::from_millis(s.repeat.1.max(1) as u64))); }
                } else {
                    if s.again.is_some_and(|a| a.0 == key) { s.again = None; }
                    let meta = s.meta();
                    if let Some(i) = s.down.iter().position(|d| d.0 == key) { let c = s.down.remove(i).1; s.input.push(In::Key(false, c, meta)); }
                }
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => if let Some((_, st)) = &mut s.keys { st.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group); },
            wl_keyboard::Event::RepeatInfo { rate, delay } => s.repeat = (rate, delay),
            _ => {}
        }
    }
}
impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn event(s: &mut State, _: &wl_data_device::WlDataDevice, e: wl_data_device::Event, _: &(), c: &Connection, _: &QueueHandle<State>) {
        match e {
            wl_data_device::Event::DataOffer { id } => s.offers.push((id, vec![])),
            wl_data_device::Event::Selection { id } => {
                let Some(id) = id else { return };
                // (what comes from here comes back, too)
                if s.mine.is_none() {
                    if let Some((o, k)) = s.offers.iter().find(|o| o.0 == id) {
                        if let Some(k) = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"].iter().find(|x| k.iter().any(|y| y == *x)) {
                            let mut p = [0i32; 2];
                            if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) } == 0 {
                                let (r, w) = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
                                o.receive(k.to_string(), w.as_fd());
                                let _ = c.flush();
                                s.reads.push((quiet(r), vec![]));
                            }
                        }
                    }
                }
                s.offers.retain(|o| { if o.0 == id { true } else { o.0.destroy(); false } });
            }
            _ => {}
        }
    }
    event_created_child!(State, wl_data_device::WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ())]);
}
impl Dispatch<wl_data_offer::WlDataOffer, ()> for State { fn event(s: &mut State, o: &wl_data_offer::WlDataOffer, e: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) { if let wl_data_offer::Event::Offer { mime_type } = e { if let Some(x) = s.offers.iter_mut().find(|x| x.0 == *o) { x.1.push(mime_type); } } } }
impl Dispatch<wl_data_source::WlDataSource, ()> for State {
    fn event(s: &mut State, o: &wl_data_source::WlDataSource, e: wl_data_source::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match e {
            wl_data_source::Event::Send { fd, .. } => { s.writes.push((quiet(fd), s.text.clone().into_bytes(), 0)); s.carry(); }
            wl_data_source::Event::Cancelled => { if s.mine.as_ref() == Some(o) { s.mine = None; s.text.clear(); } o.destroy(); }
            _ => {}
        }
    }
}
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore frac_man::WpFractionalScaleManagerV1);
delegate_noop!(State: ignore xdg_activation_v1::XdgActivationV1);
delegate_noop!(State: ignore xdg_activation_token_v1::XdgActivationTokenV1);
delegate_noop!(State: ignore deco_man::ZxdgDecorationManagerV1);
delegate_noop!(State: ignore deco::ZxdgToplevelDecorationV1);
delegate_noop!(State: ignore wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(State: ignore shape_man::WpCursorShapeManagerV1);
delegate_noop!(State: ignore shape_dev::WpCursorShapeDeviceV1);
