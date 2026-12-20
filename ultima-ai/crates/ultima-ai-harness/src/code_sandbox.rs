//! Sandboxed Python 3 execution (`run_code`) inside `bwrap`:
//! - Isolation: `--unshare-all` (no network, private PID/IPC/UTS/cgroup), read-only `/usr`,
//!   private tmpfs `/work`, ZERO `/home` access, and ONLY the user's attached files mounted
//!   read-only at `/work/attachments/<name>`.
//! - Resource limits: 10 s CPU (`RLIMIT_CPU`) + 12 s wall timeout, 256 MB memory (`RLIMIT_AS`),
//!   1 MB stdout/stderr cap.
//! - Charts: any `.png` files saved into `/work/out/` are copied to `~/.cache/ultima/assistant/plots/`
//!   so Ultima Assistant displays them inline in the chat feed.
//! - Off by default in Settings (`assistant_code_execution_enabled = false`), and every run
//!   requires explicit user confirmation showing the code unless auto-approve is switched on.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub const DEFAULT_CPU_LIMIT_SECS: u64 = 10;
pub const DEFAULT_WALL_TIMEOUT_SECS: u64 = 12;
pub const DEFAULT_MEMORY_LIMIT_BYTES: u64 = 256 * 1024 * 1024;
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 1024 * 1024;
pub const MAX_SAVED_PNG_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeSandboxLimits {
    pub cpu_secs: u64,
    pub wall_timeout_secs: u64,
    pub memory_bytes: u64,
    pub max_output_bytes: usize,
}

impl Default for CodeSandboxLimits {
    fn default() -> Self {
        Self {
            cpu_secs: DEFAULT_CPU_LIMIT_SECS,
            wall_timeout_secs: DEFAULT_WALL_TIMEOUT_SECS,
            memory_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeRunResult {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    pub output_truncated: bool,
    pub saved_images: Vec<PathBuf>,
}

/// Build the Python resource-limiter bootstrap string executed inside the sandbox.
pub fn build_python_rlimit_bootstrap(script_path_in_sandbox: &str, limits: &CodeSandboxLimits) -> String {
    let cpu = limits.cpu_secs.max(1);
    let mem = limits.memory_bytes.max(32 * 1024 * 1024);
    let fsize: u64 = 16 * 1024 * 1024;
    format!(
        "import resource, sys\n\
resource.setrlimit(resource.RLIMIT_CPU, ({cpu}, {cpu}))\n\
resource.setrlimit(resource.RLIMIT_AS, ({mem}, {mem}))\n\
resource.setrlimit(resource.RLIMIT_FSIZE, ({fsize}, {fsize}))\n\
code = open({script_path_in_sandbox:?}, 'rb').read()\n\
exec(compile(code, 'script.py', 'exec'), {{'__name__': '__main__'}})\n"
    )
}

fn sanitize_attachment_name(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "file".to_string()
    } else {
        clean
    }
}

fn add_usr_compat_mount(args: &mut Vec<String>, host_path: &str, usr_target: &str) {
    let p = Path::new(host_path);
    if fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        args.push("--symlink".into());
        args.push(usr_target.into());
        args.push(host_path.into());
    } else if p.is_dir() {
        args.push("--ro-bind".into());
        args.push(host_path.into());
        args.push(host_path.into());
    }
}

/// Build deny-by-default `bwrap` arguments for running Python 3 in an isolated sandbox:
/// zero network, read-only `/usr`, private tmpfs `/work`, NO `/home`, and ONLY user attachments
/// mounted read-only under `/work/attachments/`.
pub fn build_bwrap_python_args(
    script_host_path: &Path,
    out_host_dir: &Path,
    attachments: &[(String, PathBuf)],
    limits: &CodeSandboxLimits,
) -> Vec<String> {
    let mut args = vec![
        "--unshare-all".into(),
        "--die-with-parent".into(),
        "--new-session".into(),
        "--ro-bind".into(),
        "/usr".into(),
        "/usr".into(),
    ];
    add_usr_compat_mount(&mut args, "/bin", "usr/bin");
    add_usr_compat_mount(&mut args, "/lib", "usr/lib");
    add_usr_compat_mount(&mut args, "/lib64", "usr/lib64");

    args.extend([
        "--proc".into(),
        "/proc".into(),
        "--dev".into(),
        "/dev".into(),
        "--tmpfs".into(),
        "/tmp".into(),
        "--tmpfs".into(),
        "/work".into(),
        "--bind".into(),
        out_host_dir.to_string_lossy().into_owned(),
        "/work/out".into(),
        "--ro-bind".into(),
        script_host_path.to_string_lossy().into_owned(),
        "/work/script.py".into(),
    ]);

    for (idx, (name, host_path)) in attachments.iter().enumerate() {
        if host_path.is_file() {
            let safe = sanitize_attachment_name(name);
            let mount_dest = if idx == 0 {
                format!("/work/attachments/{safe}")
            } else {
                format!("/work/attachments/{idx}_{safe}")
            };
            args.push("--ro-bind".into());
            args.push(host_path.to_string_lossy().into_owned());
            args.push(mount_dest);
        }
    }

    let bootstrap = build_python_rlimit_bootstrap("/work/script.py", limits);
    args.extend([
        "--chdir".into(),
        "/work".into(),
        "--clearenv".into(),
        "--setenv".into(),
        "PATH".into(),
        "/usr/bin:/bin".into(),
        "--setenv".into(),
        "HOME".into(),
        "/work".into(),
        "--setenv".into(),
        "TMPDIR".into(),
        "/tmp".into(),
        "--setenv".into(),
        "MPLBACKEND".into(),
        "Agg".into(),
        "--".into(),
        "python3".into(),
        "-I".into(),
        "-B".into(),
        "-c".into(),
        bootstrap,
    ]);
    args
}

async fn run_command_with_limits(
    program: &str,
    args: &[String],
    limits: &CodeSandboxLimits,
) -> Result<(Option<i32>, bool, String, String, bool), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to spawn `{program}`: {e}"))?;

    let cap = limits.max_output_bytes;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let out_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let _ = pipe.take((cap as u64) + 1).read_to_end(&mut buf).await;
        }
        buf
    });
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(pipe) = stderr_pipe {
            let _ = pipe.take((cap as u64) + 1).read_to_end(&mut buf).await;
        }
        buf
    });

    let wait_res =
        tokio::time::timeout(Duration::from_secs(limits.wall_timeout_secs), child.wait()).await;

    let (exit_code, timed_out) = match wait_res {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return Err(format!("Sandbox wait error: {e}")),
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            (None, true)
        }
    };

    let mut out_bytes = out_task.await.unwrap_or_default();
    let mut err_bytes = err_task.await.unwrap_or_default();
    let truncated = out_bytes.len() > cap || err_bytes.len() > cap;
    if out_bytes.len() > cap {
        out_bytes.truncate(cap);
    }
    if err_bytes.len() > cap {
        err_bytes.truncate(cap);
    }

    Ok((
        exit_code,
        timed_out,
        String::from_utf8_lossy(&out_bytes).into_owned(),
        String::from_utf8_lossy(&err_bytes).into_owned(),
        truncated,
    ))
}

fn plots_cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::cache_dir)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/assistant/plots")
}

fn collect_png_outputs(out_dir: &Path, run_tag: &str) -> Vec<PathBuf> {
    let mut saved = Vec::new();
    let Ok(entries) = fs::read_dir(out_dir) else {
        return saved;
    };
    let dest_root = plots_cache_dir();
    let _ = fs::create_dir_all(&dest_root);

    for entry in entries.flatten() {
        if saved.len() >= 4 {
            break;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()).map(|s| s.eq_ignore_ascii_case("png"))
            != Some(true)
        {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SAVED_PNG_BYTES {
            continue;
        }
        let safe_name = sanitize_attachment_name(&path.to_string_lossy());
        let dest = dest_root.join(format!("{run_tag}_{safe_name}"));
        if fs::copy(&path, &dest).is_ok() {
            saved.push(dest);
        }
    }
    saved
}

/// Execute Python 3 code strictly inside `bwrap` with zero network, zero `/home`,
/// 10s CPU / 256 MB RAM / 1 MB output limits, and read-only attachment mounts.
pub async fn run_python_in_bwrap(
    code: &str,
    attachments: &[(String, PathBuf)],
    limits: &CodeSandboxLimits,
) -> Result<CodeRunResult, String> {
    if code.trim().is_empty() {
        return Err("run_code requires non-empty Python `code`".into());
    }
    let run_tag = format!(
        "run_{}_{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let staging = std::env::temp_dir().join(format!("ultima_code_{run_tag}"));
    let out_dir = staging.join("out");
    fs::create_dir_all(&out_dir).map_err(|e| format!("Failed creating sandbox staging dir: {e}"))?;
    let script_path = staging.join("script.py");
    fs::write(&script_path, code).map_err(|e| format!("Failed writing sandbox script: {e}"))?;

    let bwrap_args = build_bwrap_python_args(&script_path, &out_dir, attachments, limits);
    let run_res = run_command_with_limits("bwrap", &bwrap_args, limits).await;
    let saved_images = collect_png_outputs(&out_dir, &run_tag);
    let _ = fs::remove_dir_all(&staging);

    let (exit_code, timed_out, stdout, stderr, output_truncated) = run_res?;
    Ok(CodeRunResult {
        ok: !timed_out && exit_code == Some(0),
        exit_code,
        timed_out,
        stdout,
        stderr,
        output_truncated,
        saved_images,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bwrap_args_enforce_no_network_no_home_and_readonly_attachments() {
        let dir = std::env::temp_dir().join(format!("ultima_bwrap_spec_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let fake_att = dir.join("sales.csv");
        fs::write(&fake_att, "a,b\n1,2\n").unwrap();

        let script = dir.join("script.py");
        let out = dir.join("out");
        let args = build_bwrap_python_args(
            &script,
            &out,
            &[("sales.csv".into(), fake_att.clone())],
            &CodeSandboxLimits::default(),
        );

        assert!(args.contains(&"--unshare-all".to_string()));
        assert!(args.contains(&"--new-session".to_string()));
        assert!(args.contains(&"--die-with-parent".to_string()));
        assert!(args.contains(&"--clearenv".to_string()));
        assert!(args.windows(3).any(|w| w == ["--ro-bind", "/usr", "/usr"]));
        assert!(args.windows(2).any(|w| w == ["--tmpfs", "/work"]));
        // Never binds /home
        assert!(!args.iter().any(|a| a == "/home"));
        // Mounts ONLY the attached file read-only at /work/attachments/sales.csv
        assert!(args
            .windows(3)
            .any(|w| w[0] == "--ro-bind" && w[2] == "/work/attachments/sales.csv"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn python_bootstrap_enforces_memory_time_and_output_limits_and_bwrap_when_available() {
        if std::process::Command::new("python3")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }

        let staging = std::env::temp_dir().join(format!("ultima_py_lim_{}", std::process::id()));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).unwrap();

        // 1. Memory limit (256 MB RLIMIT_AS rejects 320 MB allocation with MemoryError)
        let mem_script = staging.join("mem.py");
        fs::write(&mem_script, "buf = bytearray(320 * 1024 * 1024)\nprint(len(buf))\n").unwrap();
        let lim = CodeSandboxLimits::default();
        let boot = build_python_rlimit_bootstrap(&mem_script.to_string_lossy(), &lim);
        let (code, timed_out, _out, err, _) = run_command_with_limits(
            "python3",
            &["-I".into(), "-B".into(), "-c".into(), boot],
            &lim,
        )
        .await
        .unwrap();
        assert!(!timed_out);
        assert_ne!(code, Some(0));
        assert!(err.contains("MemoryError"), "expected MemoryError, got stderr: {err}");

        // 2. Time limit kills infinite loop
        let loop_script = staging.join("loop.py");
        fs::write(&loop_script, "while True:\n    pass\n").unwrap();
        let short_lim = CodeSandboxLimits {
            cpu_secs: 1,
            wall_timeout_secs: 2,
            memory_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
            max_output_bytes: 16 * 1024,
        };
        let boot2 = build_python_rlimit_bootstrap(&loop_script.to_string_lossy(), &short_lim);
        let (code2, timed_out2, _, _, _) = run_command_with_limits(
            "python3",
            &["-I".into(), "-B".into(), "-c".into(), boot2],
            &short_lim,
        )
        .await
        .unwrap();
        assert!(timed_out2 || code2 != Some(0), "infinite loop must be terminated");

        // 3. Output cap truncates oversized stdout safely
        let spam_script = staging.join("spam.py");
        fs::write(&spam_script, "print('X' * (128 * 1024))\n").unwrap();
        let boot3 = build_python_rlimit_bootstrap(&spam_script.to_string_lossy(), &short_lim);
        let (_, _, out3, _, truncated) = run_command_with_limits(
            "python3",
            &["-I".into(), "-B".into(), "-c".into(), boot3],
            &short_lim,
        )
        .await
        .unwrap();
        assert!(truncated);
        assert_eq!(out3.len(), short_lim.max_output_bytes);

        // 4. If host permits unprivileged bwrap, verify live no-network & no-/home isolation
        let mut probe_args = vec![
            "--unshare-all".into(),
            "--ro-bind".into(),
            "/usr".into(),
            "/usr".into(),
        ];
        add_usr_compat_mount(&mut probe_args, "/bin", "usr/bin");
        add_usr_compat_mount(&mut probe_args, "/lib", "usr/lib");
        add_usr_compat_mount(&mut probe_args, "/lib64", "usr/lib64");
        probe_args.extend(["--".into(), "/usr/bin/true".into()]);
        let bwrap_works = std::process::Command::new("bwrap")
            .args(&probe_args)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if bwrap_works {
            let py_check = concat!(
                "import os, socket\n",
                "assert not os.path.exists('/home'), 'home must not exist'\n",
                "try:\n",
                "    s = socket.create_connection(('1.1.1.1', 80), timeout=1)\n",
                "    raise SystemExit('network unexpectedly reachable')\n",
                "except OSError:\n",
                "    print('ISOLATED_OK')\n",
            );
            let res = run_python_in_bwrap(py_check, &[], &CodeSandboxLimits::default())
                .await
                .unwrap();
            assert!(res.ok, "bwrap run failed: {:?}", res);
            assert!(res.stdout.contains("ISOLATED_OK"));
        }

        let _ = fs::remove_dir_all(&staging);
    }
}
