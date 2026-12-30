//! A whole device: virtual machine, services, screen and input, driven by
//! whoever owns the event loop (a native program or a web page).
use crate::fw::os::{Cb, InputEv};
use crate::gfx::geom::IRect;
use crate::vm::*;

/// `locale`: languages that its user understands, the best one first, with commas between them; `tz`: see zone.rs; `hours`: Some(true) with 24 of them, None: as the language has it; `sim`: country of the SIM card,
/// empty without one
pub struct Config { pub w: i32, pub h: i32, pub dpi: i32, pub rgb565: bool, pub locale: String, pub tz: String, pub hours: Option<bool>, pub sim: String, pub ram_mb: u32, pub cache: String, pub budget_mb: u32, pub net: bool, pub props: Vec<(String, String)> }
impl Default for Config { fn default() -> Config { Config { w: 720, h: 1280, dpi: 320, rgb565: false, locale: "en-US".into(), tz: "UTC".into(), hours: None, sim: String::new(), ram_mb: 512, cache: String::new(), budget_mb: 50, net: false, props: vec![] } } }
/// The languages of a device from what a computer says. `shown`: those of its windows, the best one first; `counts`: the one whose dates and numbers it has. Who has English windows
/// in Indonesia speaks English there, and then Indonesian.
pub fn languages(shown: &[String], counts: &str) -> String {
    use crate::natives::world::Tag;
    let tidy = |s: &str| -> Option<Tag> {
        let t = Tag::parse(s.split(['_', '.', '@']).next()?);
        (matches!(t.lang.len(), 2 | 3) && t.lang != "qps" && t.lang.bytes().all(|b| b.is_ascii_lowercase()) && (t.region.is_empty() || matches!(t.region.len(), 2 | 3))).then_some(t)
    };
    let say = |t: &Tag| [&t.lang, &t.script, &t.region].iter().filter(|x| !x.is_empty()).map(|x| x.as_str()).collect::<Vec<_>>().join("-");
    let here = tidy(counts);
    let mut v: Vec<String> = vec![];
    for (i, mut t) in shown.iter().filter_map(|s| tidy(s)).enumerate() {
        if let Some(h) = here.as_ref().filter(|h| i == 0 && !h.region.is_empty()) {
            // Chinese in Taiwan has other letters unless one says so
            if t.lang == "zh" && t.script.is_empty() && h.region != t.region { t.script = if matches!(t.region.as_str(), "TW" | "HK" | "MO") { "Hant" } else { "Hans" }.into(); }
            t.region = h.region.clone();
        }
        v.push(say(&t));
    }
    if let Some(h) = here { v.push(say(&h)); }
    v.join(",")
}
impl Config {
    /// The device follows the computer, except in what was chosen in its own settings (`java/tinydroid/Setelan.java`), whose lines are `set`.
    pub fn here(&mut self, languages: String, tz: String, hours: Option<bool>, set: &str) {
        let own = |k: &str| set.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.to_string());
        // each of them once, or Android does not take the list
        let mut l: Vec<&str> = vec![];
        for t in languages.split(',') { if !t.is_empty() && !l.contains(&t) { l.push(t); } }
        if !l.is_empty() { self.locale = l.join(","); }
        if !tz.is_empty() { self.tz = tz; }
        self.hours = hours;
        self.props.push(("tinydroid.languages".into(), self.locale.clone()));
        self.props.push(("tinydroid.zone".into(), self.tz.clone()));
        if let Some(v) = own("languages=") { self.locale = v; }
        if let Some(v) = own("zone=") { self.tz = v; }
    }
}
pub struct Machine { pub vm: Box<Vm>, down: i64, /* when the finger moved last, or 0 */ went: i64, /* a finger that began on the status bar */ pull: bool, keep: Keeper, _only: Only }
/// A process has one device, never a second one beside it. That a computer has one such process is up to whoever runs it (host/src/one.rs, web/www/device.js).
struct Only;
static THERE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
impl Only { fn new() -> Result<Only, String> { if THERE.swap(true, std::sync::atomic::Ordering::Relaxed) { Err("this process has a device already".into()) } else { Ok(Only) } } }
impl Drop for Only { fn drop(&mut self) { THERE.store(false, std::sync::atomic::Ordering::Relaxed); } }
/// Decides when memory goes back to the system. Pages of files are dropped as soon as the device
/// is quiet or over its budget: the next access brings back only what is really used.
#[derive(Default)]
struct Keeper { /* the most so far, for TINYDROID_PUNCAK */ #[cfg(feature = "trace")] high: u64, /* when what is packed may be made smaller again while something moves */ squeezed: u64, /* when the log hears next what the memory is made of, and how often it has */ note: u64, notes: u32, /* when the last step ended */ out: u64, /* when somebody last looked whether the app takes its inputs; it does (0), has not for `MUTE` (1), or twice that (2) */ heard: u64, mute: u8, /* times the device stood still, as far as the log has heard of them */ stalls: u32, /* when the first picture was there, or 0 */ shown: u64, /* since when the app has needed more than there is, when it was told, and the least that it has had since */ short: u64, told: u64, least: u64, /* pages of files after they were given back the last time */ files: u64, /* giving them back goes on with the next look: thoroughly, how many there were at its begin, and the time that it has taken */ going: Option<(bool, u64, u64)>, checked: u64, /* until when journals may wait for a pause */ owed: u64, /* the last full collection */ full: u64, quiet: u64, cold: u64, last: u64, deep: u64, cost: u64, mark: u64, budget: u64, alloc: u64, /* how long the device worked, and how long the hands went round, since they last had seen everything at rest */ work: u64, round: u64, /* how much of the work there had been when they set out */ since: u64, step: u64, /* time that packing may take now */ credit: i64, /* since when it has been far over the budget */ burst: u64, /* it was over the budget at the last look */ over: bool, pub count: u32, pub ns: u64, pub peak: u64 }
const MS: u64 = 1_000_000;
/// File pages (KiB) that may come back before an app over the budget loses them again.
const SLACK: u64 = 3 << 10;
/// And if it is not over the budget: most of them were needed once. Dropping them takes a millisecond, and so does getting
/// back what is used all the time.
const EASY: u64 = 6 << 10;
/// An app that starts for the first time may unpack a hundred megabytes of its own and write them out a few seconds later. All of that is in use: what
/// is packed comes back at once, and it takes a quarter longer for a tenth less. So what is far over the budget may be so for this long, and what grows
/// while several hands compute, too.
const BURST: u64 = 8000 * MS;
/// So long after its first picture an app is no longer opening
const OPEN: u64 = 10_000 * MS;
/// Once round in this time go the hands where an app takes half as much again as there is for it, while nobody touches it. They may cost more then, too (host/src/cold.rs)
pub const FAR: u64 = 100 * MS;
/// While an app opens, before anybody has touched it, it reads files as it never does again. So many of their pages (KiB) may come before they are dropped, and so many may
/// stay when the first picture is there. Most of them are needed once, and it takes less than a millisecond.
const OPENS: u64 = 8 << 10;
const OPENED: u64 = 4 << 10;
/// And after it once a second, while something still moves by itself
const LOADS: u64 = 2 << 10;
/// So long after the first picture the hands begin to go round, if it still does
const WAITS: u64 = 2000 * MS;
/// And when nothing has happened for a second
const RESTS: u64 = 1 << 10;
/// So long after a touch somebody still looks at what he has moved, and moves it again.
const READING: u64 = 4000 * MS;
impl Keeper {
    /// The device worked for `ran`. Returns how soon it wants to look again.
    fn run(&mut self, vm: &mut Vm, now: u64, next: u64, ran: u64) -> u64 {
        // a game may take what it wants: nothing is packed, dropped or looked for
        if vm.ext.fw.game { (vm.tight, vm.full) = (false, false); return u64::MAX; }
        self.work += ran;
        // it is not quiet either while somebody computes on another hand
        if next < now + 40 * MS || !crate::hands::alone() { self.quiet = 0; } else if self.quiet == 0 { self.quiet = now; }
        // An app that opens reads some megabytes of files in every hundredth of a second
        let untouched = vm.ext.fw.pulse.hand == 0;
        let every = if untouched && self.shown == 0 { 20 } else { 40 } * MS;
        if now < self.checked + every { return if self.quiet != 0 { self.checked + every - now } else { u64::MAX }; }
        // While something moves the main thread has to be there for the next beat. What it does not need until then is enough for all of this, however much
        // the others have to do; only if that does not come for a while a little is done all the same. An app over the budget that never rests (what it draws takes
        // longer than a beat) gets a fiftieth of the time for it, or it would stay there as long as something moves.
        let busy = vm.ext.fw.pulse.busy(now);
        let room = if busy { vm.pause(now) } else { u64::MAX };
        if room < 4 * MS && now < self.checked + if self.over { 100 } else { 400 } * MS { return if self.quiet != 0 { 10 * MS } else { u64::MAX }; }
        let most = if !busy { u64::MAX } else { room.saturating_sub(3 * MS).clamp(if self.over { 2 * MS } else { MS }, 6 * MS) };
        self.checked = now;
        let look = crate::fw::pict::rest(vm, now);
        if crate::hands::near() { crate::fw::graphics::leave(vm, now); }
        let (rss, files) = vm.host.resident();
        self.peak = self.peak.max(rss);
        self.over = self.budget != 0 && rss > self.budget;
        #[cfg(feature = "trace")]
        if rss > self.high + 2048 && std::env::var_os("TINYDROID_PUNCAK").is_some() { self.high = rss; let s = made_of(vm, rss, files, self.budget); vm.log(5, "puncak", &s); }
        if self.note == 0 { self.note = now + 10_000 * MS; }
        if now > self.note && self.notes < 60 {
            (self.note, self.notes) = (now + if self.over { 30_000 } else { 180_000 } * MS, self.notes + 1);
            let s = made_of(vm, rss, files, self.budget);
            vm.log(5, "tinydroid", &s);
        }
        // memory that went by itself is not allowed to come back as pages of files
        self.mark = self.mark.min(rss);
        self.files = self.files.min(files);
        let quiet = if self.quiet != 0 { now - self.quiet } else { 0 };
        // a list has come to rest: what would soon stop the next movement is done now
        let (used, live) = (vm.heap.used_bytes(), vm.heap.live_after_full);
        if quiet > 120 * MS { vm.heap.calm(); }
        let soon = quiet > 120 * MS && now > self.full + 2000 * MS && used > live + live / 5 + (1 << 20);
        if soon || quiet > 1500 * MS && vm.heap.total_alloc > self.alloc + (1 << 20) {
            // (in steps: a finger may come at any moment)
            if !vm.gc_pack() { vm.gc(true); vm.heap.trim(0); }
            self.alloc = vm.heap.total_alloc;
            self.full = now;
        }
        // What is still new is packed soon, too, and then the next small cycle would have to open all of it, just when something begins to move
        else if quiet > 250 * MS && vm.heap.pack == 0 && vm.heap.young_bytes > 128 << 10 && !cfg!(target_arch = "wasm32") { vm.gc(false); }
        if quiet > 300 * MS { crate::gfx::again::rest(); }
        crate::a64::blok::sweep(now);
        // What is not used gets packed: slowly long before memory is short, soon when there is hardly
        // room for the code that runs, at once in the moments that need everything together (another
        // video begins), and once everything rests.
        let (own, b) = (rss - files, self.budget);
        vm.tight = b != 0 && own + (8 << 10) > b;
        vm.full = b != 0 && own + (24 << 10) > b;
        // (what an app needed to open lies around when it is open, and until somebody touches it for the first time nobody waits for any of that, not even if a sign turns
        // all the time because it waits for its server)
        let watched = vm.ext.fw.pulse.alone(now) && self.shown != 0 && now > self.shown + OPEN;
        let round = if watched && b != 0 && own > b + b / 2 { FAR } else { MS * if b != 0 && own + (4 << 10) > b { 125 } else if own + (12 << 10) > b { 250 } else if own + (20 << 10) > b { 1000 } else if own + (28 << 10) > b { 2500 } else if quiet > 0 { if vm.ext.fw.pulse.hand == 0 { 1500 } else { 3000 } } else if own > b / 2 { 6000 } else if untouched && self.shown != 0 && now > self.shown + WAITS { 3000 } else { 0 } };
        // Somebody reads: the next touch needs all of that again, and he would wait for a thousand pages or two. What an app has at most it has while something moves
        let reads = quiet > 0 && vm.ext.fw.pulse.hand != 0 && now < vm.ext.fw.pulse.hand + READING;
        // A small app does not have so many pages that anybody would wait for them, and somebody who scrolls for a minute never lets four seconds pass: the hands go round,
        // but only for what nobody needed in a whole round, as while something moves
        let small = reads && own < b / 3;
        // At rest once is enough. A clock that moves on or a number that is shown again does not make all of that necessary
        // once more, only real work does.
        let rest = quiet > 0 && self.work > 40 * MS;
        // The pauses in between do not count: what was used after them has to become cold first. What has just come back is let go in the third round.
        if self.work > self.since + 40 * MS { (self.since, self.round) = (self.work, 0); }
        if rest && !reads { self.round += (now - self.step).min(100 * MS); if self.round > (round * 4).clamp(1500 * MS, 10_000 * MS) { (self.work, self.round, self.since) = (0, 0, 0); } }
        // The app comes first: only so much of the time goes into this, a sixteenth as long as there is room, a third when
        // there is none left. At rest nobody waits. What a step took too long the next ones do without.
        let share = if quiet > 0 { 2 } else if own > b { 3 } else if own + (4 << 10) > b { 8 } else { 16 };
        self.credit = (self.credit + ((now - self.step).min(200 * MS) / share) as i64).min(20 * MS as i64);
        self.step = now;
        let many = crate::hands::many();
        if self.burst != 0 { if own < b + b / 4 && !many { self.burst = 0; } } else if b != 0 && (own > b + b / 2 || many && own + (8 << 10) > b) {
            self.burst = now;
            vm.ext.files.fs.cool(now, 0, 0, false, most);
        }
        let burst = self.burst != 0 && now < self.burst + BURST && quiet == 0;
        // while the kernel fills memory for a thread on another hand nobody may lock it
        if round != 0 && !burst && (!reads || small) && (quiet == 0 || rest) && self.credit > 0 && crate::hands::near() {
            vm.cool(now, round, rest && !reads, most);
            let took = vm.host.now() - now;
            self.cold += took;
            vm.ext.fw.held.kept(took, "locking");
            self.credit -= took as i64;
        } else if burst && round != 0 && self.credit > 0 && crate::hands::near() {
            // players that wait do not need their pictures even then
            vm.cool(now, u64::MAX, false, most);
            self.credit -= (vm.host.now() - now) as i64;
        }
        // And what has been packed for long gets smaller still, once there is time. That must not take any from what brings memory back at once, so while
        // something moves it has a share of its own, a thirtieth
        let mut more = u64::MAX;
        if !burst && crate::hands::near() && (quiet > 0 || now > self.squeezed && most >= 3 * MS) {
            let began = vm.host.now();
            more = vm.ext.files.fs.squeeze(if quiet > 0 { 6 * MS } else { most.min(5 * MS) });
            let took = vm.host.now().saturating_sub(began);
            if quiet == 0 { self.squeezed = now + took * 33; vm.ext.fw.held.kept(took, "packing again"); }
        }
        let there = vm.ext.fw.screen.seq != 0;
        // Nobody pushes what moves by itself before the first touch: that does not keep the pages, or an app that shows a sign until its server answers has 20 MB of them
        let opens = untouched && (files > self.files + if there && self.shown == 0 { OPENED } else { OPENS } && (!busy || now > self.last + self.cost * 25)
            || there && files > self.files + LOADS && now > self.last + 1000 * MS);
        if there && self.shown == 0 { self.shown = now; }
        let idle = quiet > 250 * MS && vm.heap.pack == 0 && rss > self.mark + 2048 || quiet > 1000 * MS && files > self.files + RESTS && now > self.last + 5000 * MS;
        // For seconds already the app has needed more than all of it: a phone would tell it to give back what it only keeps
        // to be quicker. Once a minute, because it has to make all of that again, and sooner if it has taken a lot since.
        // Not while somebody scrolls: apps drop the pictures then that are about to be seen. What moves by itself is a reason to wait only while the app opens: in a feed with videos one always plays.
        self.least = self.least.min(own);
        let calm = !busy || watched;
        let again = self.told == 0 || now > self.told + 60_000 * MS || now > self.told + 20_000 * MS && own > self.least + (32 << 10);
        if b == 0 || own < b { self.short = now; } else if calm && again && now > self.short + 3000 * MS {
            (self.told, self.least) = (now, own);
            vm.log(4, "tinydroid", &format!("memory is short, {} MB: the app is asked to let go of what it keeps", own >> 10));
            tell(vm, "Ltinydroid/Am;", "shortage(Ljava/lang/String;)V", "15");
        }
        // Not more than a small part of the time goes into this. What comes between two looks needs some room: on the average
        // it is to be an eighth less than the budget. Above it more of the time is worth it: an app that has just begun touches as much as it can.
        // Something that moves for ever must not keep it all: then it goes now and then, the less often the more of it comes back.
        let slow = busy && vm.ext.fw.pulse.alone(now) && rss > b - b / 8 && now > self.last + (files.saturating_sub(self.files) / 4 * 2000 * 400).max(3000 * MS);
        if rss != 0 && (!busy || slow || opens || self.cost.max(2 * MS) < room / 2 || self.over && now > self.last + (self.cost * 25).clamp(250 * MS, 1000 * MS)) && (idle || opens || rss > b - b / 8 && rss > self.mark + SLACK && now > self.last + self.cost * if rss > b { 8 } else { 25 } || files > self.files + EASY && now > self.last + (self.cost * 200).max(1000 * MS)) {
            if self.going.is_none() { self.going = Some(((idle || now > self.deep + 2000 * MS && !busy) && crate::hands::alone(), files, 0)); }
        }
        // At rest, too, a finger can come at any moment: nobody is to wait for this longer than for the packer
        if let Some((deep, files, before)) = self.going {
            let began = vm.host.now();
            let deep = deep && !busy && crate::hands::alone();
            let all = vm.ext.files.fs.reclaim(deep, most.saturating_sub(began.saturating_sub(now)).clamp(MS, 6 * MS)).2;
            let took = vm.host.now().saturating_sub(began);
            self.ns += took;
            vm.ext.fw.held.kept(took, if all && deep { "giving back empty pages" } else { "giving back pages of files" });
            self.going = Some((deep, files, before + took));
            if all {
                self.going = None;
                if deep { self.deep = now; }
                (self.mark, self.files) = vm.host.resident();
                self.last = now;
                self.count += 1;
                // what is needed again comes back page by page, two microseconds each
                self.cost = before + took + files.saturating_sub(self.files) / 4 * 2000;
            }
        }
        if self.going.is_some() { 40 * MS } else if quiet > 0 && (rss > self.mark + 2048 || vm.heap.total_alloc > self.alloc + (1 << 20)) { 150 * MS } else if rest { 60 * MS } else { u64::MAX }.min(look).min(if quiet > 0 { more.max(20 * MS) } else { u64::MAX })
    }
}

/// Photos whose pixels are gone, for the log
pub fn photos() -> String {
    use crate::gfx::paint::{AGAIN, GONE, KEPT};
    let n = |a: &std::sync::atomic::AtomicUsize| a.load(std::sync::atomic::Ordering::Relaxed);
    if n(&AGAIN[0]) == 0 { return String::new(); }
    format!(" (+{} let go, their files {:.1}; let go {}x, opened again {}x in {} ms, {}x before anybody saw them)", n(&GONE) >> 20, n(&KEPT) as f64 / 1048576., n(&AGAIN[0]), n(&AGAIN[1]), n(&AGAIN[2]) / 1000, n(&AGAIN[3]))
}
/// What the memory is made of, for the log: what is there by place, and what the biggest ones have in them, whether that is packed or not
pub fn made_of(vm: &mut Vm, rss: u64, files: u64, budget: u64) -> String {
    let mb = |n: u64| (n + (1 << 19)) >> 20;
    #[cfg(target_arch = "x86_64")]
    let code = crate::dj::held() + crate::a64::jit::held();
    #[cfg(not(target_arch = "x86_64"))]
    let code = 0;
    let web = crate::fw::web::memory(vm);
    format!("memory {} MB, goal {}, files {} of it: {}, translated code {}. What it has: Java {} (at least {}), photos {}{}, video frames {}, native blocks of the app {}{}",
        mb(rss << 10), mb(budget << 10), mb(files << 10), vm.host.parts(), mb(code as u64), mb(vm.heap.used_bytes() as u64), mb(vm.heap.live_after_full as u64),
        mb(crate::gfx::paint::PIXELS.load(std::sync::atomic::Ordering::Relaxed) as u64), photos(), mb(crate::h264::alive().1 as u64), mb(crate::a64::hle::taken()), if web != 0 { format!(", and a browser with {}", mb(web << 10)) } else { String::new() })
}
fn tell(vm: &mut Vm, class: &'static str, method: &'static str, s: &str) {
    let l = vm.ext.fw.main_looper;
    if l == 0 { return; }
    let r = vm.str_new(s);
    let g = vm.global(r);
    vm.ext.fw.loopers[l as usize].cbs.push_back(crate::fw::os::Cb::Call(g, class, method, vec![]));
    crate::fw::os::wake_looper(vm, l);
}

/// Mobile country codes behind their countries, in one piece: a list of pointers would be written to at every start.
const MCC: &str = "ad213 ae424 af412 ag344 ai365 al276 am283 ao631 ar722 as544 at232 au505 aw363 az400 ba218 bb342 bd470 be206 bf613 bg284 bh426 bi642 bj616 bm350 bn528 bo736 br724 bs364 bt402 bw652 by257 bz702 ca302 cd630 cf623 cg629 ch228 ci612 ck548 cl730 cm624 cn460 co732 cr712 cu368 cv625 cw362 cy280 cz230 de262 dj638 dk238 dm366 do370 dz603 ec740 ee248 eg602 er657 es214 et636 fi244 fj542 fk750 fm550 fo288 fr208 ga628 gb234 gd352 ge282 gf742 gh620 gi266 gl290 gm607 gn611 gp340 gq627 gr202 gt704 gu535 gw632 gy738 hk454 hn708 hr219 ht372 hu216 id510 ie272 il425 in404 iq418 ir432 is274 it222 jm338 jo416 jp440 ke639 kg437 kh456 ki545 km654 kn356 kp467 kr450 kw419 ky346 kz401 la457 lb415 lc358 li295 lk413 lr618 ls651 lt246 lu270 lv247 ly606 ma604 mc212 md259 me297 mg646 mh551 mk294 ml610 mm414 mn428 mo455 mp534 mq340 mr609 ms354 mt278 mu617 mv472 mw650 mx334 my502 mz643 na649 nc546 ne614 ng621 ni710 nl204 no242 np429 nr536 nu555 nz530 om422 pa714 pe716 pf547 pg537 ph515 pk410 pl260 pm308 pr330 ps425 pt268 pw552 py744 qa427 re647 ro226 rs220 ru250 rw635 sa420 sb540 sc633 sd634 se240 sg525 sh658 si293 sk231 sl619 sm292 sn608 so637 sr746 ss659 st626 sv706 sx362 sy417 sz653 tc376 td622 tg615 th520 tj436 tk554 tl514 tm438 tn605 to539 tr286 tt374 tv553 tw466 tz640 ua255 ug641 us310 uy748 uz434 va225 vc360 ve734 vg348 vi332 vn452 vu541 wf543 ws549 xk221 ye421 yt647 za655 zm645 zw648";

/// What the runtime wants from its surroundings.
#[derive(Debug, Clone, PartialEq)]
pub enum Event { Home, Open(String), Keyboard(bool), Drawn(String), Idle(String), Crash(String), Other(String) }

/// All threads take turns, so whatever does not give its turn back stops everything. Whoever reads the log wants to know what it was.
fn stalled(vm: &mut Vm, ms: u64) {
    let m = vm.cm;
    let what = if m != 0 && m < vm.methods.len() { let c = vm.mth(m).class; format!("{}.{}", vm.cls(c).name(), String::from_utf8_lossy(vm.mname(m))) } else { "?".into() };
    vm.log(5, "tinydroid", &format!("stood still for {ms} ms, the last native call was {what}"));
}
/// An input that the app has not taken for so long: a phone says that it does not answer.
const MUTE: u64 = 5000 * MS;
impl Machine {
    /// Does the app still take what its user does? The device goes on when its main thread waits for something that never comes, and nobody else would notice. The
    /// log hears who has what it waits for; after twice the time the host may ask whether the app should end, and it hears when that is over. Returns when to look again.
    fn listens(&mut self, now: u64) -> u64 {
        let l = self.vm.ext.fw.main_looper as usize;
        let Some(q) = self.vm.ext.fw.loopers.get(l).map(|l| &l.cbs) else { return u64::MAX };
        if q.is_empty() && self.keep.mute == 0 { return u64::MAX; }
        if now < self.keep.heard + 500 * MS { return 500 * MS; }
        self.keep.heard = now;
        let old = q.iter().find_map(|c| match c { Cb::Input(_, e) => Some(now.saturating_sub(e.time as u64)), _ => None }).unwrap_or(0);
        let k = (old / MUTE).min(2) as u8;
        let was = std::mem::replace(&mut self.keep.mute, k);
        if was == 0 && k != 0 {
            let vm = &mut self.vm;
            let (v, round) = vm.chain();
            let mut s = format!("the app does not answer: an input waits for {} ms{}", old / MS, if round { ", and its threads wait for each other" } else { "" });
            for t in v.iter().filter_map(|i| vm.threads[*i as usize].as_ref()) {
                s.push_str(&format!("\n\"{}\" {:?}", t.name, t.wait));
                // what runs on another processor changes meanwhile
                if !t.out && t.on == 0 { for (m, pc) in vm.frames(t).iter().take(12) { s.push_str("\n    at "); s.push_str(&vm.frame_line(*m, *pc)); } }
            }
            for l in s.lines() { vm.log(5, "tinydroid", l); }
        }
        if (was == 2) != (k == 2) { self.vm.ext.fw.cmds.push(format!("mute {}", k / 2)); }
        500 * MS
    }
    /// For tests: from now on the main thread waits for something that never comes.
    pub fn hush(&mut self) { let t = self.vm.thread(self.vm.main_tid); t.wait = Wait::Never; t.wake_at = u64::MAX; }
    /// `boot` holds the boot class path (name, dex bytes) in order.
    pub fn new(host: Box<dyn Host>, fs: Box<dyn crate::vfs::Fs>, boot: &[(String, &'static [u8])], c: &Config) -> Result<Machine, String> {
        let only = Only::new()?;
        let mut vm = Vm::new(host);
        if std::env::var("TINYDROID_PHOTOS").is_ok_and(|v| v == "0") { crate::gfx::paint::EAGER.store(true, std::sync::atomic::Ordering::Relaxed); }
        let fs = crate::vfs::Named::new(fs);
        vm.ext.files.watch = fs.watch.clone();
        vm.ext.files.fs = Box::new(fs);
        vm.ext.boot_jars = boot.iter().map(|b| b.0.clone()).collect();
        for (n, d) in boot { vm.add_dex(d, n, 0); }
        if let Some(d) = crate::natives::bundle::icu(&mut vm) { crate::uchar::open(d); }
        vm.ext.fw.screen.set(c.w, c.h, c.dpi, if c.rgb565 { crate::gfx::paint::Fmt::Rgb565 } else { crate::gfx::paint::Fmt::Rgba });
        vm.ext.fw.ram_mb = c.ram_mb;
        vm.ext.fw.cache_dir = c.cache.clone();
        vm.ext.app_uid = 10085;
        let locales = crate::natives::world::spoken(crate::natives::bundle::data(&mut vm), &c.locale);
        if locales != c.locale { vm.log(5, "tinydroid", &format!("this image only knows English and Indonesian: {} becomes {locales} (docs/building.md)", c.locale)); }
        crate::lang::speak(&locales);
        let locale = locales.split(',').next().unwrap_or("");
        let region = crate::natives::world::Tag::parse(locale).region;
        let zone = crate::zone::name(&mut vm, &c.tz, &region);
        for (k, v) in [
            ("ro.build.version.sdk", "30"), ("ro.build.version.release", "11"), ("ro.build.version.release_or_codename", "11"), ("ro.build.version.codename", "REL"), ("ro.build.version.all_codenames", "REL"), ("ro.build.version.incremental", "1"), ("ro.build.version.security_patch", "2021-10-01"), ("ro.build.version.preview_sdk", "0"), ("ro.build.version.min_supported_target_sdk", "23"),
            ("ro.product.first_api_level", "30"), ("ro.build.id", "TINYDROID"), ("ro.build.display.id", "Tinydroid"), ("ro.build.type", "user"), ("ro.build.tags", "release-keys"), ("ro.build.user", "tinydroid"), ("ro.build.host", "tinydroid"), ("ro.build.date.utc", "1633046400"), ("ro.build.fingerprint", "tinydroid/tinydroid/tinydroid:11/TINYDROID/1:user/release-keys"),
            ("ro.product.brand", "ProtOS"), ("ro.product.manufacturer", "ProtOS"), ("ro.product.model", "ProtOS"), ("ro.product.name", "tinydroid"), ("ro.product.device", "tinydroid"), ("ro.product.board", "tinydroid"), ("ro.board.platform", "tinydroid"), ("ro.hardware", "tinydroid"), ("ro.bootloader", "none"), ("ro.serialno", "unknown"),
            ("tinydroid.net", if c.net { "true" } else { "false" }), ("ro.product.cpu.abi", "arm64-v8a"), ("ro.product.cpu.abilist", "arm64-v8a"), ("ro.product.cpu.abilist64", "arm64-v8a"), ("ro.product.cpu.abilist32", ""), ("ro.config.low_ram", "true"), ("ro.debuggable", "0"), ("ro.secure", "1"), ("ro.opengles.version", "196608"), ("ro.zygote", "none"),
            /* what an installer writes goes straight into the file */ ("fw.revocable_fd", "true"), ("dalvik.vm.heapsize", "64m"), ("dalvik.vm.heapgrowthlimit", "64m"), ("persist.sys.timezone", &zone), ("persist.sys.locale", locale), ("tinydroid.locales", &locales), ("tinydroid.hours", match c.hours { Some(true) => "24", Some(false) => "12", None => "" }), ("ro.product.locale", locale), ("sys.boot_completed", "1"), ("dev.bootcomplete", "1"), ("init.svc.bootanim", "stopped"), ("debug.force_rtl", "false"), ("persist.debug.new_insets", "2"), ("persist.sys.strictmode.disable", "true"), ("debug.hwui.render_dirty_regions", "true"),
        ] { crate::fw::os::set_prop(&mut vm, k, v); }
        for (k, v) in [("ro.sf.lcd_density", c.dpi.to_string()), ("qemu.sf.lcd_density", c.dpi.to_string())] { crate::fw::os::set_prop(&mut vm, k, &v); }
        if let Some(mcc) = MCC.split(' ').find(|m| m[..2] == c.sim).map(|m| &m[2..]) {
            // a card of no operator in particular: apps look at the country to tell where they are
            let n = format!("{mcc}99");
            for (k, v) in [("gsm.sim.state", "READY"), ("gsm.sim.operator.iso-country", &c.sim), ("gsm.operator.iso-country", &c.sim), ("gsm.sim.operator.numeric", &n), ("gsm.operator.numeric", &n), ("gsm.sim.operator.alpha", "Tinydroid"), ("gsm.operator.alpha", "Tinydroid")] { crate::fw::os::set_prop(&mut vm, k, v); }
        }
        for (k, v) in &c.props { if k == "tinydroid.zone" { let z = crate::zone::name(&mut vm, v, &region); crate::fw::os::set_prop(&mut vm, k, &z); } else { crate::fw::os::set_prop(&mut vm, k, v); } }
        vm.start()?;
        vm.start_daemons()?;
        Ok(Machine { vm, down: 0, went: 0, pull: false, keep: Keeper { budget: c.budget_mb as u64 * 1024, ..Default::default() }, _only: only })
    }
    /// Boot into an app (guest path of its APK) or the home screen ("").
    pub fn open(&mut self, apk: &str) -> Result<(), String> {
        let vm = &mut self.vm;
        let c = vm.boot("Ltinydroid/Boot;");
        vm.init_class(c)?;
        let m = vm.method(c, "main", "(Ljava/lang/String;)V");
        let s = vm.str_new(apk);
        let t = vm.thread(vm.main_tid);
        t.host = false;
        t.dead = false;
        t.wait = Wait::None;
        // what the activity manager gives the app in front
        t.nice = -10;
        crate::interp::push_call(vm, t, m, &[s], FK_BASE);
        Ok(())
    }
    /// Let the device run for up to `ns`. Returns nanoseconds until it needs to
    /// run again (0: right away, u64::MAX: nothing planned).
    pub fn step(&mut self, ns: u64) -> u64 {
        if self.vm.ext.fw.ledger.on { let t = self.vm.host.now(); self.vm.ext.fw.ledger.rest(t.saturating_sub(self.keep.out)); }
        let d = self.step_(ns);
        if self.vm.ext.fw.ledger.on { self.keep.out = self.vm.host.now(); }
        d
    }
    fn step_(&mut self, ns: u64) -> u64 {
        crate::fw::sysui::tick(&mut self.vm);
        let s = &self.vm.ext.fw.screen;
        if s.seq == 0 && s.empty != 0 && self.vm.host.now() > s.empty { crate::fw::view::rt_schedule(&mut self.vm); }
        if self.vm.ext.fw.screen.held && self.vm.host.ready() { self.vm.ext.fw.screen.held = false; crate::fw::view::rt_schedule(&mut self.vm); }
        if std::mem::take(&mut self.vm.ext.fw.trim) && !self.vm.ext.fw.game { self.vm.trim_memory(); }
        crate::fw::web::tick(&mut self.vm);
        let t = self.vm.host.now();
        if crate::hands::near() { self.vm.ext.files.fs.go_on(t); }
        let r = self.vm.run(ns);
        let ran = self.vm.host.now() - t;
        if ran > 400 * MS && self.keep.stalls < 40 { self.keep.stalls += 1; stalled(&mut self.vm, ran / MS); }
        let t = t + ran;
        // Windows takes its time to put a journal on the disk: that can wait for a pause, but not for long
        if t >= self.keep.owed || !self.vm.ext.fw.pulse.busy(t) || self.vm.pause(t) > 4 * MS { self.vm.ext.files.fs.turn(t); self.keep.owed = t + 100 * MS; }
        if self.vm.ext.files.watch.eager.get() && self.vm.ext.files.watch.rings(t) { self.tell("Ltinydroid/Media;", "stirred(Ljava/lang/String;)V", ""); }
        let jobs = crate::adb::exec::tick(self);
        let sound = crate::fw::audio::tick(&mut self.vm);
        let now = self.vm.host.now();
        let calm = if r.is_some() { self.vm.calm } else { 0 };
        let again = self.keep.run(&mut self.vm, now, calm, ran).min(self.listens(now));
        if std::mem::take(&mut self.vm.more) { return 0; }
        // work in a pause delays no picture
        if calm > now + 40 * MS && self.vm.ext.fw.pulse.cost.is_some() { let t = self.vm.host.spent(); self.vm.ext.fw.pulse.cost.as_mut().unwrap().last = t; }
        // what the engine for web pages has said meanwhile: the bell for it may have been heard already
        if self.vm.ext.fw.web.on && crate::fw::web::tick(&mut self.vm) { return 0; }
        crate::fw::ledger::tick(&mut self.vm, now);
        let rest = crate::fw::view::part_ways(&mut self.vm, now);
        let d = match r { None => return 0, Some(u64::MAX) => u64::MAX, Some(t) => t.saturating_sub(now) };
        if d > 3 * MS && again > 0 && jobs > 0 { crate::near::step(&mut self.vm, now); }
        // a pause: Java that will be needed is translated, for a small part of it
        #[cfg(target_arch = "x86_64")]
        let d = if d > 3 * MS && again > 0 && jobs > 0 { let t = self.vm.host.spent(); let more = crate::dj::ahead(&mut self.vm, d); if std::mem::take(&mut self.vm.dj.warm.slept) { self.keep.work += 50 * MS; } if let Some(c) = &mut self.vm.ext.fw.pulse.cost { c.last += self.vm.host.spent() - t; } d.min(more) } else { d };
        let d = if d > 3 * MS && again > 0 && jobs > 0 { let t = self.vm.host.spent(); let more = crate::facts::step(&mut self.vm, now, d); if let Some(c) = &mut self.vm.ext.fw.pulse.cost { c.last += self.vm.host.spent() - t; } d.min(more) } else { d };
        (if self.vm.ext.fw.ui.bar != 0 || self.vm.ext.fw.ui.meter { d.min(1_000_000_000) } else { d }).min(again).min(sound).min(jobs).min(self.vm.ext.files.fs.soon()).min(self.vm.ext.files.watch.next(now)).min(rest)
    }
    /// Times memory was given back, and what that cost.
    /// Time spent on finding and packing unused memory, in ns
    pub fn cooled(&self) -> u64 { self.keep.cold }
    pub fn kept(&mut self) -> (u32, u64, u64) { (self.keep.count, self.keep.ns, std::mem::take(&mut self.keep.peak)) }
    /// Nobody has touched anything for a second? Then the first picture needs a lot of what is packed.
    fn wake(&mut self, now: u64) { if now > self.vm.ext.fw.pulse.hand + 1000 * MS && crate::hands::near() { self.vm.ext.files.fs.wake(now); } }
    /// 0 down, 1 up, 2 move, 3 cancel. The hands of a person: those of a program are in robot.rs
    pub fn touch(&mut self, action: i32, x: f32, y: f32) {
        let now = self.vm.host.now();
        if action == 0 { self.wake(now); }
        self.vm.ext.fw.pulse.hand = now;
        // a finger on the status bar pulls down what is there, if there is something; the app hears nothing of it
        if action == 0 { let u = &self.vm.ext.fw.ui; self.pull = u.bar != 0 && u.notes > 0 && y < crate::fw::sysui::bar_h(&self.vm) as f32; }
        if self.pull { if action == 1 { self.tell("Ltinydroid/Notes;", "open(Ljava/lang/String;)V", ""); } return; }
        if let Some(c) = &mut self.vm.ext.fw.pulse.cost { if c.touch == 0 { c.touch = now; } }
        let ms = (now / 1_000_000) as i64;
        if action == 0 { self.down = ms; }
        // a screen of glass goes on saying where a finger is that rests, a mouse is silent: without a word the app would think that it is still under way
        if action == 1 && self.went != 0 && ms >= self.went + 40 { crate::fw::input::inject(&mut self.vm, InputEv { action: 2, x, y, down: self.down, time: now as i64, key: 0, meta: 0 }); }
        self.went = if action == 2 { ms } else { 0 };
        crate::fw::input::inject(&mut self.vm, InputEv { action, x, y, down: self.down, time: now as i64, key: 0, meta: 0 });
    }
    /// The wheel of a mouse was turned over this point, or two fingers moved on a touchpad: go on by so much. `notch`: it comes in big steps.
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, notch: bool) {
        let now = self.vm.host.now();
        self.wake(now);
        self.vm.ext.fw.pulse.hand = now;
        if [x, y, dx, dy].iter().all(|v| v.is_finite()) { self.tell("Ltinydroid/Wm;", "wheel(Ljava/lang/String;)V", &format!("{x} {y} {dx} {dy} {}", notch as u8)); }
    }
    pub fn key(&mut self, action: i32, code: i32, meta: i32) {
        let now = self.vm.host.now() as i64;
        crate::fw::input::inject(&mut self.vm, InputEv { action, x: 0., y: 0., down: now / 1_000_000, time: now, key: code, meta });
    }
    pub fn text(&mut self, s: &str) {
        let l = self.vm.ext.fw.main_looper;
        if l == 0 { return; }
        let r = self.vm.str_new(s);
        let g = self.vm.global(r);
        self.vm.ext.fw.loopers[l as usize].cbs.push_back(crate::fw::os::Cb::Call(g, "Ltinydroid/Wm;", "type(Ljava/lang/String;)V", vec![]));
        crate::fw::os::wake_looper(&mut self.vm, l);
    }
    /// Text that an input method is still working on; what `text` brings then takes its place. "": there is nothing any more
    pub fn compose(&mut self, s: &str) { self.tell("Ltinydroid/Wm;", "compose(Ljava/lang/String;)V", s) }
    /// How many pictures a second there can be; 0: up to 60, as usual. The device remembers it.
    pub fn fps(&mut self, n: u32) {
        let l = self.vm.ext.fw.main_looper;
        if l == 0 { return; }
        let r = self.vm.str_new(&n.to_string());
        let g = self.vm.global(r);
        self.vm.ext.fw.loopers[l as usize].cbs.push_back(crate::fw::os::Cb::Call(g, "Ltinydroid/Setelan;", "fps(Ljava/lang/String;)V", vec![]));
        crate::fw::os::wake_looper(&mut self.vm, l);
    }
    /// Calls a static method with one string on the main thread, for tools.
    pub fn tell(&mut self, class: &'static str, method: &'static str, s: &str) { tell(&mut self.vm, class, method, s) }
    /// Width and height of the screen as the device is held now
    pub fn size(&self) -> (i32, i32) { let s = &self.vm.ext.fw.screen; (s.w, s.h) }
    /// Hold the device another way: 0 to 3 quarters of a turn; "" for the other one of upright and lying. It counts for apps that do not ask for
    /// one of them.
    pub fn turn(&mut self, how: &str) { self.tell("Ltinydroid/Wm;", "user(Ljava/lang/String;)V", how) }
    /// The window of the device has another size: width, height, dots per inch. (ProtOS)
    pub fn resize(&mut self, w: i32, h: i32, dpi: i32) { self.tell("Ltinydroid/Wm;", "resized(Ljava/lang/String;)V", &format!("{w} {h} {dpi}")) }
    /// Who draws OpenGL from the next app on: "gpu", "cpu", or "auto" as it fits
    pub fn gl(&mut self, how: &str) { self.tell("Ltinydroid/Setelan;", "gl(Ljava/lang/String;)V", how) }
    /// May native code use several processors, from the next app on: "auto", or "1" for one only
    pub fn cores(&mut self, how: &str) { self.tell("Ltinydroid/Setelan;", "many(Ljava/lang/String;)V", how) }
    /// When web pages may start the browser of this computer: "auto", "always" or "off"
    pub fn web(&mut self, how: &str) { self.tell("Ltinydroid/Setelan;", "web(Ljava/lang/String;)V", how) }
    /// Mode for games: "on", "off", or "auto" as the app is
    pub fn game(&mut self, how: &str) { self.tell("Ltinydroid/Setelan;", "game(Ljava/lang/String;)V", how) }
    /// Somebody has to see this part of the screen again.
    pub fn expose(&mut self, r: IRect) { let s = &mut self.vm.ext.fw.screen; s.damage = s.damage.union(&r.sect(&IRect::new(0, 0, s.w, s.h))); crate::fw::view::rt_schedule(&mut self.vm); }
    /// All pixels of the screen as 0xAABBGGRR. Asks for them the first time; they come with the next picture.
    pub fn grab(&mut self) -> Option<Vec<u32>> { crate::fw::view::grab(&mut self.vm) }
    pub fn events(&mut self) -> Vec<Event> {
        if self.vm.ext.fw.cmds.iter().any(|c| c.starts_with("crash")) { for l in self.vm.ext.files.trail.take() { self.vm.log(6, "before", &l); } }
        std::mem::take(&mut self.vm.ext.fw.cmds).into_iter().map(|c| {
            let (k, v) = c.split_once(' ').unwrap_or((&c, ""));
            match k { "home" => Event::Home, "open" => Event::Open(v.into()), "ime" => Event::Keyboard(v == "1"), "drawn" => Event::Drawn(v.into()), "idle" => Event::Idle(v.into()), "crash" => Event::Crash(v.into()), _ => Event::Other(c.clone()) }
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn languages_of_a_computer() {
        let l = |s: &[&str], c: &str| languages(&s.iter().map(|s| s.to_string()).collect::<Vec<_>>(), c);
        assert_eq!(l(&["de-DE"], "de-AT"), "de-AT,de-AT");
        assert_eq!(l(&["en-US", "fr-FR"], "id-ID"), "en-ID,fr-FR,id-ID");
        assert_eq!(l(&["zh-CN"], "zh-TW"), "zh-Hans-TW,zh-TW");
        assert_eq!(l(&["sr-Latn-RS"], "de-DE_phoneb"), "sr-Latn-DE,de-DE");
        assert_eq!((l(&["C"], "C"), l(&["qps-ploc", "tr-TR"], "")), (String::new(), "tr-TR".into()));
        let mut c = Config::default();
        c.here("de-AT,de-AT".into(), "+60".into(), None, "fps=30\nzone=Asia/Tokyo\n");
        assert_eq!((c.locale.as_str(), c.tz.as_str()), ("de-AT", "Asia/Tokyo"));
    }
}
