// SPDX-License-Identifier: GPL-3.0-only

pub mod alarms;
pub mod alerts;
pub mod app;
pub mod i18n;
pub mod preview;
pub mod stopwatch;
pub mod timers;
pub mod ultima;
pub mod world_clocks;

/// Ends the app at once. The usual way first takes the window's libraries apart while threads that listen to the
/// window, the clipboard or sound still run, and one of them can crash then.
pub fn end_now() -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    unsafe { _exit(0) }
}
