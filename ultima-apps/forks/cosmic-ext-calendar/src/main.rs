// SPDX-License-Identifier: GPL-3.0-only

mod app;
mod features;
mod shared;
mod ultima;
pub mod config;
pub mod i18n;

pub use shared::error::{Error, Result};

fn main() -> cosmic::iced::Result {
    app::init_runtime();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--notification-worker"))
    {
        if let Err(err) = features::event::notifications::run_worker() {
            tracing::error!("could not start event alert worker: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let flags = app::flags();
    let settings = app::settings(flags.keep_running);
    if flags.keep_running {
        cosmic::app::run_single_instance::<app::AppModel>(settings, flags)
    } else {
        cosmic::app::run::<app::AppModel>(settings, flags)
    }?;
    end_now()
}

/// Ends the app at once. The usual way first takes the window's libraries apart while threads that listen to the
/// window, the clipboard or sound still run, and one of them can crash then.
pub(crate) fn end_now() -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    unsafe { _exit(0) }
}
