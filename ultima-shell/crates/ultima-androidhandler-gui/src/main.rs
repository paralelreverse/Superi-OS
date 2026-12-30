//! The window that opens for an `.apk` file: what is it, may it go on the internet, may it see files.
//!
//! `ultima-androidbox` does the work. This window only asks.

use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, icon, text, toggler, Column, Row};
use cosmic::{Application, Element};
use serde::Deserialize;
use std::process::Command;

pub const APP_ID: &str = "org.ultima.AndroidHandler";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Found {
    ok: bool,
    message: String,
    at: String,
    package: String,
    name: String,
    version: String,
    installed: Option<String>,
    icon: String,
    wants_internet: bool,
    wants_files: bool,
    can_open: bool,
}

fn read(output: &str) -> Result<Found, String> {
    let line = output.lines().rev().find(|l| l.starts_with('{')).ok_or("Android apps cannot be installed now.")?;
    let f: Found = serde_json::from_str(line).map_err(|e| e.to_string())?;
    if f.ok { Ok(f) } else { Err(f.message) }
}

fn ask(args: &[String]) -> Result<Found, String> {
    let out = Command::new("ultima-androidbox").args(args).output().map_err(|e| format!("Android apps cannot be installed now: {e}"))?;
    read(&String::from_utf8_lossy(&out.stdout))
}

fn install_args(f: &Found, file: &str, internet: bool, files: bool) -> Vec<String> {
    let mut a = vec!["install".to_string(), f.at.clone(), file.to_string()];
    if internet && f.wants_internet {
        a.push("--network".into());
    }
    if files && f.wants_files {
        a.push("--files".into());
    }
    a
}

#[derive(Debug, Clone)]
pub enum Message {
    Looked(Result<Found, String>),
    /// The app's icon is loaded beside the window, and nothing draws the window again when it is there.
    Again,
    Internet(bool),
    Files(bool),
    Install,
    Installed(Result<Found, String>),
    Open,
    Close,
}

enum Step {
    Looking,
    Asking,
    Installing,
    Done,
    Failed(String),
}

pub struct AndroidHandler {
    core: Core,
    file: String,
    step: Step,
    found: Found,
    /// Kept here: its file moves when the app is installed.
    icon: Option<icon::Handle>,
    internet: bool,
    files: bool,
}

impl AndroidHandler {
    fn forget(&self) {
        if !self.found.at.is_empty() && !matches!(self.step, Step::Installing | Step::Done) {
            let _ = Command::new("ultima-androidbox").args(["forget", &self.found.at]).status();
        }
    }
}

impl Application for AndroidHandler {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = String;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn on_close_requested(&self, id: cosmic::iced::window::Id) -> Option<Message> {
        if self.core.main_window_id() == Some(id) {
            self.forget();
            end_now();
        }
        None
    }

    fn init(core: Core, file: String) -> (Self, Task<Message>) {
        let args = vec!["look".to_string(), file.clone()];
        let app = Self { core, file, step: Step::Looking, found: Found::default(), icon: None, internet: true, files: false };
        (app, Task::perform(async move { ask(&args) }, |r| cosmic::Action::App(Message::Looked(r))))
    }

    fn view(&self) -> Element<'_, Message> {
        let mut body = Column::new().spacing(14).padding(20).width(Length::Fill);
        let f = &self.found;
        if !f.name.is_empty() {
            let version = match &f.installed {
                Some(old) if *old == f.version => format!("Version {}, installed already", f.version),
                Some(old) => format!("Version {} (installed: {old})", f.version),
                None => format!("Version {}", f.version),
            };
            let mut head = Row::new().spacing(14).align_y(Alignment::Center);
            if let Some(i) = &self.icon {
                head = head.push(icon::icon(i.clone()).size(56));
            }
            body = body.push(head.push(Column::new().spacing(2).push(text(&f.name).size(20)).push(text(version).size(12))));
        } else {
            body = body.push(text("Android app").size(20));
        }
        let close = |label: &'static str| button::standard(label).on_press(Message::Close);
        match &self.step {
            Step::Looking => body.push(text("Looking at the file…")).into(),
            Step::Installing => body.push(text("Installing…").size(15)).into(),
            Step::Failed(why) => body
                .push(container(text(why).size(13)).padding(12).width(Length::Fill).class(cosmic::theme::Container::Card))
                .push(close("Close"))
                .into(),
            Step::Done => {
                let what = if f.can_open { "It is installed. You find it in the Start menu." } else { "It is installed. It has no window of its own and works for other apps." };
                let mut buttons = Row::new().spacing(10);
                if f.can_open {
                    buttons = buttons.push(button::suggested("Open").on_press(Message::Open));
                }
                body.push(text(what).size(15)).push(buttons.push(close("Close"))).into()
            }
            Step::Asking => {
                body = body.push(
                    container(
                        text("Only go on if you trust where it came from. It runs shut off from the rest of the PC: it does not see your files, your other apps or your passwords. You can change what it may do later in Settings, under Apps.").size(12),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .class(cosmic::theme::Container::Card),
                );
                // An update keeps what was chosen for the app before.
                if f.installed.is_none() {
                    let row = |on: bool, what: &'static str, message: fn(bool) -> Message| {
                        Row::new().spacing(12).align_y(Alignment::Center).push(toggler(on).on_toggle(message)).push(text(what).size(13))
                    };
                    if f.wants_internet {
                        body = body.push(row(self.internet, "It may use the internet", Message::Internet));
                    }
                    if f.wants_files {
                        body = body.push(row(self.files, "It may see and change Documents, Downloads, Music, Pictures and Videos", Message::Files));
                    }
                }
                let label = if f.installed.is_some() { "Update" } else { "Install" };
                body.push(
                    Row::new()
                        .spacing(10)
                        .push(button::suggested(label).on_press(Message::Install))
                        .push(button::text("Cancel").on_press(Message::Close)),
                )
                .into()
            }
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Looked(Ok(f)) => {
                self.icon = std::fs::read(&f.icon).ok().map(icon::from_raster_bytes);
                self.found = f;
                self.step = Step::Asking;
                return Task::batch([120, 150, 300].map(|ms| {
                    Task::perform(async move { std::thread::sleep(std::time::Duration::from_millis(ms)) }, |()| cosmic::Action::App(Message::Again))
                }));
            }
            Message::Again => {}
            Message::Looked(Err(e)) => self.step = Step::Failed(e),
            Message::Installed(Ok(_)) => self.step = Step::Done,
            Message::Installed(Err(e)) => {
                self.step = Step::Failed(e);
                self.forget();
            }
            Message::Internet(on) => self.internet = on,
            Message::Files(on) => self.files = on,
            Message::Install => {
                self.step = Step::Installing;
                let args = install_args(&self.found, &self.file, self.internet, self.files);
                return Task::perform(async move { ask(&args) }, |r| cosmic::Action::App(Message::Installed(r)));
            }
            Message::Open => {
                // Not a child of this window, which is about to go.
                match Command::new("setsid").args(["--fork", "ultima-androidbox", "run", &self.found.package]).status() {
                    Ok(_) => end_now(),
                    Err(e) => self.step = Step::Failed(format!("It could not be opened: {e}")),
                }
            }
            Message::Close => {
                self.forget();
                end_now();
            }
        }
        Task::none()
    }
}

fn main() -> cosmic::iced::Result {
    let file = std::env::args().nth(1).unwrap_or_default();
    let size = cosmic::iced::Size::new(520.0, 390.0);
    cosmic::app::run::<AndroidHandler>(cosmic::app::Settings::default().size(size), file)?;
    end_now()
}

/// Ends the app at once. The usual way first takes the window's libraries apart while threads that listen to the
/// window, the clipboard or sound still run, and one of them can crash then.
fn end_now() -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    unsafe { _exit(0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_the_answers() {
        let f = read("noise\n{\"ok\":true,\"at\":\"/x/.new-1\",\"package\":\"a.b\",\"name\":\"A\",\"version\":\"1\",\"installed\":null,\"wants_internet\":true}\n").unwrap();
        assert_eq!(install_args(&f, "/x/a.apk", true, true), ["install", "/x/.new-1", "/x/a.apk", "--network"]);
        assert_eq!(install_args(&f, "/x/a.apk", false, true), ["install", "/x/.new-1", "/x/a.apk"]);
        assert_eq!(read("{\"ok\":false,\"message\":\"No.\"}"), Err("No.".into()));
        assert!(read("").is_err());
        assert!(read("{\"ok\":true,\"package\":\"a.b\",\"name\":\"A\"}").is_ok());
    }
}
