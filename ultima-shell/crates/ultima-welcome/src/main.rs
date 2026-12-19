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
    PrepareWindowsApps,
    ToggleProvider(&'static str),
    OpenOnlineAccounts,
    ToggleAutoUpdates(bool),
    Status(String),
    AutoUpdatesChanged(bool),
    Finish,
}

pub struct UltimaWelcome {
    core: Core,
    step: WelcomeStep,
    settings: UltimaUserSettings,
    hardware: Option<HardwareReport>,
    auto_updates: bool,
    hibernate_text: String,
    status: String,
}

impl UltimaWelcome {
    fn progress_bar(&self) -> Element<'_, Message> {
        let mut row = Row::new().spacing(8).align_y(Alignment::Center);
        for (i, step) in WelcomeStep::ALL.iter().enumerate() {
            let label = format!("{}. {}", i + 1, step.title());
            let chip: Element<'_, Message> = if *step == self.step {
                button::suggested(label).into()
            } else {
                button::text(label).into()
            };
            row = row.push(chip);
        }
        row.into()
    }

    fn layout_page(&self) -> Column<'_, Message> {
        let mut col = Column::new().spacing(10);
        for layout in [DesktopLayout::Ultima, DesktopLayout::ClearWall, DesktopLayout::FruitLike] {
            let selected = self.settings.desktop_layout == layout;
            let card = Column::new()
                .spacing(4)
                .push(text(wizard::layout_label(layout)).size(15))
                .push(text(wizard::layout_description(layout)).size(12));
            let btn = if selected {
                button::custom(card).class(cosmic::theme::Button::Suggested)
            } else {
                button::custom(card).class(cosmic::theme::Button::Standard)
            };
            col = col.push(btn.width(Length::Fill).padding(12).on_press(Message::PickLayout(layout)));
        }
        col
    }

    fn hardware_page(&self) -> Column<'_, Message> {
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
        col.push(divider::horizontal::default())
            .push(text("Windows apps & games").size(15))
            .push(
                text("Creates a sandboxed \"Windows Apps\" space in Bottles and a Games folder that Steam/Proton games are limited to. Installers you open later go there automatically.")
                    .size(12),
            )
            .push(button::standard("Get Windows apps & games ready").on_press(Message::PrepareWindowsApps))
    }

    fn cloud_page(&self) -> Column<'_, Message> {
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
    }

    fn safety_page(&self) -> Column<'_, Message> {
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

        let mut nav = Row::new().spacing(10).align_y(Alignment::Center);
        if self.step.prev().is_some() {
            nav = nav.push(button::standard("Back").on_press(Message::Back));
        }
        nav = nav.push(text(&self.status).size(12).width(Length::Fill));
        nav = nav.push(if self.step.next().is_some() {
            button::suggested("Continue").on_press(Message::Next)
        } else {
            button::suggested("Start using Ultima OS").on_press(Message::Finish)
        });

        let page = Column::new()
            .spacing(16)
            .padding(24)
            .width(Length::Fill)
            .push(text("Welcome to Ultima OS").size(24))
            .push(self.progress_bar())
            .push(divider::horizontal::default())
            .push(text(self.step.title()).size(18))
            .push(text(self.step.subtitle()).size(13))
            .push(scrollable(body).height(Length::Fill))
            .push(divider::horizontal::default())
            .push(nav);

        container(page).width(Length::Fill).height(Length::Fill).into()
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
            Message::PrepareWindowsApps => {
                return Task::perform(
                    async move {
                        if let Some(home) = dirs::home_dir() {
                            let _ = fs::create_dir_all(home.join("Games"));
                        }
                        run(
                            "bottles-cli",
                            &["new", "--bottle-name", "Windows Apps", "--environment", "application"],
                            "Windows apps & games are ready: a \"Windows Apps\" bottle and a Games folder were created.",
                            "Games folder created, but the Windows Apps bottle could not be made",
                        ).await
                    },
                    |s| cosmic::Action::App(Message::Status(s)),
                );
            }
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
            Message::Finish => {
                let marker = wizard::done_marker_path();
                if let Some(parent) = marker.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::write(&marker, "1\n");
                let _ = self.settings.save();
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
