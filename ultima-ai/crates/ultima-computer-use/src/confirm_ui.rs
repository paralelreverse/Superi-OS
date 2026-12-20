//! Daemon-owned `libcosmic` confirmation dialog subprocess.
//!
//! Spawned directly by `ultima-computer-use` (`--confirm-dialog <step_json> <app_id> <title>`)
//! so untrusted D-Bus callers can never forge `user_confirmed = true`.
//! Exit code `0` = user approved; exit code `1` = user denied/closed.

use crate::guard::PlannedStep;
use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, text, Column, Row};
use cosmic::Element;

pub const CONFIRM_APP_ID: &str = "org.ultima.ComputerUse.Confirm";

#[derive(Debug, Clone)]
pub struct ConfirmFlags {
    pub step_json: String,
    pub app_id: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub enum ConfirmMsg {
    Approve,
    Deny,
}

pub struct ConfirmDialogApp {
    core: Core,
    flags: ConfirmFlags,
    parsed: Option<PlannedStep>,
}

impl cosmic::Application for ConfirmDialogApp {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ConfirmFlags;
    type Message = ConfirmMsg;
    const APP_ID: &'static str = CONFIRM_APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, flags: Self::Flags) -> (Self, Task<Self::Message>) {
        let parsed = serde_json::from_str::<PlannedStep>(&flags.step_json).ok();
        (Self { core, flags, parsed }, Task::none())
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let mut col = Column::new().spacing(12).padding(20).width(Length::Fill);
        col = col
            .push(text("Confirm Visual Computer Use Action").size(18))
            .push(divider::horizontal::default())
            .push(text(format!("Verified active window: {} — {}", self.flags.app_id, self.flags.title)).size(13));

        if let Some(ref step) = self.parsed {
            let action_summary = serde_json::to_string_pretty(&step.action).unwrap_or_default();
            col = col.push(
                container(
                    Column::new()
                        .spacing(6)
                        .push(text(format!("Step #{} · Confidence: {:.0}%", step.step_index, step.confidence * 100.0)).size(13))
                        .push(text(format!("Reason: {}", step.thought)).size(12))
                        .push(text(action_summary).size(11)),
                )
                .padding(12)
                .width(Length::Fill)
                .class(cosmic::theme::Container::Card),
            );
        } else {
            col = col.push(text("Invalid action payload — please deny.").size(13));
        }

        let buttons = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(button::suggested("Approve Action").on_press(ConfirmMsg::Approve))
            .push(button::destructive("Deny & Abort").on_press(ConfirmMsg::Deny));
        col = col.push(buttons);
        col.into()
    }

    fn update(&mut self, msg: Self::Message) -> Task<Self::Message> {
        match msg {
            ConfirmMsg::Approve => {
                if self.parsed.is_some() {
                    std::process::exit(0);
                }
                std::process::exit(1);
            }
            ConfirmMsg::Deny => {
                std::process::exit(1);
            }
        }
    }
}

pub fn run_confirm_dialog(flags: ConfirmFlags) -> cosmic::iced::Result {
    cosmic::app::run::<ConfirmDialogApp>(cosmic::app::Settings::default(), flags)
}
