//! Entry point for `org.ultima.Assistant` (Ultima Assistant GUI + session D-Bus
//! listener for `OpenWithPrompt` handoffs from the Start Menu and `RankNotification`).

mod app;
mod conversation;

use app::UltimaAssistantApp;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_assistant=info")
        .init();

    let initial_prompt = std::env::args().nth(1);
    cosmic::app::run::<UltimaAssistantApp>(cosmic::app::Settings::default(), initial_prompt)
}
