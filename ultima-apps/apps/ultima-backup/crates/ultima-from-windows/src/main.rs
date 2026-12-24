//! "From Windows" (`org.ultima.FromWindows`): what is in the Windows on this PC, shortcuts to its files, its
//! programs in ProtOS, moving everything over, and at the very end deleting Windows. The work is done by
//! `ultima-port` and, with administrator rights, `ultima-port-helper`; this is only the window.

mod app;
mod ops;

fn main() {
    tracing_subscriber::fmt().with_env_filter("ultima_from_windows=info").init();
    let settings = cosmic::app::Settings::default().size(cosmic::iced::Size::new(1000.0, 680.0));
    if let Err(e) = cosmic::app::run::<app::FromWindows>(settings, ()) {
        eprintln!("ultima-from-windows: {e}");
        std::process::exit(1);
    }
    end_now()
}

/// Ends the app at once. The usual way first takes the window's libraries apart while threads that listen to the
/// window or the clipboard still run, and one of them can crash then.
pub(crate) fn end_now() -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    unsafe { _exit(0) }
}
