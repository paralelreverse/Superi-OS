//! Runs small programs without ever waiting for them forever.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Standard output of a program that succeeded within the time limit.
pub async fn output(program: &str, args: &[&str], limit: Duration) -> Option<String> {
    let (program, args) = (program.to_string(), args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    tokio::task::spawn_blocking(move || output_blocking(&program, &args, limit)).await.ok()?
}

fn output_blocking(program: &str, args: &[String], limit: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut child.stdout.take()?, &mut text).ok()?;
                return status.success().then_some(text);
            }
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                tracing::warn!("{program} took too long and was stopped");
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Starts a program and collects it when it ends, so that no zombies are left behind.
pub fn start(program: &str, args: &[&str]) {
    if let Ok(mut child) = Command::new(program).args(args).stdin(Stdio::null()).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn returns_output_and_stops_hanging_programs() {
        assert_eq!(output("echo", &["hi"], Duration::from_secs(2)).await.as_deref(), Some("hi\n"));
        assert_eq!(output("false", &[], Duration::from_secs(2)).await, None);
        assert_eq!(output("no-such-program", &[], Duration::from_secs(2)).await, None);
        let started = Instant::now();
        assert_eq!(output("sleep", &["20"], Duration::from_millis(200)).await, None);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
