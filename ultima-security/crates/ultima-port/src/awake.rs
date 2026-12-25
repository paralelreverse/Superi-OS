//! Keeps the PC from falling asleep by itself while something long is running. The screen may turn off, and whoever
//! presses "Sleep" still gets it. `ultima-idle-sleep` asks for these locks before the desktop puts the PC to sleep.

use std::process::{Child, Command, Stdio};

/// Holds the lock until it is dropped. If this program ends in any other way, the lock goes with it.
pub struct Awake(Option<Child>);

impl Awake {
    pub fn new(why: &str) -> Self {
        let mut lock = Command::new("systemd-inhibit");
        lock.args(["--what=idle", "--who=ProtOS", &format!("--why={why}"), "cat"]);
        // `cat` ends as soon as nobody holds the other end of its input. Without the lock the work still goes on.
        Self(lock.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut lock) = self.0.take() {
            drop(lock.stdin.take());
            let _ = lock.wait();
        }
    }
}
