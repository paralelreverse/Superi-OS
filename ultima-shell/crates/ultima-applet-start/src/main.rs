//! Entry point for `org.ultima.Shell.StartMenu` — Ultima OS bottom-left corner Start Menu.

mod app;
mod key;
mod search_view;

use app::StartMenuApplet;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_applet_start=info")
        .init();

    cosmic::applet::run::<StartMenuApplet>(())
}
