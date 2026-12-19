//! `org.ultima.Welcome` — first-run onboarding wizard (4 steps):
//! 1. Desktop Layout (Ultima OS / Clear Wall / FruitOS-like)
//! 2. Drivers & Hardware (NVIDIA edition switch, Windows apps & games prep)
//! 3. Cloud Accounts (providers recorded for the sync service)
//! 4. Automatic Safety Nets (auto updates, rollback, hibernation status)
//!
//! Every system change goes through `pkexec` (COSMIC's polkit agent shows a
//! normal password dialog), so the user never needs a terminal.

mod wizard;

use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, scrollable, text, toggler, Column, Row};
use cosmic::Element;
use std::fs;
use std::path::Path;
use std::process::Command;
use ultima_shell_common::user_settings::{DesktopLayout, UltimaUserSettings};
use wizard::{DriverAdvice, GpuVendor, WelcomeStep};

pub const APP_ID: &str = "org.ultima.Welcome";

/// Runs a command without blocking the UI and turns the result into one
/// plain-language line.
async fn run(cmd: &str, args: &[&str], ok_msg: &str, fail_msg: &str) -> String {
    match tokio::process::Command::new(cmd).args(args).output().await {
        Ok(o) if o.status.success() => ok_msg.to_string(),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            let detail = err.lines().last().unwrap_or("").trim();
            if detail.is_empty() {
                fail_msg.to_string()
            } else {
                format!("{fail_msg} ({detail})")
            }
        }
        Err(_) => format!("{fail_msg} ({cmd} is not installed)"),
    }
}

fn unit_enabled(unit: &str) -> bool {
    Command::new("systemctl")
        .args(["is-enabled", "--quiet", unit])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[derive(Debug, Clone)]
pub struct HardwareReport {
    gpus: Vec<GpuVendor>,
    advice: DriverAdvice,
}

#[derive(Debug, Clone)]
pub enum Message {
    Next,
    Back,
    PickLayout(DesktopLayout),
    HardwareDetected(HardwareReport),
    SwitchToNvidia(String),
    TogglePrepareWindows(bool),
    ToggleProvider(&'static str),
    OpenOnlineAccounts,
    ToggleAutoUpdates(bool),
    Status(String),
    AutoUpdatesChanged(bool),
    /// Footer "Skip Setup": keep defaults, never show the wizard again.
    Skip,
    /// Last step's button: run deferred setup (Bottles/Proton), then close.
    Finish,
    Exit,
}

pub struct UltimaWelcome {
    core: Core,
    step: WelcomeStep,
    settings: UltimaUserSettings,
    hardware: Option<HardwareReport>,
    auto_updates: bool,
    hibernate_text: String,
    status: String,
    /// "Pre-configure Windows app compatibility (Bottles & Proton)" on step 1.
    prepare_windows: bool,
}

pub const SIDEBAR_WIDTH_PX: f32 = 210.0;

/// Creates ~/Games (the only folder Proton/umu games may touch) and a
/// sandboxed "Windows Apps" bottle.
async fn prepare_windows_apps() -> String {
    if let Some(home) = dirs::home_dir() {
        let _ = fs::create_dir_all(home.join("Games"));
    }
    run(
        "bottles-cli",
        &["new", "--bottle-name", "Windows Apps", "--environment", "application"],
        "Windows apps & games are ready.",
        "Games folder created, but the Windows Apps bottle could not be made",
    )
    .await
}

fn mark_done() {
    let marker = wizard::done_marker_path();
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&marker, "1\n");
}

impl UltimaWelcome {
    /// Left 210px stepper: gold dot + highlighted row for the active step.
    fn sidebar(&self) -> Element<'_, Message> {
        let mut col = Column::new().spacing(6).width(Length::Fill);
        for (i, step) in WelcomeStep::ALL.iter().enumerate() {
            let active = *step == self.step;
            let done = step.index() < self.step.index();
            let marker = if active { "●" } else if done { "✓" } else { "○" };
            let label = format!("{marker}  {}. {}", i + 1, step.title());
            let row: Element<'_, Message> = if active {
                button::suggested(label).width(Length::Fill).into()
            } else {
                button::text(label).width(Length::Fill).into()
            };
            col = col.push(row);
        }
        container(col)
            .padding(12)
            .width(Length::Fixed(SIDEBAR_WIDTH_PX))
            .height(Length::Fill)
            .into()
    }

    fn layout_page(&self) -> Element<'_, Message> {
        let mut cards = Row::new().spacing(12).width(Length::Fill);
        for layout in [DesktopLayout::Ultima, DesktopLayout::ClearWall, DesktopLayout::FruitLike] {
            let selected = self.settings.desktop_layout == layout;
            let select_label = if selected {
                format!("✓ Select {}", wizard::layout_short_name(layout))
            } else {
                format!("Select {}", wizard::layout_short_name(layout))
            };
            let select: Element<'_, Message> = if selected {
                button::suggested(select_label).width(Length::Fill).on_press(Message::PickLayout(layout)).into()
            } else {
                button::standard(select_label).width(Length::Fill).on_press(Message::PickLayout(layout)).into()
            };
            let card = Column::new()
                .spacing(8)
                .push(text(wizard::layout_label(layout)).size(15))
                .push(text(wizard::layout_description(layout)).size(12).height(Length::Fill))
                .push(select);
            cards = cards.push(
                container(card)
                    .padding(12)
                    .width(Length::FillPortion(1))
                    .height(Length::Fixed(220.0))
                    .class(cosmic::theme::Container::Card),
            );
        }
        Column::new().spacing(16).push(cards).push(
            Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .push(toggler(self.prepare_windows).on_toggle(Message::TogglePrepareWindows))
                .push(text("Pre-configure Windows app compatibility (Bottles & Proton)").size(13)),
        )
        .into()
    }

    fn hardware_page(&self) -> Element<'_, Message> {
        let mut col = Column::new().spacing(10);
        match &self.hardware {
            None => col = col.push(text("Checking your graphics hardware…").size(13)),
            Some(report) => {
                let names: Vec<&str> = report.gpus.iter().map(|g| g.label()).collect();
                let found = if names.is_empty() {
                    "No graphics card details found.".to_string()
                } else {
                    format!("Graphics: {}", names.join(" + "))
                };
                col = col
                    .push(text(found).size(14))
                    .push(text(wizard::driver_advice_text(&report.advice)).size(12));
                if let DriverAdvice::SwitchToNvidia { target_image } = &report.advice {
                    col = col.push(
                        button::suggested("Install NVIDIA edition")
                            .on_press(Message::SwitchToNvidia(target_image.clone())),
                    );
                }
            }
        }
        let windows_note = if self.prepare_windows {
            "A sandboxed \"Windows Apps\" space in Bottles and a Games folder for Steam/Proton games will be set up when you finish."
        } else {
            "Windows app compatibility is off. You can turn it on later in Bottles & Gaming."
        };
        col.push(divider::horizontal::default())
            .push(text("Windows apps & games").size(15))
            .push(text(windows_note).size(12))
        .into()
    }

    fn cloud_page(&self) -> Element<'_, Message> {
        let mut col = Column::new().spacing(10);
        for &(id, label) in wizard::CLOUD_PROVIDERS {
            let on = self.settings.cloud_providers.iter().any(|p| p == id);
            col = col.push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(text(label).width(Length::Fill))
                    .push(toggler(on).on_toggle(move |_| Message::ToggleProvider(id))),
            );
        }
        col.push(text("Nothing is uploaded until you sign in. You can skip this and add accounts later in Settings → Users & Accounts.").size(12))
            .push(button::standard("Sign in to accounts now").on_press(Message::OpenOnlineAccounts))
        .into()
    }

    fn safety_page(&self) -> Element<'_, Message> {
        Column::new()
            .spacing(12)
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(text("Automatic updates").size(14))
                            .push(text("Updates download quietly and apply on the next restart.").size(12)),
                    )
                    .push(toggler(self.auto_updates).on_toggle(Message::ToggleAutoUpdates)),
            )
            .push(
                Column::new()
                    .push(text("Automatic rollback").size(14))
                    .push(text("If an update ever stops your PC from starting properly, it goes back to the previous version by itself. Always on.").size(12)),
            )
            .push(
                Column::new()
                    .push(text("Battery-safe sleep").size(14))
                    .push(text(&self.hibernate_text).size(12)),
            )
            .push(
                Column::new()
                    .push(text("Backups").size(14))
                    .push(text("Plug in a USB drive any time and Ultima Backup will offer to protect your files with encryption.").size(12)),
            )
        .into()
    }
}

impl cosmic::Application for UltimaWelcome {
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
        let detect = Task::perform(
            async move {
                let gpus = wizard::detect_gpus(Path::new("/sys/class/drm"));
                let booted = Command::new("bootc")
                    .args(["status", "--json"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .and_then(|o| wizard::parse_booted_image(&String::from_utf8_lossy(&o.stdout)));
                let advice = wizard::driver_advice(&gpus, booted.as_deref());
                HardwareReport { gpus, advice }
            },
            |r| cosmic::Action::App(Message::HardwareDetected(r)),
        );
        let hibernate_raw = fs::read_to_string(wizard::HIBERNATE_STATUS_FILE).ok();
        (
            Self {
                core,
                step: WelcomeStep::DesktopLayout,
                settings: UltimaUserSettings::load(),
                hardware: None,
                auto_updates: unit_enabled(wizard::AUTO_UPDATE_TIMER),
                hibernate_text: wizard::hibernate_status_text(hibernate_raw.as_deref()),
                status: String::new(),
                prepare_windows: true,
            },
            detect,
        )
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let body = match self.step {
            WelcomeStep::DesktopLayout => self.layout_page(),
            WelcomeStep::DriversHardware => self.hardware_page(),
            WelcomeStep::CloudAccounts => self.cloud_page(),
            WelcomeStep::SafetyNets => self.safety_page(),
        };

        let header = Column::new()
            .padding([12, 18])
            .push(text("Ultima Welcome").size(16))
            .push(
                text(format!(
                    "Step {} of {}: {}",
                    self.step.index() + 1,
                    WelcomeStep::ALL.len(),
                    self.step.title()
                ))
                .size(12),
            );

        let mut footer = Row::new().spacing(10).align_y(Alignment::Center);
        footer = footer.push(button::standard("Skip Setup").on_press(Message::Skip));
        if self.step.prev().is_some() {
            footer = footer.push(button::text("Back").on_press(Message::Back));
        }
        footer = footer.push(text(&self.status).size(12).width(Length::Fill));
        let next_msg = if self.step.next().is_some() { Message::Next } else { Message::Finish };
        footer = footer.push(button::suggested(self.step.next_button_label()).on_press(next_msg));

        let content = Column::new()
            .spacing(14)
            .padding(20)
            .width(Length::Fill)
            .push(text(self.step.heading()).size(20))
            .push(text(self.step.subtitle()).size(13))
            .push(scrollable(body).height(Length::Fill))
            .push(divider::horizontal::default())
            .push(footer);

        Column::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(header)
            .push(divider::horizontal::default())
            .push(
                Row::new()
                    .height(Length::Fill)
                    .push(self.sidebar())
                    .push(divider::vertical::default())
                    .push(content),
            )
            .into()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Next => {
                if let Some(n) = self.step.next() {
                    self.step = n;
                    self.status.clear();
                }
            }
            Message::Back => {
                if let Some(p) = self.step.prev() {
                    self.step = p;
                    self.status.clear();
                }
            }
            Message::PickLayout(layout) => {
                self.settings.desktop_layout = layout;
                self.settings.clear_wall_start_menu = layout == DesktopLayout::ClearWall;
                let applied = wizard::apply_panel_layout(layout, &wizard::cosmic_user_config_dir());
                let saved = self.settings.save();
                self.status = match (applied, saved) {
                    (Ok(()), Ok(())) => format!("{} layout applied.", wizard::layout_label(layout)),
                    _ => "Could not save the layout. You can change it later in Settings.".into(),
                };
            }
            Message::HardwareDetected(report) => self.hardware = Some(report),
            Message::SwitchToNvidia(image) => {
                self.status = "Downloading the NVIDIA edition in the background…".into();
                return Task::perform(
                    async move {
                        run(
                            "pkexec",
                            &["bootc", "switch", image.as_str()],
                            "NVIDIA edition is ready. It will be used after you restart.",
                            "The NVIDIA edition could not be installed",
                        ).await
                    },
                    |s| cosmic::Action::App(Message::Status(s)),
                );
            }
            Message::TogglePrepareWindows(on) => self.prepare_windows = on,
            Message::ToggleProvider(id) => {
                wizard::toggle_provider(&mut self.settings.cloud_providers, id);
                if self.settings.save().is_err() {
                    self.status = "Could not save your cloud choices.".into();
                }
            }
            Message::OpenOnlineAccounts => {
                self.status = match Command::new("gnome-control-center").arg("online-accounts").spawn() {
                    Ok(_) => "Opened account sign-in.".into(),
                    Err(_) => "Account sign-in isn't available yet; add accounts later in Settings → Users & Accounts.".into(),
                };
            }
            Message::ToggleAutoUpdates(on) => {
                return Task::perform(
                    async move {
                        let verb = if on { "enable" } else { "disable" };
                        let _ = tokio::process::Command::new("pkexec")
                            .args(["systemctl", verb, "--now", wizard::AUTO_UPDATE_TIMER])
                            .status()
                            .await;
                        // Report the real state, whether or not the user approved.
                        unit_enabled(wizard::AUTO_UPDATE_TIMER)
                    },
                    |state| cosmic::Action::App(Message::AutoUpdatesChanged(state)),
                );
            }
            Message::AutoUpdatesChanged(state) => {
                self.auto_updates = state;
                self.status = if state {
                    "Automatic updates are on.".into()
                } else {
                    "Automatic updates are off. You can update from Settings → System & Updates.".into()
                };
            }
            Message::Status(s) => self.status = s,
            Message::Skip => {
                mark_done();
                let _ = self.settings.save();
                std::process::exit(0);
            }
            Message::Finish => {
                let _ = self.settings.save();
                if !self.prepare_windows {
                    mark_done();
                    std::process::exit(0);
                }
                self.status = "Getting Windows apps & games ready…".into();
                return Task::perform(prepare_windows_apps(), |_| cosmic::Action::App(Message::Exit));
            }
            Message::Exit => {
                mark_done();
                std::process::exit(0);
            }
        }
        Task::none()
    }
}

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_welcome=info")
        .init();

    // Autostart passes --first-run: do nothing once the wizard has been completed.
    let first_run = std::env::args().any(|a| a == "--first-run");
    if first_run && wizard::done_marker_path().exists() {
        return Ok(());
    }

    cosmic::app::run::<UltimaWelcome>(cosmic::app::Settings::default(), ())
}
