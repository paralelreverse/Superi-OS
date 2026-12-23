//! Ultima Assistant `libcosmic` GUI:
//! - Header: `Assistant`, `Runs on this PC`
//! - Left sidebar: `+ New Chat`, persisted `RECENT CHATS`, honest `What it may use`
//!   grouped by `ToolDomain` with live per-group on/off toggles and stdio MCP approval
//! - Main pane: collapsible `Running local tools...` trace (`✓` / `✗` steps), model-driven
//!   OpenAI `tool_calls` execution (never pre-executing tools before the model asks),
//!   contextual quick-action buttons routed through `org.ultima.AppAutomation`,
//!   `ConfirmDestructive` card pausing & resuming the tool loop on state-changing actions,
//!   voice dictation via `org.ultima.Accessibility.Voice`, D-Bus `OpenWithPrompt` handoff,
//!   and offline privacy footer.

use crate::conversation::{
    default_threads_path, load_threads, plain_text, save_threads, title_for, ChatThread, ConversationMessage,
    PendingDestructiveCall, QuickAction, ToolTrace,
};
use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, ContentFit, Length, Subscription};
use cosmic::widget::{
    button, container, divider, icon, image, scrollable, text, text_input, Column, Row,
};
use cosmic::Element;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use ultima_ai_harness::app_automation::{
    discover_running_ultima_apps, invoke_app_automation, select_dynamic_app_tools_for_query,
};
use ultima_ai_harness::attachments::{
    build_attachment_prompt_context, load_attachment, pick_files_via_portal, LoadedAttachment,
};
use ultima_ai_harness::desktop_apps::{find_desktop_app, launch_desktop_app, scan_installed_apps};
use ultima_ai_harness::executor::ToolExecutionContext;
use ultima_ai_harness::mcp_stdio::{
    default_mcp_config_path, discover_enabled_mcp_tools, load_mcp_config, save_mcp_config,
    to_openai_tool as mcp_to_openai_tool, McpServersConfig,
};
use ultima_ai_harness::mcp_tools::{
    default_settings_path, is_assistant_online_enabled, is_code_execution_enabled,
    load_enabled_tool_domains, read_code_confirm_each_run_from,
    read_confirm_state_changes_setting_from, save_enabled_tool_domains, search_tools_for_turn,
    to_openai_tool_schema, ToolDomain,
};
use ultima_ai_harness::memory::default_memory_path;
use ultima_ai_harness::thinking::{
    resume_after_confirmation, run_tool_calling_loop, AgentLoopOutcome, ChatMessage,
    HarnessToolRunner, LocalInferenceClient,
};
use ultima_ai_harness::voice::VoiceState;
use ultima_ai_harness::web_search::WebSource;

pub const APP_ID: &str = "org.ultima.Assistant";

static EXTERNAL_PROMPTS: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();

pub fn enqueue_external_prompt(prompt: String) {
    let q = EXTERNAL_PROMPTS.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Ok(mut guard) = q.lock() {
        let trimmed = prompt.trim();
        if !trimmed.is_empty() {
            guard.push_back(trimmed.to_string());
        }
    }
}

fn pop_external_prompt() -> Option<String> {
    let q = EXTERNAL_PROMPTS.get()?;
    q.lock().ok()?.pop_front()
}

#[derive(Debug, Clone)]
pub enum TurnResult {
    Finished {
        content: String,
        steps: Vec<String>,
        elapsed: String,
        actions: Vec<QuickAction>,
        sources: Vec<WebSource>,
        images: Vec<PathBuf>,
    },
    NeedsConfirmation {
        pending: PendingDestructiveCall,
        elapsed: String,
    },
}

#[derive(Debug, Clone)]
pub enum Message {
    NewChat,
    SelectThread(usize),
    InputChanged(String),
    SubmitPrompt,
    AttachFiles,
    FilesPicked(Result<Vec<LoadedAttachment>, String>),
    RemoveAttachment(String),
    OpenWebSource(String),
    PollExternalPrompt,
    /// The window is there: put the cursor into the text field.
    FocusInput,
    ToggleVoice,
    VoiceStarted(bool),
    VoiceTranscribed(String),
    ReadAloud(usize),
    StopReading,
    ToggleTrace(usize),
    ToggleToolDomain(ToolDomain),
    ApproveMcpServer(String),
    RunQuickAction(QuickAction),
    QuickActionFinished(Result<String, String>),
    ConfirmDestructive(bool),
    TurnCompleted(Result<TurnResult, String>),
}

pub struct UltimaAssistantApp {
    core: Core,
    threads: Vec<ChatThread>,
    threads_path: PathBuf,
    active_thread: usize,
    input_draft: String,
    attachments: Vec<LoadedAttachment>,
    next_attachment_seq: usize,
    voice_state: VoiceState,
    pending_destructive: Option<PendingDestructiveCall>,
    enabled_domains: Vec<ToolDomain>,
    online_enabled: bool,
    code_enabled: bool,
    mcp_config: McpServersConfig,
    status_notice: Option<String>,
    ai_endpoint: String,
    /// The answer that is being read aloud.
    reading: Option<usize>,
    /// The chat the last question was asked in: the answer belongs there, whatever is open by then.
    asked_in: String,
    thinking: bool,
    has_answered: bool,
}

impl UltimaAssistantApp {
    fn persist(&self) {
        let _ = save_threads(&self.threads_path, &self.threads);
    }

    fn refresh_settings_flags(&mut self) {
        if let Ok(settings_path) = default_settings_path() {
            self.online_enabled = is_assistant_online_enabled(&settings_path);
            self.code_enabled = is_code_execution_enabled(&settings_path);
        } else {
            self.online_enabled = false;
            self.code_enabled = false;
        }
    }

    /// Opens an empty chat: the newest one if nothing was written in it, otherwise a new one.
    fn open_new_chat(&mut self) {
        if self.threads.first().map_or(true, |t| !t.messages.is_empty()) {
            let id = format!("thread-{}", chrono::Local::now().timestamp_micros());
            self.threads.insert(0, ChatThread::new_empty(id));
        }
        self.active_thread = 0;
        self.reading = None;
    }

    fn dispatch_prompt(&mut self, prompt: String) -> Task<Message> {
        let mut prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            if self.attachments.is_empty() {
                return Task::none();
            }
            prompt = "Inspect the attached file(s).".to_string();
        }
        self.refresh_settings_flags();
        self.pending_destructive = None;
        self.status_notice = None;
        let thread = &mut self.threads[self.active_thread];
        if thread.messages.is_empty() {
            thread.title = title_for(&prompt);
        }
        self.asked_in = thread.id.clone();
        self.thinking = true;
        thread.messages.push(ConversationMessage {
            is_user: true,
            text: prompt.clone(),
            trace: None,
            actions: Vec::new(),
            sources: Vec::new(),
            images: Vec::new(),
        });

        let msg_count = thread.messages.len();
        let attachments = self.attachments.clone();
        let mut base_history: Vec<ChatMessage> = Vec::with_capacity(msg_count);
        for (idx, m) in thread.messages.iter().enumerate() {
            if m.is_user {
                if idx + 1 == msg_count && !attachments.is_empty() {
                    let (att_ctx, image_urls) = build_attachment_prompt_context(&attachments);
                    let combined = format!("{}\n{}", m.text, att_ctx);
                    base_history.push(ChatMessage::user_with_images(combined, &image_urls));
                } else {
                    base_history.push(ChatMessage::user(m.text.clone()));
                }
            } else {
                base_history.push(ChatMessage::assistant(m.text.clone()));
            }
        }
        let endpoint = self.ai_endpoint.clone();
        let enabled_domains = self.enabled_domains.clone();
        let mcp_config = self.mcp_config.clone();
        self.persist();

        Task::perform(
            async move {
                let t0 = Instant::now();
                let settings_path = default_settings_path()?;
                let memory_path = default_memory_path()?;
                let online_enabled = is_assistant_online_enabled(&settings_path);
                let code_execution_enabled = is_code_execution_enabled(&settings_path);
                let code_confirm_each_run = read_code_confirm_each_run_from(&settings_path);
                let confirm_state_changes = read_confirm_state_changes_setting_from(&settings_path);

                // 1. Shortlist built-in tool schemas ONLY (never execute before the model asks;
                //    strictly omits online tools when offline and `run_code` when disabled).
                let mut tool_schemas: Vec<Value> = search_tools_for_turn(
                    &prompt,
                    &enabled_domains,
                    online_enabled,
                    code_execution_enabled,
                    !attachments.is_empty(),
                    6,
                )
                .into_iter()
                .map(to_openai_tool_schema)
                .collect();

                // 2. Discover running org.ultima.* AppAutomation capabilities if enabled.
                let discovered_apps = if enabled_domains.contains(&ToolDomain::Applications) {
                    if let Ok(conn) = zbus::Connection::session().await {
                        discover_running_ultima_apps(&conn).await
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                if !discovered_apps.is_empty() {
                    tool_schemas.extend(select_dynamic_app_tools_for_query(
                        &prompt,
                        &discovered_apps,
                        6,
                    ));
                }

                // 3. Discover approved local stdio MCP extension tools if opted in.
                let mcp_tools = if enabled_domains.contains(&ToolDomain::McpExtensions) {
                    discover_enabled_mcp_tools(&mcp_config).await
                } else {
                    Vec::new()
                };
                for t in &mcp_tools {
                    tool_schemas.push(mcp_to_openai_tool(t));
                }

                let ctx = ToolExecutionContext {
                    enabled_domains,
                    online_enabled,
                    code_execution_enabled,
                    code_confirm_each_run,
                    confirm_state_changes,
                    user_prompt: prompt.clone(),
                    attachments,
                    discovered_apps,
                    mcp_config,
                    mcp_tools,
                    settings_path,
                    memory_path,
                    ai_endpoint: endpoint.clone(),
                };
                let runner = HarnessToolRunner { ctx: ctx.clone() };
                let client = LocalInferenceClient::new(endpoint);

                let outcome = run_tool_calling_loop(&base_history, tool_schemas, &client, &runner)
                    .await
                    .map_err(|e| e.to_string())?;
                let elapsed = format!("{:.1}s", t0.elapsed().as_secs_f32());

                Ok(match outcome {
                    AgentLoopOutcome::Finished {
                        content,
                        steps,
                        actions,
                        sources,
                        generated_images,
                        ..
                    } => TurnResult::Finished {
                        content,
                        steps: steps.iter().map(|s| s.format_line()).collect(),
                        elapsed,
                        actions: actions.into_iter().map(QuickAction::from_spec).collect(),
                        sources,
                        images: generated_images,
                    },
                    AgentLoopOutcome::NeedsConfirmation(suspended) => {
                        let tool_name = suspended.pending_call.function.name.clone();
                        let summary = suspended.pending_call.display_summary();
                        TurnResult::NeedsConfirmation {
                            pending: PendingDestructiveCall {
                                tool_name,
                                summary,
                                suspended,
                                context: ctx,
                            },
                            elapsed,
                        }
                    }
                })
            },
            |res| cosmic::Action::App(Message::TurnCompleted(res)),
        )
    }

    fn render_sidebar(&self) -> Element<'_, Message> {
        let mut recent = Column::new().spacing(6).width(Length::Fill);
        for (idx, t) in self.threads.iter().enumerate() {
            let prefix = if idx == self.active_thread { "▸ " } else { "" };
            recent = recent.push(
                button::custom(
                    Column::new()
                        .spacing(2)
                        .push(text(t.when()).size(11))
                        .push(text(format!("{prefix}{}", t.title)).size(12)),
                )
                .width(Length::Fill)
                .padding(8)
                .on_press(Message::SelectThread(idx)),
            );
        }

        let mut mcp_list = Column::new()
            .spacing(6)
            .width(Length::Fill)
            .push(text("What it may use").size(11));

        for &domain in ToolDomain::ALL {
            let enabled = self.enabled_domains.contains(&domain);
            let badge = match domain {
                ToolDomain::WebAndOnline if !self.online_enabled => "Off (Settings)",
                ToolDomain::CodeSandbox if !self.code_enabled => "Off (Settings)",
                _ if enabled => "On",
                _ => "Off",
            };
            let tool_summary = if domain == ToolDomain::McpExtensions {
                if self.mcp_config.servers.is_empty() {
                    "None added".to_string()
                } else {
                    self.mcp_config
                        .servers
                        .iter()
                        .map(|s| {
                            if s.approved {
                                s.id.clone()
                            } else {
                                format!("{} (unapproved)", s.id)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            } else {
                String::new()
            };

            let row = Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .push(text(domain.display_name()).size(12).width(Length::Fill))
                .push(button::text(badge).on_press(Message::ToggleToolDomain(domain)));

            mcp_list = mcp_list.push(row);
            if !tool_summary.is_empty() {
                mcp_list = mcp_list.push(text(tool_summary).size(10));
            }
        }

        for srv in &self.mcp_config.servers {
            if srv.enabled && !srv.approved {
                mcp_list = mcp_list.push(
                    button::suggested(format!("Approve MCP: {}", srv.id))
                        .on_press(Message::ApproveMcpServer(srv.id.clone())),
                );
            }
        }

        container(
            Column::new()
                .spacing(12)
                .padding(12)
                .width(Length::Fixed(240.0))
                .height(Length::Fill)
                .push(
                    button::text("+ New Chat")
                        .width(Length::Fill)
                        .on_press(Message::NewChat),
                )
                .push(text("RECENT CHATS").size(11))
                .push(scrollable(recent).height(Length::FillPortion(2)))
                .push(divider::horizontal::default())
                .push(scrollable(mcp_list).height(Length::FillPortion(3))),
        )
        .height(Length::Fill)
        .into()
    }

    fn render_conversation(&self) -> Element<'_, Message> {
        let thread = &self.threads[self.active_thread];
        let mut feed = Column::new().spacing(12).width(Length::Fill);

        for (idx, msg) in thread.messages.iter().enumerate() {
            if msg.is_user {
                feed = feed.push(
                    container(text(msg.text.clone()).size(14))
                        .padding(10)
                        .width(Length::Fill)
                        .class(cosmic::theme::Container::Card),
                );
                continue;
            }

            let mut block = Column::new().spacing(8).width(Length::Fill);
            if let Some(trace) = &msg.trace {
                let header = format!("{} What I did ({})", if trace.expanded { "▾" } else { "▸" }, trace.duration_display);
                let mut trace_col = Column::new()
                    .spacing(4)
                    .push(button::text(header).on_press(Message::ToggleTrace(idx)));
                if trace.expanded {
                    for step in &trace.steps {
                        let line = if step.starts_with("✓ ")
                            || step.starts_with("✗ ")
                            || step.starts_with("🌐 ")
                        {
                            step.clone()
                        } else {
                            format!("✓ {step}")
                        };
                        trace_col = trace_col.push(text(line).size(12));
                    }
                }
                block = block.push(container(trace_col).padding(8).width(Length::Fill));
            }

            block = block.push(text(msg.text.clone()).size(14));

            block = block.push(if self.reading == Some(idx) {
                button::text("Stop reading").on_press(Message::StopReading)
            } else {
                button::text("Read aloud").on_press(Message::ReadAloud(idx))
            });

            if !msg.images.is_empty() {
                for img_path in &msg.images {
                    if img_path.is_file() {
                        block = block.push(
                            image(image::Handle::from_path(img_path.clone()))
                                .width(Length::Fixed(420.0))
                                .height(Length::Fixed(280.0))
                                .content_fit(ContentFit::Contain),
                        );
                    }
                }
            }

            if !msg.sources.is_empty() {
                let mut src_col = Column::new()
                    .spacing(4)
                    .push(text("Sources").size(11));
                for src in &msg.sources {
                    let short_title: String = src.title.chars().take(64).collect();
                    let label = format!("🌐 [{}] {}", src.index, short_title);
                    src_col = src_col.push(
                        button::text(label).on_press(Message::OpenWebSource(src.url.clone())),
                    );
                }
                block = block.push(container(src_col).padding(6).width(Length::Fill));
            }

            if !msg.actions.is_empty() {
                let mut act_row = Row::new().spacing(8);
                for act in &msg.actions {
                    act_row = act_row.push(
                        button::text(act.label.clone())
                            .on_press(Message::RunQuickAction(act.clone())),
                    );
                }
                block = block.push(act_row);
            }

            feed = feed.push(block);
        }
        let asked_here = thread.id == self.asked_in;
        if self.thinking && asked_here {
            feed = feed.push(text(if self.has_answered {
                "Thinking…"
            } else {
                "Thinking… The first answer takes longer, because the AI has to start."
            }).size(14));
        }

        let mut main_col = Column::new()
            .spacing(10)
            .padding(16)
            .width(Length::Fill)
            .height(Length::Fill)
            .push(
                Column::new()
                    .spacing(2)
                    .push(text(thread.title.clone()).size(15))
                    .push(text(thread.when()).size(11)),
            )
            .push(divider::horizontal::default())
            .push(scrollable(feed).anchor_bottom().height(Length::Fill));

        if let Some(notice) = &self.status_notice {
            main_col = main_col.push(text(notice.clone()).size(11));
        }

        if let Some(pending) = self.pending_destructive.as_ref().filter(|_| asked_here) {
            main_col = main_col.push(
                container(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(
                            text(format!("May I do this? {}", pending.summary))
                                .size(12)
                                .width(Length::Fill),
                        )
                        .push(button::suggested("Yes").on_press(Message::ConfirmDestructive(true)))
                        .push(button::standard("No").on_press(Message::ConfirmDestructive(false))),
                )
                .padding(10)
                .width(Length::Fill),
            );
        }

        if !self.attachments.is_empty() {
            let mut chip_row = Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(text("Attached:").size(11));
            for att in &self.attachments {
                chip_row = chip_row.push(
                    button::standard(format!("{} ×", att.filename))
                        .on_press(Message::RemoveAttachment(att.id.clone())),
                );
            }
            main_col = main_col.push(chip_row);
        }

        let mic_icon = match self.voice_state {
            VoiceState::Idle => "audio-input-microphone-symbolic",
            VoiceState::Listening | VoiceState::Transcribing => "media-record-symbolic",
        };
        let input_row = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(button::icon(icon::from_name(mic_icon)).on_press(Message::ToggleVoice))
            .push(
                text_input("Ask anything", &self.input_draft)
                    .id(input_id())
                    .on_input(Message::InputChanged)
                    .on_submit(|_| Message::SubmitPrompt)
                    .width(Length::Fill),
            )
            .push(
                button::icon(icon::from_name("mail-attachment-symbolic"))
                    .on_press(Message::AttachFiles),
            )
            .push(button::text("Send").on_press(Message::SubmitPrompt));

        let footer = if self.online_enabled {
            "Runs on this PC and may look things up on the internet"
        } else {
            "Runs on this PC. Nothing you write leaves it."
        };

        main_col = main_col.push(input_row).push(text(footer).size(11));

        main_col.into()
    }
}

fn input_id() -> cosmic::widget::Id {
    cosmic::widget::Id::new("ask")
}

impl cosmic::Application for UltimaAssistantApp {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = Option<String>;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, initial_prompt: Self::Flags) -> (Self, Task<Self::Message>) {
        let threads_path = default_threads_path();
        let threads = load_threads(&threads_path);
        let (enabled_domains, online_enabled, code_enabled) = match default_settings_path() {
            Ok(settings_path) => (
                load_enabled_tool_domains(&settings_path),
                is_assistant_online_enabled(&settings_path),
                is_code_execution_enabled(&settings_path),
            ),
            Err(_) => (ToolDomain::DEFAULT_ENABLED.to_vec(), false, false),
        };
        let mcp_config = load_mcp_config(&default_mcp_config_path());
        let ai_endpoint = std::env::var("ULTIMA_AI_ENDPOINT")
            .unwrap_or_else(|_| "http://127.0.0.1:11435".into());

        let mut app = Self {
            core,
            threads,
            threads_path,
            active_thread: 0,
            input_draft: String::new(),
            attachments: Vec::new(),
            next_attachment_seq: 1,
            voice_state: VoiceState::Idle,
            pending_destructive: None,
            enabled_domains,
            online_enabled,
            code_enabled,
            mcp_config,
            status_notice: None,
            ai_endpoint,
            reading: None,
            asked_in: String::new(),
            thinking: false,
            has_answered: false,
        };

        let task = match initial_prompt {
            Some(prompt) if !prompt.trim().is_empty() => {
                app.open_new_chat();
                app.dispatch_prompt(prompt)
            }
            _ => Task::none(),
        };
        let focus = Task::perform(async { tokio::time::sleep(Duration::from_millis(400)).await }, |()| cosmic::Action::App(Message::FocusInput));

        (app, Task::batch([task, focus]))
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        cosmic::iced::time::every(Duration::from_millis(250)).map(|_| Message::PollExternalPrompt)
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let header = Row::new()
            .spacing(12)
            .padding([8, 14])
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text("Assistant").size(15))
            .push(text("Runs on this PC").size(12));

        let split = Row::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(self.render_sidebar())
            .push(divider::vertical::default())
            .push(self.render_conversation());

        Column::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(header)
            .push(divider::horizontal::default())
            .push(split)
            .into()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::NewChat => {
                self.open_new_chat();
                self.attachments.clear();
                self.refresh_settings_flags();
                self.persist();
                text_input::focus(input_id())
            }
            Message::FocusInput => text_input::focus(input_id()),
            Message::SelectThread(idx) => {
                if idx < self.threads.len() {
                    self.active_thread = idx;
                    self.reading = None;
                }
                self.refresh_settings_flags();
                Task::none()
            }
            Message::InputChanged(v) => {
                self.input_draft = v;
                Task::none()
            }
            // One question at a time; what is written stays in the box.
            Message::SubmitPrompt if self.thinking => Task::none(),
            Message::SubmitPrompt => {
                let prompt = std::mem::take(&mut self.input_draft);
                self.dispatch_prompt(prompt)
            }
            Message::AttachFiles => {
                let start_seq = self.next_attachment_seq;
                Task::perform(
                    async move {
                        let paths = pick_files_via_portal().await?;
                        let mut loaded = Vec::new();
                        for (idx, p) in paths.into_iter().enumerate() {
                            let id = format!("att-{}", start_seq + idx);
                            loaded.push(load_attachment(id, &p)?);
                        }
                        Ok(loaded)
                    },
                    |res| cosmic::Action::App(Message::FilesPicked(res)),
                )
            }
            Message::FilesPicked(res) => {
                match res {
                    Ok(mut items) => {
                        if !items.is_empty() {
                            self.next_attachment_seq += items.len();
                            let names: Vec<String> =
                                items.iter().map(|a| a.filename.clone()).collect();
                            self.attachments.append(&mut items);
                            self.status_notice =
                                Some(format!("Attached: {}", names.join(", ")));
                        }
                    }
                    Err(e) => {
                        self.status_notice = Some(format!("Could not attach file: {e}"));
                    }
                }
                Task::none()
            }
            Message::RemoveAttachment(id) => {
                self.attachments.retain(|a| a.id != id);
                Task::none()
            }
            Message::OpenWebSource(url) => {
                if !(url.starts_with("https://") || url.starts_with("http://")) {
                    self.status_notice = Some("Refused non-http(s) source URL.".into());
                    return Task::none();
                }
                Task::perform(
                    async move {
                        let out = Command::new("xdg-open")
                            .arg(&url)
                            .output()
                            .map_err(|e| format!("Failed running xdg-open: {e}"))?;
                        if !out.status.success() {
                            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                            return Err(format!("xdg-open failed ({}): {stderr}", out.status));
                        }
                        Ok(format!("Opened {url}"))
                    },
                    |res| cosmic::Action::App(Message::QuickActionFinished(res)),
                )
            }
            Message::PollExternalPrompt if self.thinking => Task::none(),
            Message::PollExternalPrompt => {
                if let Some(prompt) = pop_external_prompt() {
                    self.open_new_chat();
                    return self.dispatch_prompt(prompt);
                }
                Task::none()
            }
            Message::ToggleToolDomain(domain) => {
                self.refresh_settings_flags();
                if let Some(pos) = self.enabled_domains.iter().position(|d| *d == domain) {
                    self.enabled_domains.remove(pos);
                } else {
                    self.enabled_domains.push(domain);
                    if domain == ToolDomain::WebAndOnline && !self.online_enabled {
                        self.status_notice = Some(
                            "Switch on 'Let the assistant use the internet' in Settings, AI and search, first."
                                .into(),
                        );
                    } else if domain == ToolDomain::CodeSandbox && !self.code_enabled {
                        self.status_notice = Some(
                            "Switch on 'Let it write and run small programs' in Settings, AI and search, first."
                                .into(),
                        );
                    }
                }
                if let Ok(settings_path) = default_settings_path() {
                    let _ = save_enabled_tool_domains(&settings_path, &self.enabled_domains);
                }
                if domain == ToolDomain::McpExtensions {
                    self.mcp_config.enabled =
                        self.enabled_domains.contains(&ToolDomain::McpExtensions);
                    let _ = save_mcp_config(&default_mcp_config_path(), &self.mcp_config);
                }
                Task::none()
            }
            Message::ApproveMcpServer(server_id) => {
                if let Some(srv) = self
                    .mcp_config
                    .servers
                    .iter_mut()
                    .find(|s| s.id == server_id)
                {
                    srv.approved = true;
                    let _ = save_mcp_config(&default_mcp_config_path(), &self.mcp_config);
                    self.status_notice = Some(format!("Approved local stdio MCP server `{server_id}`."));
                }
                Task::none()
            }
            Message::TurnCompleted(res) => {
                self.refresh_settings_flags();
                self.thinking = false;
                let Some(thread) = self.threads.iter_mut().find(|t| t.id == self.asked_in) else {
                    return Task::none();
                };
                match res {
                    Ok(TurnResult::Finished {
                        content,
                        steps,
                        elapsed,
                        actions,
                        sources,
                        images,
                    }) => {
                        self.pending_destructive = None;
                        self.has_answered = true;
                        let trace = if steps.is_empty() {
                            None
                        } else {
                            Some(ToolTrace {
                                duration_display: elapsed,
                                expanded: false,
                                steps,
                            })
                        };
                        thread.messages.push(ConversationMessage {
                            is_user: false,
                            text: plain_text(&content, !sources.is_empty()),
                            trace,
                            actions,
                            sources,
                            images,
                        });
                    }
                    Ok(TurnResult::NeedsConfirmation { pending, .. }) => {
                        self.pending_destructive = Some(pending);
                    }
                    Err(err) => {
                        self.pending_destructive = None;
                        // Nobody listens: switched off, by a person or because this PC has too little memory.
                        let on = std::net::TcpStream::connect(("127.0.0.1", 11435)).is_ok();
                        if !on {
                            let _ = std::process::Command::new("ultima-settings-app").args(["open", "assistant"]).spawn();
                        }
                        thread.messages.push(ConversationMessage {
                            is_user: false,
                            text: if on {
                                eprintln!("no answer: {err}");
                                "Something went wrong and I could not answer. Please ask again in a moment.".to_string()
                            } else {
                                "AI is switched off on this PC, so I cannot answer. On PCs with less than 8 GB of memory it is off from the start, because it would be very slow. Settings has just opened, where you can switch it on.".to_string()
                            },
                            trace: None,
                            actions: Vec::new(),
                            sources: Vec::new(),
                            images: Vec::new(),
                        });
                    }
                }
                self.persist();
                Task::none()
            }
            Message::ToggleVoice => match self.voice_state {
                VoiceState::Idle => {
                    self.voice_state = VoiceState::Listening;
                    Task::perform(
                        async move {
                            let Ok(conn) = zbus::Connection::session().await else {
                                return false;
                            };
                            let name = "org.ultima.Accessibility.Voice";
                            let path = "/org/ultima/Accessibility/Voice";
                            match conn.call_method(Some(name), path, Some(name), "StartDictation", &()).await {
                                Ok(reply) => reply.body().deserialize::<bool>().unwrap_or(false),
                                Err(_) => false,
                            }
                        },
                        |started| cosmic::Action::App(Message::VoiceStarted(started)),
                    )
                }
                VoiceState::Listening => {
                    self.voice_state = VoiceState::Transcribing;
                    Task::perform(
                        async move {
                            if let Ok(conn) = zbus::Connection::session().await {
                                if let Ok(reply) = conn
                                    .call_method(
                                        Some("org.ultima.Accessibility.Voice"),
                                        "/org/ultima/Accessibility/Voice",
                                        Some("org.ultima.Accessibility.Voice"),
                                        "StopAndReturn",
                                        &(),
                                    )
                                    .await
                                {
                                    if let Ok(text) = reply.body().deserialize::<String>() {
                                        if !text.trim().is_empty() {
                                            return text;
                                        }
                                    }
                                }
                            }
                            String::new()
                        },
                        |text| cosmic::Action::App(Message::VoiceTranscribed(text)),
                    )
                }
                VoiceState::Transcribing => {
                    self.voice_state = VoiceState::Idle;
                    Task::none()
                }
            },
            Message::VoiceStarted(started) => {
                if !started {
                    self.voice_state = VoiceState::Idle;
                    self.status_notice = Some("Voice typing needs a microphone and AI switched on (Settings, AI and search).".into());
                }
                Task::none()
            }
            Message::ReadAloud(idx) => {
                let text = self.threads[self.active_thread].messages.get(idx).map(|m| m.text.clone()).unwrap_or_default();
                self.reading = Some(idx);
                Task::perform(
                    async move {
                        use tokio::io::AsyncWriteExt;
                        let child = tokio::process::Command::new("ultima-speak").stdin(std::process::Stdio::piped()).spawn();
                        if let Ok(mut child) = child {
                            if let Some(mut input) = child.stdin.take() {
                                let _ = input.write_all(text.as_bytes()).await;
                            }
                            let _ = child.wait().await;
                        }
                    },
                    |()| cosmic::Action::App(Message::StopReading),
                )
            }
            Message::StopReading => {
                if self.reading.take().is_some() {
                    let _ = std::process::Command::new("ultima-speak").arg("--stop").spawn();
                }
                Task::none()
            }
            Message::VoiceTranscribed(transcript) => {
                if self.voice_state == VoiceState::Transcribing {
                    self.voice_state = VoiceState::Idle;
                }
                if !transcript.trim().is_empty() {
                    if self.input_draft.is_empty() {
                        self.input_draft = transcript;
                    } else {
                        self.input_draft.push(' ');
                        self.input_draft.push_str(&transcript);
                    }
                }
                Task::none()
            }
            Message::ToggleTrace(idx) => {
                if let Some(msg) = self.threads[self.active_thread].messages.get_mut(idx) {
                    if let Some(t) = &mut msg.trace {
                        t.expanded = !t.expanded;
                    }
                }
                Task::none()
            }
            Message::RunQuickAction(act) => Task::perform(
                async move {
                    // Prefer org.ultima.AppAutomation for structured app actions.
                    if act.kind == "app_automation"
                        || (act.label == "Show in Files" && !act.target.is_empty())
                    {
                        let app = act.app.as_deref().unwrap_or("files");
                        let action_id = act.action_id.as_deref().unwrap_or("open_path");
                        let params: Value = if act.params_json.trim().is_empty() {
                            serde_json::json!({ "path": act.target })
                        } else {
                            serde_json::from_str(&act.params_json)
                                .unwrap_or_else(|_| serde_json::json!({ "path": act.target }))
                        };
                        match invoke_app_automation(app, action_id, &params, false, true).await {
                            Ok(Ok((display, res))) if res.ok => {
                                return Ok(format!("{display}: {}", res.message));
                            }
                            Ok(Ok((display, res))) => {
                                return Err(format!("{display} `{action_id}` failed: {}", res.message));
                            }
                            Ok(Err(e)) => return Err(e),
                            Err(e) => return Err(e.to_string()),
                        }
                    }

                    if act.kind == "open_app" || act.app.is_some() {
                        let app_query = act.app.as_deref().unwrap_or(&act.label);
                        let installed = scan_installed_apps();
                        if let Some(entry) = find_desktop_app(app_query, &installed) {
                            let target = (!act.target.trim().is_empty()).then_some(act.target.as_str());
                            return launch_desktop_app(entry, target);
                        }
                    }

                    let out = Command::new("xdg-open")
                        .arg(&act.target)
                        .output()
                        .map_err(|e| format!("Failed running xdg-open: {e}"))?;
                    if !out.status.success() {
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        return Err(format!("xdg-open failed ({}): {stderr}", out.status));
                    }
                    Ok(format!("Opened `{}`", act.target))
                },
                |res| cosmic::Action::App(Message::QuickActionFinished(res)),
            ),
            Message::QuickActionFinished(res) => {
                match res {
                    Ok(msg) => self.status_notice = Some(msg),
                    Err(err) => self.status_notice = Some(format!("Action failed: {err}")),
                }
                Task::none()
            }
            Message::ConfirmDestructive(approved) => {
                let Some(call) = self.pending_destructive.take() else {
                    return Task::none();
                };
                self.status_notice = None;
                self.thinking = true;
                let endpoint = self.ai_endpoint.clone();
                Task::perform(
                    async move {
                        let t0 = Instant::now();
                        let ctx = call.context.clone();
                        let runner = HarnessToolRunner { ctx: ctx.clone() };
                        let client = LocalInferenceClient::new(endpoint);
                        let outcome =
                            resume_after_confirmation(call.suspended, approved, &client, &runner)
                                .await
                                .map_err(|e| e.to_string())?;
                        let elapsed = format!("{:.1}s", t0.elapsed().as_secs_f32());
                        Ok(match outcome {
                            AgentLoopOutcome::Finished {
                                content,
                                steps,
                                actions,
                                sources,
                                generated_images,
                                ..
                            } => TurnResult::Finished {
                                content,
                                steps: steps.iter().map(|s| s.format_line()).collect(),
                                elapsed,
                                actions: actions.into_iter().map(QuickAction::from_spec).collect(),
                                sources,
                                images: generated_images,
                            },
                            AgentLoopOutcome::NeedsConfirmation(suspended) => {
                                let tool_name = suspended.pending_call.function.name.clone();
                                let summary = suspended.pending_call.display_summary();
                                TurnResult::NeedsConfirmation {
                                    pending: PendingDestructiveCall {
                                        tool_name,
                                        summary,
                                        suspended,
                                        context: ctx,
                                    },
                                    elapsed,
                                }
                            }
                        })
                    },
                    |res| cosmic::Action::App(Message::TurnCompleted(res)),
                )
            }
        }
    }
}
