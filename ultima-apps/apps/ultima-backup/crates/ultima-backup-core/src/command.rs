//! A description of a process to run, and the captured result of running one.

use std::path::PathBuf;

/// A process to run: program, arguments, extra environment and working directory.
/// Building one has no side effects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
}

impl CommandSpec {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    /// The value of an environment variable set on this spec.
    pub fn env_value(&self, key: &str) -> Option<&str> {
        self.env
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Program and arguments as one line, quoting words with spaces. For logs and the UI.
    pub fn display(&self) -> String {
        std::iter::once(self.program.as_str())
            .chain(self.args.iter().map(String::as_str))
            .map(|w| {
                if w.is_empty() || w.contains(char::is_whitespace) || w.contains('\'') {
                    format!("'{}'", w.replace('\'', r"'\''"))
                } else {
                    w.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// What a finished process returned. `code` is `None` if the process could not be
/// started or was killed by a signal.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// An output for a process that could not be started.
    pub fn failed_to_start(message: impl Into<String>) -> Self {
        Self {
            code: None,
            stdout: String::new(),
            stderr: message.into(),
        }
    }

    /// The last non-empty lines of stderr (or stdout), for showing an error to a person.
    pub fn error_summary(&self, max_lines: usize) -> String {
        let source = if self.stderr.trim().is_empty() {
            &self.stdout
        } else {
            &self.stderr
        };
        let lines: Vec<&str> = source
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let start = lines.len().saturating_sub(max_lines);
        let summary = lines[start..].join(" ");
        if summary.is_empty() {
            match self.code {
                Some(code) => format!("exited with status {code}"),
                None => "could not be started".to_string(),
            }
        } else {
            summary
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_and_display() {
        let spec = CommandSpec::new("borg")
            .arg("list")
            .args(["--json", "/run/media/me/My Drive/ProtOS-Backup"])
            .env("A", "1")
            .env("A", "2");
        assert_eq!(spec.args.len(), 3);
        assert_eq!(spec.env_value("A"), Some("2"));
        assert_eq!(spec.env_value("B"), None);
        assert_eq!(
            spec.display(),
            "borg list --json '/run/media/me/My Drive/ProtOS-Backup'"
        );
    }

    #[test]
    fn error_summary_prefers_stderr_tail() {
        let out = CommandOutput {
            code: Some(2),
            stdout: "ignored".into(),
            stderr: "line one\n\nline two\nline three\n".into(),
        };
        assert_eq!(out.error_summary(2), "line two line three");
        assert!(!out.success());
        let empty = CommandOutput {
            code: Some(3),
            ..Default::default()
        };
        assert_eq!(empty.error_summary(2), "exited with status 3");
        assert_eq!(
            CommandOutput::failed_to_start("").error_summary(1),
            "could not be started"
        );
    }
}
