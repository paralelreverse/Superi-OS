//! Autonomous `<NEED_THINKING>` reasoning router and OpenAI-compatible multi-round
//! `/v1/chat/completions` `tools` / `tool_calls` loop over local `llama-server` (`--jinja`).
//!
//! No tool is ever executed before the model explicitly emits a `tool_call`. The loop caps
//! at `MAX_TOOL_ROUNDS` (6) and pauses cleanly with `AgentLoopOutcome::NeedsConfirmation`
//! whenever a tool call changes system or user state and confirmation is enabled in Settings.

use crate::executor::{
    execute_tool_call, QuickActionSpec, ToolExecutionContext, ToolExecutionResult,
};
use crate::mcp_tools::McpHarnessError;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use thiserror::Error;

pub const NEED_THINKING_TOKEN: &str = "<NEED_THINKING>";
pub const MAX_TOOL_ROUNDS: usize = 6;

pub const SYSTEM_PROMPT: &str = "\
You are Ultima Assistant running 100% locally on Ultima OS (LFM3-VL 2B).
Be concise, private, and helpful. You may ONLY call the provided whitelisted OS tools when needed.
Never call a state-changing tool if the user is only asking a question or telling you NOT to do something.
If a request requires multi-step planning, complex disambiguation, or careful reasoning,
emit ONLY the token <NEED_THINKING> so the harness re-runs this turn with reasoning enabled.";

#[derive(Debug, Error)]
pub enum InferenceError {
    #[error("HTTP error contacting local llama-server: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Local llama-server returned HTTP {0}: {1}")]
    HttpStatus(u16, String),
    #[error("Invalid JSON from local llama-server: {0}")]
    Decode(String),
    #[error("Empty completion from local llama-server")]
    EmptyResponse,
}

fn default_function_type() -> String {
    "function".to_string()
}

/// Accept OpenAI `arguments` as either a JSON-encoded string (`"{\"a\":1}"`) or a raw JSON
/// object (`{"a":1}`), normalizing both into a JSON string.
fn deserialize_arguments_flexible<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Value::deserialize(deserializer)?;
    match val {
        Value::String(s) => Ok(s),
        Value::Null => Ok("{}".to_string()),
        other => Ok(other.to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallFunction {
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_arguments_flexible")]
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "default_function_type")]
    pub call_type: String,
    pub function: ToolCallFunction,
}

impl ToolCall {
    pub fn parsed_arguments(&self) -> Result<Value, String> {
        let trimmed = self.function.arguments.trim();
        if trimmed.is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str::<Value>(trimmed)
            .map_err(|e| format!("Invalid JSON arguments for `{}`: {e}", self.function.name))
    }

    pub fn display_summary(&self) -> String {
        let compact = self.function.arguments.trim();
        if compact.is_empty() || compact == "{}" {
            self.function.name.clone()
        } else {
            format!("{} {}", self.function.name, compact)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".into(),
            content: Some(content.into()),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: Some(content.into()),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".into(),
            content: Some(content.into()),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant_tool_calls(content: Option<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant".into(),
            content,
            tool_calls,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".into(),
            content: Some(content.into()),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
            name: Some(name.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceStep {
    pub ok: bool,
    pub summary: String,
}

impl TraceStep {
    pub fn format_line(&self) -> String {
        if self.ok {
            format!("✓ {}", self.summary)
        } else {
            format!("✗ {}", self.summary)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelReply {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantTurn {
    pub content: String,
    pub escalated_to_thinking: bool,
    pub tool_traces: Vec<String>,
}

/// Snapshot of a paused multi-round tool loop awaiting user confirmation in the UI.
#[derive(Debug, Clone)]
pub struct SuspendedToolLoop {
    pub pending_call: ToolCall,
    pub remaining_calls: VecDeque<ToolCall>,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<Value>,
    pub steps: Vec<TraceStep>,
    pub actions: Vec<QuickActionSpec>,
    pub round: usize,
    pub escalated_to_thinking: bool,
}

#[derive(Debug, Clone)]
pub enum AgentLoopOutcome {
    Finished {
        content: String,
        escalated_to_thinking: bool,
        steps: Vec<TraceStep>,
        actions: Vec<QuickActionSpec>,
    },
    NeedsConfirmation(SuspendedToolLoop),
}

#[derive(Debug, Serialize)]
struct CompletionRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    temperature: f32,
    reasoning: bool,
    #[serde(skip_serializing_if = "slice_is_empty")]
    tools: &'a [Value],
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_choice: Option<&'a str>,
}

fn slice_is_empty(s: &&[Value]) -> bool {
    s.is_empty()
}

#[derive(Debug, Deserialize)]
struct CompletionResponse {
    choices: Vec<Choice>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: ChoiceMessage,
}

#[derive(Debug, Deserialize)]
struct ChoiceMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

/// Detect whether the raw model output requests autonomous thinking escalation.
pub fn needs_thinking_escalation(raw_output: &str) -> bool {
    raw_output.contains(NEED_THINKING_TOKEN)
}

/// Strip any accidental `<NEED_THINKING>` token so it is NEVER printed to the user.
pub fn sanitize_assistant_output(raw_output: &str) -> String {
    raw_output.replace(NEED_THINKING_TOKEN, "").trim().to_string()
}

/// Model backend abstraction so unit tests can supply fake `/v1/chat/completions` replies
/// containing `tool_calls` without a live HTTP server.
pub trait ModelClient: Send + Sync {
    fn complete<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        tools: &'a [Value],
        reasoning: bool,
    ) -> Pin<Box<dyn Future<Output = Result<ModelReply, InferenceError>> + Send + 'a>>;
}

/// Tool runner abstraction so unit tests can verify exact tool calls and arguments.
pub trait ToolRunner: Send + Sync {
    fn run_tool<'a>(
        &'a self,
        tool_call: &'a ToolCall,
        user_confirmed: bool,
    ) -> Pin<Box<dyn Future<Output = Result<ToolExecutionResult, McpHarnessError>> + Send + 'a>>;
}

pub struct HarnessToolRunner {
    pub ctx: ToolExecutionContext,
}

impl ToolRunner for HarnessToolRunner {
    fn run_tool<'a>(
        &'a self,
        tool_call: &'a ToolCall,
        user_confirmed: bool,
    ) -> Pin<Box<dyn Future<Output = Result<ToolExecutionResult, McpHarnessError>> + Send + 'a>> {
        Box::pin(async move {
            let args = match tool_call.parsed_arguments() {
                Ok(v) => v,
                Err(e) => {
                    return Ok(ToolExecutionResult::err(
                        &tool_call.function.name,
                        format!("Malformed arguments for `{}`", tool_call.function.name),
                        e,
                    ));
                }
            };
            execute_tool_call(&tool_call.function.name, &args, &self.ctx, user_confirmed).await
        })
    }
}

pub struct LocalInferenceClient {
    endpoint: String,
    model_alias: String,
    http: reqwest::Client,
}

impl LocalInferenceClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            model_alias: "lfm3-vl".into(),
            http: reqwest::Client::new(),
        }
    }

    pub async fn call_once(
        &self,
        messages: &[ChatMessage],
        tools: &[Value],
        reasoning: bool,
    ) -> Result<ModelReply, InferenceError> {
        let body = CompletionRequest {
            model: &self.model_alias,
            messages,
            temperature: if reasoning { 0.3 } else { 0.1 },
            reasoning,
            tools,
            tool_choice: if tools.is_empty() { None } else { Some("auto") },
        };
        let resp = self
            .http
            .post(format!("{}/v1/chat/completions", self.endpoint))
            .json(&body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(InferenceError::HttpStatus(status.as_u16(), text));
        }
        let parsed: CompletionResponse = serde_json::from_str(&text)
            .map_err(|e| InferenceError::Decode(format!("{e}: {text}")))?;

        let msg = parsed
            .choices
            .into_iter()
            .next()
            .map(|c| c.message)
            .ok_or(InferenceError::EmptyResponse)?;

        let mut tool_calls = msg.tool_calls;
        for (i, tc) in tool_calls.iter_mut().enumerate() {
            if tc.id.trim().is_empty() {
                tc.id = format!("call_{i}");
            }
        }
        Ok(ModelReply {
            content: msg.content.unwrap_or_default(),
            tool_calls,
        })
    }

    /// Execute one plain conversational turn (no tools), escalating once on `<NEED_THINKING>`.
    pub async fn run_turn(&self, history: &[ChatMessage]) -> Result<AssistantTurn, InferenceError> {
        let mut messages = Vec::with_capacity(history.len() + 1);
        messages.push(ChatMessage::system(SYSTEM_PROMPT));
        messages.extend_from_slice(history);

        let fast_reply = self.call_once(&messages, &[], false).await?;
        if needs_thinking_escalation(&fast_reply.content) {
            tracing::info!("Intercepted <NEED_THINKING>; re-running turn with reasoning enabled");
            let deep_reply = self.call_once(&messages, &[], true).await?;
            return Ok(AssistantTurn {
                content: sanitize_assistant_output(&deep_reply.content),
                escalated_to_thinking: true,
                tool_traces: Vec::new(),
            });
        }

        Ok(AssistantTurn {
            content: sanitize_assistant_output(&fast_reply.content),
            escalated_to_thinking: false,
            tool_traces: Vec::new(),
        })
    }
}

impl ModelClient for LocalInferenceClient {
    fn complete<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        tools: &'a [Value],
        reasoning: bool,
    ) -> Pin<Box<dyn Future<Output = Result<ModelReply, InferenceError>> + Send + 'a>> {
        Box::pin(async move { self.call_once(messages, tools, reasoning).await })
    }
}

async fn continue_tool_loop(
    mut messages: Vec<ChatMessage>,
    tools: Vec<Value>,
    mut steps: Vec<TraceStep>,
    mut actions: Vec<QuickActionSpec>,
    mut remaining_calls: VecDeque<ToolCall>,
    mut round: usize,
    mut escalated_to_thinking: bool,
    model: &dyn ModelClient,
    runner: &dyn ToolRunner,
) -> Result<AgentLoopOutcome, InferenceError> {
    loop {
        // Drain any remaining tool calls from the current assistant message first.
        while let Some(tc) = remaining_calls.pop_front() {
            match runner.run_tool(&tc, false).await {
                Ok(res) => {
                    steps.push(TraceStep {
                        ok: res.ok,
                        summary: res.trace_summary,
                    });
                    actions.extend(res.suggested_actions);
                    messages.push(ChatMessage::tool_result(
                        &tc.id,
                        &tc.function.name,
                        res.observation,
                    ));
                }
                Err(McpHarnessError::ConfirmationRequired(_)) => {
                    return Ok(AgentLoopOutcome::NeedsConfirmation(SuspendedToolLoop {
                        pending_call: tc,
                        remaining_calls,
                        messages,
                        tools,
                        steps,
                        actions,
                        round,
                        escalated_to_thinking,
                    }));
                }
                Err(err) => {
                    let msg = err.to_string();
                    steps.push(TraceStep {
                        ok: false,
                        summary: msg.clone(),
                    });
                    messages.push(ChatMessage::tool_result(
                        &tc.id,
                        &tc.function.name,
                        json!({ "ok": false, "error": msg }).to_string(),
                    ));
                }
            }
        }

        if round >= MAX_TOOL_ROUNDS {
            let final_reply = model.complete(&messages, &[], false).await?;
            return Ok(AgentLoopOutcome::Finished {
                content: sanitize_assistant_output(&final_reply.content),
                escalated_to_thinking,
                steps,
                actions,
            });
        }

        let mut reply = model.complete(&messages, &tools, false).await?;
        if reply.tool_calls.is_empty() && needs_thinking_escalation(&reply.content) {
            escalated_to_thinking = true;
            steps.push(TraceStep {
                ok: true,
                summary: "Escalated turn to local reasoning mode".into(),
            });
            reply = model.complete(&messages, &tools, true).await?;
        }

        if reply.tool_calls.is_empty() {
            return Ok(AgentLoopOutcome::Finished {
                content: sanitize_assistant_output(&reply.content),
                escalated_to_thinking,
                steps,
                actions,
            });
        }

        round += 1;
        let assistant_content = if reply.content.trim().is_empty() {
            None
        } else {
            Some(sanitize_assistant_output(&reply.content))
        };
        messages.push(ChatMessage::assistant_tool_calls(
            assistant_content,
            reply.tool_calls.clone(),
        ));
        remaining_calls = reply.tool_calls.into();
    }
}

/// Run an OpenAI-style multi-round tool-calling turn (capped at `MAX_TOOL_ROUNDS = 6`).
/// Guarantees zero tools execute before the model explicitly requests them in `tool_calls`.
pub async fn run_tool_calling_loop(
    history: &[ChatMessage],
    tools: Vec<Value>,
    model: &dyn ModelClient,
    runner: &dyn ToolRunner,
) -> Result<AgentLoopOutcome, InferenceError> {
    let mut messages = Vec::with_capacity(history.len() + 1);
    messages.push(ChatMessage::system(SYSTEM_PROMPT));
    messages.extend_from_slice(history);
    continue_tool_loop(
        messages,
        tools,
        Vec::new(),
        Vec::new(),
        VecDeque::new(),
        0,
        false,
        model,
        runner,
    )
    .await
}

/// Resume a suspended tool loop after the user clicks Approve or Cancel on the confirmation card.
pub async fn resume_after_confirmation(
    mut suspended: SuspendedToolLoop,
    approved: bool,
    model: &dyn ModelClient,
    runner: &dyn ToolRunner,
) -> Result<AgentLoopOutcome, InferenceError> {
    let tc = suspended.pending_call;
    if approved {
        match runner.run_tool(&tc, true).await {
            Ok(res) => {
                suspended.steps.push(TraceStep {
                    ok: res.ok,
                    summary: res.trace_summary,
                });
                suspended.actions.extend(res.suggested_actions);
                suspended.messages.push(ChatMessage::tool_result(
                    &tc.id,
                    &tc.function.name,
                    res.observation,
                ));
            }
            Err(err) => {
                let msg = err.to_string();
                suspended.steps.push(TraceStep {
                    ok: false,
                    summary: msg.clone(),
                });
                suspended.messages.push(ChatMessage::tool_result(
                    &tc.id,
                    &tc.function.name,
                    json!({ "ok": false, "error": msg }).to_string(),
                ));
            }
        }
    } else {
        suspended.steps.push(TraceStep {
            ok: false,
            summary: format!("Cancelled `{}`", tc.function.name),
        });
        suspended.messages.push(ChatMessage::tool_result(
            &tc.id,
            &tc.function.name,
            json!({ "ok": false, "cancelled_by_user": true }).to_string(),
        ));
    }

    continue_tool_loop(
        suspended.messages,
        suspended.tools,
        suspended.steps,
        suspended.actions,
        suspended.remaining_calls,
        suspended.round,
        suspended.escalated_to_thinking,
        model,
        runner,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_tools::{search_tools, to_openai_tool_schema, tool_call_needs_confirmation};
    use std::sync::Mutex;

    struct FakeModel {
        replies: Mutex<VecDeque<ModelReply>>,
        seen_messages: Mutex<Vec<Vec<ChatMessage>>>,
    }

    impl FakeModel {
        fn new(replies: Vec<ModelReply>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                seen_messages: Mutex::new(Vec::new()),
            }
        }
    }

    impl ModelClient for FakeModel {
        fn complete<'a>(
            &'a self,
            messages: &'a [ChatMessage],
            _tools: &'a [Value],
            _reasoning: bool,
        ) -> Pin<Box<dyn Future<Output = Result<ModelReply, InferenceError>> + Send + 'a>> {
            self.seen_messages.lock().unwrap().push(messages.to_vec());
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(ModelReply {
                    content: "Done.".into(),
                    tool_calls: Vec::new(),
                });
            Box::pin(async move { Ok(reply) })
        }
    }

    struct RecordingRunner {
        calls: Mutex<Vec<(String, Value, bool)>>,
        confirm_enabled: bool,
    }

    impl RecordingRunner {
        fn new(confirm_enabled: bool) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                confirm_enabled,
            }
        }
    }

    impl ToolRunner for RecordingRunner {
        fn run_tool<'a>(
            &'a self,
            tool_call: &'a ToolCall,
            user_confirmed: bool,
        ) -> Pin<Box<dyn Future<Output = Result<ToolExecutionResult, McpHarnessError>> + Send + 'a>>
        {
            Box::pin(async move {
                let args = tool_call.parsed_arguments().unwrap_or_else(|_| json!({}));
                if !user_confirmed
                    && tool_call_needs_confirmation(
                        &tool_call.function.name,
                        &args,
                        false,
                        self.confirm_enabled,
                    )
                {
                    return Err(McpHarnessError::ConfirmationRequired(
                        tool_call.function.name.clone(),
                    ));
                }
                self.calls
                    .lock()
                    .unwrap()
                    .push((tool_call.function.name.clone(), args.clone(), user_confirmed));
                Ok(ToolExecutionResult::ok(
                    &tool_call.function.name,
                    format!("Ran {}", tool_call.function.name),
                    json!({ "ok": true, "echo": args }).to_string(),
                    Vec::new(),
                ))
            })
        }
    }

    #[test]
    fn intercepts_and_strips_need_thinking_token() {
        assert!(needs_thinking_escalation("<NEED_THINKING>"));
        assert!(needs_thinking_escalation("  <NEED_THINKING> let me plan"));
        assert!(!needs_thinking_escalation("Your Team Sync is at 12:30 PM."));
        assert_eq!(
            sanitize_assistant_output("<NEED_THINKING> Your Team Sync is at 12:30 PM."),
            "Your Team Sync is at 12:30 PM."
        );
    }

    #[test]
    fn deserializes_null_content_and_string_or_object_arguments() {
        let raw = r#"{
            "choices": [{
                "message": {
                    "content": null,
                    "tool_calls": [
                        {"id":"c1","type":"function","function":{"name":"alarm_timer","arguments":"{\"action\":\"list_alarms\"}"}},
                        {"id":"c2","type":"function","function":{"name":"files_search","arguments":{"query":"draft"}}}
                    ]
                }
            }]
        }"#;
        let parsed: CompletionResponse = serde_json::from_str(raw).unwrap();
        let msg = &parsed.choices[0].message;
        assert!(msg.content.is_none());
        assert_eq!(msg.tool_calls.len(), 2);
        assert_eq!(
            msg.tool_calls[0].parsed_arguments().unwrap(),
            json!({"action": "list_alarms"})
        );
        assert_eq!(
            msg.tool_calls[1].parsed_arguments().unwrap(),
            json!({"query": "draft"})
        );
    }

    #[tokio::test]
    async fn no_tool_runs_before_model_asks_for_it() {
        let prompt = "Please don't turn off Wi-Fi!";
        // Shortlisting returns system_toggle schema, but NEVER executes it.
        let schemas: Vec<Value> = search_tools(prompt, 5)
            .into_iter()
            .map(to_openai_tool_schema)
            .collect();
        assert!(schemas
            .iter()
            .any(|s| s["function"]["name"] == "system_toggle"));

        let model = FakeModel::new(vec![ModelReply {
            content: "Okay, I left Wi-Fi alone.".into(),
            tool_calls: Vec::new(),
        }]);
        let runner = RecordingRunner::new(true);

        let outcome = run_tool_calling_loop(&[ChatMessage::user(prompt)], schemas, &model, &runner)
            .await
            .unwrap();
        assert!(runner.calls.lock().unwrap().is_empty());
        match outcome {
            AgentLoopOutcome::Finished { content, steps, .. } => {
                assert_eq!(content, "Okay, I left Wi-Fi alone.");
                assert!(steps.is_empty());
            }
            AgentLoopOutcome::NeedsConfirmation(_) => panic!("should not ask confirmation"),
        }
    }

    #[tokio::test]
    async fn fake_model_tool_call_runs_right_tool_with_right_arguments() {
        let model = FakeModel::new(vec![
            ModelReply {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: "call_timer_1".into(),
                    call_type: "function".into(),
                    function: ToolCallFunction {
                        name: "alarm_timer".into(),
                        arguments: r#"{"action":"start_timer","seconds":300,"label":"Tea"}"#.into(),
                    },
                }],
            },
            ModelReply {
                content: "Started a 5-minute Tea timer.".into(),
                tool_calls: Vec::new(),
            },
        ]);
        let runner = RecordingRunner::new(true);

        let outcome = run_tool_calling_loop(
            &[ChatMessage::user("Set a 5 minute tea timer")],
            vec![],
            &model,
            &runner,
        )
        .await
        .unwrap();

        let calls = runner.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "alarm_timer");
        assert_eq!(
            calls[0].1,
            json!({"action": "start_timer", "seconds": 300, "label": "Tea"})
        );
        drop(calls);

        // Verify round 2 sent role="tool" with matching tool_call_id back to the model
        let seen = model.seen_messages.lock().unwrap();
        assert_eq!(seen.len(), 2);
        let tool_msg = seen[1].last().unwrap();
        assert_eq!(tool_msg.role, "tool");
        assert_eq!(tool_msg.tool_call_id.as_deref(), Some("call_timer_1"));

        match outcome {
            AgentLoopOutcome::Finished { content, steps, .. } => {
                assert_eq!(content, "Started a 5-minute Tea timer.");
                assert_eq!(steps.len(), 1);
                assert!(steps[0].ok);
            }
            _ => panic!("expected Finished"),
        }
    }

    #[tokio::test]
    async fn state_changing_tool_pauses_for_confirmation_and_resumes_on_approval() {
        let model = FakeModel::new(vec![
            ModelReply {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: "call_wifi_1".into(),
                    call_type: "function".into(),
                    function: ToolCallFunction {
                        name: "system_toggle".into(),
                        arguments: r#"{"target":"wifi","state":"off"}"#.into(),
                    },
                }],
            },
            ModelReply {
                content: "Wi-Fi has been turned off.".into(),
                tool_calls: Vec::new(),
            },
        ]);
        let runner = RecordingRunner::new(true);

        let first = run_tool_calling_loop(
            &[ChatMessage::user("Turn off Wi-Fi")],
            vec![],
            &model,
            &runner,
        )
        .await
        .unwrap();

        assert!(runner.calls.lock().unwrap().is_empty());
        let AgentLoopOutcome::NeedsConfirmation(suspended) = first else {
            panic!("expected confirmation pause");
        };
        assert_eq!(suspended.pending_call.function.name, "system_toggle");

        let resumed = resume_after_confirmation(suspended, true, &model, &runner)
            .await
            .unwrap();
        let calls = runner.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "system_toggle");
        assert!(calls[0].2, "expected user_confirmed=true");
        drop(calls);

        match resumed {
            AgentLoopOutcome::Finished { content, .. } => {
                assert_eq!(content, "Wi-Fi has been turned off.");
            }
            _ => panic!("expected Finished after approval"),
        }
    }

    #[tokio::test]
    async fn caps_tool_loop_at_max_rounds() {
        let mut replies = Vec::new();
        for i in 0..10 {
            replies.push(ModelReply {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    id: format!("c_{i}"),
                    call_type: "function".into(),
                    function: ToolCallFunction {
                        name: "files_search".into(),
                        arguments: r#"{"query":"test"}"#.into(),
                    },
                }],
            });
        }
        replies.push(ModelReply {
            content: "Reached summary.".into(),
            tool_calls: Vec::new(),
        });
        let model = FakeModel::new(replies);
        let runner = RecordingRunner::new(true);

        let outcome = run_tool_calling_loop(
            &[ChatMessage::user("loop forever")],
            vec![],
            &model,
            &runner,
        )
        .await
        .unwrap();

        assert_eq!(runner.calls.lock().unwrap().len(), MAX_TOOL_ROUNDS);
        assert!(matches!(outcome, AgentLoopOutcome::Finished { .. }));
    }
}
