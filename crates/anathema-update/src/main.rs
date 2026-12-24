//! anathema-update-helper: runs as root under launchd (QueueDirectories on the request spool).
//! The only inputs are --root and --esp for tests, and --self-check; the signing key is always the embedded one.

use anathema_update::blockdev::{Aligned, Dev};
use anathema_update::esp::EspOpener;
use anathema_update::updater::{Outcome, Updater};
use std::path::PathBuf;

struct FileEsp(PathBuf);

impl EspOpener for FileEsp {
    fn settle(&self) -> Result<(), String> {
        std::fs::File::open(&self.0).and_then(|f| f.sync_all()).map_err(|e| e.to_string())
    }
    fn open(&self) -> Result<Box<dyn Dev>, String> {
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&self.0).map_err(|e| e.to_string())?;
        Ok(Box::new(Aligned::new(f, None).map_err(|e| e.to_string())?))
    }
}

#[cfg(target_os = "macos")]
fn discovered() -> Box<dyn EspOpener> {
    match anathema_update::mac::chosen_boot_uuid() {
        Ok(u) => Box::new(anathema_update::esp::Discovering::new(anathema_update::mac::MacDisks, u)),
        Err(e) => Box::new(NoEsp(e)),
    }
}

#[cfg(not(target_os = "macos"))]
fn discovered() -> Box<dyn EspOpener> {
    Box::new(NoEsp("Finding the boot partition only works on the Mac itself.".into()))
}

struct NoEsp(String);

impl EspOpener for NoEsp {
    fn open(&self) -> Result<Box<dyn Dev>, String> {
        Err(self.0.clone())
    }
}

fn main() {
    let mut root = PathBuf::from("/");
    let mut esp: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            // the updater runs this on a new copy before trusting it: exit before touching anything
            "--self-check" => std::process::exit(0),
            "--root" => root = args.next().map(PathBuf::from).unwrap_or_else(|| usage()),
            "--esp" => esp = Some(args.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            _ => usage(),
        }
    }
    // a test root has no accounts of its own
    #[cfg(unix)]
    if root == std::path::Path::new("/") {
        use anathema_update::{home, state::Paths};
        home::repair_all(&Paths::new(&root), home::FIRST_UID, &home::home_of);
    }
    let opener: Box<dyn EspOpener> = match esp {
        Some(p) => Box::new(FileEsp(p)),
        None => discovered(),
    };
    // a test root is not this computer
    let real = root == std::path::Path::new("/");
    let restart = move || {
        if real {
            let _ = std::process::Command::new("/sbin/shutdown").args(["-r", "now"]).status();
        }
    };
    let mut u = Updater::new(root, anathema_update::embedded_key(), &*opener);
    u.restart = &restart;
    let steady = move || {
        let look = || {
            let out = std::process::Command::new("/bin/ps").args(["-axo", "pid=,comm="]).output().ok()?;
            anathema_update::whole::login_window(&String::from_utf8_lossy(&out.stdout))
        };
        !real || anathema_update::whole::steady(&look, &std::thread::sleep)
    };
    u.steady = &steady;
    let login_list = move || {
        if real {
            let _ = std::process::Command::new("/usr/bin/defaults").args(["write", "/Library/Preferences/com.apple.loginwindow", "SHOWFULLNAME", "-bool", "false"]).status();
        }
    };
    u.login_list = &login_list;
    #[cfg(unix)]
    let forget = move |uid: u32, keychain: &std::path::Path| {
        if real {
            anathema_update::system::forget_old_items("/usr/bin/security", uid, keychain);
        }
    };
    #[cfg(unix)]
    {
        u.forget_items = &forget;
    }
    let boxed = move || real && anathema_update::boxes::in_use();
    let running = |program: &std::path::Path| anathema_update::boxes::running(program);
    #[cfg(unix)]
    {
        u.apps = anathema_update::system::AppSide { boxed: &boxed, folders: &anathema_update::boxes::folders, running: &running };
    }
    let outcomes = u.process_queue();
    if outcomes.contains(&Outcome::Failed) {
        std::process::exit(1);
    }
}

fn usage() -> ! {
    eprintln!("usage: anathema-update-helper [--root DIR] [--esp IMAGE] [--self-check]");
    std::process::exit(2);
}
