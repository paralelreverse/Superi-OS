//! Talks to `ultima-port`. Everything here may take long and runs beside the window.

use serde::Deserialize;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const HELPER: &str = "/usr/libexec/ultima/ultima-port-helper";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Status {
    pub could_be_windows: Vec<String>,
    pub locked: Vec<String>,
    pub attached: Option<String>,
    pub device: Option<String>,
    pub links: Vec<Link>,
    pub moves: Vec<Move>,
    /// Short names of the programs that are in ProtOS.
    pub programs: Vec<String>,
    pub still_in_windows: Vec<String>,
    pub room: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Link {
    pub at: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Move {
    pub name: String,
    pub from: String,
    pub to: String,
    pub bytes: u64,
    pub state: String,
    pub files: u64,
    pub left_out: Vec<LeftOut>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LeftOut {
    pub path: String,
    pub why: String,
}

impl LeftOut {
    /// Gone together with Windows? Links lead elsewhere, and what is only online stays online.
    pub fn is_lost(&self) -> bool {
        self.why != "is_a_link" && self.why != "only_online"
    }

    pub fn reason(&self) -> &'static str {
        match self.why.as_str() {
            "only_online" => "only in the cloud, not on this PC",
            "encrypted" => "encrypted by Windows, only Windows can open it",
            "too_deep" => "inside too many folders",
            _ => "cannot be read",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Found {
    pub windows: About,
    pub people: Vec<Person>,
    pub elsewhere: Vec<Place>,
    pub programs: Vec<Program>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct About {
    pub name: String,
    pub not_shut_down: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Person {
    pub name: String,
    pub places: Vec<Place>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Place {
    pub kind: String,
    pub name: String,
    pub windows_path: String,
    pub path: String,
    pub amount: Amount,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Amount {
    pub files: u64,
    pub bytes: u64,
    pub only_online: u64,
    pub encrypted: u64,
    pub unreadable: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Program {
    pub name: String,
    pub slug: String,
    pub publisher: String,
    pub bytes: u64,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Verdict {
    pub answer: String,
    pub store_id: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Look {
    pub windows: Part,
    pub helpers: Vec<Part>,
    pub stays: Vec<Part>,
    pub joins: bool,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Part {
    pub what: String,
    pub bytes: u64,
}

/// What a running step says about itself. The window looks at it a few times a second.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub name: String,
    pub comparing: bool,
    pub done: u64,
    pub all: u64,
    /// The process, so that it can be stopped.
    pub process: Option<u32>,
}

pub type SharedProgress = Arc<Mutex<Progress>>;

pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(work).await {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// What it printed, or the last thing it said when it failed.
fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{program} cannot be started: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
    }
    // pkexec: the person has closed the question for the password.
    if out.status.code() == Some(126) {
        return Err(String::new());
    }
    if program == "pkexec" && out.status.code() == Some(127) {
        return Err("Only an administrator of this PC can do this.".into());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(said.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("copied ")).last().unwrap_or("It did not work.").to_string())
}

fn read<T: for<'a> Deserialize<'a>>(text: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|e| format!("The answer could not be read: {e}"))
}

pub fn status() -> Status {
    run("ultima-port", &["status"]).and_then(|t| read(&t)).unwrap_or_default()
}

/// Started from the USB stick: nothing would last, and there is no room to move anything to.
pub fn from_the_stick() -> bool {
    std::path::Path::new("/run/initramfs/live").exists()
}

pub fn attach() -> Result<(), String> {
    run("pkexec", &[HELPER, "attach"]).map(drop)
}

pub fn scan() -> Result<Found, String> {
    read(&run("ultima-port", &["scan", "--json"])?)
}

pub fn link() -> Result<usize, String> {
    run("ultima-port", &["link"]).map(|t| t.lines().count())
}

pub fn unlink() -> Result<usize, String> {
    run("ultima-port", &["unlink"]).map(|t| t.parse().unwrap_or(0))
}

/// One after the other: each needs a lot of the PC for half a minute.
pub fn carry(slugs: &[(String, String)], progress: &SharedProgress) -> Vec<(String, Result<(), String>)> {
    let mut results = Vec::new();
    for (n, (slug, name)) in slugs.iter().enumerate() {
        if let Ok(mut p) = progress.lock() {
            *p = Progress { name: name.clone(), done: n as u64, all: slugs.len() as u64, ..Default::default() };
        }
        results.push((name.clone(), run("ultima-port", &["carry", "--program", slug]).map(drop)));
    }
    results
}

pub fn move_all(progress: &SharedProgress) -> Result<(), String> {
    let mut child = Command::new("ultima-port")
        .args(["move", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Ok(mut p) = progress.lock() {
        *p = Progress { process: Some(child.id()), ..Default::default() };
    }
    let mut errors = child.stderr.take();
    let said = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(e) = errors.as_mut() {
            let _ = e.read_to_string(&mut text);
        }
        text
    });
    for line in child.stdout.take().map(BufReader::new).into_iter().flat_map(|r| r.lines().map_while(Result::ok)) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        if let (Some(done), Ok(mut p)) = (v["done"].as_u64(), progress.lock()) {
            p.name = v["name"].as_str().unwrap_or_default().into();
            p.comparing = v["step"] == "compare";
            p.done = done;
            p.all = v["all"].as_u64().unwrap_or(0);
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if let Ok(mut p) = progress.lock() {
        *p = Progress::default();
    }
    let said = said.join().unwrap_or_default();
    match status.code() {
        Some(0) => Ok(()),
        None => Err("Stopped. Nothing is lost, it goes on from here the next time.".into()),
        Some(_) => Err(said.trim().to_string()),
    }
}

/// It may be stopped at any moment: only whole and compared folders are used.
pub fn stop(progress: &SharedProgress) {
    if let Some(process) = progress.lock().ok().and_then(|p| p.process) {
        let _ = Command::new("kill").arg(process.to_string()).status();
    }
}

pub fn look(device: &str) -> Result<Look, String> {
    read(&run("pkexec", &[HELPER, "look", device])?)
}

pub fn delete(device: &str, lost: usize) -> Result<(), String> {
    run("pkexec", &[HELPER, "delete", device, "--lost", &lost.to_string()]).map(drop)
}

pub fn open(what: &str) {
    let _ = Command::new("xdg-open").arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0 => "empty".into(),
        1..=999_999 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..=999_999_999 => format!("{} MB", bytes / 1_000_000),
        1_000_000_000..=999_999_999_999 => format!("{:.1} GB", bytes as f64 / 1e9),
        _ => format!("{:.1} TB", bytes as f64 / 1e12),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_scan_says() {
        let text = r#"{"windows":{"name":"Windows 11 Home","build":"26100","not_shut_down":false},"people":[{"name":"Anna","home":"C:\\Users\\Anna","path":"/x","places":[
          {"kind":"Documents","name":"Documents","windows_path":"C:\\Users\\Anna\\Documents","path":"/x/Documents","amount":{"files":3,"bytes":5,"only_online":1,"encrypted":0,"unreadable":0}}]}],
          "elsewhere":[],"programs":[{"name":"VLC","version":"3","publisher":"","folder":"","bytes":0,"only_for":null,"opens":[],"verdict":{"answer":"in_store","store_id":"org.videolan.VLC"},"slug":"vlc"},
          {"name":"X","version":"","publisher":"","folder":"","bytes":0,"only_for":null,"opens":[],"verdict":{"answer":"can_be_tried"},"slug":"x"}]}"#;
        let f: Found = read(text).unwrap();
        assert_eq!((f.people[0].places[0].amount.only_online, f.programs[0].verdict.store_id.as_str()), (1, "org.videolan.VLC"));
        assert_eq!(f.programs[1].verdict.answer, "can_be_tried");
    }

    #[test]
    fn sizes() {
        assert_eq!((size(0), size(1), size(1_500_000), size(2_340_000_000)), ("empty".into(), "1 KB".into(), "1 MB".into(), "2.3 GB".into()));
    }
}
