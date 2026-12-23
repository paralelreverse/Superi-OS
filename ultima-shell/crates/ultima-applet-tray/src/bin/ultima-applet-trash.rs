//! `org.ultima.Shell.Trash` — Right-wing corner Trash applet.

use cosmic::app::{Core, Task};
use cosmic::iced::Subscription;
use cosmic::Element;
use std::time::Duration;
use ultima_applet_tray::count_trash_items;

pub const APP_ID: &str = "org.ultima.Shell.Trash";

#[derive(Debug, Clone)]
pub enum Message {
    OpenTrash,
    /// Looks again whether the trash is empty.
    Tick,
}

struct TrashApplet {
    core: Core,
    items: usize,
}

impl cosmic::Application for TrashApplet {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Self::Message>) {
        (Self { core, items: count_trash_items() }, Task::none())
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        cosmic::iced::time::every(Duration::from_secs(4)).map(|_| Message::Tick)
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let icon_name = if self.items > 0 {
            "user-trash-full-symbolic"
        } else {
            "user-trash-symbolic"
        };
        self.core
            .applet
            .icon_button(icon_name)
            .on_press(Message::OpenTrash)
            .into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::OpenTrash => {
                // Files knows the trash by this option; an address like trash:/// opens the home folder.
                if let Ok(mut child) = std::process::Command::new("cosmic-files").arg("--trash").spawn() {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                }
                Task::none()
            }
            Message::Tick => {
                self.items = count_trash_items();
                Task::none()
            }
        }
    }
}

fn main() -> cosmic::iced::Result {
    cosmic::applet::run::<TrashApplet>(())
}
