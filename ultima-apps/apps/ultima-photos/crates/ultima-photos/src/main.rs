//! Ultima Photos (`org.ultima.Photos`): offline-first photo manager reading `user.ultima.*`
//! metadata directly. See `app.rs` for the window and `automation.rs` for
//! `org.ultima.AppAutomation`.

mod app;
mod automation;
mod thumbs;
mod viewer;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ultima_photos=info,ultima_photos_core=info".into()),
        )
        .init();
    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(1080.0, 680.0));
    let files = std::env::args().skip(1).filter_map(|a| viewer::file_of(&a)).collect();
    cosmic::app::run::<app::PhotosApp>(settings, files)?;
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
