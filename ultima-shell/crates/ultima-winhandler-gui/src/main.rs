//! Native `libcosmic` dialog for double-clicking `.exe` / `.msi` files (W5).
//!
//! Invokes `ultima-winhandler <file> --json` and offers:
//! 1. If a Linux alternative is found (Zorin DB): "Open in Ultima Store" or "Install the Windows version anyway".
//! 2. Otherwise: "Install as app", "Run once (throwaway sandbox)", and "Cancel",
//!    showing a strict offline warning banner for unknown installers.

use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, text, Column, Row};
use cosmic::Element;
use serde::Deserialize;
use std::process::Command;

pub const APP_ID: &str = "org.ultima.WinHandler";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NativeAlternative {
    pub native_name: String,
    #[serde(default)]
    pub flatpak_id: Option<String>,
    #[serde(default)]
    pub web_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CatalogRecipe {
    pub slug: String,
    pub display_name: String,
    #[serde(default)]
    pub network_enabled: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Decision {
    pub kind: String,
    pub file_name: String,
    pub slug: String,
    #[serde(default)]
    pub native_alternative: Option<NativeAlternative>,
    #[serde(default)]
    pub catalog_recipe: Option<CatalogRecipe>,
}

pub fn parse_decision_json(raw: &str) -> Result<Decision, String> {
    serde_json::from_str::<Decision>(raw).map_err(|e| format!("Invalid classifier JSON: {e}"))
}

pub fn build_winbox_install_args(slug: &str, file_path: &str, display_name: &str, run_once: bool) -> Vec<String> {
    let mut args = vec![
        "install-exe".to_string(),
        slug.to_string(),
        file_path.to_string(),
        "--name".to_string(),
        display_name.to_string(),
    ];
    if run_once {
        args.push("--run-once".to_string());
    }
    args
}

#[derive(Debug, Clone)]
pub enum Message {
    OpenNativeAlternative,
    ForceWindowsView,
    InstallAsApp,
    RunOnce,
    Cancel,
    ActionFailed(String),
}

pub struct WinHandlerDialogApp {
    core: Core,
    file_path: String,
    decision: Option<Decision>,
    error_message: Option<String>,
    force_windows_view: bool,
}

fn load_decision(file_path: &str, force_windows: bool) -> Result<Decision, String> {
    let mut cmd = Command::new("ultima-winhandler");
    cmd.arg(file_path).arg("--json");
    if force_windows {
        cmd.arg("--force-windows");
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Could not run ultima-winhandler: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "ultima-winhandler exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    parse_decision_json(&String::from_utf8_lossy(&out.stdout))
}

impl cosmic::Application for WinHandlerDialogApp {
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

    fn init(core: Core, file_path: Self::Flags) -> (Self, Task<Self::Message>) {
        let (decision, error_message) = if file_path.is_empty() {
            (None, Some("No .exe or .msi file path was provided.".to_string()))
        } else {
            match load_decision(&file_path, false) {
                Ok(d) => (Some(d), None),
                Err(e) => (None, Some(e)),
            }
        };
        (
            Self {
                core,
                file_path,
                decision,
                error_message,
                force_windows_view: false,
            },
            Task::none(),
        )
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let mut body = Column::new().spacing(14).padding(20).width(Length::Fill);
        body = body.push(text("Ultima Windows Apps").size(20));

        if let Some(ref err) = self.error_message {
            body = body
                .push(
                    container(text(err).size(13))
                        .padding(12)
                        .width(Length::Fill)
                        .class(cosmic::theme::Container::Card),
                )
                .push(button::standard("Close").on_press(Message::Cancel));
            return body.into();
        }

        let Some(ref decision) = self.decision else {
            body = body.push(text("Inspecting installer..."));
            return body.into();
        };

        body = body.push(text(format!("File: {}", decision.file_name)).size(13));
        body = body.push(divider::horizontal::default());

        if decision.kind == "PreferNativeAlternative" && !self.force_windows_view {
            if let Some(ref alt) = decision.native_alternative {
                body = body
                    .push(text(format!("A native Linux version is available: {}", alt.native_name)).size(15))
                    .push(
                        text("Using the native app gives better speed, battery life, and full integration with Ultima OS.")
                            .size(12),
                    );
                if let Some(ref fp) = alt.flatpak_id {
                    body = body.push(text(format!("Store package: {fp}")).size(12));
                } else if let Some(ref url) = alt.web_url {
                    body = body.push(text(format!("Web link: {url}")).size(12));
                }
                let actions = Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(button::suggested("Open in Ultima Store").on_press(Message::OpenNativeAlternative))
                    .push(button::standard("Install the Windows version anyway").on_press(Message::ForceWindowsView))
                    .push(button::text("Cancel").on_press(Message::Cancel));
                body = body.push(actions);
                return body.into();
            }
        }

        let is_unknown = decision.kind == "UnknownInstaller" || decision.kind == "PortableOrInstaller";
        if is_unknown {
            body = body.push(
                container(
                    Column::new()
                        .spacing(4)
                        .push(text("Strict Sandbox Warning — Unknown Windows Installer").size(14))
                        .push(
                            text(
                                "This file is not in Ultima's verified catalog. It will run in a private bubblewrap sandbox with NETWORK OFF and ZERO access to your personal files (~/.ssh, Documents, browser profiles). You can loosen permissions later in Settings → Apps.",
                            )
                            .size(12),
                        ),
                )
                .padding(12)
                .width(Length::Fill)
                .class(cosmic::theme::Container::Card),
            );
        } else if let Some(ref recipe) = decision.catalog_recipe {
            let net_note = if recipe.network_enabled {
                "Network enabled (per verified recipe)"
            } else {
                "Network disabled by default"
            };
            body = body.push(
                container(
                    Column::new()
                        .spacing(4)
                        .push(text(format!("Verified Catalog Recipe: {}", recipe.display_name)).size(14))
                        .push(text(net_note).size(12))
                        .push(text(&recipe.notes).size(12)),
                )
                .padding(12)
                .width(Length::Fill)
                .class(cosmic::theme::Container::Card),
            );
        }

        let actions = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(button::suggested("Install as app").on_press(Message::InstallAsApp))
            .push(button::standard("Run once (throwaway sandbox)").on_press(Message::RunOnce))
            .push(button::text("Cancel").on_press(Message::Cancel));
        body = body.push(actions);
        body.into()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::OpenNativeAlternative => {
                if let Some(alt) = self
                    .decision
                    .as_ref()
                    .and_then(|d| d.native_alternative.as_ref())
                {
                    let res = if let Some(ref fp) = alt.flatpak_id {
                        Command::new("ultima-store").arg(fp).spawn()
                    } else if let Some(ref url) = alt.web_url {
                        Command::new("xdg-open").arg(url).spawn()
                    } else {
                        Command::new("ultima-store").spawn()
                    };
                    match res {
                        Ok(_) => std::process::exit(0),
                        Err(e) => {
                            self.error_message = Some(format!("Failed to open alternative: {e}"));
                        }
                    }
                }
                Task::none()
            }
            Message::ForceWindowsView => {
                match load_decision(&self.file_path, true) {
                    Ok(d) => {
                        self.decision = Some(d);
                        self.force_windows_view = true;
                    }
                    Err(e) => self.error_message = Some(e),
                }
                Task::none()
            }
            Message::InstallAsApp | Message::RunOnce => {
                let run_once = matches!(message, Message::RunOnce);
                if let Some(ref d) = self.decision {
                    let display = d
                        .catalog_recipe
                        .as_ref()
                        .map(|r| r.display_name.as_str())
                        .unwrap_or(&d.slug);
                    let args = build_winbox_install_args(&d.slug, &self.file_path, display, run_once);
                    match Command::new("ultima-winbox").args(&args).spawn() {
                        Ok(_) => std::process::exit(0),
                        Err(e) => {
                            return cosmic::task::message(cosmic::Action::App(
                                Message::ActionFailed(format!("Failed to start ultima-winbox: {e}")),
                            ));
                        }
                    }
                }
                Task::none()
            }
            Message::Cancel => {
                std::process::exit(0);
            }
            Message::ActionFailed(err) => {
                self.error_message = Some(err);
                Task::none()
            }
        }
    }
}

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_winhandler_gui=info")
        .init();
    let file_path = std::env::args().nth(1).unwrap_or_default();
    cosmic::app::run::<WinHandlerDialogApp>(cosmic::app::Settings::default(), file_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_native_alternative_and_unknown_decisions() {
        let native_json = r#"{
            "kind": "PreferNativeAlternative",
            "file_name": "vlc-setup.exe",
            "slug": "vlc-setup",
            "native_alternative": { "native_name": "VLC", "flatpak_id": "org.videolan.VLC" }
        }"#;
        let d = parse_decision_json(native_json).unwrap();
        assert_eq!(d.kind, "PreferNativeAlternative");
        assert_eq!(
            d.native_alternative.unwrap().flatpak_id.as_deref(),
            Some("org.videolan.VLC")
        );

        let args = build_winbox_install_args("demo", "/tmp/demo.exe", "Demo App", true);
        assert_eq!(
            args,
            vec!["install-exe", "demo", "/tmp/demo.exe", "--name", "Demo App", "--run-once"]
        );
    }
}
