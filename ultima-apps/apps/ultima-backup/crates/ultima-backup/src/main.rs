//! Ultima Backup & Recovery (`org.ultima.Backup`).
//!
//! - `ultima-backup`: the window.
//! - `ultima-backup --scheduled`: headless automatic backup, run by the
//!   `ultima-backup-auto` systemd user timer and path units.

mod app;
mod automation;
mod awake;
mod ops;

use std::sync::{Arc, Mutex};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_backup=info")
        .init();

    if std::env::args().skip(1).any(|a| a == "--scheduled") {
        std::process::exit(ops::run_scheduled());
    }

    let shared = Arc::new(Mutex::new(automation::Shared::default()));
    automation::spawn_service(shared.clone());

    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(1000.0, 680.0));
    if let Err(e) = cosmic::app::run::<app::BackupApp>(settings, shared) {
        eprintln!("ultima-backup: {e}");
        std::process::exit(1);
    }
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
