//! Ultima Music (`org.ultima.Music`): local music library, GStreamer playback, MPRIS2 player
//! and a live Lyrics & Spoken Transcript panel.

mod app;
mod automation;
mod cli;
mod library;
mod lyrics;
mod mpris;
mod player;
mod playlist;
mod queue;
mod tags;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("ultima_music=info")),
        )
        .init();

    let args = cli::parse(std::env::args().skip(1));
    // One window: hand a file to the running instance instead of opening a second one.
    if automation::forward_to_running_instance(args.files.first().map(|p| p.as_path()), args.start_sec) {
        return Ok(());
    }

    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(1080.0, 680.0))
        .size_limits(cosmic::iced::Limits::NONE.min_width(760.0).min_height(560.0));
    cosmic::app::run::<app::App>(settings, args)?;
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
