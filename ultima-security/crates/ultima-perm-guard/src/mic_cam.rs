//! Who may listen to the microphone now?
//!
//! "While you use it" means the same as on a phone: an app that can be seen may start to listen, and a
//! call that has begun goes on when the person looks at something else. An app nobody sees cannot start.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use ultima_freezer::focus::Look;
use ultima_freezer::sound::Stream;
use ultima_security_core::policy::MicCamState;

/// Somebody presses "Join" and looks at another window while the call still connects.
pub const JUST_SEEN: Duration = Duration::from_secs(5);

/// `seen`: the app was visible just now; `None` if it is not known what its windows are.
pub fn may_listen(policy: MicCamState, seen: Option<bool>, already: bool) -> bool {
    match policy {
        MicCamState::Deny => false,
        MicCamState::WhileOpen => true,
        MicCamState::FocusedOnly => already || seen != Some(false),
    }
}

#[derive(Default)]
pub struct Microphone {
    /// When each app that has or had a window was visible for the last time.
    last_seen: HashMap<String, Instant>,
    visible: BTreeSet<String>,
    /// Recordings that run, and whether they may.
    pub running: HashMap<u32, bool>,
    /// Apps that were muted here. The sound server remembers it for their next recording as well.
    muted: BTreeSet<String>,
    kept: PathBuf,
}

impl Microphone {
    pub fn new(kept: &Path) -> Self {
        let muted = std::fs::read_to_string(kept).unwrap_or_default().lines().map(String::from).collect();
        Self { muted, kept: kept.into(), ..Self::default() }
    }

    pub fn windows(&mut self, now: &std::collections::BTreeMap<String, Look>, at: Instant) {
        let visible: BTreeSet<String> = now.iter().filter(|(_, l)| l.visible).map(|(a, _)| a.clone()).collect();
        for app in now.keys() {
            self.last_seen.entry(app.clone()).or_insert(at);
        }
        for app in visible.union(&self.visible) {
            self.last_seen.insert(app.clone(), at);
        }
        self.visible = visible;
    }

    /// Nobody says any more which windows there are.
    pub fn blind(&mut self) {
        self.last_seen.clear();
        self.visible.clear();
    }

    /// Which recordings have to be muted (`true`) or heard again.
    pub fn check(&mut self, streams: &[Stream], policies: &HashMap<String, MicCamState>, at: Instant) -> Vec<(u32, bool)> {
        let mut to_do = Vec::new();
        let mut running = HashMap::new();
        let before = self.muted.clone();
        for s in streams.iter().filter(|s| s.listens) {
            let Some(app) = &s.app else { continue };
            let policy = policies.get(app).copied().unwrap_or(MicCamState::FocusedOnly);
            let seen = self.last_seen.get(app).map(|t| self.visible.contains(app) || at.duration_since(*t) < JUST_SEEN);
            let may = may_listen(policy, seen, self.running.get(&s.number) == Some(&true));
            running.insert(s.number, may);
            if !may && !s.muted {
                self.muted.insert(app.clone());
                to_do.push((s.number, true));
            } else if may && s.muted && self.muted.contains(app) {
                to_do.push((s.number, false));
            }
        }
        // Forgotten only when nothing of the app is left that has to stay silent.
        for s in streams.iter().filter(|s| to_do.contains(&(s.number, false))) {
            let app = s.app.as_ref().expect("has an app");
            if !streams.iter().any(|o| o.app.as_ref() == Some(app) && running.get(&o.number) == Some(&false)) {
                self.muted.remove(app);
            }
        }
        self.running = running;
        if self.muted != before {
            let _ = self.kept.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(&self.kept, self.muted.iter().map(|a| format!("{a}\n")).collect::<String>());
        }
        to_do
    }
}

pub fn set_muted(stream: u32, muted: bool) {
    let _ = Command::new("pactl").args(["set-source-output-mute", &stream.to_string(), if muted { "1" } else { "0" }]).status();
}

/// Tells every time a recording begins or changes. Comes back when the sound server is gone.
pub fn listen(tell: &Sender<()>) -> std::io::Result<()> {
    let mut pactl = Command::new("pactl").arg("subscribe").env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let _ = tell.send(());
    for line in BufReader::new(pactl.stdout.take().expect("asked for")).lines() {
        if line?.contains(" on source-output #") {
            let _ = tell.send(());
        }
    }
    pactl.wait().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn stream(number: u32, app: &str, muted: bool) -> Stream {
        Stream { number, listens: true, stopped: false, muted, app: Some(app.into()) }
    }

    fn windows(apps: &[(&str, bool)]) -> BTreeMap<String, Look> {
        apps.iter().map(|(a, v)| (a.to_string(), Look { in_use: false, visible: *v })).collect()
    }

    #[test]
    fn a_call_goes_on_but_nobody_starts_to_listen_in_secret() {
        let file = std::env::temp_dir().join(format!("ultima_mic_{}/muted", std::process::id()));
        let (mut m, t, none) = (Microphone::new(&file), Instant::now(), HashMap::new());
        let after = |s| t + Duration::from_secs(s);
        assert!(m.check(&[stream(1, "org.x.Call", false)], &none, t).is_empty()); // Its window is not known
        m.windows(&windows(&[("org.x.Call", true)]), t);
        assert!(m.check(&[stream(2, "org.x.Call", false)], &none, t).is_empty());
        m.windows(&windows(&[("org.x.Call", false)]), after(1));
        // The call goes on, and one that began the moment before is heard too. A later one is not.
        assert!(m.check(&[stream(2, "org.x.Call", false), stream(3, "org.x.Call", false)], &none, after(3)).is_empty());
        assert_eq!(m.check(&[stream(2, "org.x.Call", false), stream(4, "org.x.Call", false)], &none, after(20)), [(4, true)]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "org.x.Call\n");
        // Back in front, also after this program started anew.
        let mut m = Microphone::new(&file);
        m.windows(&windows(&[("org.x.Call", true)]), after(30));
        assert_eq!(m.check(&[stream(4, "org.x.Call", true)], &none, after(30)), [(4, false)]);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        // Muted by the person, so it stays that way.
        assert!(m.check(&[stream(5, "org.x.Call", true)], &none, after(30)).is_empty());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn never_means_never() {
        let mut m = Microphone::new(Path::new("/dev/null"));
        let rules = HashMap::from([("org.x.Spy".to_string(), MicCamState::Deny), ("org.x.Radio".to_string(), MicCamState::WhileOpen)]);
        m.windows(&windows(&[("org.x.Spy", true), ("org.x.Radio", false)]), Instant::now());
        assert_eq!(m.check(&[stream(1, "org.x.Spy", false), stream(2, "org.x.Radio", false)], &rules, Instant::now() + Duration::from_secs(60)), [(1, true)]);
    }
}
