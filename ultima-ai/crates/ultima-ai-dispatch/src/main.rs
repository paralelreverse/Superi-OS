//! `ultima-ai-dispatch` — Probes host hardware, verifies GGUF SHA256 + `llama.cpp >= 1.1.0`,
//! and launches sandboxed `llama-server` (`LFM3-VL`, `--reasoning off`, loopback-only).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use ultima_ai_dispatch::gguf_verify::{
    check_llama_cpp_version, verify_gguf_against_manifest, ModelHashManifest,
};
use ultima_ai_dispatch::hardware::{probe_host_hardware, select_backend};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_ai_dispatch=info")
        .init();

    let (gpus, cpu) = probe_host_hardware();
    let backend = select_backend(&gpus, &cpu);
    tracing::info!(?backend, "Selected deterministic inference backend");

    let model_path = PathBuf::from(
        std::env::var("ULTIMA_GGUF_MODEL")
            .unwrap_or_else(|_| "/var/lib/ultima-ai/models/lfm3-vl-2b-q4_k_m.gguf".into()),
    );
    let manifest_path = PathBuf::from(
        std::env::var("ULTIMA_GGUF_MANIFEST")
            .unwrap_or_else(|_| "/usr/share/ultima/ai/models.sha256.json".into()),
    );

    // Support `ultima-ai-dispatch --pin-model <gguf_path>` to pin real model SHA256 before load.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--pin-model") {
        if let Some(target_str) = args.next() {
            let target = PathBuf::from(target_str);
            let hash = ultima_ai_dispatch::gguf_verify::compute_file_sha256(&target)?;
            let name = target
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model.gguf")
                .to_string();
            let mut manifest = fs::read_to_string(&manifest_path)
                .ok()
                .and_then(|s| serde_json::from_str::<ModelHashManifest>(&s).ok())
                .unwrap_or(ModelHashManifest {
                    models: std::collections::HashMap::new(),
                });
            manifest.models.insert(name.clone(), hash.clone());
            if let Some(parent) = manifest_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)?;
            tracing::info!(%name, %hash, "Pinned GGUF SHA256 hash");
            return Ok(());
        }
    }
    let llama_bin = std::env::var("ULTIMA_LLAMA_SERVER_BIN")
        .unwrap_or_else(|_| "/usr/bin/llama-server".into());

    // 1. Verify llama.cpp version >= 1.1.0
    let ver_out = Command::new(&llama_bin).arg("--version").output()?;
    let ver_text = String::from_utf8_lossy(&ver_out.stdout);
    check_llama_cpp_version(&ver_text)?;

    // 2. Verify GGUF SHA256 against pinned manifest before load
    let manifest: ModelHashManifest = serde_json::from_str(&fs::read_to_string(&manifest_path)?)?;
    verify_gguf_against_manifest(&model_path, &manifest)?;

    // 3. Exec llama-server on loopback with --reasoning off default
    let mut cmd = Command::new(&llama_bin);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        "11435",
        "--model",
        &model_path.to_string_lossy(),
        "--alias",
        "lfm3-vl",
        "--ctx-size",
        "4096",
        "--reasoning",
        "off",
    ]);
    cmd.args(backend.llama_server_args());
    for (k, v) in backend.env_overrides() {
        cmd.env(k, v);
    }

    let status = cmd.status()?;
    if !status.success() {
        return Err(format!("llama-server exited with status {status}").into());
    }
    Ok(())
}
