//! Ultima Assistant `libcosmic` GUI:
//! - Header: `Ultima Assistant`, `Local · LFM3-VL 2B`, `System Ready · 0% CPU`
//! - Left sidebar: `+ New Chat`, persisted `RECENT CHATS`, `Tools & MCP Extensions`
//! - Main pane: collapsible `Running local tools...` trace, assistant replies,
//!   contextual quick-action buttons (`Open in FreeCAD`, `Show in Files`),
//!   live destructive-action replay banner, Parakeet voice dictation via
//!   `org.ultima.Accessibility.Voice`, D-Bus `OpenWithPrompt` handoff, and offline privacy footer.

use crate::conversation::{
    default_threads_path, load_threads, save_threads, ChatThread, ConversationMessage,
    PendingDestructiveCall, QuickAction, ToolTrace,
};
use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length, Subscription};
use cosmic::widget::{button, container, divider, icon, scrollable, text, text_input, Column, Row};
use cosmic::Element;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use ultima_ai_harness::executor::execute_whitelisted_tool;
use ultima_ai_harness::mcp_tools::{search_tools, McpHarnessError};
use ultima_ai_harness::thinking::{ChatMessage, LocalInferenceClient};
use ultima_ai_harness::voice::{
    record_wav_16k, transcribe_wav_local, VoicePipelineConfig, VoiceState,
};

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
pub enum Message {
    NewChat,
    SelectThread(usize),
    InputChanged(String),
    SubmitPrompt,
    PollExternalPrompt,
    ToggleVoice,
    VoiceTranscribed(String),
    ToggleTrace(usize),
    RunQuickAction(QuickAction),
    ConfirmDestructive(bool),
    DestructiveExecuted(Result<(String, String, Vec<QuickAction>), String>),
    ReplyReceived(
        Result<
            (
                String,
                Vec<String>,
                String,
                Vec<QuickAction>,
                Option<PendingDestructiveCall>,
            ),
            String,
        >,
    ),
}

pub struct UltimaAssistantApp {
    core: Core,
    threads: Vec<ChatThread>,
    threads_path: PathBuf,
    active_thread: usize,
    input_draft: String,
    voice_state: VoiceState,
    pending_destructive: Option<PendingDestructiveCall>,
    ai_endpoint: String,
}

impl UltimaAssistantApp {
    fn persist(&self) {
        let _ = save_threads(&self.threads_path, &self.threads);
    }

    fn dispatch_prompt(&mut self, prompt: String) -> Task<Message> {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return Task::none();
        }
        let thread = &mut self.threads[self.active_thread];
        if thread.messages.is_empty() {
            thread.title = prompt.chars().take(40).collect();
        }
        thread.messages.push(ConversationMessage {
            is_user: true,
            text: prompt.clone(),
            trace: None,
            actions: Vec::new(),
        });
        let candidate_tools: Vec<&'static str> = search_tools(&prompt, 3)
            .into_iter()
            .map(|t| t.name)
            .collect();
        let base_history: Vec<ChatMessage> = thread
            .messages
            .iter()
            .map(|m| ChatMessage {
                role: if m.is_user {
                    "user".into()
                } else {
                    "assistant".into()
                },
                content: m.text.clone(),
            })
            .collect();
        let endpoint = self.ai_endpoint.clone();
        self.persist();

        Task::perform(
            async move {
                let t0 = Instant::now();
                let mut steps = Vec::new();
                let mut observations = Vec::new();
                let mut actions = Vec::new();
                let mut needs_confirm: Option<PendingDestructiveCall> = None;

                for tool_name in candidate_tools {
                    match execute_whitelisted_tool(tool_name, &prompt, false).await {
                        Ok(res) => {
                            steps.push(res.trace_summary);
                            observations.push(format!("[{tool_name}]: {}", res.observation));
                            for (label, target) in res.suggested_actions {
                                actions.push(QuickAction {
                                    id: tool_name.to_string(),
                                    label,
                                    target,
                                });
                            }
                        }
                        Err(McpHarnessError::ConfirmationRequired(t)) => {
                            needs_confirm = Some(PendingDestructiveCall {
                                tool_name: t,
                                prompt: prompt.clone(),
                            });
                        }
                        Err(_) => {}
                    }
                }

                let mut history = base_history;
                if !observations.is_empty() {
                    history.push(ChatMessage {
                        role: "system".into(),
                        content: format!("Local MCP tool results:\n{}", observations.join("\n")),
                    });
                }

                let client = LocalInferenceClient::new(endpoint);
                let elapsed = format!("{:.1}s", t0.elapsed().as_secs_f32());
                match client.run_turn(&history).await {
                    Ok(turn) => {
                        if turn.escalated_to_thinking {
                            steps.push("Escalated turn to local reasoning mode".into());
                        }
                        Ok((turn.content, steps, elapsed, actions, needs_confirm))
                    }
                    Err(e) => Err(e.to_string()),
                }
            },
            |res| cosmic::Action::App(Message::ReplyReceived(res)),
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
                        .push(text(t.date_label.clone()).size(11))
                        .push(text(format!("{prefix}{}", t.title)).size(12)),
                )
                .width(Length::Fill)
                .padding(8)
                .on_press(Message::SelectThread(idx)),
            );
        }

        let mcp_list = Column::new()
            .spacing(6)
            .push(text("Tools & MCP Extensions").size(11))
            .push(text("• File System").size(12))
            .push(text("• Audio").size(12))
            .push(text("• System Controls").size(12))
            .push(text("• Calendar").size(12))
            .push(text("• Settings").size(12));

        container(
            Column::new()
                .spacing(12)
                .padding(12)
                .width(Length::Fixed(220.0))
                .height(Length::Fill)
                .push(button::text("+ New Chat").width(Length::Fill).on_press(Message::NewChat))
                .push(text("RECENT CHATS").size(11))
                .push(scrollable(recent).height(Length::Fill))
                .push(divider::horizontal::default())
                .push(mcp_list),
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
                    container(text(msg.text.clone()).size(13))
                        .padding(10)
                        .width(Length::Fill),
                );
                continue;
            }

            let mut block = Column::new().spacing(8).width(Length::Fill);
            if let Some(trace) = &msg.trace {
                let header = format!("✦ Running local tools... ({})", trace.duration_display);
                let mut trace_col = Column::new()
                    .spacing(4)
                    .push(button::text(header).on_press(Message::ToggleTrace(idx)));
                if trace.expanded {
                    for step in &trace.steps {
                        trace_col = trace_col.push(text(format!("✓ {step}")).size(12));
                    }
                }
                block = block.push(container(trace_col).padding(8).width(Length::Fill));
            }

            block = block.push(text(msg.text.clone()).size(13));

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

        let mut main_col = Column::new()
            .spacing(10)
            .padding(16)
            .width(Length::Fill)
            .height(Length::Fill)
            .push(
                Column::new()
                    .spacing(2)
                    .push(text(thread.title.clone()).size(15))
                    .push(text(thread.date_label.clone()).size(11)),
            )
            .push(divider::horizontal::default())
            .push(scrollable(feed).height(Length::Fill));

        if let Some(pending) = &self.pending_destructive {
            main_col = main_col.push(
                container(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(
                            text(format!(
                                "Confirm destructive action `{}`?",
                                pending.tool_name
                            ))
                            .width(Length::Fill),
                        )
                        .push(button::text("Approve").on_press(Message::ConfirmDestructive(true)))
                        .push(button::text("Cancel").on_press(Message::ConfirmDestructive(false))),
                )
                .padding(10)
                .width(Length::Fill),
            );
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
                text_input("Ask Ultima or hold Space to speak...", &self.input_draft)
                    .on_input(Message::InputChanged)
                    .on_submit(|_| Message::SubmitPrompt)
                    .width(Length::Fill),
            )
            .push(button::text("Send").on_press(Message::SubmitPrompt));

        main_col = main_col
            .push(input_row)
            .push(text("LFM3-VL · 100% offline & private · Model running locally").size(11));

        main_col.into()
    }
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
        let ai_endpoint = std::env::var("ULTIMA_AI_ENDPOINT")
            .unwrap_or_else(|_| "http://127.0.0.1:11435".into());

        let mut app = Self {
            core,
            threads,
            threads_path,
            active_thread: 0,
            input_draft: String::new(),
            voice_state: VoiceState::Idle,
            pending_destructive: None,
            ai_endpoint,
        };

        let task = match initial_prompt {
            Some(prompt) if !prompt.trim().is_empty() => {
                app.threads.insert(0, ChatThread::new_empty(format!("thread-{}", app.threads.len() + 1)));
                app.active_thread = 0;
                app.dispatch_prompt(prompt)
            }
            _ => Task::none(),
        };

        (app, task)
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
            .push(text("Ultima Assistant").size(15))
            .push(text("Local · LFM3-VL 2B").size(12))
            .push(text("System Ready · 0% CPU").size(12));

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
                let id = format!("thread-{}", self.threads.len() + 1);
                self.threads.insert(0, ChatThread::new_empty(id));
                self.active_thread = 0;
                self.persist();
                Task::none()
            }
            Message::SelectThread(idx) => {
                if idx < self.threads.len() {
                    self.active_thread = idx;
                }
                Task::none()
            }
            Message::InputChanged(v) => {
                self.input_draft = v;
                Task::none()
            }
            Message::SubmitPrompt => {
                let prompt = std::mem::take(&mut self.input_draft);
                self.dispatch_prompt(prompt)
            }
            Message::PollExternalPrompt => {
                if let Some(prompt) = pop_external_prompt() {
                    let id = format!("thread-{}", self.threads.len() + 1);
                    self.threads.insert(0, ChatThread::new_empty(id));
                    self.active_thread = 0;
                    return self.dispatch_prompt(prompt);
                }
                Task::none()
            }
            Message::ReplyReceived(res) => {
                let thread = &mut self.threads[self.active_thread];
                match res {
                    Ok((content, steps, elapsed, actions, needs_confirm)) => {
                        self.pending_destructive = needs_confirm;
                        let trace = if steps.is_empty() {
                            None
                        } else {
                            Some(ToolTrace {
                                duration_display: elapsed,
                                expanded: true,
                                steps,
                            })
                        };
                        thread.messages.push(ConversationMessage {
                            is_user: false,
                            text: content,
                            trace,
                            actions,
                        });
                    }
                    Err(err) => {
                        thread.messages.push(ConversationMessage {
                            is_user: false,
                            text: format!("Local inference service unavailable: {err}"),
                            trace: None,
                            actions: Vec::new(),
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
                            if let Ok(conn) = zbus::Connection::session().await {
                                let _ = conn
                                    .call_method(
                                        Some("org.ultima.Accessibility.Voice"),
                                        "/org/ultima/Accessibility/Voice",
                                        Some("org.ultima.Accessibility.Voice"),
                                        "StartDictation",
                                        &(),
                                    )
                                    .await;
                            }
                        },
                        |_| cosmic::Action::App(Message::VoiceTranscribed(String::new())),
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
                                        "StopDictation",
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
                            let wav = std::env::temp_dir().join(format!(
                                "ultima_assistant_ptt_{}.wav",
                                std::process::id()
                            ));
                            let mut text = String::new();
                            if record_wav_16k(&wav, 6) {
                                let cfg = VoicePipelineConfig::default();
                                text = transcribe_wav_local(&wav, &cfg).unwrap_or_default();
                                let _ = std::fs::remove_file(&wav);
                            }
                            text
                        },
                        |text| cosmic::Action::App(Message::VoiceTranscribed(text)),
                    )
                }
                VoiceState::Transcribing => {
                    self.voice_state = VoiceState::Idle;
                    Task::none()
                }
            },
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
            Message::RunQuickAction(act) => {
                match act.label.as_str() {
                    "Show in Files" => {
                        if Command::new("cosmic-files").arg(&act.target).spawn().is_err() {
                            let _ = Command::new("xdg-open").arg(&act.target).spawn();
                        }
                    }
                    "Open in FreeCAD" => {
                        if Command::new("freecad").arg(&act.target).spawn().is_err() {
                            let _ = Command::new("xdg-open").arg(&act.target).spawn();
                        }
                    }
                    _ => {
                        let _ = Command::new("xdg-open").arg(&act.target).spawn();
                    }
                }
                Task::none()
            }
            Message::ConfirmDestructive(approved) => {
                let pending = self.pending_destructive.take();
                if !approved {
                    self.threads[self.active_thread]
                        .messages
                        .push(ConversationMessage {
                            is_user: false,
                            text: "Cancelled destructive action.".into(),
                            trace: None,
                            actions: Vec::new(),
                        });
                    self.persist();
                    return Task::none();
                }
                let Some(call) = pending else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        match execute_whitelisted_tool(&call.tool_name, &call.prompt, true).await {
                            Ok(res) => {
                                let actions = res
                                    .suggested_actions
                                    .into_iter()
                                    .map(|(label, target)| QuickAction {
                                        id: call.tool_name.clone(),
                                        label,
                                        target,
                                    })
                                    .collect();
                                Ok((res.trace_summary, res.observation, actions))
                            }
                            Err(e) => Err(e.to_string()),
                        }
                    },
                    |r| cosmic::Action::App(Message::DestructiveExecuted(r)),
                )
            }
            Message::DestructiveExecuted(res) => {
                let thread = &mut self.threads[self.active_thread];
                match res {
                    Ok((trace_summary, observation, actions)) => {
                        thread.messages.push(ConversationMessage {
                            is_user: false,
                            text: observation,
                            trace: Some(ToolTrace {
                                duration_display: "confirmed".into(),
                                expanded: true,
                                steps: vec![trace_summary],
                            }),
                            actions,
                        });
                    }
                    Err(e) => {
                        thread.messages.push(ConversationMessage {
                            is_user: false,
                            text: format!("Confirmed action failed: {e}"),
                            trace: None,
                            actions: Vec::new(),
                        });
                    }
                }
                self.persist();
                Task::none()
            }
        }
    }
}
