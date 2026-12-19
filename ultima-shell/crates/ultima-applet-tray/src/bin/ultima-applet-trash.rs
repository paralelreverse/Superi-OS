//! `org.ultima.Shell.Trash` — Right-wing corner Trash applet.

use cosmic::app::{Core, Task};
use cosmic::Element;
use ultima_applet_tray::count_trash_items;

pub const APP_ID: &str = "org.ultima.Shell.Trash";

#[derive(Debug, Clone)]
pub enum Message {
    OpenTrash,
}

struct TrashApplet {
    core: Core,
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
        (Self { core }, Task::none())
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let icon_name = if count_trash_items() > 0 {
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
                let _ = std::process::Command::new("cosmic-files")
                    .arg("trash:///")
                    .spawn();
                Task::none()
            }
        }
    }
}

fn main() -> cosmic::iced::Result {
    cosmic::applet::run::<TrashApplet>(())
}
