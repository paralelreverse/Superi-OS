//! `ultima-port scan <where Windows is mounted> [--drive D=<folder>] [--json]`
//! `ultima-port link <…>`     shortcuts to the files
//! `ultima-port unlink`       takes them away again
//! `ultima-port carry <…> --program <name>`   makes a box for one program and prints its name

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use ultima_port::verdict::Verdict;
use ultima_port::windows::Windows;
use ultima_port::{link, scan, Found};
use ultima_security_core::windows_sandbox::{sanitize_winapp_slug, winapp_data_root};

fn after<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
    args.windows(2).filter(|w| w[0] == flag).map(|w| w[1].as_str()).collect()
}

fn size(bytes: u64) -> String {
    match bytes {
        0..=999_999 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..=999_999_999 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

fn show(found: &Found) {
    println!("{} ({})", found.windows.name, found.windows.build);
    if found.windows.not_shut_down {
        println!("  ! Windows was only paused. Start it, then choose Shut down while holding Shift.");
    }
    let places = |all: &[ultima_port::files::Place]| {
        for p in all {
            let a = &p.amount;
            print!("  {:<32} {:>7} files {:>9}  {}", p.name, a.files, size(a.bytes), p.windows_path);
            for (n, what) in [(a.only_online, "only online"), (a.encrypted, "encrypted by Windows"), (a.unreadable, "unreadable")] {
                if n > 0 {
                    print!("  ! {n} {what}");
                }
            }
            println!();
        }
    };
    for person in &found.people {
        println!("\nFiles of {}", person.name);
        places(&person.places);
    }
    if !found.elsewhere.is_empty() {
        println!("\nOther places");
        places(&found.elsewhere);
    }
    type Group = (&'static str, fn(&Verdict) -> bool);
    let groups: [Group; 5] = [
        ("In the Store for ProtOS", |v| matches!(v, Verdict::InStore { .. })),
        ("Another way", |v| matches!(v, Verdict::Through { .. })),
        ("Can be tried", |v| *v == Verdict::CanBeTried),
        ("Will not work", |v| matches!(v, Verdict::WillNotWork { .. })),
        ("Not needed", |v| matches!(v, Verdict::NotNeeded { .. })),
    ];
    for (title, fits) in groups {
        let all: Vec<_> = found.programs.iter().filter(|p| fits(&p.verdict)).collect();
        if all.is_empty() {
            continue;
        }
        println!("\n{title}: {}", all.len());
        for p in all {
            let note = match &p.verdict {
                Verdict::InStore { store_id } => store_id.clone(),
                Verdict::Through { why, .. } | Verdict::NotNeeded { why } | Verdict::WillNotWork { why } => why.clone(),
                Verdict::CanBeTried => format!("{} | {}", p.folder, p.opens.iter().map(|o| o.file.rsplit('\\').next().unwrap_or_default()).collect::<Vec<_>>().join(", ")),
            };
            println!("  {:<44} {:>9}  {note}", p.name, size(p.bytes));
        }
    }
}

fn list_of_links() -> PathBuf {
    dirs::data_dir().unwrap_or_default().join("ultima/port/links.json")
}

fn open(args: &[String]) -> Result<Windows, String> {
    let c = args.get(1).filter(|a| !a.starts_with("--")).ok_or("Where is Windows mounted?")?;
    let mut others = Vec::new();
    for drive in after(args, "--drive") {
        let (letter, folder) = drive.split_once('=').ok_or("--drive needs D=<folder>")?;
        others.push((letter.chars().next().ok_or("--drive needs a letter")?, PathBuf::from(folder)));
    }
    Windows::open(Path::new(c), &others)
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("scan") => {
            let found = scan(&open(args)?);
            if args.iter().any(|a| a == "--json") {
                println!("{}", serde_json::to_string_pretty(&found).map_err(|e| e.to_string())?);
            } else {
                show(&found);
            }
            Ok(())
        }
        #[cfg(unix)]
        Some("link") => {
            let found = scan(&open(args)?);
            let home = link::Home::of_this_person().ok_or("There is no home folder.")?;
            let made = link::make(&link::plan(&found, &home), &list_of_links()).map_err(|e| format!("The shortcuts could not be made: {e}"))?;
            made.iter().for_each(|l| println!("{} -> {}", l.at.display(), l.to.display()));
            Ok(())
        }
        Some("unlink") => {
            let gone = link::remove(&list_of_links()).map_err(|e| format!("The shortcuts could not be taken away: {e}"))?;
            println!("{gone}");
            Ok(())
        }
        Some("carry") => {
            let win = open(args)?;
            let found = scan(&win);
            let wanted = after(args, "--program").first().map(|n| n.to_lowercase()).ok_or("--program is missing")?;
            let same = |p: &&ultima_port::programs::Program| p.name.to_lowercase() == wanted;
            let p = found.programs.iter().find(same).ok_or("There is no such program.")?;
            let slug = sanitize_winapp_slug(&ultima_port::programs::plain(&p.name));
            let root = winapp_data_root(&dirs::data_dir().ok_or("There is no home folder.")?, &slug);
            if root.exists() {
                return Err(format!("{} is already in ProtOS.", p.name));
            }
            let user = std::env::var("USER").map_err(|_| "Nobody is logged in.")?;
            let done = ultima_port::carry::prepare(&win, &found.people, p, &root, &user);
            let ready = done.and_then(|d| {
                eprintln!("copied {} files, {}, left out {}", d.files, size(d.bytes), d.left_out.len());
                let status = Command::new("ultima-winbox").args(["adopt", &slug]).status().map_err(|e| e.to_string())?;
                if status.success() { Ok(()) } else { Err(format!("{} could not be set up.", p.name)) }
            });
            if ready.is_err() {
                // Only what was made a moment ago. The program itself is still in Windows.
                let _ = std::fs::remove_dir_all(&root);
            }
            ready.map(|()| println!("{slug}"))
        }
        _ => Err("Usage: ultima-port scan|link|carry <folder of Windows> …, or ultima-port unlink".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
