//! Ultima Assistant `libcosmic` GUI matching Screenshot 4:
//! - Header: `Ultima Assistant`, `Local · LFM3-VL 2B`, `System Ready · 0% CPU`
//! - Left sidebar: `+ New Chat`, `RECENT CHATS`, `Tools & MCP Extensions`
//! - Main pane: collapsible `Running local tools...` trace, assistant replies,
//!   contextual quick-action buttons, destructive-action confirmation banner,
//!   hold-Space voice input bar, and offline privacy footer.

use crate::conversation::{ChatThread, ConversationMessage, QuickAction, ToolTrace};
use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, icon, scrollable, text, text_input, Column, Row};
use cosmic::Element;
use ultima_ai_harness::executor::execute_whitelisted_tool;
use ultima_ai_harness::mcp_tools::{search_tools, McpHarnessError};
use ultima_ai_harness::thinking::{ChatMessage, LocalInferenceClient};
use ultima_ai_harness::voice::VoiceState;
use std::time::Instant;

pub const APP_ID: &str = "org.ultima.Assistant";

#[derive(Debug, Clone)]
pub enum Message {
    NewChat,
    SelectThread(usize),
    InputChanged(String),
    SubmitPrompt,
    ToggleVoice,
    ToggleTrace(usize),
    RunQuickAction(QuickAction),
    ConfirmDestructive(bool),
    ReplyReceived(Result<(String, Vec<String>, String, Vec<QuickAction>, Option<String>), String>),
}

pub struct UltimaAssistantApp {
    core: Core,
    threads: Vec<ChatThread>,
    active_thread: usize,
    input_draft: String,
    voice_state: VoiceState,
    pending_destructive_tool: Option<String>,
    ai_endpoint: String,
}

impl UltimaAssistantApp {
    fn render_sidebar(&self) -> Element<'_, Message> {
        let mut recent = Column::new().spacing(6).width(Length::Fill);
        for (idx, t) in self.threads.iter().enumerate() {
            let prefix = if idx == self.active_thread { "▸ " } else { "" };
            recent = recent.push(
                button::custom(
                    Column::new()
                        .spacing(2)
                        .push(text(&t.date_label).size(11))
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
                    container(text(&msg.text).size(13))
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

            block = block.push(text(&msg.text).size(13));

            if !msg.actions.is_empty() {
                let mut act_row = Row::new().spacing(8);
                for act in &msg.actions {
                    act_row = act_row.push(
                        button::text(&act.label).on_press(Message::RunQuickAction(act.clone())),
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
                    .push(text(&thread.title).size(15))
                    .push(text(&thread.date_label).size(11)),
            )
            .push(divider::horizontal::default())
            .push(scrollable(feed).height(Length::Fill));

        if let Some(tool) = &self.pending_destructive_tool {
            main_col = main_col.push(
                container(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(text(format!("Confirm destructive tool `{tool}`?")).width(Length::Fill))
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
            .push(
                text("LFM3-VL · 100% offline & private · Model running locally")
                    .size(11),
            );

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
        let mut threads = vec![ChatThread::new_empty("thread-1")];
        if let Some(prompt) = initial_prompt {
            if !prompt.trim().is_empty() {
                threads[0].title = prompt.chars().take(36).collect();
                threads[0].messages.push(ConversationMessage {
                    is_user: true,
                    text: prompt,
                    trace: None,
                    actions: Vec::new(),
                });
            }
        }
        let ai_endpoint = std::env::var("ULTIMA_AI_ENDPOINT")
            .unwrap_or_else(|_| "http://127.0.0.1:11435".into());

        (
            Self {
                core,
                threads,
                active_thread: 0,
                input_draft: String::new(),
                voice_state: VoiceState::Idle,
                pending_destructive_tool: None,
                ai_endpoint,
            },
            Task::none(),
        )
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
                let prompt = self.input_draft.trim().to_string();
                if prompt.is_empty() {
                    return Task::none();
                }
                self.input_draft.clear();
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
                        role: if m.is_user { "user".into() } else { "assistant".into() },
                        content: m.text.clone(),
                    })
                    .collect();
                let endpoint = self.ai_endpoint.clone();

                Task::perform(
                    async move {
                        let t0 = Instant::now();
                        let mut steps = Vec::new();
                        let mut observations = Vec::new();
                        let mut actions = Vec::new();
                        let mut needs_confirm: Option<String> = None;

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
                                    needs_confirm = Some(t);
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
            Message::ReplyReceived(res) => {
                let thread = &mut self.threads[self.active_thread];
                match res {
                    Ok((content, steps, elapsed, actions, needs_confirm)) => {
                        self.pending_destructive_tool = needs_confirm;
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
                Task::none()
            }
            Message::ToggleVoice => {
                self.voice_state = match self.voice_state {
                    VoiceState::Idle => VoiceState::Listening,
                    VoiceState::Listening | VoiceState::Transcribing => VoiceState::Idle,
                };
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
                let _ = std::process::Command::new("xdg-open").arg(&act.target).spawn();
                Task::none()
            }
            Message::ConfirmDestructive(_approved) => {
                self.pending_destructive_tool = None;
                Task::none()
            }
        }
    }
}
