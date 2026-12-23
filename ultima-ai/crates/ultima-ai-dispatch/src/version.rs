//! `llama-server` before 1.1.0 can be attacked through a prepared model file. It is not used.
//! The models themselves are checked against a fixed SHA256 when they are downloaded
//! (`ultima-ai-download`), and only that service can write to their folder.

use thiserror::Error;

pub const MIN_LLAMA_CPP_MAJOR: u32 = 1;
pub const MIN_LLAMA_CPP_MINOR: u32 = 1;
pub const MIN_LLAMA_CPP_BUILD: u32 = 5000;

#[derive(Debug, Error)]
pub enum VersionError {
    #[error("llama-server version `{0}` is below minimum required 1.1.0")]
    OutdatedRuntime(String),
}

/// Validate `llama-server --version` output satisfies either semver `>= 1.1.0`
/// or modern upstream `llama.cpp` build numbering (`version: 5000+` / `b5000+`).
pub fn check_llama_cpp_version(version_str: &str) -> Result<(), VersionError> {
    let tokens: Vec<&str> = version_str.split_whitespace().collect();

    // Check `version: <build>` or `b<build>` formats used by upstream llama.cpp releases.
    for pair in tokens.windows(2) {
        if pair[0].eq_ignore_ascii_case("version:") {
            let num_tok = pair[1].trim_matches(|c: char| !c.is_ascii_digit());
            if let Ok(build) = num_tok.parse::<u32>() {
                if build >= MIN_LLAMA_CPP_BUILD {
                    return Ok(());
                }
                return Err(VersionError::OutdatedRuntime(version_str.to_string()));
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
                    return Err(VersionError::OutdatedRuntime(version_str.to_string()));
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
        .ok_or_else(|| VersionError::OutdatedRuntime(version_str.to_string()))?;

    let clean = token.trim_start_matches('v');
    let mut parts = clean.split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    if (major, minor) < (MIN_LLAMA_CPP_MAJOR, MIN_LLAMA_CPP_MINOR) {
        return Err(VersionError::OutdatedRuntime(version_str.to_string()));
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
