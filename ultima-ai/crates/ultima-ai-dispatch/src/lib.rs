//! Chooses how `llama-server` runs on this PC, and where its model is.

pub mod installed;
pub mod version;
pub mod hardware;

use std::path::Path;

/// Base CLI arguments passed to `llama-server` for local Ultima Assistant inference.
/// Includes `--jinja` so OpenAI-compatible `/v1/chat/completions` `tools` / `tool_calls`
/// work, and `--reasoning off` by default until `<NEED_THINKING>` escalates a turn.
pub fn base_llama_server_args(model_path: &Path, pictures: Option<&Path>, port: u16) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--model".into(),
        model_path.to_string_lossy().into_owned(),
        "--alias".into(),
        "lfm3-vl".into(),
        "--ctx-size".into(),
        "4096".into(),
        "--jinja".into(),
        "--reasoning".into(),
        "off".into(),
        // One conversation at a time: every further one would need its own memory.
        "--parallel".into(),
        "1".into(),
    ];
    if let Some(p) = pictures {
        args.extend(["--mmproj".into(), p.to_string_lossy().into_owned()]);
    }
    args
}

/// Arguments for the small model that turns texts and photos into meaning (EmbeddingGemma 2, `pictures.gguf`
/// next to it is the part that sees). A text or photo has to fit into one batch. It is fast enough on
/// the processor, and leaves the graphics card to the assistant.
pub fn search_server_args(model_path: &Path, port: u16) -> Vec<String> {
    ["--host", "127.0.0.1", "--port", &port.to_string(), "--model", &model_path.to_string_lossy(), "--alias", "embeddinggemma-2",
        "--mmproj", &model_path.with_file_name("pictures.gguf").to_string_lossy(), "--image-max-tokens", "140",
        "--embeddings", "--ctx-size", "2048", "--batch-size", "2048", "--ubatch-size", "2048", "--parallel", "1", "-ngl", "0"]
        .map(str::to_string)
        .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_args_enable_jinja_tool_calling_and_default_reasoning_off() {
        let args = base_llama_server_args(Path::new("/m/standard.gguf"), Some(Path::new("/m/p.gguf")), 11436);
        assert!(args.iter().any(|a| a == "--jinja"));
        let pos = args
            .iter()
            .position(|a| a == "--reasoning")
            .expect("missing --reasoning");
        assert_eq!(args.get(pos + 1).map(String::as_str), Some("off"));
        assert!(args.windows(2).any(|w| w == ["--host", "127.0.0.1"]));
        assert!(args.windows(2).any(|w| w == ["--mmproj", "/m/p.gguf"]));
        assert!(args.windows(2).any(|w| w == ["--port", "11436"]));
    }
}
