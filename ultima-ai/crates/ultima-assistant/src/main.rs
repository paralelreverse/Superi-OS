//! Entry point for `org.ultima.Assistant` (Ultima Assistant GUI + session D-Bus
//! listener for `OpenWithPrompt` handoffs from the Start Menu).

mod app;
mod conversation;

use app::{enqueue_external_prompt, UltimaAssistantApp};
use zbus::{interface, ConnectionBuilder};

struct AssistantDbusService;

#[interface(name = "org.ultima.Assistant")]
impl AssistantDbusService {
    fn open_with_prompt(&self, prompt: &str) {
        enqueue_external_prompt(prompt.to_string());
    }
}

fn spawn_dbus_listener() {
    std::thread::spawn(|| {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            if let Ok(_conn) = ConnectionBuilder::session()
                .and_then(|b| b.name("org.ultima.Assistant"))
                .and_then(|b| b.serve_at("/org/ultima/Assistant", AssistantDbusService))
                .expect("assistant dbus builder")
                .build()
                .await
            {
                tracing::info!("ultima-assistant listening on org.ultima.Assistant");
                std::future::pending::<()>().await;
            }
        });
    });
}

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_assistant=info")
        .init();

    spawn_dbus_listener();
    let initial_prompt = std::env::args().nth(1);
    cosmic::app::run::<UltimaAssistantApp>(cosmic::app::Settings::default(), initial_prompt)
}
