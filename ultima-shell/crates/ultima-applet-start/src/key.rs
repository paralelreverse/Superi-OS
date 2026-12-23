//! The Windows key opens the Start menu: the desktop calls `Toggle` on the session bus
//! (`system_actions`, set in the image's Containerfile).

use crate::app::{Message, APP_ID};
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::futures::{SinkExt, Stream};
use cosmic::iced::Subscription;

struct Key(mpsc::Sender<Message>);

#[zbus::interface(name = "org.ultima.Shell.StartMenu")]
impl Key {
    async fn toggle(&self) {
        let _ = self.0.clone().send(Message::TogglePopup).await;
    }
}

pub fn subscription() -> Subscription<Message> {
    Subscription::run(presses)
}

fn presses() -> impl Stream<Item = Message> {
    cosmic::iced::stream::channel(4, |output: mpsc::Sender<Message>| async move {
        let served = async {
            zbus::connection::Builder::session()?
                .name(APP_ID)?
                .serve_at("/org/ultima/Shell/StartMenu", Key(output))?
                .build()
                .await
        }
        .await;
        // With two screens there are two panels; the first one answers.
        if let Err(e) = &served {
            tracing::info!("the Windows key belongs to another panel: {e}");
        }
        std::future::pending::<()>().await;
        drop(served);
    })
}
