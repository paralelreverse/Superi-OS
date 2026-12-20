//! Ultima Photos (`org.ultima.Photos`): offline-first photo manager reading `user.ultima.*`
//! metadata directly. See `app.rs` for the window and `automation.rs` for
//! `org.ultima.AppAutomation`.

mod app;
mod automation;
mod thumbs;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ultima_photos=info,ultima_photos_core=info".into()),
        )
        .init();
    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(1200.0, 800.0));
    cosmic::app::run::<app::PhotosApp>(settings, ())
}
