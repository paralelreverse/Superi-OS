//! `org.ultima.Shell.DownloadsStack` — Aqua Downloads Stack panel applet watching `~/Downloads`.

mod watcher;

use cosmic::app::{Core, Task};
use cosmic::iced::window::Id;
use cosmic::iced::{Length, Limits};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{button, container, scrollable, text, Column};
use cosmic::Element;
use std::path::PathBuf;
use watcher::{scan_recent_downloads, DownloadItem};

pub const APP_ID: &str = "org.ultima.Shell.DownloadsStack";

#[derive(Debug, Clone)]
pub enum Message {
    TogglePopup,
    /// Esc closes the window, like every menu.
    Escape,
    PopupClosed(Id),
    Refresh,
    OpenItem(PathBuf),
    OpenDownloadsFolder,
}

pub struct DownloadsStackApplet {
    core: Core,
    popup: Option<Id>,
    downloads_dir: PathBuf,
    items: Vec<DownloadItem>,
}

impl cosmic::Application for DownloadsStackApplet {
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
        let downloads_dir = dirs::download_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Downloads"));
        let items = scan_recent_downloads(&downloads_dir, 12);
        (
            Self {
                core,
                popup: None,
                downloads_dir,
                items,
            },
            Task::none(),
        )
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> cosmic::iced::Subscription<Self::Message> {
        cosmic::iced::event::listen_with(|event, _, _| match event {
            cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
                key: cosmic::iced::keyboard::Key::Named(cosmic::iced::keyboard::key::Named::Escape),
                ..
            }) => Some(Message::Escape),
            _ => None,
        })
    }

    fn view(&self) -> Element<'_, Self::Message> {
        self.core
            .applet
            .icon_button("folder-download-symbolic")
            .on_press(Message::TogglePopup)
            .into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let mut list = Column::new().spacing(6).width(Length::Fill);
        if self.items.is_empty() {
            list = list.push(text("Downloads is empty").size(13));
        } else {
            for item in &self.items {
                list = list.push(
                    button::text(&item.filename)
                        .width(Length::Fill)
                        .on_press(Message::OpenItem(item.path.clone())),
                );
            }
        }

        let body = container(
            Column::new()
                .spacing(10)
                .padding(12)
                .width(Length::Fixed(300.0))
                .height(Length::Fixed(360.0))
                .push(text("DOWNLOADS").size(12))
                .push(scrollable(list).height(Length::Fill))
                .push(button::text("Open in Files").on_press(Message::OpenDownloadsFolder)),
        );

        // The window is as wide as its content, or a second frame shows around it.
        let size = Limits::NONE.min_width(300.0).max_width(300.0).min_height(1.0).max_height(360.0);
        self.core.applet.popup_container(body).limits(size).into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Escape if self.popup.is_some() => self.update(Message::TogglePopup),
            Message::Escape => Task::none(),
            Message::TogglePopup => {
                if let Some(p) = self.popup.take() {
                    return cosmic::task::message(cosmic::Action::Surface(destroy_popup(p)));
                }
                self.items = scan_recent_downloads(&self.downloads_dir, 12);
                cosmic::task::message(cosmic::Action::Surface(app_popup::<Self>(
                    |_| Default::default(),
                    move |state: &mut Self| {
                        let new_id = Id::unique();
                        state.popup = Some(new_id);
                        let mut settings = state.core.applet.get_popup_settings(
                            state.core.main_window_id().unwrap(),
                            new_id,
                            None,
                            None,
                            None,
                        );
                        settings.positioner.size_limits = Limits::NONE
                            .min_width(300.0)
                            .max_width(300.0)
                            .min_height(360.0)
                            .max_height(360.0);
                        settings
                    },
                    None,
                )))
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
                Task::none()
            }
            Message::Refresh => {
                self.items = scan_recent_downloads(&self.downloads_dir, 12);
                Task::none()
            }
            Message::OpenItem(path) => {
                let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
                Task::none()
            }
            Message::OpenDownloadsFolder => {
                let _ = std::process::Command::new("xdg-open")
                    .arg(&self.downloads_dir)
                    .spawn();
                Task::none()
            }
        }
    }
}

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_applet_downloads=info")
        .init();
    cosmic::applet::run::<DownloadsStackApplet>(())
}
