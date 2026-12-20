//! Deterministic hardware dispatcher & mandatory GGUF SHA256 verifier for `llama-server`.

pub mod gguf_verify;
pub mod hardware;

use std::path::Path;

/// Base CLI arguments passed to `llama-server` for local Ultima Assistant inference.
/// Includes `--jinja` so OpenAI-compatible `/v1/chat/completions` `tools` / `tool_calls`
/// work, and `--reasoning off` by default until `<NEED_THINKING>` escalates a turn.
pub fn base_llama_server_args(model_path: &Path) -> Vec<String> {
    vec![
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        "11435".into(),
        "--model".into(),
        model_path.to_string_lossy().into_owned(),
        "--alias".into(),
        "lfm3-vl".into(),
        "--ctx-size".into(),
        "4096".into(),
        "--jinja".into(),
        "--reasoning".into(),
        "off".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_args_enable_jinja_tool_calling_and_default_reasoning_off() {
        let args = base_llama_server_args(Path::new("/var/lib/ultima-ai/models/lfm3.gguf"));
        assert!(args.iter().any(|a| a == "--jinja"));
        let pos = args
            .iter()
            .position(|a| a == "--reasoning")
            .expect("missing --reasoning");
        assert_eq!(args.get(pos + 1).map(String::as_str), Some("off"));
        assert!(args.windows(2).any(|w| w == ["--host", "127.0.0.1"]));
        assert!(args.windows(2).any(|w| w == ["--port", "11435"]));
    }
}
