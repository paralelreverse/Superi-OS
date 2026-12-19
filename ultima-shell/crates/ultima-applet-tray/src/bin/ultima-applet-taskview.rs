//! `org.ultima.Shell.TaskView` — Left-wing Task View (`Win+Tab`) multitasking trigger.

use cosmic::app::{Core, Task};
use cosmic::Element;

pub const APP_ID: &str = "org.ultima.Shell.TaskView";

#[derive(Debug, Clone)]
pub enum Message {
    OpenTaskView,
}

struct TaskViewApplet {
    core: Core,
}

impl cosmic::Application for TaskViewApplet {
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
        self.core
            .applet
            .icon_button("view-grid-symbolic")
            .on_press(Message::OpenTaskView)
            .into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::OpenTaskView => {
                let _ = std::process::Command::new("cosmic-workspaces").spawn();
                Task::none()
            }
        }
    }
}

fn main() -> cosmic::iced::Result {
    cosmic::applet::run::<TaskViewApplet>(())
}
