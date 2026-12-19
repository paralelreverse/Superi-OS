//! Entry point for `org.ultima.Shell.Hub` — Far-right corner Bell icon opening THE HUB.

mod app;

use app::HubApplet;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_applet_hub=info")
        .init();
    cosmic::applet::run::<HubApplet>(())
}
