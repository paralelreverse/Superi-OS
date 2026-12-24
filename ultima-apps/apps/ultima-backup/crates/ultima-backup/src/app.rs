//! The window: 210px sidebar with a gold bar on the active page (mockup 377), and the
//! Dashboard, Automated Backups, System Rollbacks, Factory Reset & Recovery and Storage
//! Destinations pages.

use crate::automation::{SharedState, UiCommand};
use crate::ops::{self, SystemSnapshot};
use chrono::Local;
use cosmic::app::{Core, Task};
use cosmic::iced::widget::container::Style as ContainerStyle;
use cosmic::iced::{Alignment, Background, Border, Color, Length, Subscription};
use cosmic::widget::{button, container, divider, scrollable, secure_input, text, text_input, toggler, Column, Row};
use cosmic::Element;
use std::time::Duration;
use ultima_backup_core::bootc::{Deployment, Slot};
use ultima_backup_core::borg::{CreateSummary, RepoListing};
use ultima_backup_core::config::{passphrase_problem, BackupConfig, Interval};
use ultima_backup_core::confirm::{reset_confirmed, RESET_PHRASE};
use ultima_backup_core::drives::{backup_candidates, Drive};
use ultima_backup_core::factory_reset::FactoryResetState;
use ultima_backup_core::format::{human_bytes, time_until, timestamp_to_day, timestamp_to_display, unix_to_display};
use ultima_backup_core::greenboot::GreenbootStatus;
use ultima_backup_core::privileged::HelperVerb;

pub const SIDEBAR_WIDTH: f32 = 210.0;

/// A page that is opened starts at its top, not where the one before was scrolled to.
fn to_the_top() -> Task<Message> {
    cosmic::iced::widget::scrollable::scroll_to(
        cosmic::iced::widget::Id::new("page"),
        cosmic::iced::widget::scrollable::AbsoluteOffset { x: None, y: Some(0.0) },
    )
}

fn gold() -> Color {
    Color::from_rgb8(0xD4, 0xA8, 0x53)
}

fn gold_bar(_: &cosmic::Theme) -> ContainerStyle {
    ContainerStyle {
        background: Some(Background::Color(gold())),
        border: Border {
            radius: 2.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn chip<'a>(label: impl Into<String>, highlighted: bool) -> Element<'a, Message> {
    let border_color = if highlighted {
        gold()
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.25)
    };
    container(text(label.into()).size(11))
        .padding([2, 10])
        .class(cosmic::theme::Container::custom(move |_| ContainerStyle {
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 10.0.into(),
            },
            ..Default::default()
        }))
        .into()
}

fn card<'a>(content: Column<'a, Message, cosmic::Theme, cosmic::Renderer>) -> Element<'a, Message> {
    container(content.spacing(10))
        .padding(16)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card)
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Backups,
    Rollbacks,
    Reset,
    Destinations,
}

impl Page {
    const ALL: [Page; 5] = [
        Page::Dashboard,
        Page::Backups,
        Page::Rollbacks,
        Page::Reset,
        Page::Destinations,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Dashboard => "Overview",
            Page::Backups => "Your files",
            Page::Rollbacks => "Earlier versions",
            Page::Reset => "Reset this PC",
            Page::Destinations => "Backup drives",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Page::Dashboard => "dashboard",
            Page::Backups => "backups",
            Page::Rollbacks => "rollbacks",
            Page::Reset => "reset",
            Page::Destinations => "destinations",
        }
    }

    fn from_id(id: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.id() == id)
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Navigate(Page),
    Refresh,
    SystemLoaded(Box<SystemSnapshot>),
    ArchivesLoaded(Result<RepoListing, String>),
    BackUpNow,
    BackupFinished(Box<(BackupConfig, Result<CreateSummary, String>)>),
    Browse(Option<String>),
    BrowseFinished(Result<String, String>),
    CloseBrowse,
    ChooseDrive(String),
    MountDrive(String),
    MountFinished(Result<(), String>),
    PassphraseInput(String),
    PassphraseConfirmInput(String),
    TogglePassphraseVisible,
    SetUpRepo,
    SetupFinished(Result<String, String>),
    SetAutomatic(bool),
    SetInterval(Interval),
    RequestRollback,
    CancelRollback,
    ConfirmRollback,
    RollbackFinished(Result<(), String>),
    RestartNow,
    RestartFinished(Result<(), String>),
    ShowResetPrompt,
    ResetInput(String),
    CancelResetPrompt,
    ConfirmReset,
    ResetRequested(Result<(), String>),
    CancelPendingReset,
    CancelPendingFinished(Result<(), String>),
    DismissNotice,
    PollAutomation,
}

pub struct BackupApp {
    core: Core,
    shared: SharedState,
    page: Page,
    config: BackupConfig,
    system: Option<SystemSnapshot>,
    archives: Option<Result<RepoListing, String>>,
    refreshing: bool,
    busy: Option<String>,
    notice: Option<(bool, String)>,
    browse_mount: Option<String>,
    passphrase: String,
    passphrase_confirm: String,
    passphrase_hidden: bool,
    rollback_confirm: bool,
    rollback_done: bool,
    reset_prompt: bool,
    reset_input: String,
}

fn perform<T, F>(work: F, to_msg: fn(T) -> Message) -> Task<Message>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    Task::perform(ops::blocking(work), move |r| cosmic::Action::App(to_msg(r)))
}

impl BackupApp {
    fn drive(&self) -> Option<&Drive> {
        self.system.as_ref()?.backup_drive(&self.config)
    }

    fn repo_present(&self) -> bool {
        self.system.as_ref().map(|s| s.repo_present).unwrap_or(false)
    }

    fn drive_name(&self) -> String {
        self.drive()
            .map(Drive::display_name)
            .or_else(|| self.config.drive_label.clone())
            .unwrap_or_else(|| "your backup drive".to_string())
    }

    fn set_notice(&mut self, ok: bool, message: impl Into<String>) {
        self.notice = Some((ok, message.into()));
    }

    fn refresh(&mut self) -> Task<Message> {
        if self.refreshing {
            return Task::none();
        }
        self.refreshing = true;
        let cfg = self.config.clone();
        perform(move || Box::new(ops::load_system(&cfg)), Message::SystemLoaded)
    }

    fn load_archives(&self) -> Task<Message> {
        let (Some(drive), true) = (self.drive().cloned(), self.repo_present()) else {
            return Task::none();
        };
        let cfg = self.config.clone();
        perform(move || ops::list_archives(&cfg, &drive), Message::ArchivesLoaded)
    }

    fn privileged(&mut self, verb: HelperVerb, busy: &str, done: fn(Result<(), String>) -> Message) -> Task<Message> {
        if self.busy.is_some() {
            return Task::none();
        }
        self.busy = Some(busy.to_string());
        perform(move || ops::run_privileged(verb), done)
    }

    fn sync_shared(&self) {
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        shared.active_page = self.page.id().to_string();
        let system = self.system.as_ref();
        let drive = self.drive();
        let status = serde_json::json!({
            "page": self.page.id(),
            "busy": self.busy,
            "backup": {
                "drive": self.config.drive_label,
                "drive_connected": drive.map(|d| d.mountpoint.is_some()).unwrap_or(false),
                "drive_free_bytes": drive.and_then(|d| d.avail),
                "encrypted_repository_ready": self.repo_present(),
                "automatic": self.config.automatic,
                "interval": self.config.interval,
                "last_success_unix": self.config.last_success_unix,
                "last_summary": self.config.last_summary,
                "last_error": self.config.last_error,
                "next_due_unix": self.config.next_due(),
                "archives": self.archives.as_ref().and_then(|a| a.as_ref().ok()).map(|l| &l.archives),
            },
            "rollback": system.and_then(|s| s.rollback.as_ref().ok()),
            "greenboot": system.map(|s| s.greenboot),
            "factory_reset": system.map(|s| s.reset),
        });
        shared.status_json = status.to_string();
    }

    // ---------- views ----------

    fn sidebar(&self) -> Element<'_, Message> {
        let mut col = Column::new()
            .spacing(4)
            .width(Length::Fill)
            .push(text("Backup & Recovery").size(16))
            .push(text("Safety nets for your files and system").size(11))
            .push(divider::horizontal::default());
        for page in Page::ALL {
            let active = self.page == page;
            let bar = container(text(" "))
                .width(Length::Fixed(3.0))
                .height(Length::Fixed(28.0));
            let bar = if active {
                bar.class(cosmic::theme::Container::custom(gold_bar))
            } else {
                bar
            };
            let btn = if active {
                button::standard(page.label())
            } else {
                button::text(page.label())
            };
            col = col.push(
                Row::new()
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .push(bar)
                    .push(btn.width(Length::Fill).on_press(Message::Navigate(page))),
            );
        }
        col = col
            .push(container(text("")).height(Length::Fill))
            .push(divider::horizontal::default())
            .push(text(self.drive_status_line()).size(11))
            .push(text(self.protection_line()).size(11));
        container(col)
            .padding(10)
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .into()
    }

    fn drive_status_line(&self) -> String {
        match self.drive() {
            Some(d) if d.mountpoint.is_some() => match d.avail {
                Some(free) => format!("USB Drive: {} ({} free)", d.display_name(), human_bytes(free)),
                None => format!("USB Drive: {}", d.display_name()),
            },
            Some(d) => format!("USB Drive: {} (not opened)", d.display_name()),
            None => match &self.config.drive_label {
                Some(l) => format!("USB Drive: {l} (unplugged)"),
                None => "No backup drive chosen".to_string(),
            },
        }
    }

    fn protection_line(&self) -> String {
        let Some(sys) = &self.system else {
            return "Checking system…".to_string();
        };
        match (sys.greenboot, &sys.rollback) {
            (GreenbootStatus::Failed, _) => "⚠ This start had a problem".to_string(),
            (_, Ok(_)) if sys.greenboot.is_ok() => "The system is fine".to_string(),
            (_, Ok(_)) => "An earlier version can be started".to_string(),
            (_, Err(_)) => "No earlier versions here".to_string(),
        }
    }

    fn header<'a>(&self, title: &'a str, subtitle: &'a str) -> Element<'a, Message> {
        Column::new()
            .spacing(2)
            .push(text(title).size(22))
            .push(text(subtitle).size(12))
            .into()
    }

    fn banner(&self) -> Option<Element<'_, Message>> {
        if let Some(busy) = &self.busy {
            return Some(card(Column::new().push(text(format!("⏳ {busy}")).size(13))));
        }
        let (ok, msg) = self.notice.as_ref()?;
        let icon = if *ok { "✓" } else { "⚠" };
        Some(card(
            Column::new().push(
                Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(text(format!("{icon} {msg}")).size(13).width(Length::Fill))
                    .push(button::text("Dismiss").on_press(Message::DismissNotice)),
            ),
        ))
    }

    fn backup_status_chip(&self) -> (String, bool) {
        if self.config.drive_uuid().is_none() {
            return ("Not set up".into(), false);
        }
        match self.drive() {
            None => return ("Drive unplugged".into(), false),
            Some(d) if d.mountpoint.is_none() => return ("Drive not opened".into(), false),
            Some(_) => {}
        }
        if !self.repo_present() {
            return ("Needs set-up".into(), false);
        }
        if self.config.last_error.is_some() {
            return ("Last backup failed".into(), false);
        }
        match self.config.last_success_unix {
            Some(last) if ops::now_unix() < last + self.config.interval.secs() * 2 => ("Current · Encrypted".into(), true),
            Some(_) => ("Out of date · Encrypted".into(), false),
            None => ("No backups yet · Encrypted".into(), false),
        }
    }

    fn file_backup_card(&self) -> Element<'_, Message> {
        let (status, good) = self.backup_status_chip();
        let ready = self.repo_present() && self.busy.is_none();
        let last = match self.config.last_success_unix {
            Some(t) => format!(
                "Last backup: {}{}",
                unix_to_display(t as i64, &Local),
                self.config
                    .last_summary
                    .as_ref()
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default()
            ),
            None => "Last backup: never".to_string(),
        };
        let next = if !self.config.automatic {
            "Next backup: automatic backups are off".to_string()
        } else if self.drive().and_then(|d| d.mountpoint.as_ref()).is_none() {
            format!("Next backup: when {} is plugged in", self.drive_name())
        } else {
            match self.config.next_due() {
                Some(due) => format!("Next backup: {}", time_until(ops::now_unix(), due)),
                None => "Next backup: not scheduled".to_string(),
            }
        };
        let scope = if self.config.sources.is_empty() {
            "What: your home folder, without temporary files and the trash".to_string()
        } else {
            format!("What: {}", self.config.sources.join(", "))
        };

        let mut back_up = button::suggested("Back Up Now");
        if ready {
            back_up = back_up.on_press(Message::BackUpNow);
        }
        let mut browse = button::standard("Browse Files to Restore");
        if ready {
            browse = browse.on_press(Message::Browse(None));
        }
        let mut col = Column::new()
            .push(
                Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(text("Backup of your files").size(16).width(Length::Fill))
                    .push(chip(status, good)),
            )
            .push(text(last).size(13))
            .push(text(next).size(13))
            .push(text(scope).size(12));
        if let Some(err) = &self.config.last_error {
            col = col.push(text(format!("⚠ {err}")).size(12));
        }
        col = col.push(
            Row::new()
                .spacing(8)
                .push(back_up)
                .push(browse)
                .push(button::text("Configure Backup…").on_press(Message::Navigate(Page::Backups))),
        );
        if let Some(mp) = &self.browse_mount {
            col = col.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(text(format!("Backup open read-only at {mp}")).size(12).width(Length::Fill))
                    .push(button::text("Close Backup").on_press(Message::CloseBrowse)),
            );
        }
        card(col)
    }

    fn deployment_row(&self, d: &Deployment) -> Element<'_, Message> {
        let version = d.version.clone().unwrap_or_else(|| "unknown version".into());
        let title = match d.slot {
            Slot::Staged => format!("Update ready after restart · {version}"),
            Slot::Booted => format!("Current system · {version}"),
            Slot::Rollback => format!("Previous system · {version}"),
            Slot::Other => format!("Older system · {version}"),
        };
        let mut sub = Vec::new();
        if let Some(t) = &d.timestamp {
            sub.push(timestamp_to_display(t, &Local));
        }
        if d.pinned {
            sub.push("pinned".into());
        }
        let marker = if d.slot == Slot::Booted { "●" } else { "○" };
        let mut row = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(text(marker).size(16))
            .push(
                Column::new()
                    .spacing(2)
                    .width(Length::Fill)
                    .push(text(title).size(13))
                    .push(text(sub.join(" · ")).size(11)),
            );
        if d.slot == Slot::Rollback && !self.rollback_confirm && !self.rollback_done {
            let queued = self
                .system
                .as_ref()
                .and_then(|s| s.rollback.as_ref().ok())
                .map(|s| s.rollback_queued)
                .unwrap_or(false);
            if !queued {
                let day = d
                    .timestamp
                    .as_deref()
                    .and_then(|t| timestamp_to_day(t, &Local))
                    .map(|day| format!("Roll Back to {day}"))
                    .unwrap_or_else(|| "Roll Back".to_string());
                let mut b = button::standard(day);
                if self.busy.is_none() {
                    b = b.on_press(Message::RequestRollback);
                }
                row = row.push(b);
            }
        }
        row.into()
    }

    fn rollback_card(&self) -> Element<'_, Message> {
        let mut col = Column::new();
        let greenboot = self.system.as_ref().map(|s| s.greenboot).unwrap_or(GreenbootStatus::Unknown);
        col = col.push(
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(text("Earlier versions of ProtOS").size(16).width(Length::Fill))
                .push(chip(greenboot.label(), greenboot.is_ok())),
        );
        match self.system.as_ref().map(|s| &s.rollback) {
            None => col = col.push(text("Looking for earlier versions…").size(13)),
            Some(Err(e)) => col = col.push(text(e.clone()).size(13)),
            Some(Ok(status)) => {
                if status.rollback_queued {
                    col = col.push(text("The previous version starts after the next restart.").size(13)).push(
                        Row::new()
                            .spacing(8)
                            .push(button::suggested("Restart Now").on_press(Message::RestartNow))
                            .push(button::text("Stay with this version").on_press(Message::RequestRollback)),
                    );
                }
                for d in &status.deployments {
                    col = col.push(self.deployment_row(d));
                }
                if status.rollback_target().is_none() && !status.rollback_queued {
                    col = col.push(text("None yet. One appears after the first update.").size(12));
                }
            }
        }
        if self.rollback_confirm {
            col = col
                .push(divider::horizontal::default())
                .push(text("Switch back to the previous system at the next restart? Your files and apps stay. System settings changed since that update go back to how they were.").size(13))
                .push(
                    Row::new()
                        .spacing(8)
                        .push(button::destructive("Roll Back").on_press(Message::ConfirmRollback))
                        .push(button::text("Cancel").on_press(Message::CancelRollback)),
                );
        }
        if self.rollback_done {
            col = col
                .push(divider::horizontal::default())
                .push(text("Done. Restart to finish rolling back.").size(13))
                .push(button::suggested("Restart Now").on_press(Message::RestartNow));
        }
        card(col)
    }

    fn recovery_card(&self) -> Element<'_, Message> {
        card(
            Column::new()
                .push(text("Reset this PC").size(16))
                .push(text("Erases your files, apps and settings, and starts ProtOS fresh. Back up first.").size(12))
                .push(button::standard("More…").on_press(Message::Navigate(Page::Reset))),
        )
    }

    fn page_shell<'a>(&'a self, header: Element<'a, Message>, cards: Vec<Element<'a, Message>>) -> Element<'a, Message> {
        let mut col = Column::new().spacing(14).padding(20).width(Length::Fill).push(header);
        if let Some(b) = self.banner() {
            col = col.push(b);
        }
        for c in cards {
            col = col.push(c);
        }
        scrollable(col).id(cosmic::iced::widget::Id::new("page")).height(Length::Fill).into()
    }

    fn dashboard(&self) -> Element<'_, Message> {
        self.page_shell(
            self.header("Overview", "Your files, your system, and a way back."),
            vec![self.file_backup_card(), self.rollback_card(), self.recovery_card()],
        )
    }

    fn backups_page(&self) -> Element<'_, Message> {
        let mut cards = vec![self.file_backup_card()];

        // Drive and set-up.
        let mut setup = Column::new().push(text("Backup Drive").size(16));
        match self.drive() {
            None => {
                setup = setup
                    .push(text(match &self.config.drive_label {
                        Some(l) => format!("{l} is not plugged in."),
                        None => "Choose a USB drive to keep your backups on.".to_string(),
                    }).size(13))
                    .push(button::standard("Choose a Drive…").on_press(Message::Navigate(Page::Destinations)));
            }
            Some(d) if d.mountpoint.is_none() => {
                setup = setup
                    .push(text(format!("{} is plugged in but not opened.", d.display_name())).size(13))
                    .push(button::standard("Open Drive").on_press(Message::MountDrive(d.device.clone())));
            }
            Some(d) => {
                let needs_password = !self.repo_present()
                    || matches!(&self.archives, Some(Err(e)) if e == ops::PASSPHRASE_NEEDED);
                setup = setup.push(text(d.display_name()).size(13));
                if needs_password {
                    let new_repo = !self.repo_present();
                    setup = setup
                        .push(text(if new_repo {
                            "Set a backup password. Backups are encrypted with it; you need it to restore on another PC. ProtOS keeps it in your login keyring."
                        } else {
                            "This drive has ProtOS backups. Enter their password to unlock them."
                        }).size(12))
                        .push(
                            secure_input("Backup password", &self.passphrase, Some(Message::TogglePassphraseVisible), self.passphrase_hidden)
                                .on_input(Message::PassphraseInput),
                        );
                    let problem = if new_repo {
                        setup = setup.push(
                            secure_input("Repeat the password", &self.passphrase_confirm, None, self.passphrase_hidden)
                                .on_input(Message::PassphraseConfirmInput),
                        );
                        passphrase_problem(&self.passphrase, &self.passphrase_confirm)
                    } else if self.passphrase.is_empty() {
                        Some("Enter the password.")
                    } else {
                        None
                    };
                    if let (Some(p), false) = (problem, self.passphrase.is_empty()) {
                        setup = setup.push(text(p).size(11));
                    }
                    let mut go = button::suggested(if new_repo { "Encrypt & Set Up Drive" } else { "Unlock Backups" });
                    if problem.is_none() && self.busy.is_none() {
                        go = go.on_press(Message::SetUpRepo);
                    }
                    setup = setup.push(go);
                } else {
                    setup = setup.push(text("✓ This drive is ready. The backups on it are encrypted.").size(12));
                }
            }
        }
        cards.push(card(setup));

        // Schedule.
        let mut intervals = Row::new().spacing(8);
        for i in Interval::ALL {
            let b = if self.config.interval == i {
                button::suggested(i.label())
            } else {
                button::standard(i.label())
            };
            intervals = intervals.push(b.on_press(Message::SetInterval(i)));
        }
        let r = self.config.retention;
        cards.push(card(
            Column::new()
                .push(text("Schedule").size(16))
                .push(
                    Row::new()
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(text("Back up automatically when the drive is plugged in").width(Length::Fill))
                        .push(toggler(self.config.automatic).on_toggle(Message::SetAutomatic)),
                )
                .push(intervals)
                .push(text(format!(
                    "Keeps {} daily, {} weekly and {} monthly backups; older ones are removed automatically.",
                    r.daily, r.weekly, r.monthly
                )).size(12)),
        ));

        // Archives.
        let mut list = Column::new().push(text("Backups on This Drive").size(16));
        match &self.archives {
            None => list = list.push(text(if self.repo_present() { "Reading backups…" } else { "Connect and set up the backup drive to see its backups." }).size(13)),
            Some(Err(e)) => list = list.push(text(e.clone()).size(13)),
            Some(Ok(l)) if l.archives.is_empty() => list = list.push(text("No backups yet.").size(13)),
            Some(Ok(l)) => {
                for a in l.archives.iter().rev() {
                    let mut b = button::text("Browse");
                    if self.busy.is_none() {
                        b = b.on_press(Message::Browse(Some(a.name.clone())));
                    }
                    list = list.push(
                        Row::new()
                            .spacing(10)
                            .align_y(Alignment::Center)
                            .push(text(timestamp_to_display(&a.time, &Local)).size(13).width(Length::Fill))
                            .push(b),
                    );
                }
            }
        }
        cards.push(card(list));
        self.page_shell(
            self.header("Your files", "Encrypted copies of your files on a USB drive, made when you plug it in."),
            cards,
        )
    }

    fn rollbacks_page(&self) -> Element<'_, Message> {
        self.page_shell(
            self.header(
                "Earlier versions",
                "Each update keeps the previous system. If something breaks, switch back in one click.",
            ),
            vec![
                self.rollback_card(),
                card(
                    Column::new()
                        .push(text("It also happens by itself").size(16))
                        .push(text("After an update ProtOS checks that the PC starts correctly. If that fails three times, it goes back to the previous version on its own.").size(12))
                        .push(text("Only the system changes. Your files and apps are not touched.").size(12)),
                ),
            ],
        )
    }

    fn reset_page(&self) -> Element<'_, Message> {
        let state = self.system.as_ref().map(|s| s.reset);
        let mut main = Column::new()
            .push(text("Start from zero").size(16))
            .push(text("Erases all accounts, files, apps and settings on this PC, then starts ProtOS as new. Your USB backups are not touched.").size(12));
        match state {
            None => main = main.push(text("Checking…").size(13)),
            Some(FactoryResetState::Pending) => {
                main = main
                    .push(text(FactoryResetState::Pending.description()).size(13))
                    .push(
                        Row::new()
                            .spacing(8)
                            .push(button::destructive("Restart & Reset Now").on_press(Message::RestartNow))
                            .push(button::standard("Cancel Reset").on_press(Message::CancelPendingReset)),
                    );
            }
            Some(s) if s.can_request() => {
                main = main.push(text(s.description()).size(12));
                if !self.reset_prompt {
                    main = main.push(button::destructive("Reset System…").on_press(Message::ShowResetPrompt));
                } else {
                    let mut erase = button::destructive("Erase Everything & Reset");
                    if reset_confirmed(&self.reset_input) && self.busy.is_none() {
                        erase = erase.on_press(Message::ConfirmReset);
                    }
                    main = main
                        .push(divider::horizontal::default())
                        .push(text(format!("This cannot be undone. Type {RESET_PHRASE} to confirm.")).size(13))
                        .push(text_input(RESET_PHRASE, &self.reset_input).on_input(Message::ResetInput))
                        .push(
                            Row::new()
                                .spacing(8)
                                .push(erase)
                                .push(button::text("Cancel").on_press(Message::CancelResetPrompt)),
                        )
                        .push(text("You will be asked for an administrator password. The reset runs the next time the PC starts.").size(11));
                }
            }
            Some(s) => main = main.push(text(s.description()).size(13)),
        }

        let mut before = Column::new()
            .push(text("First, save your files").size(16))
            .push(text(self.backup_status_chip().0).size(13));
        let mut b = button::suggested("Back Up Now");
        if self.repo_present() && self.busy.is_none() {
            b = b.on_press(Message::BackUpNow);
        }
        before = before.push(b);

        let other = Column::new()
            .push(text("Other ways back").size(16))
            .push(
                Row::new()
                    .spacing(8)
                    .push(button::standard("Roll Back the System").on_press(Message::Navigate(Page::Rollbacks)))
                    .push(button::standard("Restore Files from a Backup").on_press(Message::Navigate(Page::Backups))),
            );

        self.page_shell(
            self.header("Reset this PC", "Start over, or go back without losing anything."),
            vec![card(before), card(main), card(other)],
        )
    }

    fn destinations_page(&self) -> Element<'_, Message> {
        let drives = self.system.as_ref().map(|s| backup_candidates(&s.drives)).unwrap_or_default();
        let mut cards = Vec::new();
        if drives.is_empty() {
            cards.push(card(Column::new().push(text("Plug in a USB drive to use it for backups.").size(13))));
        }
        for d in drives {
            let chosen = d.uuid.is_some() && d.uuid.as_deref() == self.config.drive_uuid();
            let size = match (d.size, d.avail) {
                (Some(s), Some(a)) => format!("{} free of {}", human_bytes(a), human_bytes(s)),
                (Some(s), None) => human_bytes(s),
                _ => String::new(),
            };
            let mut row = Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(
                    Column::new()
                        .spacing(2)
                        .width(Length::Fill)
                        .push(text(d.display_name()).size(14))
                        .push(text(size).size(11)),
                );
            if d.mountpoint.is_none() {
                row = row.push(button::standard("Open Drive").on_press(Message::MountDrive(d.device.clone())));
            }
            if chosen {
                row = row.push(chip("Used for backups ✓", true));
            } else if let Some(uuid) = &d.uuid {
                row = row.push(button::suggested("Use for Backups").on_press(Message::ChooseDrive(uuid.clone())));
            }
            cards.push(card(Column::new().push(row)));
        }
        self.page_shell(
            self.header("Backup drives", "USB drives that can hold your encrypted backups."),
            cards,
        )
    }

    fn handle_ui_command(&mut self, cmd: UiCommand) -> Task<Message> {
        match cmd {
            UiCommand::OpenPage(id) => match Page::from_id(&id) {
                Some(p) => self.update_inner(Message::Navigate(p)),
                None => Task::none(),
            },
            UiCommand::BackUpNow => self.update_inner(Message::BackUpNow),
            UiCommand::PrepareRollback => {
                self.page = Page::Rollbacks;
                self.update_inner(Message::RequestRollback)
            }
            UiCommand::Refresh => self.refresh(),
        }
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(p) => {
                self.page = p;
                if p != Page::Reset {
                    self.reset_prompt = false;
                    self.reset_input.clear();
                }
                to_the_top()
            }
            Message::Refresh => self.refresh(),
            Message::SystemLoaded(snapshot) => {
                self.refreshing = false;
                let had_repo = self.repo_present();
                self.system = Some(*snapshot);
                if !self.repo_present() {
                    self.archives = None;
                    Task::none()
                } else if !had_repo || self.archives.is_none() {
                    self.load_archives()
                } else {
                    Task::none()
                }
            }
            Message::ArchivesLoaded(r) => {
                self.archives = Some(r);
                Task::none()
            }
            Message::BackUpNow => {
                if self.busy.is_some() {
                    return Task::none();
                }
                let Some(drive) = self.drive().cloned() else {
                    self.set_notice(false, "Plug in your backup drive first.");
                    return Task::none();
                };
                if !self.repo_present() {
                    self.page = Page::Backups;
                    self.set_notice(false, "Set up the backup drive first.");
                    return Task::none();
                }
                self.busy = Some(format!("Backing up to {}…", drive.display_name()));
                let mut cfg = self.config.clone();
                perform(
                    move || {
                        let r = ops::run_backup(&mut cfg, &drive);
                        Box::new((cfg, r))
                    },
                    Message::BackupFinished,
                )
            }
            Message::BackupFinished(boxed) => {
                let (cfg, result) = *boxed;
                self.busy = None;
                self.config = cfg;
                match result {
                    Ok(s) => {
                        self.set_notice(true, format!("Backup finished: {} new, {} files.", human_bytes(s.deduplicated_size), s.nfiles));
                        self.load_archives()
                    }
                    Err(e) => {
                        if e == ops::PASSPHRASE_NEEDED {
                            self.archives = Some(Err(e.clone()));
                            self.page = Page::Backups;
                        }
                        self.set_notice(false, format!("Backup didn't finish: {e}"));
                        Task::none()
                    }
                }
            }
            Message::Browse(archive) => {
                let Some(drive) = self.drive().cloned() else {
                    return Task::none();
                };
                if self.busy.is_some() {
                    return Task::none();
                }
                self.busy = Some("Opening backup…".into());
                let cfg = self.config.clone();
                perform(move || ops::browse_archive(&cfg, &drive, archive), Message::BrowseFinished)
            }
            Message::BrowseFinished(r) => {
                self.busy = None;
                match r {
                    Ok(mp) => {
                        self.set_notice(true, "The backup is open in Files, read-only. Copy files out of it to restore them.");
                        self.browse_mount = Some(mp);
                    }
                    Err(e) => self.set_notice(false, e),
                }
                Task::none()
            }
            Message::CloseBrowse => {
                let Some(mp) = self.browse_mount.take() else {
                    return Task::none();
                };
                Task::perform(ops::blocking(move || ops::close_browse(&mp)), |_| cosmic::Action::App(Message::DismissNotice))
            }
            Message::ChooseDrive(uuid) => {
                let label = self
                    .system
                    .as_ref()
                    .and_then(|s| s.drives.iter().find(|d| d.uuid.as_deref() == Some(uuid.as_str())))
                    .map(Drive::display_name);
                let closed = self
                    .system
                    .as_ref()
                    .and_then(|s| s.drives.iter().find(|d| d.uuid.as_deref() == Some(uuid.as_str())))
                    .filter(|d| d.mountpoint.is_none())
                    .map(|d| d.device.clone());
                self.config.drive_uuid = Some(uuid);
                self.config.drive_label = label;
                self.config.last_success_unix = None;
                self.config.last_summary = None;
                self.config.last_error = None;
                ops::save_config(&self.config);
                self.archives = None;
                self.page = Page::Backups;
                match closed {
                    Some(device) => perform(move || ops::mount_drive(&device), Message::MountFinished),
                    None => self.refresh(),
                }
            }
            Message::MountDrive(device) => perform(move || ops::mount_drive(&device), Message::MountFinished),
            Message::MountFinished(r) => {
                if let Err(e) = r {
                    self.set_notice(false, format!("Could not open the drive: {e}"));
                }
                self.refresh()
            }
            Message::PassphraseInput(s) => {
                self.passphrase = s;
                Task::none()
            }
            Message::PassphraseConfirmInput(s) => {
                self.passphrase_confirm = s;
                Task::none()
            }
            Message::TogglePassphraseVisible => {
                self.passphrase_hidden = !self.passphrase_hidden;
                Task::none()
            }
            Message::SetUpRepo => {
                let Some(drive) = self.drive().cloned() else {
                    return Task::none();
                };
                if self.busy.is_some() {
                    return Task::none();
                }
                let new_repo = !self.repo_present();
                if new_repo && passphrase_problem(&self.passphrase, &self.passphrase_confirm).is_some() {
                    return Task::none();
                }
                self.busy = Some(format!("Setting up {}…", drive.display_name()));
                let cfg = self.config.clone();
                let pass = std::mem::take(&mut self.passphrase);
                self.passphrase_confirm.clear();
                perform(move || ops::set_up_repo(&cfg, &drive, &pass), Message::SetupFinished)
            }
            Message::SetupFinished(r) => {
                self.busy = None;
                match r {
                    Ok(m) => {
                        self.set_notice(true, m);
                        self.archives = None;
                    }
                    Err(e) => self.set_notice(false, e),
                }
                self.refresh()
            }
            Message::SetAutomatic(on) => {
                self.config.automatic = on;
                ops::save_config(&self.config);
                Task::none()
            }
            Message::SetInterval(i) => {
                self.config.interval = i;
                ops::save_config(&self.config);
                Task::none()
            }
            Message::RequestRollback => {
                self.rollback_confirm = true;
                self.rollback_done = false;
                Task::none()
            }
            Message::CancelRollback => {
                self.rollback_confirm = false;
                Task::none()
            }
            Message::ConfirmRollback => {
                self.rollback_confirm = false;
                self.privileged(HelperVerb::Rollback, "Waiting for permission to roll back…", Message::RollbackFinished)
            }
            Message::RollbackFinished(r) => {
                self.busy = None;
                match r {
                    Ok(()) => {
                        self.rollback_done = true;
                        self.set_notice(true, "The rollback is queued. Restart to finish.");
                    }
                    Err(e) => self.set_notice(false, e),
                }
                self.refresh()
            }
            Message::RestartNow => perform(ops::reboot, Message::RestartFinished),
            Message::RestartFinished(r) => {
                if let Err(e) = r {
                    self.set_notice(false, format!("Could not restart: {e}"));
                }
                Task::none()
            }
            Message::ShowResetPrompt => {
                self.reset_prompt = true;
                self.reset_input.clear();
                Task::none()
            }
            Message::ResetInput(s) => {
                self.reset_input = s;
                Task::none()
            }
            Message::CancelResetPrompt => {
                self.reset_prompt = false;
                self.reset_input.clear();
                Task::none()
            }
            Message::ConfirmReset => {
                // Checked again here, not only by the disabled button.
                let allowed = reset_confirmed(&self.reset_input)
                    && self.system.as_ref().map(|s| s.reset.can_request()).unwrap_or(false);
                if !allowed {
                    return Task::none();
                }
                self.reset_prompt = false;
                self.reset_input.clear();
                self.privileged(HelperVerb::FactoryResetRequest, "Waiting for permission to reset…", Message::ResetRequested)
            }
            Message::ResetRequested(r) => {
                self.busy = None;
                match r {
                    Ok(()) => self.set_notice(true, "Factory reset scheduled. It runs the next time this PC starts."),
                    Err(e) => self.set_notice(false, e),
                }
                self.refresh()
            }
            Message::CancelPendingReset => {
                self.privileged(HelperVerb::FactoryResetCancel, "Cancelling the reset…", Message::CancelPendingFinished)
            }
            Message::CancelPendingFinished(r) => {
                self.busy = None;
                match r {
                    Ok(()) => self.set_notice(true, "The factory reset was cancelled."),
                    Err(e) => self.set_notice(false, e),
                }
                self.refresh()
            }
            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }
            Message::PollAutomation => {
                let cmds: Vec<UiCommand> = match self.shared.lock() {
                    Ok(mut s) => s.inbox.drain(..).collect(),
                    Err(_) => Vec::new(),
                };
                let tasks: Vec<Task<Message>> = cmds.into_iter().map(|c| self.handle_ui_command(c)).collect();
                Task::batch(tasks)
            }
        }
    }
}

impl cosmic::Application for BackupApp {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = SharedState;
    type Message = Message;
    const APP_ID: &'static str = ultima_backup_core::APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn on_close_requested(&self, id: cosmic::iced::window::Id) -> Option<Self::Message> {
        if self.core.main_window_id() == Some(id) {
            crate::end_now();
        }
        None
    }

    fn init(core: Core, shared: Self::Flags) -> (Self, Task<Self::Message>) {
        let mut app = Self {
            core,
            shared,
            page: Page::Dashboard,
            config: ops::load_config(),
            system: None,
            archives: None,
            refreshing: false,
            busy: None,
            notice: None,
            browse_mount: None,
            passphrase: String::new(),
            passphrase_confirm: String::new(),
            passphrase_hidden: true,
            rollback_confirm: false,
            rollback_done: false,
            reset_prompt: false,
            reset_input: String::new(),
        };
        let task = app.refresh();
        app.sync_shared();
        (app, task)
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let content = match self.page {
            Page::Dashboard => self.dashboard(),
            Page::Backups => self.backups_page(),
            Page::Rollbacks => self.rollbacks_page(),
            Page::Reset => self.reset_page(),
            Page::Destinations => self.destinations_page(),
        };
        Row::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(self.sidebar())
            .push(divider::vertical::default())
            .push(content)
            .into()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        let poll = matches!(message, Message::PollAutomation);
        let task = self.update_inner(message);
        if !poll || self.shared.lock().map(|s| s.status_json.is_empty()).unwrap_or(false) {
            self.sync_shared();
        }
        task
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        Subscription::batch([
            cosmic::iced::time::every(Duration::from_millis(500)).map(|_| Message::PollAutomation),
            cosmic::iced::time::every(Duration::from_secs(30)).map(|_| Message::Refresh),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_ids_round_trip_and_match_automation() {
        for p in Page::ALL {
            assert_eq!(Page::from_id(p.id()), Some(p));
            assert!(crate::automation::PAGE_IDS.contains(&p.id()));
        }
        assert_eq!(Page::ALL.len(), crate::automation::PAGE_IDS.len());
    }
}
