//! The part of the Windows API that is used here, by hand: nothing to download, nothing to generate.
#![allow(non_snake_case)]
use std::ffi::c_void;
pub type H = isize;
pub const BAD: H = -1;

#[repr(C)] #[derive(Clone, Copy)] pub struct Rec { pub code: u32, pub flags: u32, pub next: *mut Rec, pub addr: usize, pub n: u32, pub info: [usize; 15] }
#[repr(C)] pub struct Ptrs { pub rec: *mut Rec, pub ctx: *mut c_void }
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct Mbi { pub base: usize, pub alloc: usize, pub aprot: u32, pub part: u16, pub size: usize, pub state: u32, pub prot: u32, pub ty: u32 }
#[repr(C)] #[derive(Default)] pub struct Overlapped { pub a: usize, pub b: usize, pub lo: u32, pub hi: u32, pub ev: H }
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct Time { pub lo: u32, pub hi: u32 }
#[repr(C)] #[derive(Default)] pub struct Info { pub attr: u32, pub made: Time, pub used: Time, pub written: Time, pub vol: u32, pub hi: u32, pub lo: u32, pub links: u32, pub ihi: u32, pub ilo: u32 }
#[repr(C)] pub struct Find { pub attr: u32, pub made: Time, pub used: Time, pub written: Time, pub hi: u32, pub lo: u32, pub r0: u32, pub r1: u32, pub name: [u16; 260], pub alt: [u16; 14] }
#[repr(C)] #[derive(Default)] pub struct Counters { pub cb: u32, pub faults: u32, pub peak: usize, pub ws: usize, pub q: [usize; 4], pub page: usize, pub ppage: usize, pub private: usize, pub pws: usize, pub shared: u64 }
#[repr(C)] #[derive(Default)] pub struct Module { pub base: usize, pub size: u32, pub entry: usize }
#[repr(C)] #[derive(Clone, Copy)] pub struct SockAddr { pub family: u16, pub port: u16, pub ip: [u8; 4], pub zero: [u8; 8] }
#[repr(C)] #[derive(Clone, Copy)] pub struct PollFd { pub fd: usize, pub events: i16, pub revents: i16 }
#[repr(C)] pub struct AddrInfo { pub flags: i32, pub family: i32, pub ty: i32, pub proto: i32, pub len: usize, pub name: *mut u16, pub addr: *mut SockAddr, pub next: *mut AddrInfo }

#[link(name = "kernel32")]
extern "system" {
    pub fn VirtualAlloc(a: usize, n: usize, t: u32, p: u32) -> usize;
    pub fn VirtualFree(a: usize, n: usize, t: u32) -> i32;
    pub fn ReadProcessMemory(p: H, a: usize, to: *mut u8, n: usize, got: *mut usize) -> i32;
    pub fn VirtualProtect(a: usize, n: usize, p: u32, old: *mut u32) -> i32;
    pub fn VirtualQuery(a: usize, b: *mut Mbi, n: usize) -> usize;
    pub fn VirtualUnlock(a: usize, n: usize) -> i32;
    pub fn AddVectoredExceptionHandler(first: u32, h: unsafe extern "system" fn(*mut Ptrs) -> i32) -> usize;
    pub fn GetCurrentProcess() -> H;
    pub fn GetCurrentThreadId() -> u32;
    pub fn SwitchToThread() -> i32;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetTickCount64() -> u64;
    #[cfg_attr(not(feature = "trace"), allow(dead_code))]
    pub fn GetEnvironmentVariableW(n: *const u16, o: *mut u16, k: u32) -> u32;
    pub fn GetLastError() -> u32;
    pub fn GetStdHandle(k: u32) -> H;
    pub fn TerminateProcess(h: H, code: u32) -> i32;
    pub fn GetModuleHandleW(n: *const u16) -> H;
    pub fn GetProcAddress(m: H, n: *const u8) -> usize;
    pub fn CreateFileW(n: *const u16, access: u32, share: u32, sa: usize, how: u32, flags: u32, like: H) -> H;
    pub fn CloseHandle(h: H) -> i32;
    pub fn ReadFile(h: H, b: *mut u8, n: u32, got: *mut u32, o: *mut Overlapped) -> i32;
    pub fn WriteFile(h: H, b: *const u8, n: u32, got: *mut u32, o: *mut Overlapped) -> i32;
    pub fn FlushFileBuffers(h: H) -> i32;
    pub fn CreateHardLinkW(b: *const u16, a: *const u16, sa: usize) -> i32;
    /// size and load, then bytes of memory: all, free, ...
    pub fn GlobalMemoryStatusEx(m: *mut u64) -> i32;
    pub fn GetFileInformationByHandle(h: H, i: *mut Info) -> i32;
    pub fn SetFileInformationByHandle(h: H, class: i32, b: *const c_void, n: u32) -> i32;
    pub fn GetSystemTimeAsFileTime(t: *mut Time);
    pub fn SetFileTime(h: H, made: *const Time, used: *const Time, written: *const Time) -> i32;
    pub fn GetFileAttributesW(n: *const u16) -> u32;
    pub fn FindFirstFileExW(n: *const u16, level: i32, d: *mut Find, op: i32, f: usize, flags: u32) -> H;
    pub fn FindNextFileW(h: H, d: *mut Find) -> i32;
    pub fn FindClose(h: H) -> i32;
    pub fn CreateDirectoryW(n: *const u16, sa: usize) -> i32;
    pub fn RemoveDirectoryW(n: *const u16) -> i32;
    pub fn DeleteFileW(n: *const u16) -> i32;
    pub fn MoveFileExW(a: *const u16, b: *const u16, f: u32) -> i32;
    pub fn GetDiskFreeSpaceExW(n: *const u16, free: *mut u64, total: *mut u64, all: *mut u64) -> i32;
    pub fn CreateFileMappingW(h: H, sa: usize, prot: u32, hi: u32, lo: u32, name: usize) -> H;
    pub fn MapViewOfFile(h: H, access: u32, hi: u32, lo: u32, n: usize) -> usize;
    pub fn UnmapViewOfFile(a: usize) -> i32;
    pub fn DuplicateHandle(sp: H, s: H, tp: H, t: *mut H, access: u32, inherit: i32, opt: u32) -> i32;
    pub fn K32GetProcessMemoryInfo(p: H, c: *mut Counters, n: u32) -> i32;
    pub fn K32QueryWorkingSetEx(p: H, v: *mut [usize; 2], n: u32) -> i32;
    pub fn K32EnumProcessModules(p: H, l: *mut H, n: u32, need: *mut u32) -> i32;
    pub fn K32GetModuleInformation(p: H, m: H, i: *mut Module, n: u32) -> i32;
    pub fn GetProcessTimes(p: H, a: *mut Time, b: *mut Time, k: *mut Time, u: *mut Time) -> i32;
    pub fn CreateThread(sa: usize, stack: usize, f: unsafe extern "system" fn(*mut c_void) -> u32, arg: *mut c_void, flags: u32, id: *mut u32) -> H;
    pub fn GetProcessHeap() -> H;
    pub fn HeapAlloc(h: H, f: u32, n: usize) -> *mut u8;
    pub fn HeapFree(h: H, f: u32, p: *mut u8) -> i32;
}
#[link(name = "bcrypt")]
extern "system" { pub fn BCryptGenRandom(a: usize, b: *mut u8, n: u32, f: u32) -> i32; }
#[link(name = "ws2_32")]
extern "system" {
    pub fn WSAStartup(v: u16, d: *mut u8) -> i32;
    pub fn WSAGetLastError() -> i32;
    pub fn WSADuplicateSocketW(s: usize, pid: u32, i: *mut u32) -> i32;
    pub fn WSASocketW(af: i32, ty: i32, proto: i32, i: *const u32, g: u32, f: u32) -> usize;
    pub fn socket(af: i32, ty: i32, proto: i32) -> usize;
    pub fn ioctlsocket(s: usize, c: i32, v: *mut u32) -> i32;
    pub fn connect(s: usize, a: *const SockAddr, n: i32) -> i32;
    pub fn send(s: usize, b: *const u8, n: i32, f: i32) -> i32;
    pub fn sendto(s: usize, b: *const u8, n: i32, f: i32, a: *const SockAddr, l: i32) -> i32;
    pub fn recvfrom(s: usize, b: *mut u8, n: i32, f: i32, a: *mut SockAddr, l: *mut i32) -> i32;
    pub fn getsockname(s: usize, a: *mut SockAddr, l: *mut i32) -> i32;
    pub fn getsockopt(s: usize, level: i32, k: i32, v: *mut i32, l: *mut i32) -> i32;
    pub fn setsockopt(s: usize, level: i32, k: i32, v: *const i32, l: i32) -> i32;
    pub fn WSAEventSelect(s: usize, e: H, what: i32) -> i32;
    pub fn shutdown(s: usize, how: i32) -> i32;
    pub fn closesocket(s: usize) -> i32;
    pub fn WSAPoll(p: *mut PollFd, n: u32, ms: i32) -> i32;
    pub fn select(n: i32, r: *mut FdSet, w: *mut FdSet, e: *mut FdSet, t: *const [i32; 2]) -> i32;
    pub fn GetAddrInfoW(n: *const u16, s: *const u16, h: *const AddrInfo, o: *mut *mut AddrInfo) -> i32;
    pub fn FreeAddrInfoW(a: *mut AddrInfo);
}
#[repr(C)] pub struct FdSet { pub n: u32, pub fd: [usize; 64] }
/// The registers of a thread: flags at 0x30, stack at 0x98, place in the program at 0xf8
#[repr(C, align(16))] pub struct Context(pub [u8; 1232]);
#[repr(C)] pub struct Startup { pub size: u32, pub text: [usize; 3], pub nums: [u32; 8], pub show: u16, pub res: u16, pub more: usize, pub std: [H; 3] }
#[repr(C)] pub struct Program { pub size: u32, pub used: u32, pub pid: u32, pub heap: usize, pub module: u32, pub threads: u32, pub parent: u32, pub pri: i32, pub flags: u32, pub exe: [u16; 260] }
#[repr(C)] pub struct Started { pub process: H, pub thread: H, pub pid: u32, pub tid: u32 }
/// Zero-terminated UTF-16
pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

// ---- windows, pictures, sound ----
pub type Proc = unsafe extern "system" fn(H, u32, usize, isize) -> isize;
#[repr(C)] pub struct WndClass { pub size: u32, pub style: u32, pub f: Proc, pub cx: i32, pub wx: i32, pub inst: H, pub icon: H, pub cursor: H, pub back: H, pub menu: usize, pub name: *const u16, pub small: H }
#[repr(C)] #[derive(Clone, Copy, Default, PartialEq, Debug)] pub struct Rect { pub l: i32, pub t: i32, pub r: i32, pub b: i32 }
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct Point { pub x: i32, pub y: i32 }
#[repr(C)] #[derive(Clone, Copy, Default)] pub struct Msg { pub wnd: H, pub msg: u32, pub w: usize, pub l: isize, pub time: u32, pub at: Point, pub more: u32 }
#[repr(C)] pub struct Paint { pub dc: H, pub erase: i32, pub rc: Rect, pub restore: i32, pub inc: i32, pub res: [u8; 32] }
#[repr(C)] pub struct Bmi { pub size: u32, pub w: i32, pub h: i32, pub planes: u16, pub bits: u16, pub comp: u32, pub image: u32, pub xp: i32, pub yp: i32, pub used: u32, pub imp: u32, pub mask: [u32; 3] }
#[repr(C)] #[derive(Default)] pub struct Track { pub size: u32, pub flags: u32, pub wnd: H, pub time: u32 }
#[link(name = "user32")]
extern "system" {
    pub fn GetSystemMetrics(i: i32) -> i32;
    pub fn RegisterClassExW(c: *const WndClass) -> u16;
    pub fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: H, menu: H, inst: H, p: usize) -> H;
    pub fn DefWindowProcW(w: H, m: u32, a: usize, b: isize) -> isize;
    pub fn DestroyWindow(w: H) -> i32;
    pub fn ShowWindow(w: H, how: i32) -> i32;
    pub fn SetWindowPos(w: H, after: H, x: i32, y: i32, cx: i32, cy: i32, f: u32) -> i32;
    pub fn GetWindowRect(w: H, r: *mut Rect) -> i32;
    pub fn GetClientRect(w: H, r: *mut Rect) -> i32;
    pub fn AdjustWindowRectEx(r: *mut Rect, style: u32, menu: i32, ex: u32) -> i32;
    pub fn SystemParametersInfoW(a: u32, b: u32, p: *mut Rect, f: u32) -> i32;
    pub fn PeekMessageW(m: *mut Msg, w: H, a: u32, b: u32, f: u32) -> i32;
    pub fn GetMessageW(m: *mut Msg, w: H, a: u32, b: u32) -> i32;
    pub fn TranslateMessage(m: *const Msg) -> i32;
    pub fn DispatchMessageW(m: *const Msg) -> isize;
    pub fn SendMessageTimeoutW(w: H, m: u32, a: usize, b: isize, f: u32, ms: u32, r: *mut usize) -> isize;
    pub fn PostMessageW(w: H, m: u32, a: usize, b: isize) -> i32;
    pub fn MsgWaitForMultipleObjectsEx(n: u32, h: *const H, ms: u32, wake: u32, f: u32) -> u32;
    pub fn GetDC(w: H) -> H;
    pub fn ReleaseDC(w: H, dc: H) -> i32;
    pub fn BeginPaint(w: H, p: *mut Paint) -> H;
    pub fn EndPaint(w: H, p: *const Paint) -> i32;
    pub fn InvalidateRect(w: H, r: *const Rect, erase: i32) -> i32;
    pub fn FillRect(dc: H, r: *const Rect, b: H) -> i32;
    pub fn DrawTextW(dc: H, s: *const u16, n: i32, r: *mut Rect, f: u32) -> i32;
    pub fn SetCapture(w: H) -> H;
    pub fn ReleaseCapture() -> i32;
    pub fn TrackMouseEvent(t: *mut Track) -> i32;
    pub fn ScreenToClient(w: H, p: *mut Point) -> i32;
    pub fn GetKeyState(k: i32) -> i16;
    pub fn SetTimer(w: H, id: usize, ms: u32, f: usize) -> usize;
    pub fn KillTimer(w: H, id: usize) -> i32;
    pub fn LoadCursorW(i: H, n: usize) -> H;
    pub fn LoadIconW(i: H, n: usize) -> H;
    pub fn SetWindowTextW(w: H, s: *const u16) -> i32;
    pub fn MessageBoxW(w: H, s: *const u16, t: *const u16, f: u32) -> i32;
    pub fn GetWindowThreadProcessId(w: H, pid: *mut u32) -> u32;
    pub fn FindWindowExW(parent: H, after: H, class: *const u16, name: *const u16) -> H;
    pub fn SetForegroundWindow(w: H) -> i32;
    pub fn AllowSetForegroundWindow(pid: u32) -> i32;
    pub fn OpenClipboard(w: H) -> i32;
    pub fn CloseClipboard() -> i32;
    pub fn GetClipboardData(f: u32) -> H;
    pub fn IsIconic(w: H) -> i32;
    pub fn IsZoomed(w: H) -> i32;
    pub fn IsWindow(w: H) -> i32;
    pub fn CreatePopupMenu() -> H;
    pub fn AppendMenuW(m: H, f: u32, id: usize, s: *const u16) -> i32;
    pub fn TrackPopupMenu(m: H, f: u32, x: i32, y: i32, z: i32, w: H, r: usize) -> i32;
    pub fn DestroyMenu(m: H) -> i32;
    pub fn MonitorFromWindow(w: H, f: u32) -> H;
    pub fn GetMonitorInfoW(m: H, i: *mut i32) -> i32;
    pub fn SetWindowLongPtrW(w: H, i: i32, v: isize) -> isize;
    pub fn GetWindowLongPtrW(w: H, i: i32) -> isize;
    pub fn ClientToScreen(w: H, p: *mut Point) -> i32;
    pub fn SetCursor(c: H) -> H;
}
#[link(name = "gdi32")]
extern "system" {
    pub fn CreateCompatibleDC(dc: H) -> H;
    pub fn DeleteDC(dc: H) -> i32;
    pub fn CreateDIBSection(dc: H, i: *const Bmi, use_: u32, px: *mut usize, section: H, at: u32) -> H;
    pub fn BitBlt(dc: H, x: i32, y: i32, w: i32, h: i32, from: H, sx: i32, sy: i32, op: u32) -> i32;
    pub fn GdiFlush() -> i32;
    pub fn CreateSolidBrush(c: u32) -> H;
    pub fn DeleteObject(o: H) -> i32;
    pub fn SelectObject(dc: H, o: H) -> H;
    pub fn SetTextColor(dc: H, c: u32) -> u32;
    pub fn SetBkMode(dc: H, m: i32) -> i32;
    pub fn CreateFontW(h: i32, w: i32, e: i32, o: i32, weight: i32, it: u32, un: u32, so: u32, cs: u32, op: u32, cp: u32, q: u32, pf: u32, face: *const u16) -> H;
    pub fn GetDeviceCaps(dc: H, i: i32) -> i32;
    pub fn ExcludeClipRect(dc: H, l: i32, t: i32, r: i32, b: i32) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn LoadLibraryExW(n: *const u16, f: H, flags: u32) -> H;
    pub fn QueryPerformanceCounter(t: *mut i64) -> i32;
    pub fn QueryPerformanceFrequency(t: *mut i64) -> i32;
    pub fn CreateWaitableTimerExW(sa: usize, n: usize, f: u32, access: u32) -> H;
    pub fn SetWaitableTimer(h: H, due: *const i64, period: i32, f: usize, arg: usize, wake: i32) -> i32;
    pub fn CreateEventW(sa: usize, manual: i32, set: i32, n: *const u16) -> H;
    pub fn SetEvent(h: H) -> i32;
    pub fn WaitForMultipleObjects(n: u32, h: *const H, all: i32, ms: u32) -> u32;
    pub fn WaitForSingleObject(h: H, ms: u32) -> u32;
    pub fn GetExitCodeProcess(h: H, c: *mut u32) -> i32;
    pub fn GlobalLock(h: H) -> *const u16;
    pub fn GlobalUnlock(h: H) -> i32;
    pub fn AttachConsole(pid: u32) -> i32;
    pub fn SetStdHandle(k: u32, h: H) -> i32;
    pub fn GetProcessId(h: H) -> u32;
    pub fn SetHandleInformation(h: H, mask: u32, f: u32) -> i32;
    pub fn GetDynamicTimeZoneInformation(t: *mut u16) -> u32;
    pub fn GetLocalTime(t: *mut [u16; 8]);
    pub fn CreateToolhelp32Snapshot(what: u32, pid: u32) -> H;
    pub fn Process32FirstW(s: H, e: *mut Program) -> i32;
    pub fn Process32NextW(s: H, e: *mut Program) -> i32;
    pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> H;
    pub fn Sleep(ms: u32);
    pub fn GetCurrentThread() -> H;
    pub fn GetThreadTimes(t: H, a: *mut Time, b: *mut Time, k: *mut Time, u: *mut Time) -> i32;
    pub fn SetThreadPriority(t: H, p: i32) -> i32;
    pub fn QueryThreadCycleTime(t: H, n: *mut u64) -> i32;
    pub fn SuspendThread(t: H) -> u32;
    pub fn ResumeThread(t: H) -> u32;
    pub fn GetThreadContext(t: H, c: *mut Context) -> i32;
    pub fn CreateProcessW(n: *const u16, line: *mut u16, pa: usize, ta: usize, inherit: i32, flags: u32, env: usize, dir: *const u16, s: *const Startup, o: *mut Started) -> i32;
    pub fn GetUserPreferredUILanguages(flags: u32, n: *mut u32, b: *mut u16, len: *mut u32) -> i32;
    pub fn GetLocaleInfoEx(locale: *const u16, what: u32, b: *mut u16, len: i32) -> i32;
    pub fn SetUnhandledExceptionFilter(f: unsafe extern "system" fn(*mut Ptrs) -> i32) -> usize;
    pub fn SetPriorityClass(p: H, c: u32) -> i32;
    pub fn SetThreadExecutionState(f: u32) -> u32;
    pub fn CopyFileW(a: *const u16, b: *const u16, no: i32) -> i32;
}
#[link(name = "kernel32")]
extern "system" { pub fn SetFileAttributesW(n: *const u16, a: u32) -> i32; }
#[link(name = "ws2_32")]
extern "system" { pub fn WSAIoctl(s: usize, code: u32, i: *const c_void, ni: u32, o: *mut c_void, no: u32, got: *mut u32, ov: usize, done: usize) -> i32; }
/// A function of a library that is only loaded when it is needed; 0 if there is none.
pub fn far(lib: &str, name: &std::ffi::CStr) -> usize { unsafe { let m = LoadLibraryExW(wide(lib).as_ptr(), 0, 0x800); if m == 0 { 0 } else { GetProcAddress(m, name.as_ptr() as *const u8) } } }
