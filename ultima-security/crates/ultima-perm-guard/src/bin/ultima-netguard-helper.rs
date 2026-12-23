//! The one thing the permission guard needs the administrator for: cutting apps off from the internet.
//! `ultima-perm-guard` starts it with pkexec, without a password question (org.ultima.netguard-helper.policy),
//! so it takes no firewall rules, only a list of the caller's own apps, and can only ever block those.
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use ultima_perm_guard::network_kill::{render_for_user, NetguardRequest};

fn run() -> Result<(), String> {
    let uid: u32 = std::env::var("PKEXEC_UID")
        .ok()
        .and_then(|u| u.parse().ok())
        .ok_or("must be started through pkexec")?;
    let mut text = String::new();
    std::io::stdin().take(1 << 20).read_to_string(&mut text).map_err(|e| e.to_string())?;
    let mut request: NetguardRequest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    // nft refuses the whole list when one of the apps has been closed.
    request.blocked.retain(|b| b.is_safe() && Path::new("/sys/fs/cgroup").join(&b.cgroup_rel_path).is_dir());
    let rules = render_for_user(uid, &request);

    let mut nft = Command::new("/usr/bin/nft")
        .args(["-f", "-"])
        .env_clear()
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    nft.stdin.take().ok_or("no input")?.write_all(rules.as_bytes()).map_err(|e| e.to_string())?;
    match nft.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("nft: {status}")),
        Err(e) => Err(e.to_string()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ultima-netguard-helper: {e}");
            ExitCode::FAILURE
        }
    }
}
