//! Somebody who does not know the app and does anything: what ends an app or stops it is found that way without a script for it. The same number does the same.
use tinydroid_core::machine::Machine;
use std::cell::RefCell;

/// Each part is a command of its own, so that the rest goes on in the next process when this app opens another one.
const PART: u32 = 10;
pub fn parts(c: String) -> Vec<String> {
    let w: Vec<&str> = c.split_whitespace().collect();
    let n = |i: usize| w.get(i).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let many = n(1);
    if w[0] != "jelajah" || many <= PART { return vec![c]; }
    (0..many.div_ceil(PART)).map(|k| format!("jelajah {} {} {}", PART.min(many - k * PART), n(2).wrapping_mul(1000).wrapping_add(k), w[3.min(w.len())..].join(" "))).collect()
}
/// The hands of a program: core/src/robot.rs
fn touch(m: &mut Machine, a: i32, x: f32, y: f32) { if let Ok(mut r) = m.robot() { r.touch(a, x, y); } }
fn key(m: &mut Machine, a: i32, c: i32) { if let Ok(mut r) = m.robot() { r.key(a, c); } }
/// Nothing that could be the name, the address or the number of somebody: it may be sent to a server.
const WORDS: [&str; 8] = ["qzxvkwj", "q", "Good morning, how are you?", "qzx 123", "000", "qzxvkwj@example.com", "\u{1f600} \u{2764}\u{fe0f}", "x  y\tz"];
/// `w`: how many, which number, and the app that it is about (it opens again if another one is in front). Anything behind that: without words, for apps in which
/// they could log somebody in or send something.
pub fn roam(m: &mut Machine, w: &[&str], spots: &RefCell<String>, run: &mut dyn FnMut(&mut Machine, u64, bool)) {
    let n = |i: usize| w.get(i).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let mut x = (n(1) + 1).wrapping_mul(0x9e37_79b9) | 1;
    let mut any = move |k: u32| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; (x >> 4) % k.max(1) };
    let t0 = std::time::Instant::now();
    for _ in 0..n(0) {
        spots.borrow_mut().clear();
        if let Ok(mut r) = m.robot() { r.tell("Ltinydroid/Look;", "spots(Ljava/lang/String;)V", w.get(2).copied().unwrap_or("")); }
        for _ in 0..40 { run(m, 25, false); if !spots.borrow().is_empty() || m.vm.exit_code.is_some() { break; } }
        if m.vm.exit_code.is_some() { return; }
        // (x, y, one can write there)
        let list: Vec<(f32, f32, bool)> = spots.borrow().split_whitespace().skip(2).filter_map(|s| { let (a, b) = s.split_once(',')?; Some((a.parse().ok()?, b.trim_end_matches('e').parse().ok()?, b.ends_with('e'))) }).collect();
        let (sw, sh) = (m.vm.ext.fw.screen.w as f32, m.vm.ext.fw.screen.h as f32);
        let mut at = |any: &mut dyn FnMut(u32) -> u32| if list.is_empty() || any(5) == 0 { (any(sw as u32) as f32, any(sh as u32) as f32, false) } else { list[any(list.len() as u32) as usize] };
        let what = match any(100) { 86..=92 if w.len() > 3 => 0, k => k };
        let say = |s: String| println!("{:7.3} jelajah {}: {s}", t0.elapsed().as_secs_f64(), w.get(1).copied().unwrap_or(""));
        match what {
            0..=49 => { let p = at(&mut any); say(format!("tap {} {}", p.0, p.1)); touch(m, 0, p.0, p.1); run(m, 20 + any(80) as u64, false); touch(m, 1, p.0, p.1); }
            50..=53 => { let p = at(&mut any); say(format!("press {} {}", p.0, p.1)); touch(m, 0, p.0, p.1); run(m, 700, false); touch(m, 1, p.0, p.1); }
            54..=85 => {
                let (x0, y0) = (sw * (10 + any(80)) as f32 / 100., sh * (15 + any(70)) as f32 / 100.);
                let far = (30 + any(50)) as f32 / 100.;
                let (dx, dy) = match any(10) { 0..=5 => (0., -far * sh), 6 | 7 => (0., far * sh), 8 => (-far * sw, 0.), _ => (far * sw, 0.) };
                let steps = 4 + any(24);
                say(format!("swipe {x0:.0} {y0:.0} {:.0} {:.0} {}", x0 + dx, y0 + dy, steps * 16));
                touch(m, 0, x0, y0);
                for k in 1..=steps { run(m, 16, false); let t = k as f32 / steps as f32; touch(m, 2, (x0 + dx * t).clamp(0., sw - 1.), (y0 + dy * t).clamp(0., sh - 1.)); }
                touch(m, 1, (x0 + dx).clamp(0., sw - 1.), (y0 + dy).clamp(0., sh - 1.));
            }
            86..=92 => {
                if let Some(p) = list.iter().find(|p| p.2) { touch(m, 0, p.0, p.1); run(m, 50, false); touch(m, 1, p.0, p.1); run(m, 200, false); }
                let s = WORDS[any(WORDS.len() as u32) as usize];
                say(format!("text {s}"));
                if let Ok(mut r) = m.robot() { r.text(s); }
                if any(3) == 0 { run(m, 100, false); key(m, 0, 66); key(m, 1, 66); }
            }
            93..=98 => { say("key 4".into()); key(m, 0, 4); key(m, 1, 4); }
            _ => { let k = any(2); say(format!("rotate {k}")); m.turn(if k == 0 { "0" } else { "1" }); }
        }
        run(m, [30, 60, 120, 300, 300, 1200][any(6) as usize], false);
        if m.vm.exit_code.is_some() { return; }
    }
}
/// What the app shows at its top: below the bar with the clock, as high as the title of a page. What it takes to look is not the app's work.
fn top(m: &mut Machine, run: &mut dyn FnMut(&mut Machine, u64, bool)) -> Vec<u32> {
    let t = crate::os::spent();
    let end = std::time::Instant::now() + std::time::Duration::from_millis(300);
    let p = loop { let p = m.grab(); if p.is_some() || std::time::Instant::now() > end { break p; } run(m, 1, false); };
    let (w, h) = (m.vm.ext.fw.screen.w as usize, m.vm.ext.fw.screen.h as usize);
    if let Some(c) = &mut m.vm.ext.fw.pulse.cost { c.last += crate::os::spent() - t; }
    p.map(|p| p[w * (h / 24)..w * (h / 9)].to_vec()).unwrap_or_default()
}
/// Does the app show something else at its top now? A script that taps on whatever a feed has there knows by this whether "back" would leave the app: a photo
/// may have gone already because somebody swiped over it.
pub fn other(m: &mut Machine, was: &[u32], run: &mut dyn FnMut(&mut Machine, u64, bool)) -> bool { let now = top(m, run); was.iter().zip(&now).filter(|(a, b)| a != b).count() * 12 > was.len() }
/// Taps there. If something opens: what was at the top before that.
pub fn open(m: &mut Machine, x: f32, y: f32, run: &mut dyn FnMut(&mut Machine, u64, bool)) -> Option<Vec<u32>> {
    // (what was thrown may still move)
    let mut was = top(m, run);
    for _ in 0..12 { run(m, 200, false); let t = top(m, run); if std::mem::replace(&mut was, t) == was { break; } }
    touch(m, 0, x, y);
    run(m, 60, false);
    touch(m, 1, x, y);
    run(m, 1500, false);
    if m.vm.exit_code.is_some() { return None; }
    let new = other(m, &was, run);
    println!("open {x:.0} {y:.0}: {}", if new { "something else" } else { "nothing" });
    if new { Some(was) } else { None }
}
