//! `ultima-port status`      as JSON: is there a Windows, is it attached, what is done already
//! `ultima-port scan [<where Windows is mounted> [--drive D=<folder>]] [--json]`
//! Without a folder: where `ultima-port-helper attach` has put it.
//! `ultima-port link <…>`     shortcuts to the files
//! `ultima-port unlink`       takes them away again
//! `ultima-port move <…> [--json]`   copies everything over and compares it; goes on where it was stopped
//! `ultima-port carry <…> --program <name>`   makes a box for one program and prints its name

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use ultima_port::verdict::Verdict;
use ultima_port::windows::Windows;
use ultima_port::{attach, link, moving, scan, Found};
use ultima_security_core::windows_sandbox::winapp_data_root;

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

fn list_of_moves() -> PathBuf {
    list_of_links().with_file_name("move.json")
}

/// The boxes of programs whose folder is still on the Windows partition.
fn boxes() -> Vec<PathBuf> {
    let all = winapp_data_root(&dirs::data_dir().unwrap_or_default(), "x");
    all.parent().map(moving::boxes).unwrap_or_default()
}

/// Is a program of this box open? Its files must not change under it.
fn is_open(root: &Path) -> bool {
    let slug = root.file_name().unwrap_or_default().to_string_lossy();
    let scope = format!("app-ultima-bottle-{slug}.scope");
    Command::new("systemctl").args(["--user", "is-active", "--quiet", &scope]).status().is_ok_and(|s| s.success())
}

fn room_here() -> u64 {
    #[cfg(unix)]
    return dirs::home_dir().and_then(|h| moving::room(&h)).unwrap_or(0);
    #[cfg(not(unix))]
    0
}

#[cfg(unix)]
fn move_all(args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|a| a == "--json");
    let win = open(args)?;
    let found = scan(&win);
    if found.windows.not_shut_down {
        return Err("Windows was only paused. Start it, then choose Shut down while holding Shift. Otherwise the newest changes are missing.".into());
    }
    let home = dirs::home_dir().ok_or("There is no home folder.")?;
    let places = link::Home::of_this_person().ok_or("There is no home folder.")?;
    let links = link::make(&link::plan(&found, &places), &list_of_links()).map_err(|e| e.to_string())?;
    let hidden: Vec<_> = found.people.iter().flat_map(|p| &p.places).collect();
    // What was moved before stays in the list, everything new is added.
    let mut orders = moving::load(&list_of_moves());
    for new in moving::plan(win.c(), &links, &hidden, &boxes(), &home) {
        if !orders.iter().any(|o| o.from == new.from && o.box_root == new.box_root) {
            orders.push(new);
        }
    }
    let save = |orders: &[moving::Order]| moving::save(orders, &list_of_moves()).map_err(|e| format!("The list could not be written: {e}"));
    save(&orders)?;
    let (need, room) = (moving::room_needed(&orders), moving::room(&home).unwrap_or(0));
    if orders.iter().any(|o| o.state == moving::State::Waiting) && need > room {
        return Err(format!("ProtOS needs {} of free room for this and has {}.", size(need), size(room)));
    }
    let mut problems = Vec::new();
    for n in 0..orders.len() {
        if orders[n].box_root.as_deref().is_some_and(is_open) {
            problems.push(format!("{} is open. Close it and start again.", orders[n].name));
            continue;
        }
        let (name, all) = (orders[n].name.clone(), orders[n].bytes);
        let mut told = std::time::Instant::now();
        let result = moving::run(&mut orders[n], &mut |step, done| {
            if told.elapsed().as_millis() > 250 {
                told = std::time::Instant::now();
                if json {
                    println!("{}", serde_json::json!({"name": name, "step": step, "done": done, "all": all}));
                } else {
                    eprint!("\r{name}: {step:?} {} of {}      ", size(done), size(all));
                }
            }
            true
        });
        save(&orders)?;
        match result {
            Ok(()) if json => println!("{}", serde_json::to_string(&orders[n]).unwrap_or_default()),
            Ok(()) => println!("{}: {} files, all the same as in Windows, {} left out", orders[n].name, orders[n].files, orders[n].left_out.len()),
            Err(e) => problems.push(format!("{}: {e}", orders[n].name)),
        }
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join("\n")) }
}

fn open(args: &[String]) -> Result<Windows, String> {
    let Some(c) = args.get(1).filter(|a| !a.starts_with("--")) else {
        let mut drives = attach::attached();
        let c = drives.remove(&'C').filter(|c| attach::is_mounted(c)).ok_or("The Windows disk is not open.")?;
        drives.retain(|_, at| attach::is_mounted(at));
        return Windows::open(&c, &drives.into_iter().collect::<Vec<_>>());
    };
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
        Some("status") => {
            let all = attach::partitions();
            let inside = |content: &str| all.iter().filter(|p| !p.outside && p.content == content).map(|p| p.device.clone()).collect::<Vec<_>>();
            let drives = attach::attached();
            let c = drives.get(&'C').filter(|c| attach::is_mounted(c));
            let device = c.and_then(|c| ultima_port::delete::tool("findmnt", &["-nvro", "SOURCE", "--mountpoint", &c.to_string_lossy()]).ok());
            let boxes = winapp_data_root(&dirs::data_dir().unwrap_or_default(), "x");
            let names = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
            let status = serde_json::json!({
                "could_be_windows": inside("ntfs"),
                "locked": inside("bitlocker"),
                "attached": c,
                "device": device,
                "links": link::read_list(&list_of_links()),
                "moves": moving::load(&list_of_moves()),
                "programs": boxes.parent().map(names).unwrap_or_default(),
                "still_in_windows": self::boxes().iter().filter_map(|b| b.file_name()).map(|n| n.to_string_lossy().into_owned()).collect::<Vec<_>>(),
                "room": room_here(),
            });
            println!("{status}");
            Ok(())
        }
        Some("unlink") => {
            let gone = link::remove(&list_of_links()).map_err(|e| format!("The shortcuts could not be taken away: {e}"))?;
            println!("{gone}");
            Ok(())
        }
        #[cfg(unix)]
        Some("move") => {
            let _awake = ultima_port::awake::Awake::new("Files are being moved from Windows");
            move_all(args)
        }
        Some("carry") => {
            let _awake = ultima_port::awake::Awake::new("A program is being moved from Windows");
            let win = open(args)?;
            let found = scan(&win);
            let wanted = after(args, "--program").first().map(|n| n.to_lowercase()).ok_or("--program is missing")?;
            let same = |p: &&ultima_port::programs::Program| p.name.to_lowercase() == wanted || p.slug == wanted;
            let p = found.programs.iter().find(same).ok_or("There is no such program.")?;
            let slug = p.slug.clone();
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
        _ => Err("Usage: ultima-port status|scan|link|unlink|carry|move …".into()),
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
