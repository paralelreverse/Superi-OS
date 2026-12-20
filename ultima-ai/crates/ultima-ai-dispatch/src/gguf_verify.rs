//! Mandatory GGUF SHA256 verification and minimum `llama.cpp >= 1.1.0` version guard
//! mitigating May 2026 GGUF parser vulnerabilities before loading weights into `llama-server`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use thiserror::Error;

pub const MIN_LLAMA_CPP_MAJOR: u32 = 1;
pub const MIN_LLAMA_CPP_MINOR: u32 = 1;
pub const MIN_LLAMA_CPP_BUILD: u32 = 5000;

#[derive(Debug, Error)]
pub enum VerifyError {
    #[error("I/O error reading model or manifest: {0}")]
    Io(#[from] std::io::Error),
    #[error("Manifest parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Model `{0}` is not pinned in models.sha256.json")]
    UnpinnedModel(String),
    #[error("SHA256 mismatch for `{model}`: expected {expected}, got {actual}")]
    HashMismatch {
        model: String,
        expected: String,
        actual: String,
    },
    #[error("llama-server version `{0}` is below minimum required 1.1.0")]
    OutdatedRuntime(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelHashManifest {
    pub models: HashMap<String, String>,
}

pub fn compute_file_sha256(path: &Path) -> Result<String, std::io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn verify_gguf_against_manifest(
    model_path: &Path,
    manifest: &ModelHashManifest,
) -> Result<(), VerifyError> {
    let file_name = model_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| VerifyError::UnpinnedModel(model_path.display().to_string()))?;

    let expected = manifest
        .models
        .get(file_name)
        .ok_or_else(|| VerifyError::UnpinnedModel(file_name.to_string()))?;

    if expected.chars().all(|c| c == '0') {
        return Err(VerifyError::UnpinnedModel(format!(
            "{file_name} (run `ultima-ai-dispatch --pin-model <path>` to pin real SHA256)"
        )));
    }

    let actual = compute_file_sha256(model_path)?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(VerifyError::HashMismatch {
            model: file_name.to_string(),
            expected: expected.clone(),
            actual,
        });
    }
    Ok(())
}

/// Validate `llama-server --version` output satisfies either semver `>= 1.1.0`
/// or modern upstream `llama.cpp` build numbering (`version: 5000+` / `b5000+`).
pub fn check_llama_cpp_version(version_str: &str) -> Result<(), VerifyError> {
    let tokens: Vec<&str> = version_str.split_whitespace().collect();

    // Check `version: <build>` or `b<build>` formats used by upstream llama.cpp releases.
    for pair in tokens.windows(2) {
        if pair[0].eq_ignore_ascii_case("version:") {
            let num_tok = pair[1].trim_matches(|c: char| !c.is_ascii_digit());
            if let Ok(build) = num_tok.parse::<u32>() {
                if build >= MIN_LLAMA_CPP_BUILD {
                    return Ok(());
                }
                return Err(VerifyError::OutdatedRuntime(version_str.to_string()));
            }
        }
    }
    for tok in &tokens {
        let trimmed = tok.trim_matches(|c: char| c == '(' || c == ')' || c == ',');
        if let Some(rest) = trimmed.strip_prefix('b') {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(build) = rest.parse::<u32>() {
                    if build >= MIN_LLAMA_CPP_BUILD {
                        return Ok(());
                    }
                    return Err(VerifyError::OutdatedRuntime(version_str.to_string()));
                }
            }
        }
    }

    let token = tokens
        .iter()
        .copied()
        .find(|tok| {
            tok.trim_start_matches('v')
                .chars()
                .next()
                .map_or(false, |c| c.is_ascii_digit())
        })
        .ok_or_else(|| VerifyError::OutdatedRuntime(version_str.to_string()))?;

    let clean = token.trim_start_matches('v');
    let mut parts = clean.split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    if (major, minor) < (MIN_LLAMA_CPP_MAJOR, MIN_LLAMA_CPP_MINOR) {
        return Err(VerifyError::OutdatedRuntime(version_str.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_minimum_llama_cpp_version_1_1_0_or_build_5000() {
        assert!(check_llama_cpp_version("llama-server v1.1.0").is_ok());
        assert!(check_llama_cpp_version("llama.cpp 1.2.4").is_ok());
        assert!(check_llama_cpp_version("version: 5412 (abcdef12)").is_ok());
        assert!(check_llama_cpp_version("llama-server b5200").is_ok());
        assert!(check_llama_cpp_version("llama-server v0.7.9").is_err());
        assert!(check_llama_cpp_version("llama-server v1.0.3").is_err());
        assert!(check_llama_cpp_version("version: 3000 (old)").is_err());
        assert!(check_llama_cpp_version("llama-server b4100").is_err());
    }
}
