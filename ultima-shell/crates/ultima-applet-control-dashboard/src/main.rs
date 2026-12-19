//! Entry point for `org.ultima.Shell.ControlDashboard` — Ultima OS right-side
//! bottom-up Control Dashboard (opened exclusively from the `[Wi-Fi | Vol | Battery]` pill).

mod app;
mod backends;
mod widgets;

use app::ControlDashboardApplet;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_applet_control_dashboard=info")
        .init();

    cosmic::applet::run::<ControlDashboardApplet>(())
}
