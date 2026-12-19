//! Autonomous `<NEED_THINKING>` reasoning router over local OpenAI-compatible
//! `llama-server` (`LFM3-VL`). Runs with `--reasoning off` by default; if the model
//! emits `<NEED_THINKING>`, silently intercepts it (never printing it to the user)
//! and re-runs that single turn with reasoning enabled.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const NEED_THINKING_TOKEN: &str = "<NEED_THINKING>";

pub const SYSTEM_PROMPT: &str = "\
You are Ultima Assistant running 100% locally on Ultima OS (LFM3-VL 2B).
Be concise, private, and helpful. You may ONLY call whitelisted OS tools via MCP.
If a request requires multi-step planning, complex disambiguation, or careful reasoning,
emit ONLY the token <NEED_THINKING> so the harness re-runs this turn with reasoning enabled.";

#[derive(Debug, Error)]
pub enum InferenceError {
    #[error("HTTP error contacting local llama-server: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Empty completion from local llama-server")]
    EmptyResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantTurn {
    pub content: String,
    pub escalated_to_thinking: bool,
    pub tool_traces: Vec<String>,
}

#[derive(Debug, Serialize)]
struct CompletionRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    temperature: f32,
    reasoning: bool,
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
    content: String,
}

/// Detect whether the raw model output requests autonomous thinking escalation.
pub fn needs_thinking_escalation(raw_output: &str) -> bool {
    raw_output.contains(NEED_THINKING_TOKEN)
}

/// Strip any accidental `<NEED_THINKING>` token so it is NEVER printed to the user.
pub fn sanitize_assistant_output(raw_output: &str) -> String {
    raw_output.replace(NEED_THINKING_TOKEN, "").trim().to_string()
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

    async fn call_once(
        &self,
        messages: &[ChatMessage],
        reasoning: bool,
    ) -> Result<String, InferenceError> {
        let body = CompletionRequest {
            model: &self.model_alias,
            messages,
            temperature: if reasoning { 0.3 } else { 0.1 },
            reasoning,
        };
        let resp: CompletionResponse = self
            .http
            .post(format!("{}/v1/chat/completions", self.endpoint))
            .json(&body)
            .send()
            .await?
            .json()
            .await?;

        resp.choices
            .into_iter()
            .next()
            .map(|c| c.message.content)
            .ok_or(InferenceError::EmptyResponse)
    }

    /// Execute one conversational turn: fast `--reasoning off` first, escalating
    /// silently once if `<NEED_THINKING>` is emitted.
    pub async fn run_turn(&self, history: &[ChatMessage]) -> Result<AssistantTurn, InferenceError> {
        let mut messages = Vec::with_capacity(history.len() + 1);
        messages.push(ChatMessage {
            role: "system".into(),
            content: SYSTEM_PROMPT.into(),
        });
        messages.extend_from_slice(history);

        let fast_reply = self.call_once(&messages, false).await?;
        if needs_thinking_escalation(&fast_reply) {
            tracing::info!("Intercepted <NEED_THINKING>; re-running turn with reasoning enabled");
            let deep_reply = self.call_once(&messages, true).await?;
            return Ok(AssistantTurn {
                content: sanitize_assistant_output(&deep_reply),
                escalated_to_thinking: true,
                tool_traces: Vec::new(),
            });
        }

        Ok(AssistantTurn {
            content: sanitize_assistant_output(&fast_reply),
            escalated_to_thinking: false,
            tool_traces: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
