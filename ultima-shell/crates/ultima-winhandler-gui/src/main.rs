//! Native `libcosmic` dialog for double-clicking `.exe` / `.msi` files (W5).
//!
//! Invokes `ultima-winhandler <file> --json` and offers:
//! 1. If a Linux alternative is found (Zorin DB): "Open in Ultima Store" or "Install the Windows version anyway".
//! 2. Otherwise: "Install as app", "Run once", and "Cancel",
//!    showing a strict offline warning banner for unknown installers.

use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, text, toggler, Column, Row};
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

pub fn build_winbox_install_args(slug: &str, file_path: &str, display_name: &str, run_once: bool, network: bool) -> Vec<String> {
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
    if network {
        args.push("--network".to_string());
    }
    args
}

/// "my-tool" as a name for people: "My tool".
pub fn plain_name(slug: &str) -> String {
    let words = slug.replace('-', " ");
    let mut letters = words.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[derive(Deserialize)]
struct Outcome {
    ok: bool,
    #[serde(default)]
    programs: Vec<String>,
    #[serde(default)]
    message: String,
}

pub fn parse_outcome(line: &str) -> Option<Result<Vec<String>, String>> {
    let o: Outcome = serde_json::from_str(line).ok()?;
    Some(if o.ok { Ok(o.programs) } else { Err(o.message) })
}

/// Waits until the program is installed. It says so as soon as its menu entries are there, even if
/// the installer has opened the program and that stays open.
fn run_winbox(args: &[String]) -> Result<Vec<String>, String> {
    use std::io::BufRead;
    let mut child = Command::new("ultima-winbox")
        .args(args)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Windows programs cannot be started: {e}"))?;
    let lines = child.stdout.take().map(std::io::BufReader::new).into_iter().flat_map(|r| r.lines().map_while(Result::ok));
    for line in lines {
        if let Some(outcome) = parse_outcome(&line) {
            return outcome;
        }
    }
    let _ = child.wait();
    Err("The program ended without an answer.".into())
}

#[derive(Debug, Clone)]
pub enum Message {
    AllowInternet(bool),
    Finished(Result<Vec<String>, String>),
    OpenProgram,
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
    internet: bool,
    /// What is being installed or tried out now.
    busy: Option<String>,
    installed: Option<Vec<String>>,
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

    fn on_close_requested(&self, id: cosmic::iced::window::Id) -> Option<Self::Message> {
        if self.core.main_window_id() == Some(id) {
            crate::end_now();
        }
        None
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
                internet: false,
                busy: None,
                installed: None,
            },
            Task::none(),
        )
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let mut body = Column::new().spacing(14).padding(20).width(Length::Fill);
        body = body.push(text("Windows Apps").size(20));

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
            body = body.push(text("Looking at the file…"));
            return body.into();
        };

        if let Some(ref programs) = self.installed {
            let what = match programs.as_slice() {
                [one] => format!("{one} is installed. You find it in the Start menu."),
                all => format!("Installed. You find these in the Start menu: {}.", all.join(", ")),
            };
            return body
                .push(text(what).size(15))
                .push(text("What you save in it goes to Documents, into the folder Windows apps.").size(12))
                .push(
                    Row::new()
                        .spacing(10)
                        .push(button::suggested("Open").on_press(Message::OpenProgram))
                        .push(button::standard("Close").on_press(Message::Cancel)),
                )
                .into();
        }
        if let Some(ref name) = self.busy {
            return body
                .push(text(format!("Getting {name} ready…")).size(15))
                .push(text("This takes a minute or two. The program then opens a window of its own: follow what it says there.").size(12))
                .into();
        }

        body = body.push(text(format!("File: {}", decision.file_name)).size(13));
        body = body.push(divider::horizontal::default());

        if decision.kind == "PreferNativeAlternative" && !self.force_windows_view {
            if let Some(ref alt) = decision.native_alternative {
                body = body
                    .push(text(format!("The Store has {} for ProtOS", alt.native_name)).size(15))
                    .push(
                        text("It is faster and uses less battery than the Windows version.")
                            .size(12),
                    );
                if let (None, Some(url)) = (&alt.flatpak_id, &alt.web_url) {
                    body = body.push(text(format!("Website: {url}")).size(12));
                }
                let actions = Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(button::suggested("Open in Store").on_press(Message::OpenNativeAlternative))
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
                        .push(text("ProtOS does not know this program").size(14))
                        .push(
                            text(
                                "Only go on if you trust where it came from. To be safe it runs shut off from the rest of the PC and does not see your files. You can allow it more later in Settings, under Apps.",
                            )
                            .size(12),
                        ),
                )
                .padding(12)
                .width(Length::Fill)
                .class(cosmic::theme::Container::Card),
            );
        } else if let Some(ref recipe) = decision.catalog_recipe {
            body = body.push(
                container(
                    Column::new()
                        .spacing(4)
                        .push(text(format!("{} is known to work", recipe.display_name)).size(14))
                        .push(text("It runs shut off from the rest of the PC and does not see your files. You can allow it more later in Settings, under Apps.").size(12))
                        .push(text(&recipe.notes).size(12)),
                )
                .padding(12)
                .width(Length::Fill)
                .class(cosmic::theme::Container::Card),
            );
        }

        body = body.push(
            Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .push(toggler(self.internet).on_toggle(Message::AllowInternet))
                .push(text("It may use the internet").size(13)),
        );

        let actions = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(button::suggested("Install").on_press(Message::InstallAsApp))
            .push(button::standard("Run once").on_press(Message::RunOnce))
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
                    let name = d.catalog_recipe.as_ref().map_or_else(|| plain_name(&d.slug), |r| r.display_name.clone());
                    let args = build_winbox_install_args(&d.slug, &self.file_path, &name, run_once, self.internet);
                    self.busy = Some(name);
                    return Task::perform(async move { run_winbox(&args) }, |r| cosmic::Action::App(Message::Finished(r)));
                }
                Task::none()
            }
            Message::AllowInternet(on) => {
                self.internet = on;
                Task::none()
            }
            Message::Finished(result) => {
                self.busy = None;
                match result {
                    // Tried out once: nothing stays, so there is nothing to say.
                    Ok(programs) if programs.is_empty() => std::process::exit(0),
                    Ok(programs) => self.installed = Some(programs),
                    Err(e) => self.error_message = Some(e),
                }
                Task::none()
            }
            Message::OpenProgram => {
                if let Some(ref d) = self.decision {
                    if let Err(e) = Command::new("ultima-winbox").args(["run", &d.slug]).spawn() {
                        self.error_message = Some(format!("It could not be opened: {e}"));
                        return Task::none();
                    }
                }
                std::process::exit(0);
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
    cosmic::app::run::<WinHandlerDialogApp>(cosmic::app::Settings::default(), file_path)?;
    end_now()
}

/// Ends the app at once. The usual way first takes the window's libraries apart while threads that listen to the
/// window, the clipboard or sound still run, and one of them can crash then.
pub(crate) fn end_now() -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    unsafe { _exit(0) }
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

        let args = build_winbox_install_args("demo", "/tmp/demo.exe", "Demo App", true, false);
        assert_eq!(
            args,
            vec!["install-exe", "demo", "/tmp/demo.exe", "--name", "Demo App", "--run-once"]
        );
        assert_eq!(plain_name("my-tool"), "My tool");
        assert_eq!(parse_outcome(r#"{"ok":true,"programs":["7-Zip"]}"#), Some(Ok(vec!["7-Zip".to_string()])));
        assert_eq!(parse_outcome(r#"{"ok":false,"message":"No."}"#), Some(Err("No.".to_string())));
        assert_eq!(parse_outcome("wine: hello"), None);
    }
}
