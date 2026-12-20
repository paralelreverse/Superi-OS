//! Local VLM GUI grounding prompt builder, `<think>`/fence-tolerant JSON parser,
//! low-confidence abort downgrade, and loopback `/v1/chat/completions` client.

use crate::guard::{GuiAction, PlannedStep};
use crate::portal::encode_base64;
use crate::readiness::{is_loopback_endpoint, ComputerUseSettings};
use crate::ComputerUseError;
use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct RawVlmPlan {
    thought: String,
    action: GuiAction,
    #[serde(default)]
    confidence: f32,
}

pub fn build_grounding_prompt(goal: &str, step_index: u32, max_steps: u32) -> String {
    format!(
        "You are Ultima OS's local GUI grounding assistant (step {step_index}/{max_steps}).\n\
         Goal: {goal}\n\
         Respond with ONLY a single JSON object matching:\n\
         {{\"thought\":\"brief reason\",\"confidence\":0.0-1.0,\"action\":{{\"type\":\"click\",\"point\":{{\"x\":0-1000,\"y\":0-1000}},\"button\":\"left\"}}}}\n\
         Coordinates MUST be normalized integers [0..1000]. If unsure, return type \"abort\"."
    )
}

fn strip_think_blocks(raw: &str) -> String {
    let mut out = raw.to_string();
    while let Some(start) = out.find("<think>") {
        if let Some(end) = out[start..].find("</think>") {
            out.replace_range(start..start + end + "</think>".len(), "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out
}

fn extract_json_object(text: &str) -> Option<&str> {
    let cleaned = text.trim();
    let start = cleaned.find('{')?;
    let end = cleaned.rfind('}')?;
    if end >= start {
        Some(&cleaned[start..=end])
    } else {
        None
    }
}

/// Parses raw VLM output (tolerating `<think>...</think>` blocks and markdown code
/// fences). Any non-terminal action below `min_confidence` is safely downgraded to
/// `GuiAction::Abort` instead of blind clicking.
pub fn parse_vlm_action_response(
    raw: &str,
    step_index: u32,
    min_confidence: f32,
) -> Result<PlannedStep, ComputerUseError> {
    let stripped = strip_think_blocks(raw);
    let json_slice = extract_json_object(&stripped)
        .ok_or_else(|| ComputerUseError::InvalidVlmResponse("no JSON object found".into()))?;
    let parsed: RawVlmPlan = serde_json::from_str(json_slice)
        .map_err(|e| ComputerUseError::InvalidVlmResponse(e.to_string()))?;

    let is_terminal = matches!(
        parsed.action,
        GuiAction::Done { .. } | GuiAction::Abort { .. }
    );
    let action = if !is_terminal && parsed.confidence < min_confidence {
        GuiAction::Abort {
            reason: format!(
                "Confidence {:.2} below safety floor {:.2}",
                parsed.confidence, min_confidence
            ),
        }
    } else {
        parsed.action
    };

    let requires_confirmation = !matches!(action, GuiAction::Done { .. } | GuiAction::Abort { .. });

    Ok(PlannedStep {
        step_index,
        thought: parsed.thought,
        action,
        confidence: parsed.confidence,
        requires_confirmation,
    })
}

/// Requests the next grounded GUI action from the strictly local loopback VLM.
pub async fn request_vlm_plan(
    settings: &ComputerUseSettings,
    goal: &str,
    screenshot_png_bytes: &[u8],
    step_index: u32,
) -> Result<PlannedStep, ComputerUseError> {
    if !is_loopback_endpoint(&settings.endpoint_url) {
        return Err(ComputerUseError::NonLoopbackEndpoint(
            settings.endpoint_url.clone(),
        ));
    }
    let data_url = format!(
        "data:image/png;base64,{}",
        encode_base64(screenshot_png_bytes)
    );
    let payload = serde_json::json!({
        "temperature": 0.0,
        "max_tokens": 256,
        "messages": [
            {
                "role": "user",
                "content": [
                    { "type": "text", "text": build_grounding_prompt(goal, step_index, settings.max_steps) },
                    { "type": "image_url", "image_url": { "url": data_url } }
                ]
            }
        ]
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| ComputerUseError::Http(e.to_string()))?;
    let url = format!(
        "{}/v1/chat/completions",
        settings.endpoint_url.trim_end_matches('/')
    );
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| ComputerUseError::Http(e.to_string()))?;
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| ComputerUseError::Http(e.to_string()))?;
    let content = val
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .ok_or_else(|| ComputerUseError::InvalidVlmResponse("missing choices[0].message.content".into()))?;

    parse_vlm_action_response(content, step_index, settings.min_confidence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::MouseButton;

    #[test]
    fn strips_think_block_and_markdown_fence_before_parsing() {
        let raw = r#"<think>I see the Save button near top right.</think>
```json
{"thought":"Click Save","confidence":0.91,"action":{"type":"click","point":{"x":820,"y":120},"button":"left"}}
```"#;
        let step = parse_vlm_action_response(raw, 2, 0.65).unwrap();
        assert_eq!(step.step_index, 2);
        assert!(step.requires_confirmation);
        assert!(matches!(
            step.action,
            GuiAction::Click { button: MouseButton::Left, .. }
        ));
    }

    #[test]
    fn downgrades_low_confidence_prediction_to_abort() {
        let raw = r#"{"thought":"Maybe here?","confidence":0.31,"action":{"type":"click","point":{"x":100,"y":200},"button":"left"}}"#;
        let step = parse_vlm_action_response(raw, 1, 0.65).unwrap();
        assert!(matches!(step.action, GuiAction::Abort { .. }));
        assert!(!step.requires_confirmation);
    }
}
