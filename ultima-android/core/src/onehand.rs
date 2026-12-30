//! hands.rs where there is no translator (a browser, other processors): one thread for everything.
use crate::a64::proc::Ctx;
use crate::vm::{Trap, Vm};

pub const MOST: usize = 1;
pub const PAINTERS: usize = 15;
#[derive(Clone, Copy, PartialEq)]
pub enum When { Needed, Chance, Always }
pub fn allow(_: usize, _: When) {}
pub fn bell(_: fn()) {}
pub fn greet(_: fn(usize)) {}
pub fn hello(_: usize) {}
pub fn off_as<R>(_: usize, f: impl FnOnce() -> R) -> R { f() }
pub fn woken(_: &Vm, _: usize, _: bool) {}
pub fn many() -> bool { false }
pub fn alone() -> bool { true }
pub fn still() -> bool { true }
pub fn near() -> bool { true }
pub fn idle() -> bool { false }
pub fn called() -> bool { false }
pub fn call() {}
pub fn more() {}
pub fn mind(_: u64) {}
pub fn halt() {}
pub fn report(_: &Vm) -> Option<String> { None }
pub fn full(_: &mut Vm, _: &mut Ctx, _: u64) {}
pub fn short(_: &mut Vm, _: &mut Ctx, _: u64) {}
pub fn over(_: &mut Vm, _: u64) -> bool { true }
pub fn send(_: &mut Vm, _: &mut Ctx) -> bool { false }
pub fn help(_: &mut Vm, _: u32, _: u64) {}
pub fn others(_: &mut Vm) {}
pub fn eager() -> bool { false }
pub fn breathe(_: &mut Vm) {}
pub fn linger(_: &mut Vm, _: u64) -> bool { false }
pub fn sleep(f: impl FnOnce()) { f() }
pub fn aside<R>(f: impl FnOnce() -> R) -> R { f() }
pub fn under<R>(f: impl FnOnce() -> R) -> R { f() }
pub fn free<R>(_: &mut Vm, f: impl FnOnce() -> R) -> R { f() }
pub fn run<R>(_: &mut Vm, f: impl FnOnce() -> R) -> R { f() }
pub fn hush<R>(f: impl FnOnce(&dyn Fn(usize) -> bool) -> R) -> R { f(&|_| true) }
pub fn helped() -> bool { false }
pub fn calm<R>(f: impl FnOnce() -> R) -> R { f() }
pub fn errand(_: &mut Vm, f: Box<dyn FnOnce() + Send>) -> Trap { f(); Trap::Yield }
pub fn ahead(_: &mut Vm, _: Box<dyn FnOnce() + Send>) -> bool { false }
pub fn landed(_: &mut Vm) -> bool { false }
pub fn back<T: 'static>(_: &mut Vm) -> Result<Option<Option<T>>, Trap> { Ok(None) }
pub fn ship<T: Send + 'static>(_: &mut Vm, _: bool, f: impl FnOnce() -> T + Send + 'static) -> Result<Option<T>, Trap> { Ok(Some(f())) }
