// Some texts follow Android (Apache-2.0), see NOTICE
//! The programs that only Android has. What the services know is answered by java/tinydroid/Adb.java.
use super::cmds::{dir, mkdirs, opts, stat, zone, Re, W};
use super::log::Line;
use super::sh::{Fds, Io, Sh};
use super::*;
use crate::zone::date;

const PID: u32 = 4321;
fn pkg(cx: &Cx) -> String { cx.vm().ext.fw.pkg.clone() }
fn kb(n: u64) -> String { let t = n.to_string(); let mut o = String::new(); for (i, c) in t.chars().enumerate() { if i > 0 && (t.len() - i) % 3 == 0 { o.push(','); } o.push(c); } o }

pub async fn run(sh: &mut Sh, a: &[String], name: &str, fd: &Fds) -> Option<i32> {
    let cx = sh.cx.clone();
    let cx = &cx;
    let say = async |s: String| { fd.o.write(cx, s.as_bytes()).await; 0 };
    let err = async |s: String| { fd.e.write(cx, s.as_bytes()).await; 1 };
    // what Java answers
    let ask = async |a: &[String]| -> i32 { let (c, o, e) = cx.java(a).await; if !o.is_empty() { fd.o.write(cx, o.as_bytes()).await; } if !e.is_empty() { fd.e.write(cx, e.as_bytes()).await; } c };
    let arg = |i: usize| a.get(i).map_or("", |x| x.as_str());
    Some(match name {
        "getprop" => {
            if arg(1).is_empty() || arg(1) == "-T" { let mut v = cx.vm().props.clone(); v.sort(); let mut w = W::new(cx, &fd.o); for (k, x) in v { w.put(format!("[{k}]: [{x}]\n")).await; } w.end().await; return Some(0); }
            let v = cx.vm().props.iter().find(|p| p.0 == arg(1)).map(|p| p.1.clone()).filter(|v| !v.is_empty());
            say(v.unwrap_or(arg(2).into()) + "\n").await
        }
        "setprop" => {
            let (k, v) = (arg(1), arg(2));
            if a.len() < 3 { return Some(err("usage: setprop NAME VALUE\n".into()).await); }
            if let Some(c) = k.chars().find(|c| !c.is_ascii_alphanumeric() && !":@_.-".contains(*c)) { return Some(err(format!("setprop: invalid character '{c}' in name '{k}'\n")).await); }
            // (what this user may set on a phone)
            if !["debug.", "log.", "persist.log.", "persist.debug."].iter().any(|p| k.starts_with(p)) { return Some(err(format!("setprop: failed to set property '{k}' to '{v}'\n")).await); }
            cx.system(|vm| { crate::fw::os::set_prop(vm, k, v); crate::fw::os::keep_prop(vm, k, v); });
            0
        }
        "ps" => {
            let threads = a[1..].iter().any(|x| x.starts_with('-') && x.contains('T'));
            let only = a.iter().position(|x| x == "-p").and_then(|i| a.get(i + 1)).map_or(true, |p| p == "4321" || p == "1");
            let (rss, all) = (cx.vm().host.resident().0, pkg(cx));
            let own = a.iter().position(|x| x == "-o").and_then(|i| a.get(i + 1)).cloned();
            let mut rows = vec![];
            if threads { for t in cx.vm().threads.iter().flatten() { let tid = if t.id == cx.vm().main_tid { PID } else { t.id }; rows.push((tid, t.name.clone())); } } else { rows.push((PID, all.clone())); }
            let mut w = W::new(cx, &fd.o);
            if let Some(f) = own {
                let f: Vec<&str> = f.split(',').collect();
                w.put(f.iter().map(|x| x.split('=').next().unwrap().to_uppercase()).collect::<Vec<_>>().join(" ") + "\n").await;
                for (t, n) in rows { let v: Vec<String> = f.iter().map(|k| match k.to_lowercase().split('=').next().unwrap() { "pid" => PID.to_string(), "tid" => t.to_string(), "ppid" => "1".into(), "user" | "uid" => "u0_a85".into(), "rss" => rss.to_string(), "vsz" => (rss * 4).to_string(), "name" | "args" | "cmdline" if !threads => all.clone(), "cmd" | "comm" | "name" => n.clone(), "s" | "stat" => "S".into(), _ => "-".into() }).collect(); w.put(v.join(" ") + "\n").await; }
                w.end().await;
                return Some(0);
            }
            w.put(if threads { "USER           PID   TID  PPID     VSZ    RSS WCHAN            ADDR S CMD\n" } else { "USER           PID  PPID     VSZ    RSS WCHAN            ADDR S NAME\n" }).await;
            if only { for (t, n) in rows { w.put(if threads { format!("{:<12} {PID:>5} {t:>5} {:>5} {:>7} {rss:>6} {:<16} {:>4} S {n}\n", "u0_a85", 1, rss * 4, "0", 0) } else { format!("{:<12} {t:>5} {:>5} {:>7} {rss:>6} {:<16} {:>4} S {n}\n", "u0_a85", 1, rss * 4, "0", 0) }).await; } }
            w.end().await;
            0
        }
        "pidof" | "pgrep" => { let n = pkg(cx); if a[1..].iter().any(|x| *x == n || name == "pgrep" && !x.starts_with('-') && n.contains(x.as_str())) { say(format!("{PID}\n")).await } else { 1 } }
        "kill" | "killall" | "pkill" => {
            let n = pkg(cx);
            let (o, r) = opts(a, "s");
            if o.iter().any(|x| x.0 == 'l') { return Some(say("HUP INT QUIT ILL TRAP ABRT BUS FPE KILL USR1 SEGV USR2 PIPE ALRM TERM\n".into()).await); }
            let mut c = 0;
            for x in r.iter().filter(|x| !x.starts_with('-')) {
                if !(*x == n || x == "4321" || name == "pkill" && n.contains(x.as_str())) { c = err(format!("{name}: {x}: No such process\n")).await; continue; }
                if o.iter().any(|x| x.0 == '0') || a.iter().any(|x| x == "-0") { continue; }
                if a.iter().any(|x| matches!(x.as_str(), "-3" | "-QUIT" | "-SIGQUIT")) { let t = cx.vm().dump_threads(); cx.vm().log(4, "art", &t); continue; }
                // the process ends, the device goes on with the home screen
                cx.vm().ext.fw.cmds.push("home".into());
            }
            c
        }
        "top" => {
            let n = a.iter().position(|x| x == "-n").and_then(|i| a.get(i + 1)).and_then(|x| x.parse::<u32>().ok()).unwrap_or(if fd.o.tty() { u32::MAX } else { 1 });
            let every = a.iter().position(|x| x == "-d").and_then(|i| a.get(i + 1)).and_then(|x| x.parse::<f64>().ok()).unwrap_or(1.);
            let look = || -> Vec<(u32, String, u64)> { cx.vm().threads.iter().flatten().map(|t| (t.id, t.name.clone(), t.ns)).collect() };
            for i in 0..n {
                let (b, t) = (look(), cx.vm().host.now());
                cx.sleep((every * 1e9) as u64).await;
                if cx.leaving() { break; }
                let d = (cx.vm().host.now() - t).max(1) as f64;
                let mut v: Vec<(u32, String, f64)> = look().into_iter().map(|(i, n, t)| { let o = b.iter().find(|x| x.0 == i).map_or(0, |x| x.2); (i, n, t.saturating_sub(o) as f64 * 100. / d) }).collect();
                v.sort_by(|x, y| y.2.total_cmp(&x.2));
                let rss = cx.vm().host.resident().0;
                let all: f64 = v.iter().map(|x| x.2).sum();
                let mut s = format!("{}Threads: {} total\n  Mem: {}K total, {rss}K used by Tinydroid\n{all:.0}%cpu\n  TID USER        S[%CPU] THREAD           PROCESS\n", if fd.o.tty() && i > 0 { "\x1b[H\x1b[J" } else { "" }, v.len(), cx.vm().ext.fw.ram_mb as u64 * 1024);
                for (i, n, c) in v.iter().take(20) { s.push_str(&format!("{:>5} u0_a85      S {c:>5.1} {n:<16.16} {}\n", if *i == cx.vm().main_tid { PID } else { *i }, pkg(cx))); }
                if !fd.o.write(cx, s.as_bytes()).await { break; }
            }
            0
        }
        "free" => { let (all, used) = (cx.vm().ext.fw.ram_mb as u64 * 1024, cx.vm().host.resident().0); let (h, u) = if a.iter().any(|x| x == "-h" || x == "-m") { (1024, "M") } else { (1, "") }; let f = |n: u64| if h > 1 { format!("{}{u}", n / h) } else { (n * 1024).to_string() }; say(format!("\t\ttotal        used        free      shared     buffers\nMem:   {:>12}{:>12}{:>12}{:>12}{:>12}\n-/+ buffers/cache:  {:>12}{:>12}\nSwap:  {:>12}{:>12}{:>12}\n", f(all), f(used), f(all.saturating_sub(used)), 0, 0, f(used), f(all.saturating_sub(used)), 0, 0, 0)).await }
        "logcat" => logcat(cx, a, fd).await,
        "log" => { let (o, r) = opts(a, "tpb"); let g = |c| o.iter().find(|x| x.0 == c).map(|x| x.1.clone()); let p = g('p').and_then(|p| p.to_lowercase().chars().next().and_then(|c| "vdiwef".find(c))).map_or(4, |i| i as i32 + 2); let t = g('t').unwrap_or("log".into()); cx.vm().log(p, &t, &r.join(" ")); 0 }
        "screencap" => {
            let (o, r) = opts(a, "d");
            let out = match r.first() { Some(f) => match File::open(cx, &sh.path(f), 0o1101, 0o666) { Ok(f) => Io::File(Rc::new(f), Default::default(), false), Err(e) => return Some(err(format!("Error opening file: {f} ({})\n", strerror(e))).await) }, None => fd.o.clone() };
            let png = o.iter().any(|x| x.0 == 'p') || r.first().map_or(false, |f| f.ends_with(".png"));
            let (w, h) = { let s = &cx.vm().ext.fw.screen; (s.w, s.h) };
            if !png { let mut b = vec![]; for v in [w as u32, h as u32, 1, 1] { b.extend(v.to_le_bytes()); } let px = screen(cx).await; out.write(cx, &b).await; for y in 0..h { let r = row(&px, w, y, true); if !out.write(cx, &r).await { break; } } return Some(0); }
            picture(cx, w, h, &out).await
        }
        "input" => input(cx, a, fd).await,
        "wm" => {
            let s = &cx.vm().ext.fw.screen;
            let ((w, h), d) = (s.made(), s.dpi);
            match arg(1) { "set-user-rotation" | "user-rotation" => { match a.iter().rev().find_map(|x| x.parse::<u32>().ok().filter(|n| *n < 4)) { Some(n) => { cx.m().turn(&n.to_string()); 0 } None => if a.iter().any(|x| x == "free") { 0 } else { say(format!("lock {}\n", s.turn)).await } } } "size" if a.len() == 2 => say(format!("Physical size: {w}x{h}\n")).await, "density" if a.len() == 2 => say(format!("Physical density: {d}\n")).await, "size" | "density" => err("wm: the size of the screen is chosen when Tinydroid starts (--size, --dpi)\n".into()).await, "dismiss-keyguard" => 0, x => err(format!("Unknown command: {x}\n")).await }
        }
        "pm" | "cmd" if name == "pm" || arg(1) == "package" => {
            let k = if name == "pm" { 1 } else { 2 };
            let v: Vec<String> = std::iter::once("pm".to_string()).chain(a[k.min(a.len())..].iter().cloned()).collect();
            match v.get(1).map_or("", |x| x) { "install" => install(cx, sh, &v, fd).await, "install-create" | "install-write" | "install-commit" | "install-abandon" => session(cx, sh, &v, fd).await, _ => ask(&v).await }
        }
        "cmd" => match arg(1) { "" | "-l" => say("Currently running services:\n  activity\n  package\n  settings\n  window\n".into()).await, "activity" => ask(&[&["am".to_string()], &a[2..]].concat()).await, "settings" | "appops" | "content" => ask(&a[1..]).await, "window" => { let v: Vec<String> = std::iter::once("wm".to_string()).chain(a[2..].iter().cloned()).collect(); return Box::pin(run(sh, &v, "wm", fd)).await; } "input" => input(cx, &a[1..], fd).await, "statusbar" | "uimode" | "notification" | "connectivity" | "wifi" | "phone" | "jobscheduler" | "overlay" | "shortcut" | "power" | "battery" | "deviceidle" | "device_config" | "stats" => err(format!("cmd: {} has no commands in Tinydroid\n", arg(1))).await, x => { err(format!("cmd: Can't find service: {x}\n")).await; 20 } },
        "am" if arg(1) == "instrument" && a.iter().any(|x| x == "-w") => match ask(a).await { 0 => cx.follow(vec![]).await, r => r },
        // the app opens in another process, and there one sees how long that took
        "am" if matches!(arg(1), "start" | "start-activity") && a.iter().any(|x| x == "-W") => {
            let t = cx.vm().host.wall_ms();
            let (c, o, e) = cx.java(a).await;
            let away = c == 0 && !o.contains("Status: ");
            fd.o.write(cx, o.as_bytes()).await;
            fd.e.write(cx, e.as_bytes()).await;
            if away { cx.follow(vec!["am".into(), "waited".into(), t.to_string()]).await } else { c }
        }
        "monkey" => monkey(cx, a, fd).await,
        "am" | "settings" | "svc" | "content" | "appops" | "ime" => ask(a).await,
        "dumpsys" => match arg(1) {
            "meminfo" => meminfo(cx, fd).await,
            "diskstats" => { let (d, r) = cx.vm().host.written(); let (f, t) = cx.vm().ext.files.fs.space(); say(format!("Written to the disk: {:.1} MB\nOnly in RAM: {:.1} MB\nData-Free: {}K / {}K total = {}% free\n", d as f64 / 1048576., r as f64 / 1048576., f >> 10, t >> 10, f * 100 / t.max(1))).await }
            "-l" | "" => say("Currently running services:\n  activity\n  battery\n  diskstats\n  display\n  meminfo\n  package\n  window\n".into()).await,
            _ => ask(a).await,
        },
        "fps" => {
            let v = arg(1);
            if !v.is_empty() {
                let n = match v { "dynamic" | "auto" | "0" => 0, _ => match v.parse::<u32>() { Ok(n) if (10..=240).contains(&n) => n, _ => return Some(err("usage: fps [30|60|90|120|dynamic]\n".into()).await) } };
                cx.m().fps(n);
                cx.until(|| if cx.vm().ext.fw.pulse.rate == n || n == 0 && cx.vm().ext.fw.game || cx.leaving() { Some(()) } else { cx.0.wake.set(0); None }).await;
            }
            let p = &cx.vm().ext.fw.pulse;
            let now = (1e9 / p.every() as f64).round() as u32;
            say(if p.rate == 0 { format!("dynamic: as often as something changes, at most {now} frames per second\n") } else { format!("{} frames per second{}\n", p.rate, if now.abs_diff(p.rate) > 1 { format!(", now {now} because that fits the monitor") } else { String::new() }) }).await
        }
        "game" => {
            let v = match arg(1) { "" => "", "on" | "1" => "on", "off" | "0" => "off", "auto" => "auto", _ => return Some(err("usage: game [on|off|auto]\n".into()).await) };
            if !v.is_empty() { cx.m().game(v); cx.sleep(300_000_000).await; }
            let mb = cx.vm().host.resident().0 >> 10;
            say(if cx.vm().ext.fw.game { format!("Game mode is on: RAM has no limit (now {mb} MB)\n") } else { format!("Game mode is off: RAM is limited as usual (now {mb} MB)\n") }).await
        }
        "gl" => {
            let v = match arg(1) { "" => "", "auto" => "auto", "gpu" => "gpu", "cpu" => "cpu", _ => return Some(err("usage: gl [auto|gpu|cpu]\n".into()).await) };
            if !v.is_empty() { cx.m().gl(v); cx.sleep(200_000_000).await; }
            say(format!("What draws OpenGL in this app: {}{}\n", crate::gl::host::who().map_or("the processor".into(), |n| format!("the graphics card, {n}")), if v.is_empty() { "" } else { ". The new choice is for the next app that opens" })).await
        }
        "web" => {
            let v = match arg(1) { "" => "", "auto" => "auto", "always" | "on" => "always", "off" => "off", _ => return Some(err("usage: web [auto|always|off]\n".into()).await) };
            if !v.is_empty() { cx.m().web(v); cx.sleep(200_000_000).await; }
            let now = cx.system(|vm| vm.ext.files.slurp("/data/system/prefs")).and_then(|s| String::from_utf8_lossy(&s).lines().find_map(|l| l.strip_prefix("web=").map(|x| x.to_string()))).unwrap_or("auto".into());
            let kb = crate::fw::web::memory(cx.vm());
            say(format!("Web pages: {}{}\n", match now.as_str() { "always" => "always, also those that nobody sees", "off" => "off", _ => "automatic, only those that can be seen" }, if kb == 0 { ". No browser runs".into() } else { format!(". A browser runs, {} MB", kb >> 10) })).await
        }
        "inti" => {
            let v = match arg(1) { "" => "", "auto" | "on" => "auto", "1" | "off" => "1", _ => return Some(err(format!("usage: {name} [auto|1]\n")).await) };
            if !v.is_empty() { cx.m().cores(v); cx.sleep(200_000_000).await; }
            let one = cx.system(|vm| vm.ext.files.slurp("/data/system/prefs")).is_some_and(|s| String::from_utf8_lossy(&s).lines().any(|l| l == "cores=1"));
            let so = crate::hands::report(cx.vm()).map_or(String::new(), |s| format!("In this app: {s}\n"));
            say(format!("Processor cores for apps: {}\n{so}{}", if one { "one" } else { "automatic, up to four while there is much to compute" }, if v.is_empty() { "" } else { "The new choice is for the next app that opens\n" })).await
        }
        "putar" => { let v = arg(1); if !matches!(v, "" | "0" | "1" | "2" | "3") { return Some(err(format!("usage: {name} [0|1|2|3]\n")).await); } cx.m().turn(v); 0 }
        "laju" => {
            // how even: the times between pictures
            let s = arg(1).parse::<f64>().unwrap_or(5.).clamp(0.5, 600.);
            cx.vm().ext.fw.pulse.seen = Some(vec![]);
            cx.sleep((s * 1e9) as u64).await;
            let v = cx.vm().ext.fw.pulse.seen.take().unwrap_or_default();
            let mut g: Vec<f64> = v.windows(2).map(|w| (w[1] - w[0]) as f64 / 1e6).collect();
            g.sort_by(|a, b| a.total_cmp(b));
            let q = |p: f64| g.get((g.len() as f64 * p) as usize).copied().unwrap_or(0.);
            say(format!("{} frames in {s} seconds, {:.1} per second. Time between them: median {:.1} ms, 95% below {:.1} ms, longest {:.1} ms\n", v.len(), v.len() as f64 / s, q(0.5), q(0.95), g.last().copied().unwrap_or(0.))).await
        }
        HELP => {
            let l = [("fps", "[30|60|90|120|dynamic]", "frames per second; without a number: what is chosen now"), ("laju", "[SECONDS]", "count the frames that are shown, and how even the time between them is"), ("game", "[on|off|auto]", "game mode: smooth, and RAM has no limit"),
                ("gl", "[auto|gpu|cpu]", "what draws OpenGL: the graphics card or the processor"), ("inti", "[auto|1]", "how many processor cores apps may use"), ("web", "[auto|always|off]", "when web pages may start the browser of this computer"),
                ("putar", "[0|1|2|3]", "turn the screen, if the app wants that"), ("dumpsys", "meminfo", "what RAM is used for"), ("dumpsys", "diskstats", "how much was written to the disk since Tinydroid was opened"), ("top", "-n 1", "the threads that work most")];
            let l: String = l.iter().map(|(c, a, t)| format!("  {:<28} {t}\n", format!("{c} {a}"))).collect();
            say(format!("This is Android's shell, the same as adb shell. What Tinydroid adds:\n{l}Others: pm list packages, am start -n PACKAGE/.ACTIVITY, input tap X Y, screencap -p /sdcard/a.png, logcat -d, ls /sdcard\n")).await
        }
        "reboot" => { cx.vm().ext.fw.cmds.push("home".into()); 0 }
        "start" | "stop" => err(format!("{name}: must be root\n")).await,
        "service" => match arg(1) { "check" => say(format!("Service {}: {}\n", arg(2), if ["activity", "package", "window", "settings", "display"].contains(&arg(2)) { "found" } else { "not found" })).await, _ => err("service: Tinydroid has no binder\n".into()).await },
        "run-as" => {
            let i = if arg(2) == "--user" { 4 } else { 2 };
            if arg(1).is_empty() { return Some(err("run-as: usage: run-as <package-name> [--user <uid>] <command> [<args>]\n".into()).await); }
            let mut s = match enter(sh, arg(1)).await { Ok(s) => s, Err(e) => return Some(err(e).await) };
            let (c, w) = (sh.cx.clone(), a.get(i..).unwrap_or(&[]).to_vec());
            let r = c.named(arg(1), async { if w.is_empty() { super::sh::program(&mut s, fd.clone()).await } else { s.call(w, fd.clone()).await } }).await;
            s.over.unwrap_or(r)
        }
        "uiautomator" => ask(a).await,
        _ => return None,
    })
}
/// All of the screen, as soon as there is a picture of it
async fn screen(cx: &Cx) -> Vec<u32> {
    let end = cx.vm().host.now() + 3_000_000_000;
    loop {
        if let Some(p) = crate::fw::view::grab(cx.vm()) { return p; }
        if cx.vm().host.now() > end { let s = &cx.vm().ext.fw.screen; return vec![0xff00_0000; (s.w * s.h) as usize]; }
        cx.sleep(4_000_000).await;
    }
}
/// One line of it
fn row(px: &[u32], w: i32, y: i32, alpha: bool) -> Vec<u8> { let mut v = Vec::with_capacity(w as usize * 4); for p in &px[(y * w) as usize..][..w as usize] { let p = p.to_le_bytes(); v.extend(&p[..3]); if alpha { v.push(255); } } v }
/// The screen as PNG, made while it is sent.
async fn picture(cx: &Cx, w: i32, h: i32, out: &Io) -> i32 {
    use miniz_oxide::deflate::{core::{create_comp_flags_from_zip_params, CompressorOxide}, stream::deflate};
    use miniz_oxide::MZFlush;
    let px = screen(cx).await;
    fn crc(c: u32, b: &[u8]) -> u32 { let mut c = !c; for x in b { c ^= *x as u32; for _ in 0..8 { c = c >> 1 ^ if c & 1 != 0 { 0xedb8_8320 } else { 0 }; } } !c }
    let chunk = |k: &[u8; 4], d: &[u8]| { let mut v = (d.len() as u32).to_be_bytes().to_vec(); v.extend(k); v.extend(d); let c = crc(0, &v[4..]); v.extend(c.to_be_bytes()); v };
    let mut head = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut i = (w as u32).to_be_bytes().to_vec();
    i.extend((h as u32).to_be_bytes());
    i.extend([8, 2, 0, 0, 0]);
    head.extend(chunk(b"IHDR", &i));
    if !out.write(cx, &head).await { return 1; }
    let mut z = Box::new(CompressorOxide::new(create_comp_flags_from_zip_params(3, 15, 0)));
    let mut buf = vec![0u8; 16 << 10];
    let mut have = 0;
    let mut above = vec![0u8; w as usize * 3];
    for y in 0..=h {
        // the difference to the line above is mostly nothing
        let l: Vec<u8> = if y < h { let r = row(&px, w, y, false); let l = std::iter::once(2).chain(r.iter().zip(&above).map(|(a, b)| a.wrapping_sub(*b))).collect(); above = r; l } else { vec![] };
        let mut at = 0;
        loop {
            let r = deflate(&mut z, &l[at..], &mut buf[have..], if y < h { MZFlush::None } else { MZFlush::Finish });
            at += r.bytes_consumed;
            have += r.bytes_written;
            let end = y == h && matches!(r.status, Ok(miniz_oxide::MZStatus::StreamEnd) | Err(_));
            if have == buf.len() || end { if !out.write(cx, &chunk(b"IDAT", &buf[..have])).await { return 1; } have = 0; }
            if end || y < h && at == l.len() { break; }
        }
        if y % 128 == 127 { cx.turn().await; }
    }
    out.write(cx, &chunk(b"IEND", &[])).await;
    0
}
pub async fn framebuffer(cx: Cx, tx: Rc<Pipe>) {
    let (w, h) = { let s = &cx.vm().ext.fw.screen; (s.w, s.h) };
    let mut b = vec![];
    // version, bits, colour space, size, width, height, then offset and length of red, blue, green, alpha
    for v in [2u32, 32, 0, (w * h * 4) as u32, w as u32, h as u32, 0, 8, 16, 8, 8, 8, 24, 8] { b.extend(v.to_le_bytes()); }
    tx.write(&cx, &b).await;
    let px = screen(&cx).await;
    for y in 0..h { if !tx.write(&cx, &row(&px, w, y, true)).await { return; } }
}
async fn meminfo(cx: &Cx, fd: &Fds) -> i32 {
    let vm = cx.vm();
    let (rss, files) = vm.host.resident();
    let (_, pss) = vm.host.rss_kb();
    let java = (vm.heap.regions.len() << crate::heap::RSHIFT) as u64 >> 10;
    let used = vm.heap.used_bytes() as u64 >> 10;
    let screen = 0;
    let own = rss.saturating_sub(files);
    let rest = own.saturating_sub(java + screen);
    let (up, wall) = (vm.host.now() / 1_000_000, vm.ext.fw.pkg.clone());
    let n = vm.threads.iter().flatten().count();
    let log = vm.ext.adb.as_ref().map_or(0, |s| s.log.used() >> 10);
    let (free, z, ram) = (java.saturating_sub(used), 0, vm.ext.fw.ram_mb as u64 * 1024);
    let mut t = format!("Applications Memory Usage (in Kilobytes):\nUptime: {up} Realtime: {up}\n\n** MEMINFO in pid {PID} [{wall}] **\n                   Pss  Private  Private  SwapPss     Heap     Heap     Heap\n                 Total    Dirty    Clean    Dirty     Size    Alloc     Free\n                ------   ------   ------   ------   ------   ------   ------\n");
    t.push_str(&format!("  Native Heap {rest:>8} {rest:>8} {z:>8} {z:>8} {rest:>8} {rest:>8} {z:>8}\n  Dalvik Heap {java:>8} {java:>8} {z:>8} {z:>8} {java:>8} {used:>8} {free:>8}\n     Graphics {screen:>8} {screen:>8} {z:>8} {z:>8}\n        Files {files:>8} {z:>8} {files:>8} {z:>8}\n        TOTAL {pss:>8} {own:>8} {files:>8} {z:>8} {:>8} {:>8} {free:>8}\n\n", java + rest, used + rest));
    t.push_str(&format!(" App Summary\n                       Pss(KB)\n                        ------\n           Java Heap: {java:>8}\n         Native Heap: {rest:>8}\n                Code: {files:>8}\n            Graphics: {screen:>8}\n               TOTAL: {pss:>8}       TOTAL SWAP PSS:        0\n\n"));
    t.push_str(&format!(" Everything is in this one process: system services, {wall}, the screen and adb.\n   classes loaded: {}   threads: {n}   log for logcat: {log}\n\nTotal RSS by process:\n    {:>8}K: {wall} (pid {PID})\n\nTotal PSS by process:\n    {:>8}K: {wall} (pid {PID})\n\nTotal RAM: {:>9}K\n Used RAM: {:>9}K\n", vm.nloaded, kb(rss), kb(pss), kb(ram), kb(rss)));
    let web = crate::fw::web::memory(vm);
    if web != 0 { t.push_str(&format!("\nBrowser of this computer, for web pages (not in the numbers above):\n    {:>8}K private\n", kb(web))); }
    fd.o.write(cx, t.as_bytes()).await;
    0
}
/// Names of keys and their codes
const KEYS: &str = "SOFT_LEFT=1 SOFT_RIGHT=2 HOME=3 BACK=4 CALL=5 ENDCALL=6 0=7 1=8 2=9 3=10 4=11 5=12 6=13 7=14 8=15 9=16 STAR=17 POUND=18 DPAD_UP=19 DPAD_DOWN=20 DPAD_LEFT=21 DPAD_RIGHT=22 DPAD_CENTER=23 VOLUME_UP=24 VOLUME_DOWN=25 POWER=26 CAMERA=27 CLEAR=28 COMMA=55 PERIOD=56 ALT_LEFT=57 ALT_RIGHT=58 SHIFT_LEFT=59 SHIFT_RIGHT=60 TAB=61 SPACE=62 EXPLORER=64 ENVELOPE=65 ENTER=66 DEL=67 GRAVE=68 MINUS=69 EQUALS=70 LEFT_BRACKET=71 RIGHT_BRACKET=72 BACKSLASH=73 SEMICOLON=74 APOSTROPHE=75 SLASH=76 AT=77 FOCUS=80 PLUS=81 MENU=82 NOTIFICATION=83 SEARCH=84 MEDIA_PLAY_PAUSE=85 MEDIA_STOP=86 MEDIA_NEXT=87 MEDIA_PREVIOUS=88 MEDIA_REWIND=89 MEDIA_FAST_FORWARD=90 MUTE=91 PAGE_UP=92 PAGE_DOWN=93 ESCAPE=111 FORWARD_DEL=112 CTRL_LEFT=113 CTRL_RIGHT=114 CAPS_LOCK=115 MOVE_HOME=122 MOVE_END=123 INSERT=124 FORWARD=125 MEDIA_PLAY=126 MEDIA_PAUSE=127 NUMPAD_ENTER=160 VOLUME_MUTE=164 APP_SWITCH=187 SLEEP=223 WAKEUP=224 SOFT_SLEEP=276 CUT=277 COPY=278 PASTE=279";
/// `run-as`: a shell in the name of an app, in its folder, if the app is under development
pub async fn enter(sh: &Sh, p: &str) -> Result<Sh, String> {
    let cx = &sh.cx;
    if sh.uid != SHELL { return Err("run-as: only 'shell' or 'root' users can run this program\n".into()); }
    let Some(f) = apk(cx, p).await else { return Err(format!("run-as: unknown package: {p}\n")) };
    if !crate::robot::debuggable(cx.vm(), &f) { return Err(format!("run-as: package not debuggable: {p}\n")); }
    let mut s = sh.clone();
    s.cwd = format!("/data/user/0/{p}");
    let _ = cx.system(|_| mkdirs(cx, &s.cwd));
    let u = cx.vm().ext.app_uid;
    s.turn(u);
    Ok(s)
}
/// The APK of an app, if it is installed
async fn apk(cx: &Cx, p: &str) -> Option<String> { cx.java(&["pm".to_string(), "path".into(), p.into()]).await.1.lines().next()?.strip_prefix("package:").map(String::from) }
/// `monkey -p APP [-s SEED] [--throttle MS] [-v] COUNT`: opens the app, which is the first event, and then does so much at random, always the same for the same
/// seed. An app that is left on the way is opened again, in another process, where this goes on with what is left.
async fn monkey(cx: &Cx, a: &[String], fd: &Fds) -> i32 {
    let val = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1));
    let many = a.last().and_then(|x| x.parse::<u32>().ok()).unwrap_or(1);
    let Some(p) = val("-p").filter(|_| many > 1) else { let (c, o, e) = cx.java(a).await; fd.o.write(cx, o.as_bytes()).await; fd.e.write(cx, e.as_bytes()).await; return c; };
    let Some(f) = apk(cx, p).await else { fd.o.write(cx, b"** No activities found to run, monkey aborted.\n").await; return 252 };
    if !crate::robot::may(cx.vm(), p, &f) { fd.e.write(cx, format!("monkey: {}\n", crate::robot::why(p)).as_bytes()).await; return 1; }
    let (all, seed) = (val("--all").and_then(|x| x.parse().ok()).unwrap_or(many), val("-s").and_then(|x| x.parse::<u32>().ok()).unwrap_or(0));
    let rest = |n: u32| { let mut w = a[..a.len() - 1].to_vec(); if val("--all").is_none() { w.extend(["--all".into(), all.to_string()]); } w.push(n.to_string()); w };
    let wait = val("--throttle").and_then(|x| x.parse::<u64>().ok()).unwrap_or(0).clamp(5, 60_000) * 1_000_000;
    if pkg(cx) != *p {
        let (c, o, e) = cx.java(&["monkey".to_string(), "-p".into(), p.clone(), "1".into()]).await;
        if c != 0 { fd.o.write(cx, o.as_bytes()).await; fd.e.write(cx, e.as_bytes()).await; return c; }
        return cx.follow(rest(many - 1)).await;
    }
    let end = cx.vm().host.now() + 10_000_000_000;
    while cx.vm().ext.fw.screen.seq == 0 && cx.vm().host.now() < end && !cx.leaving() { cx.sleep(20_000_000).await; }
    let mut x = (seed.wrapping_mul(1000) + many + 1).wrapping_mul(0x9e37_79b9) | 1;
    let mut any = move |k: u32| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; (x >> 4) % k.max(1) };
    for left in (1..=many).rev() {
        if cx.leaving() {
            if cx.vm().exit_code.is_none_or(|c| c == 0) { return cx.follow(rest(left)).await; }
            fd.o.write(cx, format!("// CRASH: {p} (pid {PID})\n** Monkey aborted due to error.\nEvents injected: {}\n", all - left).as_bytes()).await;
            return 1;
        }
        let (w, h) = { let s = &cx.vm().ext.fw.screen; (s.w as u32, s.h as u32) };
        let (x0, y0) = (any(w) as f32, any(h) as f32);
        let Ok(mut r) = cx.m().robot() else { return 1 };
        match any(100) {
            0..=59 => { r.touch(0, x0, y0); cx.sleep(30_000_000).await; if let Ok(mut r) = cx.m().robot() { r.touch(1, x0, y0); } }
            60..=84 => {
                let (x1, y1) = (any(w) as f32, any(h) as f32);
                r.touch(0, x0, y0);
                for k in 1..=8 { cx.sleep(16_000_000).await; let t = k as f32 / 8.; if let Ok(mut r) = cx.m().robot() { r.touch(2, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t); } }
                if let Ok(mut r) = cx.m().robot() { r.touch(1, x1, y1); }
            }
            // back, menu, the arrows and the key between them, a letter
            _ => { let k = [4, 82, 19, 20, 21, 22, 23, 29][any(8) as usize]; r.key(0, k); r.key(1, k); }
        }
        cx.sleep(wait).await;
    }
    fd.o.write(cx, format!("{}Events injected: {all}\n## Network stats: elapsed time=0ms (0ms mobile, 0ms wifi, 0ms not connected)\n{}", if a.iter().any(|x| x.starts_with("-v")) { format!(":Monkey: seed={seed} count={all}\n:AllowPackage: {p}\n") } else { String::new() }, if a.iter().any(|x| x.starts_with("-v")) { "// Monkey finished\n" } else { "" }).as_bytes()).await;
    0
}
/// A command that began in the process before this one. Words: it goes on with these. None: `am instrument -w` in the process that runs the tests: what they say
/// (tinydroid/Probe.java writes it to a file) until they are done.
pub async fn follow(cx: Cx, v2: bool, words: Vec<String>, rx: Rc<Pipe>, tx: Rc<Pipe>) {
    if !words.is_empty() {
        let o = if v2 { Io::Packet(1, tx.clone(), false) } else { Io::Pipe(tx.clone()) };
        let r = super::cmds::run(&mut Sh::new(cx), words, Fds { i: Io::Null, e: if v2 { Io::Packet(2, tx.clone(), false) } else { o.clone() }, o }).await;
        if v2 { tx.q.borrow_mut().extend([3, 1, 0, 0, 0, r as u8]); }
        return;
    }
    let (out, mut f, mut at) = (if v2 { Io::Packet(1, tx.clone(), false) } else { Io::Pipe(tx.clone()) }, None, 0);
    let end = cx.vm().host.now() + 60_000_000_000;
    let mut r = 1;
    'all: loop {
        // the process goes as soon as the tests are done: what they have said until then is there
        let last = cx.leaving();
        rx.q.borrow_mut().clear();
        if f.is_none() { f = cx.system(|_| File::open(&cx, "/data/system/instrument", 0, 0)).ok(); }
        let Some(f) = &f else { if last { break; } if cx.vm().host.now() > end { out.write(&cx, b"INSTRUMENTATION_FAILED: nothing has started\n").await; break; } cx.sleep(20_000_000).await; continue; };
        let mut h = [0; 4];
        // a piece is written at once with its length, and the last one is empty
        while let Ok(4) = f.read(at, &mut h) {
            let mut b = vec![0; word(&h) as usize];
            if b.is_empty() { r = 0; break 'all; }
            if f.read(at + 4, &mut b) != Ok(b.len()) { break; }
            at += 4 + b.len() as u64;
            if !out.write(&cx, &b).await { break 'all; }
        }
        if last { break; }
        cx.sleep(20_000_000).await;
    }
    if v2 { tx.q.borrow_mut().extend([3, 1, 0, 0, 0, r]); }
}
fn code(k: &str) -> Option<i32> { if let Ok(n) = k.parse() { return Some(n); } let k = k.to_uppercase(); let k = k.strip_prefix("KEYCODE_").unwrap_or(&k); if k.len() == 1 && k.as_bytes()[0].is_ascii_uppercase() { return Some(29 + (k.as_bytes()[0] - b'A') as i32); } KEYS.split(' ').find_map(|x| { let (n, c) = x.split_once('=')?; if n == k { c.parse().ok() } else { None } }) }
async fn input(cx: &Cx, a: &[String], fd: &Fds) -> i32 {
    const SOURCES: [&str; 14] = ["dpad", "keyboard", "mouse", "touchpad", "gamepad", "touchnavigation", "joystick", "touchscreen", "stylus", "trackball", "default", "-d", "0", "--async"];
    let k = 1 + a[1..].iter().take_while(|x| SOURCES.contains(&x.as_str())).count();
    let v: Vec<f32> = a.get(k + 1..).unwrap_or(&[]).iter().filter_map(|x| x.parse().ok()).collect();
    let bad = async |s: &str| { fd.e.write(cx, s.as_bytes()).await; 255 };
    const MS: u64 = 1_000_000;
    // the process of an app that has just been opened does not know yet which one it is
    let end = cx.vm().host.now() + 10_000 * MS;
    while cx.vm().ext.fw.pkg.is_empty() && cx.vm().host.now() < end && !cx.leaving() { cx.sleep(10 * MS).await; }
    if let Some(e) = crate::robot::refused(cx.vm()) { fd.e.write(cx, format!("input: {e}\n").as_bytes()).await; return 1; }
    let touch = |k: i32, x: f32, y: f32| if let Ok(mut r) = cx.m().robot() { r.touch(k, x, y); };
    let key = |k: i32, c: i32| if let Ok(mut r) = cx.m().robot() { r.key(k, c); };
    match (a.get(k).map_or("", |x| x), v.len()) {
        ("tap", 2..) => { touch(0, v[0], v[1]); cx.sleep(40 * MS).await; touch(1, v[0], v[1]); }
        ("press", _) | ("roll", _) => { key(0, 23); key(1, 23); }
        ("swipe" | "draganddrop", 4..) => {
            let ms = v.get(4).copied().unwrap_or(300.).max(1.);
            touch(0, v[0], v[1]);
            let t = cx.vm().host.now();
            loop {
                cx.sleep(12 * MS).await;
                let p = (cx.vm().host.now() - t) as f32 / 1e6 / ms;
                if p >= 1. || cx.leaving() { break; }
                touch(2, v[0] + (v[2] - v[0]) * p, v[1] + (v[3] - v[1]) * p);
            }
            touch(2, v[2], v[3]);
            touch(1, v[2], v[3]);
        }
        ("motionevent", 2..) => { let k = match a.get(k + 1).map_or("", |x| x).to_uppercase().as_str() { "DOWN" => 0, "UP" => 1, "MOVE" => 2, "CANCEL" => 3, _ => return bad("Error: motionevent needs DOWN, UP, MOVE or CANCEL\n").await }; touch(k, v[0], v[1]); }
        ("keyevent", _) => {
            let long = a.iter().any(|x| x == "--longpress");
            for n in a[k + 1..].iter().filter(|x| !x.starts_with("--")) {
                let c = match code(n) { Some(c) => c, None => return bad(&format!("Error: Invalid keycode: {n}\n")).await };
                key(0, c);
                cx.sleep(if long { 600 * MS } else { 10 * MS }).await;
                key(1, c);
            }
        }
        ("text", _) if a.len() > k + 1 => { let t = a[k + 1].replace("%s", " "); if let Ok(mut r) = cx.m().robot() { r.text(&t); } }
        _ => return bad("Usage: input [<source>] <command> [<arg>...]\n      text <string>\n      keyevent [--longpress] <key code number or name> ...\n      tap <x> <y>\n      swipe <x1> <y1> <x2> <y2> [duration(ms)]\n      draganddrop <x1> <y1> <x2> <y2> [duration(ms)]\n      press\n      motionevent <DOWN|UP|MOVE|CANCEL> <x> <y>\n").await,
    }
    // the app gets the time to take it in
    cx.sleep(20 * MS).await;
    0
}

// ---- the log ----
async fn logcat(cx: &Cx, a: &[String], fd: &Fds) -> i32 {
    let (mut dump, mut form, mut last, mut since, mut pid, mut re, mut max, mut silent, mut binary) = (false, Form { kind: "threadtime".into(), more: vec![] }, None, None, None, None, usize::MAX, false, false);
    let (mut spec, mut bufs): (Vec<String>, Vec<String>) = Default::default();
    let mut out = fd.o.clone();
    let mut i = 1;
    while i < a.len() {
        let x = a[i].as_str();
        i += 1;
        let (k, mut v) = match x.split_once('=') { Some((k, v)) if k.starts_with("--") => (k, Some(v.to_string())), _ if x.starts_with('-') && !x.starts_with("--") && x.len() > 2 => (&x[..2], Some(x[2..].to_string())), _ => (x, None) };
        let mut val = |i: &mut usize| v.take().unwrap_or_else(|| { *i += 1; a.get(*i - 1).cloned().unwrap_or_default() });
        match k {
            "-d" => dump = true,
            "-c" | "--clear" => { if let Some(s) = &mut cx.vm().ext.adb { s.log.clear(); } return 0; }
            "-v" | "--format" => for f in val(&mut i).split([',', ':', ';', ' ', '\t', '\n', '\r']).filter(|f| !f.is_empty()) {
                match f {
                    "brief" | "process" | "tag" | "thread" | "raw" | "time" | "threadtime" | "long" => form.kind = f.into(),
                    "uid" | "epoch" | "monotonic" | "year" | "zone" | "UTC" | "usec" | "nsec" | "color" | "colour" | "printable" | "descriptive" => form.more.push(f.into()),
                    _ => { fd.e.write(cx, format!("logcat: Invalid parameter \"{f}\" to -v\n").as_bytes()).await; return 1; }
                }
            },
            "-t" | "-T" | "--tail" => { let n = val(&mut i); if k == "-t" { dump = true; } match n.parse::<usize>() { Ok(n) => last = Some(n), Err(_) => since = when(&n, cx) } }
            "-s" => { silent = true; if x.len() > 2 { spec.push(val(&mut i)); } }
            "-e" | "--regex" => re = Re::new(&val(&mut i), true, false).ok(),
            "-m" | "--max-count" => max = val(&mut i).parse().unwrap_or(max),
            "--pid" => pid = val(&mut i).parse::<u32>().ok(),
            // there is one log: what is in none of these has nothing to say, and what apps die of is in it, too
            "-b" | "--buffer" => bufs.extend(val(&mut i).split(',').map(String::from)),
            "-r" | "-n" | "-G" | "--id" | "-D" | "--uid" => { val(&mut i); if k == "-G" { return 0; } }
            "-f" | "--file" => { let f = val(&mut i); match File::open(cx, &f, 0o2101, 0o666) { Ok(f) => out = Io::File(Rc::new(f), Default::default(), true), Err(e) => { fd.e.write(cx, format!("logcat: {f}: {}\n", strerror(e)).as_bytes()).await; return 1; } } }
            "-g" => { let n = cx.vm().ext.adb.as_ref().map_or(0, |s| s.log.used()); fd.o.write(cx, format!("main: ring buffer is 256 KiB ({} KiB consumed), max entry is 5120 B, max payload is 4068 B\n", n >> 10).as_bytes()).await; return 0; }
            "-B" => binary = true,
            // nothing is ever thrown out here before its time, and there was no crash before this start
            "-P" | "--prune" => return 0,
            "-p" => { fd.o.write(cx, b"\n").await; return 0; }
            "-L" | "--last" => return 0,
            "-S" | "--statistics" => { let n = cx.vm().ext.adb.as_ref().map_or(0, |s| s.log.used()); fd.o.write(cx, format!("size/num main               Total\nTotal    {n:<18} {n}\nNow      {n:<18} {n}\n").as_bytes()).await; return 0; }
            "--dividers" | "--print" | "--wrap" | "-Q" => {}
            _ if x.starts_with('-') => { fd.e.write(cx, format!("logcat: unknown option {x}\n").as_bytes()).await; return 1; }
            _ => spec.push(x.into()),
        }
    }
    if binary { fd.e.write(cx, b"logcat: no binary output\n").await; return 1; }
    // tag:priority; later ones win
    let pr = |c: &str| match c.to_uppercase().chars().next() { Some('D') => 3, Some('I') => 4, Some('W') => 5, Some('E') => 6, Some('F') => 7, Some('S') => 8, _ => 2 };
    let (mut rest, mut tags) = (if silent { 8u8 } else { 2 }, vec![]);
    for s in spec.iter().flat_map(|s| s.split([' ', ','])).filter(|s| !s.is_empty()) { let (t, p) = s.split_once(':').map_or((s, 2), |(t, p)| (t, pr(p))); if t == "*" { rest = p; } else { tags.push((t.to_string(), p)); } }
    let main = bufs.is_empty() || bufs.iter().any(|b| matches!(b.as_str(), "main" | "system" | "default" | "all"));
    let crash = bufs.iter().any(|b| b == "crash");
    let mut want = |l: &Line| (main || crash && l.prio >= 6 && matches!(l.tag.as_str(), "AndroidRuntime" | "DEBUG")) && l.prio >= tags.iter().rev().find(|t| t.0 == l.tag).map_or(rest, |t| t.1) && pid.map_or(true, |p| p == PID) && since.map_or(true, |s| l.ms >= s) && re.as_mut().map_or(true, |r| r.hit(l.text.as_bytes()));
    let ring = || cx.vm().ext.adb.as_ref().map(|s| &s.log);
    if ring().is_none() { return 1; }
    let mut at = 0;
    if let Some(n) = last { let mut v = vec![]; let mut p = 0; while let Some((next, l)) = ring().unwrap().at(p) { if l.map_or(false, |l| want(&l)) { v.push(p.max(ring().unwrap().tail)); } p = next; } at = if n == 0 { p } else { v[v.len().saturating_sub(n)..].first().copied().unwrap_or(p) }; }
    let mut w = W::new(cx, &out);
    if form.kind != "raw" && (main || crash) && !w.put(format!("--------- beginning of {}\n", if main { "main" } else { "crash" })).await { return 0; }
    let mut n = 0;
    let gone = || match &fd.o { Io::Pipe(p) | Io::Packet(_, p, _) | Io::Tty(p) => p.gone.get(), _ => false };
    loop {
        let next = ring().unwrap().at(at);
        match next {
            Some((next, l)) => {
                at = next;
                if let Some(l) = l { if want(&l) { if !w.put(text(cx, &l, &form)).await { return 0; } n += 1; if n >= max { break; } } }
            }
            None => {
                if !w.end().await || dump || cx.leaving() { break; }
                cx.until(|| if cx.leaving() || gone() || ring().unwrap().head > at { Some(()) } else { None }).await;
                if gone() { return 0; }
            }
        }
    }
    w.end().await;
    0
}
fn when(t: &str, cx: &Cx) -> Option<i64> {
    // "MM-DD HH:MM:SS.mmm" of this year, or seconds since 1970
    if let Ok(s) = t.parse::<f64>() { return Some((s * 1000.) as i64); }
    let n: Vec<i64> = t.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
    let t = cx.vm().host.wall_ms() / 1000;
    let now = t + zone(cx, t);
    let v = if n.len() >= 6 && n[0] > 1000 { n[1..].to_vec() } else { n };
    if v.len() < 5 { return None; }
    let day = (0..366).map(|k| now - k * 86400).find(|s| { let d = date(*s); d[1] == v[0] && d[2] == v[1] })?;
    let there = day.div_euclid(86400) * 86400 + v[2] * 3600 + v[3] * 60 + v[4];
    Some((there - zone(cx, there - zone(cx, t))) * 1000 + v.get(5).copied().unwrap_or(0))
}
/// How logcat writes a line: one of its forms, and what -v adds to that
struct Form { kind: String, more: Vec<String> }
fn text(cx: &Cx, l: &Line, f: &Form) -> String {
    let on = |n: &str| f.more.iter().any(|m| m == n);
    let (mono, zone) = (on("monotonic"), if on("UTC") { 0 } else { zone(cx, l.ms.div_euclid(1000)) });
    let ms = if mono { l.ms - cx.vm().host.wall_ms() + (cx.vm().host.now() / 1_000_000) as i64 } else { l.ms };
    let (s, d) = (ms.div_euclid(1000), date(ms.div_euclid(1000) + zone));
    let mut t = if mono { format!("{s:>6}") } else if on("epoch") { format!("{s:>19}") } else { format!("{}{:02}-{:02} {:02}:{:02}:{:02}", if on("year") { format!("{:04}-", d[0]) } else { String::new() }, d[1], d[2], d[3], d[4], d[5]) };
    t.push_str(&format!(".{:03}{}", ms.rem_euclid(1000), if on("nsec") { "000000" } else if on("usec") { "000" } else { "" }));
    if on("zone") && !mono && !on("epoch") { t.push_str(&format!(" {}{:02}{:02}", if zone < 0 { '-' } else { '+' }, zone.abs() / 3600, zone.abs() / 60 % 60)); }
    let uid = if on("uid") { format!("{:>5}{}", cx.vm().ext.app_uid, if f.kind == "threadtime" { ' ' } else { ':' }) } else { String::new() };
    let (p, tid, body) = (b"??VDIWEFS"[l.prio as usize & 7] as char, l.tid, l.text.trim_end_matches('\n'));
    let (c, off) = if on("color") || on("colour") { (format!("\x1b[38;5;{}m", match l.prio { 3 => 75, 4 => 40, 5 => 166, 6 | 7 => 196, _ => 231 }), "\x1b[0m") } else { (String::new(), "") };
    if f.kind == "long" { return format!("{c}[ {t} {uid}{PID:>5}:{tid:>5} {p}/{:<8} ]\n{body}{off}\n\n", l.tag); }
    let head = match f.kind.as_str() { "brief" => format!("{p}/{:<8}({uid}{PID:>5}): ", l.tag), "process" => format!("{p}({uid}{PID:>5}) "), "tag" => format!("{p}/{:<8}: ", l.tag), "thread" => format!("{p}({uid}{PID:>5}:{tid:>5}) "), "raw" => String::new(), "time" => format!("{t} {p}/{:<8}({uid}{PID:>5}): ", l.tag), _ => format!("{t} {uid}{PID:>5} {tid:>5} {p} {:<8}: ", l.tag) };
    let tail = if f.kind == "process" { format!("  ({})", l.tag) } else { String::new() };
    body.split('\n').map(|x| format!("{c}{head}{x}{off}{tail}\n")).collect()
}

// ---- installing ----
/// Take a file in as it comes, then let the package manager have a look at it.
async fn install(cx: &Cx, sh: &Sh, a: &[String], fd: &Fds) -> i32 {
    let (mut size, mut file, mut o) = (None, None, vec![]);
    let mut i = 2;
    while i < a.len() {
        match a[i].as_str() {
            "-S" => { size = a.get(i + 1).and_then(|x| x.parse::<u64>().ok()); i += 1; }
            "-p" => { o.extend(a[i..].iter().take(2).cloned()); i += 1; }
            "-i" => { o.push("-i".into()); i += 1; }
            "--user" | "--pkg" | "--abi" | "--originating-uri" | "--referrer" | "--install-location" | "--install-reason" | "--dexopt-compiler-filter" => i += 1,
            x if x.starts_with('-') && x != "-" => o.push(x.to_string()),
            x => file = Some(x.to_string()),
        }
        i += 1;
    }
    let from = match file.as_deref() { None | Some("-") => fd.i.clone(), Some(f) => { let p = sh.path(f); size = None; match File::open(cx, &p, 0, 0) { Ok(f) if !dir(cx, &p) => Io::File(Rc::new(f), Default::default(), false), r => { fd.e.write(cx, format!("Error: failed to open file: {f} ({})\n", strerror(r.err().unwrap_or(21))).as_bytes()).await; return 1; } } } };
    match take(cx, &from, size).await { Ok(t) => finish(cx, &t, &o, fd).await, Err(e) => { fd.o.write(cx, format!("Failure [{e}]\n").as_bytes()).await; 1 } }
}
/// Write what comes to a file; its name.
async fn take(cx: &Cx, from: &Io, size: Option<u64>) -> Result<String, String> {
    let _ = cx.system(|_| mkdirs(cx, "/data/app"));
    let t = format!("/data/app/.in{}", cx.vm().host.now());
    let f = cx.system(|_| File::open(cx, &t, 0o1102, 0o644)).map_err(|e| format!("INSTALL_FAILED_INTERNAL_ERROR: {}", strerror(e)))?;
    let mut at = 0u64;
    let mut bad = None;
    while size.map_or(true, |s| at < s) {
        let b = from.read(cx, size.map_or(ROOM, |s| (s - at).min(ROOM as u64) as usize)).await;
        if b.is_empty() { break; }
        let mut k = 0;
        while k < b.len() && bad.is_none() { match f.write(at + k as u64, &b[k..]) { Ok(n) if n > 0 => k += n, _ => bad = Some("INSTALL_FAILED_INSUFFICIENT_STORAGE".to_string()) } }
        at += b.len() as u64;
    }
    f.close();
    if size.map_or(at == 0, |s| at < s) { bad = Some("INSTALL_FAILED_INVALID_APK: the file came only in part".into()); }
    match bad { Some(e) => { let _ = cx.system(|vm| vm.ext.files.fs.remove(&t, None)); Err(e) } None => Ok(t) }
}
async fn finish(cx: &Cx, t: &str, o: &[String], fd: &Fds) -> i32 {
    let (c, x, e) = cx.java(&[&["pm".to_string(), "install-file".into(), t.into()], o].concat()).await;
    let _ = cx.system(|vm| vm.ext.files.fs.remove(t, None));
    fd.o.write(cx, x.as_bytes()).await;
    fd.e.write(cx, e.as_bytes()).await;
    c
}
thread_local! { static SESSIONS: RefCell<Vec<(u32, Vec<String>, Vec<String>)>> = const { RefCell::new(vec![]) }; }
/// Installing in steps: create, write, commit
async fn session(cx: &Cx, sh: &Sh, a: &[String], fd: &Fds) -> i32 {
    let no = |i: usize| a.get(i).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
    if a[1] == "install-create" { let id = cx.vm().host.now() as u32 >> 1 | 1; let mut o: Vec<String> = a[2..].iter().filter(|x| x.len() == 2 && x.starts_with('-') && !matches!(x.as_str(), "-S" | "-i" | "-p")).cloned().collect(); if let Some(p) = a.iter().position(|x| x == "-p").and_then(|i| a.get(i + 1)) { o.extend(["-p".into(), p.clone()]); } SESSIONS.with_borrow_mut(|s| s.push((id, o, vec![]))); fd.o.write(cx, format!("Success: created install session [{id}]\n").as_bytes()).await; return 0; }
    if a[1] == "install-write" {
        // [-S size] session name [file]
        let k = a.iter().position(|x| x == "-S");
        let size = k.and_then(|k| a.get(k + 1)).and_then(|x| x.parse().ok());
        let r: Vec<&String> = a.iter().enumerate().skip(2).filter(|(i, _)| k.map_or(true, |k| *i != k && *i != k + 1)).map(|x| x.1).collect();
        let id = r.first().and_then(|x| x.parse().ok()).unwrap_or(0u32);
        let from = match r.get(2) { Some(f) if *f != "-" => match File::open(cx, &sh.path(f), 0, 0) { Ok(f) => Io::File(Rc::new(f), Default::default(), false), Err(e) => { fd.e.write(cx, format!("Error: failed to open file: {f} ({})\n", strerror(e)).as_bytes()).await; return 1; } }, _ => fd.i.clone() };
        if !SESSIONS.with_borrow(|s| s.iter().any(|x| x.0 == id)) { fd.o.write(cx, b"Failure [INSTALL_FAILED_INTERNAL_ERROR: no such session]\n").await; return 1; }
        return match take(cx, &from, size).await { Ok(t) => { let n = stat(cx, &t, true).map_or(0, |s| s.size); SESSIONS.with_borrow_mut(|s| if let Some(x) = s.iter_mut().find(|x| x.0 == id) { x.2.push(t); }); fd.o.write(cx, format!("Success: streamed {n} bytes\n").as_bytes()).await; 0 } Err(e) => { fd.o.write(cx, format!("Failure [{e}]\n").as_bytes()).await; 1 } };
    }
    let id = no(2);
    let s = SESSIONS.with_borrow_mut(|s| s.iter().position(|x| x.0 == id).map(|i| s.remove(i)));
    let (_, o, f) = match s { Some(s) => s, None => { fd.o.write(cx, b"Failure [INSTALL_FAILED_INTERNAL_ERROR: no such session]\n").await; return 1; } };
    let r = if a[1] == "install-abandon" { fd.o.write(cx, b"Success\n").await; 0 } else if f.len() == 1 { finish(cx, &f[0], &o, fd).await } else {
        // the parts of one app go into a folder; the package manager finds out what each of them is, and takes it away
        let d = format!("/data/app/.in{}d", cx.vm().host.now());
        cx.system(|vm| { let _ = mkdirs(cx, &d); for (i, t) in f.iter().enumerate() { let _ = vm.ext.files.fs.rename(t, &format!("{d}/{i}.apk")); } });
        finish(cx, &d, &o, fd).await
    };
    cx.system(|vm| for t in f { let _ = vm.ext.files.fs.remove(&t, None); });
    r
}
