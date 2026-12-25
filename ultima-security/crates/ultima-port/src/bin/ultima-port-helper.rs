//! What needs administrator rights when moving from Windows. The window "From Windows" starts it through pkexec.
//!
//! `ultima-port-helper attach`   opens the Windows disk, for reading only, now and after every start
//! `ultima-port-helper detach`   the opposite
//! `ultima-port-helper look <partition>`   says as JSON what would be deleted and what stays
//! `ultima-port-helper delete <partition> --lost <number>`   deletes Windows, after the person has confirmed it

use std::path::PathBuf;
use std::process::ExitCode;
use ultima_port::{attach, delete, moving};

fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].as_str())
}

/// Number, group and home of the person who asked, not of the administrator.
#[cfg(unix)]
fn who_asked() -> Option<(u32, u32, PathBuf)> {
    let id: libc::uid_t = std::env::var("PKEXEC_UID").ok()?.parse().ok()?;
    // SAFETY: the answer is read before anything else asks for a user, and there is one thread.
    let (group, home) = unsafe {
        let who = libc::getpwuid(id);
        if who.is_null() {
            return None;
        }
        ((*who).pw_gid, std::ffi::CStr::from_ptr((*who).pw_dir).to_string_lossy().into_owned())
    };
    Some((id, group, home.into()))
}

#[cfg(not(unix))]
fn who_asked() -> Option<(u32, u32, PathBuf)> {
    None
}

fn their_list() -> Option<PathBuf> {
    Some(who_asked()?.2.join(".local/share/ultima/port/move.json"))
}

fn run(args: &[String]) -> Result<String, String> {
    let target = after(args, "--target").unwrap_or("/var");
    match args {
        [what, ..] if what == "attach" => {
            let (id, group, _) = who_asked().ok_or("Start this from the window From Windows.")?;
            attach::attach(id, group).and_then(|d| serde_json::to_string(&d).map_err(|e| e.to_string()))
        }
        [what, ..] if what == "detach" => attach::detach(None).map(|()| "Done".into()),
        [what, windows, ..] if what == "look" => delete::look(windows, target).and_then(|p| serde_json::to_string(&p).map_err(|e| e.to_string())),
        [what, windows, ..] if what == "delete" => {
            let _awake = ultima_port::awake::Awake::new("Windows is being deleted");
            let list = after(args, "--list").map(PathBuf::from).or_else(their_list).ok_or("Nobody has moved anything yet.")?;
            let known_lost = after(args, "--lost").and_then(|n| n.parse().ok()).ok_or("--lost is missing")?;
            let orders = moving::load(&list);
            // …/ultima/port/move.json and …/ultima/winapps
            let boxes = list.ancestors().nth(2).map(|u| moving::boxes(&u.join("winapps"))).unwrap_or_default();
            if let Some(name) = boxes.first().and_then(|b| b.file_name()) {
                return Err(format!("The program {} still runs from the Windows disk. Move it first.", name.to_string_lossy()));
            }
            let owner = who_asked().map_or((0, 0), |(id, group, _)| (id, group));
            let etc = PathBuf::from(after(args, "--etc").unwrap_or("/etc"));
            let asked = delete::Asked { windows, target, orders: &orders, known_lost, owner, etc: &etc };
            delete::run(&asked, &mut |step| println!("{step}")).map(|_| "Windows is deleted".into())
        }
        _ => Err("Usage: ultima-port-helper attach|detach|look <partition>|delete <partition> --lost <number>".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
