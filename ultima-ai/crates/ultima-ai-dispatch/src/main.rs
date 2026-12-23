//! `ultima-ai-dispatch` starts `llama-server` with the model of the system, in the way that suits this
//! PC's graphics card and processor. Runs as `ultima-llama-server.service`, only while it is needed.
//! `--search` starts the search model instead (`ultima-ai-search.service`).

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use ultima_ai_dispatch::hardware::{probe_host_hardware, select_backend};
use ultima_ai_dispatch::installed::{installed, FOLDER};
use ultima_ai_dispatch::version::check_llama_cpp_version;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_ai_dispatch=info")
        .init();

    let folder = std::env::var("ULTIMA_AI_MODELS").unwrap_or_else(|_| FOLDER.into());
    let port = std::env::var("ULTIMA_AI_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(11436);
    let (gpus, cpu) = probe_host_hardware();
    let backend = select_backend(&gpus, &cpu);
    let model = installed(Path::new(&folder));

    // For looking into problems: what would be started.
    if std::env::args().any(|a| a == "--probe") {
        let report = serde_json::json!({
            "backend": backend,
            "llama_args": backend.llama_server_args(),
            "gpus": gpus,
            "cpu": cpu,
            "model": model.map(|m| m.model),
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if std::env::args().any(|a| a == "--search") {
        let mut cmd = Command::new("/usr/bin/llama-server");
        cmd.args(ultima_ai_dispatch::search_server_args(Path::new("/usr/share/ultima/ai/search/model.gguf"), port));
        cmd.env("GGML_VK_VISIBLE_DEVICES", "");
        return Err(cmd.exec().into());
    }

    let Some(model) = model else {
        return Err(format!("no model in {folder}").into());
    };
    let server = std::env::var("ULTIMA_LLAMA_SERVER_BIN").unwrap_or_else(|_| "/usr/bin/llama-server".into());
    let said = Command::new(&server).arg("--version").output()?;
    check_llama_cpp_version(&format!(
        "{}\n{}",
        String::from_utf8_lossy(&said.stdout),
        String::from_utf8_lossy(&said.stderr)
    ))?;

    tracing::info!(?backend, ?model, "starting llama-server");
    let mut cmd = Command::new(&server);
    cmd.args(ultima_ai_dispatch::base_llama_server_args(&model.model, model.pictures.as_deref(), port));
    cmd.args(backend.llama_server_args());
    for (k, v) in backend.env_overrides() {
        cmd.env(k, v);
    }
    // Replaces this program, so that nothing of it stays in memory.
    Err(cmd.exec().into())
}
