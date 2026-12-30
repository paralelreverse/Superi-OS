//! The browser for web pages (web.rs) on Windows: where Chrome is, how it starts, and the pipes to it.
//!
//! Chrome looks for its pipes in the descriptors 3 and 4 of its C library, which Windows knows nothing about: whoever starts a
//! program can hand such descriptors over in a block of bytes that the library of the new program takes apart (`Startup::more`).
//! Our ends of the pipes never let anybody wait: what is on its way rings the bell of the sockets when it is there.
use super::api::*;
use super::sock;

/// Windows says that nobody sees the windows of a browser without windows, and it would stop to draw in them.
pub const OFF: &str = ",CalculateNativeWinOcclusion";
pub fn more(a: &mut Vec<String>) {
    a.push("--disable-backgrounding-occluded-windows".into());
    // who starts us as administrator has it start with the same rights: it would start itself again without them, and without our pipes
    a.push("--do-not-de-elevate".into());
    // Wine has none of what it is made of
    if super::wine() { a.push("--no-sandbox".into()); }
    // where to look when something is wrong: chrome_debug.log in the folder of the engine
    if std::env::var_os("TINYDROID_WEB_LOG").is_some() { a.push("--enable-logging".into()); }
}
#[link(name = "advapi32")]
extern "system" { fn RegGetValueW(k: isize, sub: *const u16, v: *const u16, f: u32, t: *mut u32, d: *mut u16, n: *mut u32) -> i32; }
#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(sa: usize, n: usize) -> H;
    fn SetInformationJobObject(j: H, class: i32, d: *const u64, n: u32) -> i32;
    fn AssignProcessToJobObject(j: H, p: H) -> i32;
    fn CreateNamedPipeW(n: *const u16, how: u32, mode: u32, most: u32, out: u32, in_: u32, ms: u32, sa: usize) -> H;
    fn GetOverlappedResult(h: H, o: *mut Overlapped, n: *mut u32, wait: i32) -> i32;
    fn CancelIoEx(h: H, o: *mut Overlapped) -> i32;
    fn InitializeProcThreadAttributeList(l: *mut u8, n: u32, f: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(l: *mut u8, f: u32, what: usize, v: *const H, n: usize, old: usize, got: usize) -> i32;
    fn DeleteProcThreadAttributeList(l: *mut u8);
}
/// Chrome of this computer; whoever knows better says so in TINYDROID_BROWSER, and an empty one there means none. Edge is not looked for.
pub fn find() -> Option<String> {
    if let Ok(b) = std::env::var("TINYDROID_BROWSER") { return Some(b).filter(|b| !b.is_empty()); }
    let there = |p: &String| std::fs::metadata(p).is_ok_and(|m| m.is_file());
    // what its installer has written down: for this user, then for all
    for root in [0x8000_0001u32, 0x8000_0002] {
        let (mut b, mut n) = ([0u16; 1024], 2048u32);
        if unsafe { RegGetValueW(root as i32 as isize, wide("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\chrome.exe").as_ptr(), std::ptr::null(), 2, std::ptr::null_mut(), b.as_mut_ptr(), &mut n) } != 0 { continue; }
        let p = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]).trim_matches('"').to_string();
        if there(&p) { return Some(p); }
    }
    let homes: Vec<String> = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(|v| std::env::var(v).ok()).collect();
    for n in ["Google\\Chrome\\Application\\chrome.exe", "Chromium\\Application\\chrome.exe", "Google\\Chrome Beta\\Application\\chrome.exe", "Google\\Chrome Dev\\Application\\chrome.exe", "Google\\Chrome SxS\\Application\\chrome.exe", "BraveSoftware\\Brave-Browser\\Application\\brave.exe", "Vivaldi\\Application\\vivaldi.exe"] {
        for h in &homes { let p = format!("{h}\\{n}"); if there(&p) { return Some(p); } }
    }
    None
}
/// One argument, the way programs take their command line apart
fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) { return a.into(); }
    let (mut o, mut back) = (String::from("\""), 0);
    for c in a.chars() {
        if c == '\\' { back += 1; continue; }
        // strokes count only in front of a quotation mark
        o.extend(std::iter::repeat('\\').take(if c == '"' { back * 2 + 1 } else { back }));
        back = 0;
        o.push(c);
    }
    o.extend(std::iter::repeat('\\').take(back * 2));
    o.push('"');
    o
}
/// Bytes on their way. The system writes here whenever it likes, so this lies in its own heap: pages of ours may be packed.
#[repr(C)]
struct Io { o: Overlapped, busy: bool, b: [u8; 65536] }
fn io() -> *mut Io { unsafe { HeapAlloc(GetProcessHeap(), 8, std::mem::size_of::<Io>()) as *mut Io } }
/// Is it still on its way? Otherwise how many bytes it was, or None if it did not work.
unsafe fn done(h: H, i: *mut Io) -> Result<Option<u32>, ()> {
    let mut n = 0;
    if GetOverlappedResult(h, &mut (*i).o, &mut n, 0) == 0 { if GetLastError() == 996 { return Err(()); } (*i).busy = false; return Ok(None); }
    (*i).busy = false;
    Ok(Some(n))
}
/// It is about to start: the bell rings when it is there.
unsafe fn ready(i: *mut Io) -> *mut Overlapped { (*i).o = Overlapped { a: 0, b: 0, lo: 0, hi: 0, ev: sock::have() }; &mut (*i).o }
/// Whatever starts takes the bell's ring away: so somebody has to look whether it had rung for something else.
unsafe fn started(i: *mut Io, ok: i32) -> bool { let e = GetLastError(); sock::heard(); (*i).busy = ok != 0 || e == 997; (*i).busy }

/// A pipe with a name that nobody can guess and room for one: our end, and the one for the other program
unsafe fn pipe(out: bool) -> Result<(H, H), String> {
    let mut k = 0u64;
    BCryptGenRandom(0, &mut k as *mut u64 as *mut u8, 8, 2);
    let n = wide(&format!("\\\\.\\pipe\\tinydroid-{}-{k:016x}", std::process::id()));
    let a = CreateNamedPipeW(n.as_ptr(), if out { 2 } else { 1 } | 0x4008_0000, 8, 1, if out { 1 << 16 } else { 0 }, if out { 0 } else { 1 << 20 }, 0, 0);
    if a == BAD { return Err(format!("no pipe: error {}", GetLastError())); }
    // this one goes to the other program
    let sa: [usize; 3] = [24, 0, 1];
    let b = CreateFileW(n.as_ptr(), 0x100 | if out { 0x8000_0000 } else { 0x4000_0000 }, 0, sa.as_ptr() as usize, 3, 0x80, 0);
    if b == BAD { let e = GetLastError(); CloseHandle(a); return Err(format!("no other end of a pipe: error {e}")); }
    Ok((a, b))
}
#[repr(C)] struct StartupEx { s: Startup, list: *mut u8 }

pub struct Proc { h: H, job: H, pid: u32, r: H, w: H, i: *mut Io, o: *mut Io }
impl Proc {
    pub fn start(exe: &str, args: &[String]) -> Result<Proc, String> {
        unsafe {
            let (w, its_r) = pipe(true)?;
            let (r, its_w) = match pipe(false) { Ok(p) => p, Err(e) => { CloseHandle(w); CloseHandle(its_r); return Err(e); } };
            // descriptors 0 to 4: how many, what each is (1 open, 8 a pipe), and their handles
            let mut fds = 5u32.to_le_bytes().to_vec();
            fds.extend([0, 0, 0, 9, 9]);
            for h in [BAD, BAD, BAD, its_r, its_w] { fds.extend(h.to_le_bytes()); }
            // of all that is open here it gets these two and nothing else, no sockets for one
            let give = [its_r, its_w];
            let mut n = 0;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut n);
            let mut list = vec![0u64; n / 8 + 1];
            let l = list.as_mut_ptr() as *mut u8;
            InitializeProcThreadAttributeList(l, 1, 0, &mut n);
            UpdateProcThreadAttribute(l, 0, 0x2_0002, give.as_ptr(), 16, 0, 0);
            let s = StartupEx { s: Startup { size: 112, text: [0; 3], nums: [0; 8], show: 0, res: fds.len() as u16, more: fds.as_ptr() as usize, std: [0; 3] }, list: l };
            let mut line: Vec<u16> = wide(&std::iter::once(quote(exe)).chain(args.iter().map(|a| quote(a))).collect::<Vec<_>>().join(" "));
            let mut o = Started { process: 0, thread: 0, pid: 0, tid: 0 };
            // it does not run before it is in the job: whatever happens to us, it goes, too, with all that it starts
            let ok = CreateProcessW(wide(exe).as_ptr(), line.as_mut_ptr(), 0, 0, 1, 0x8_0000 | 0x800_0000 | 4, 0, std::ptr::null(), &s.s, &mut o);
            let e = GetLastError();
            DeleteProcThreadAttributeList(l);
            CloseHandle(its_r);
            CloseHandle(its_w);
            if ok == 0 { CloseHandle(r); CloseHandle(w); return Err(format!("{exe}: error {e}")); }
            let job = CreateJobObjectW(0, 0);
            let mut k = [0u64; 18];
            k[2] = 0x2000;
            SetInformationJobObject(job, 9, k.as_ptr(), 144);
            AssignProcessToJobObject(job, o.process);
            ResumeThread(o.thread);
            CloseHandle(o.thread);
            let mut p = Proc { h: o.process, job, pid: o.pid, r, w, i: io(), o: io() };
            if p.i.is_null() || p.o.is_null() { p.hang_up(); p.finish(0); return Err("no memory for the pipes".into()); }
            Ok(p)
        }
    }
    pub fn id(&self) -> u32 { self.pid }
    /// As many bytes as go out now. They are on their way then, one bunch after the other.
    pub fn write(&mut self, b: &[u8]) -> usize {
        if self.w == 0 { return 0; }
        unsafe {
            if (*self.o).busy && done(self.w, self.o).is_err() { return 0; }
            let n = b.len().min(65536);
            std::ptr::copy_nonoverlapping(b.as_ptr(), std::ptr::addr_of_mut!((*self.o).b) as *mut u8, n);
            let ok = WriteFile(self.w, std::ptr::addr_of!((*self.o).b) as *const u8, n as u32, std::ptr::null_mut(), ready(self.o));
            // if there is nobody at the other end any more, reading says so
            if started(self.o, ok) { n } else { 0 }
        }
    }
    /// What has come, until there are more than `most` bytes; false: the other end is gone.
    pub fn read(&mut self, to: &mut Vec<u8>, most: usize) -> bool {
        if self.r == 0 { return false; }
        unsafe {
            loop {
                if (*self.i).busy {
                    match done(self.r, self.i) { Err(()) => return true, Ok(None) => return false, Ok(Some(n)) => to.extend_from_slice(std::slice::from_raw_parts(std::ptr::addr_of!((*self.i).b) as *const u8, n as usize)) }
                }
                let ok = ReadFile(self.r, std::ptr::addr_of_mut!((*self.i).b) as *mut u8, 65536, std::ptr::null_mut(), ready(self.i));
                if !started(self.i, ok) { return false; }
                // enough for now: the bell rings for the rest
                if to.len() > most { return true; }
            }
        }
    }
    /// Nothing more to say
    pub fn hang_up(&mut self) {
        unsafe {
            for (h, i) in [(std::mem::take(&mut self.w), std::mem::replace(&mut self.o, std::ptr::null_mut())), (std::mem::take(&mut self.r), std::mem::replace(&mut self.i, std::ptr::null_mut()))] {
                let mut free = !i.is_null();
                if h != 0 && free && (*i).busy {
                    // what was said last should get there; nobody waits for an answer
                    let mut t = 0;
                    while done(h, i).is_err() && t < 200 { if t == 40 { CancelIoEx(h, &mut (*i).o); } Sleep(5); t += 1; }
                    free = !(*i).busy;
                }
                if h != 0 { CloseHandle(h); }
                if free { HeapFree(GetProcessHeap(), 0, i as *mut u8); }
            }
        }
    }
    /// Wait for the end of it, but not for ever.
    pub fn finish(&mut self, ms: u32) {
        if self.h == 0 { return; }
        unsafe {
            if WaitForSingleObject(self.h, ms) != 0 { TerminateProcess(self.h, 1); WaitForSingleObject(self.h, 2000); }
            CloseHandle(std::mem::take(&mut self.h));
            // that is the end of what it has left behind
            CloseHandle(std::mem::take(&mut self.job));
        }
    }
}
impl Drop for Proc { fn drop(&mut self) { self.hang_up(); self.finish(0); } }
/// Private memory of this process and its children in KiB
pub fn kb(pid: u32) -> u64 {
    unsafe {
        let l = CreateToolhelp32Snapshot(2, 0);
        if l == BAD { return 0; }
        let mut e: Program = std::mem::zeroed();
        e.size = std::mem::size_of::<Program>() as u32;
        let mut all = vec![];
        let mut more = Process32FirstW(l, &mut e);
        while more != 0 { all.push((e.pid, e.parent)); more = Process32NextW(l, &mut e); }
        CloseHandle(l);
        let mut mine = vec![pid];
        let mut i = 0;
        while i < mine.len() { let p = mine[i]; let v: Vec<u32> = all.iter().filter(|x| x.1 == p && !mine.contains(&x.0)).map(|x| x.0).collect(); mine.extend(v); i += 1; }
        mine.iter().map(|p| { let h = OpenProcess(0x1000, 0, *p); if h == 0 { return 0; } let mut c = Counters::default(); c.cb = 80; let r = K32GetProcessMemoryInfo(h, &mut c, 80); CloseHandle(h); if r == 0 { 0 } else { c.private as u64 >> 10 } }).sum()
    }
}
