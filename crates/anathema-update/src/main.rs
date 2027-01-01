//! anathema-update-helper: runs as root under launchd (QueueDirectories on the request spool).
//! The only inputs are --root and --esp for tests, and --self-check; the signing key is always the embedded one.

use anathema_update::blockdev::{Aligned, Dev};
use anathema_update::esp::EspOpener;
use anathema_update::trial::{self, Trial};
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
            #[cfg(target_os = "macos")]
            "--windows" => {
                println!("{}", args.next().and_then(|p| anathema_update::mac::picture(p.parse().ok()?)).unwrap_or("unknown"));
                std::process::exit(0)
            }
            "--root" => root = args.next().map(PathBuf::from).unwrap_or_else(|| usage()),
            "--esp" => esp = Some(args.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            _ => usage(),
        }
    }
    let began = std::time::Instant::now();
    let opener: Box<dyn EspOpener> = match esp {
        Some(p) => Box::new(FileEsp(p)),
        None => discovered(),
    };
    // a test root is not this computer
    let real = root == std::path::Path::new("/");
    // the driver manager writes to the same partition: one of the two at a time, for as long as this runs
    // root's own file: anybody who can open it can hold it
    #[cfg(unix)]
    let _held = (root == std::path::Path::new("/")).then(|| {
        use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open("/Library/Anathema/boot-partition.lock").ok()?;
        // SAFETY: an open descriptor
        unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
        Some(f)
    });
    let paths = anathema_update::state::Paths::new(&root);
    let requests = paths.requests();
    let mut u = Updater::new(root.clone(), anathema_update::embedded_key(), &*opener);
    // before anything else that takes time: the login window starts at the same moment as this
    #[cfg(target_os = "macos")]
    let held = std::cell::RefCell::new(None);
    #[cfg(target_os = "macos")]
    let hold = || {
        if !real || held.borrow().is_some() {
            return true;
        }
        *held.borrow_mut() = anathema_update::hold::Hold::new(std::sync::Arc::new(anathema_update::hold::ThisMac));
        let nobody = held.borrow().is_some();
        anathema_update::state::log_line(&paths, if nobody { "system update: the login window waits" } else { "system update: somebody is logged in" });
        nobody
    };
    #[cfg(target_os = "macos")]
    {
        u.hold = &hold;
        if u.system().will_move() {
            hold();
        }
    }
    // a test root has no accounts of its own
    #[cfg(unix)]
    if root == std::path::Path::new("/") {
        use anathema_update::{home, state::Paths, wrongcache};
        home::template_fonts(&Paths::new(&root));
        home::repair_all(&Paths::new(&root), home::FIRST_UID, &home::home_of);
        wrongcache::clear_all(&Paths::new(&root), wrongcache::f16c(), home::FIRST_UID, &home::home_of);
    }
    anathema_update::oldlog::clear_once(&anathema_update::state::Paths::new(&root), &*opener);
    let going_down = std::cell::Cell::new(false);
    let restart = || {
        if !real {
            return;
        }
        // nobody's work goes with a restart they did not ask for
        #[cfg(unix)]
        if let Some(uid) = anathema_update::hold::person() {
            return anathema_update::hold::ask_to_restart(uid);
        }
        let _ = std::process::Command::new("/sbin/shutdown").args(["-r", "now"]).status();
        going_down.set(true);
    };
    u.restart = &restart;
    // the name of a request that is still being written begins with a dot
    let asked = || std::fs::read_dir(&requests).is_ok_and(|d| d.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.')));
    #[cfg(unix)]
    let nap = |d| {
        use anathema_update::down;
        down::nap(d);
        if !down::came() {
            return None;
        }
        let after = began.elapsed();
        #[cfg(target_os = "macos")]
        let touched = anathema_update::mac::idle().is_some_and(|i| i < after);
        #[cfg(not(target_os = "macos"))]
        let touched = false;
        Some(trial::Down { after, touched })
    };
    #[cfg(not(unix))]
    let nap = |d| {
        let _ = began;
        std::thread::sleep(d);
        None
    };
    // between two trials, and once the loader has its answer, macOS may end this helper at any moment
    let settled = || {
        #[cfg(unix)]
        if real && anathema_update::down::stop_listening() {
            std::process::exit(0);
        }
    };
    u.settled = &settled;
    let trial = |nobody: &dyn Fn()| {
        if !real {
            return Trial::Passed;
        }
        #[cfg(unix)]
        anathema_update::down::listen();
        trial::watch(&look, &asked, nobody, &nap)
    };
    u.trial = &trial;
    let login_list = move || {
        if real {
            let _ = std::process::Command::new("/usr/bin/defaults").args(["write", "/Library/Preferences/com.apple.loginwindow", "SHOWFULLNAME", "-bool", "false"]).status();
        }
    };
    u.login_list = &login_list;
    let pmset = move |args: &[&str]| {
        let o = std::process::Command::new("/usr/bin/pmset").args(args).output().ok().filter(|o| real && o.status.success())?;
        Some(String::from_utf8_lossy(&o.stdout).into_owned())
    };
    u.pmset = &pmset;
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
    let meet = move |known: &[u32], apps: &[PathBuf]| if real { anathema_update::system::meet(known, apps) } else { Ok(None) };
    #[cfg(unix)]
    {
        u.apps = anathema_update::system::AppSide { boxed: &boxed, folders: &anathema_update::boxes::folders, running: &running, meet: &meet };
    }
    #[cfg(target_os = "macos")]
    let cards = move || if real { anathema_update::mac::pci_cards() } else { Vec::new() };
    #[cfg(target_os = "macos")]
    let usb = move || if real { anathema_update::mac::usb_devices() } else { Vec::new() };
    #[cfg(target_os = "macos")]
    {
        u.cards.pci = &cards;
        u.cards.usb = &usb;
    }
    // what this helper does at every start; never beside files of the system that are still changing places
    let each_start = || every_start(&root);
    u.each_start = &each_start;
    let outcomes = u.process_queue();
    #[cfg(target_os = "macos")]
    {
        // the login window stands still until macOS goes down; if it doesn't, people must get in again
        if going_down.get() && held.borrow().is_some() {
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
        held.take();
    }
    if outcomes.contains(&Outcome::Failed) {
        std::process::exit(1);
    }
}

/// What older installers left or did not write yet. The updater calls it once its own files are in order (process_once).
fn every_start(root: &std::path::Path) {
    #[cfg(unix)]
    {
        let real = root == std::path::Path::new("/");
        // root's own programs out of /usr/local (helpers.rs)
        use anathema_update::helpers::{move_root_helpers, old_path_loaded};
        let old_loaded = real
            && old_path_loaded(|label| {
                let o = std::process::Command::new("/bin/launchctl").args(["print", &format!("system/{label}")]).output()?;
                Ok(String::from_utf8_lossy(&o.stdout).into_owned())
            });
        if let Err(e) = move_root_helpers(root, old_loaded) {
            eprintln!("moving root's programs out of /usr/local: {e}");
        }
        if let Err(e) = anathema_update::helpers::put_programs(root) {
            eprintln!("writing the programs of the new jobs: {e}");
        }
        // the job for an empty laptop battery, on systems installed before it (battery.rs). Before the requests: a system
        // update among them may bring the driver.
        match anathema_update::battery::write_job(root) {
            Ok(true) => load_job(root, anathema_update::battery::LABEL, |run| anathema_update::battery::load(run)),
            Ok(false) => {}
            Err(e) => eprintln!("writing the empty battery's job: {e}"),
        }
        // the job that greys Sleep out where the display cannot come back from it (sleep_switch.rs)
        match anathema_update::sleep_switch::write_job(root) {
            Ok(true) => load_job(root, anathema_update::sleep_switch::LABEL, |run| anathema_update::sleep_switch::load(run)),
            Ok(false) => {}
            Err(e) => eprintln!("writing the sleep switch's job: {e}"),
        }
        // the job that keeps the login window quiet, on systems installed before it (login_audio.rs)
        match anathema_update::login_audio::write_job(root) {
            Ok(true) => load_job(root, anathema_update::login_audio::LABEL, |run| anathema_update::login_audio::load(run)),
            Ok(false) => {}
            Err(e) => eprintln!("writing the login window's sound job: {e}"),
        }
        // the job that brings Wi-Fi back after a card has left and returned (wifi_return.rs)
        match anathema_update::wifi_return::write_job(root) {
            Ok(true) => load_job(root, anathema_update::wifi_return::LABEL, |run| anathema_update::wifi_return::load(run)),
            Ok(false) => {}
            Err(e) => eprintln!("writing the job for a returning Wi-Fi card: {e}"),
        }
        // the job that keeps a laptop's brightness over a restart (brightness.rs)
        match anathema_update::brightness::write_job(root) {
            Ok(true) => load_job(root, anathema_update::brightness::LABEL, |run| anathema_update::brightness::load(run)),
            Ok(false) => {}
            Err(e) => eprintln!("writing the brightness job: {e}"),
        }
        // the job that chooses the 2x size on a small panel with many dots (sharp_default.rs): from the next login window on
        if let Err(e) = anathema_update::sharp_default::write_job(root) {
            eprintln!("writing the job for the 2x size: {e}");
        }
        // the login job that gives Settings the wallpaper's name and preview (wallpaper.rs): each account's next login runs it
        if let Err(e) = anathema_update::wallpaper::write_job(root) {
            eprintln!("writing the wallpaper's login job: {e}");
        }
        if let Err(e) = anathema_update::wallpaper::login_picture(root) {
            eprintln!("setting the login window's picture: {e}");
        }
        // what System Settings opens for Change Keyboard Type, on systems installed before the installer left it in its place
        if real {
            if let Err(e) = anathema_update::keyboard_setup::bring_back(root, &anathema_update::keyboard_setup::switch_off) {
                eprintln!("bringing Keyboard Setup Assistant back: {e}");
            }
        }
        anathema_update::staging::clear_nested(&anathema_update::state::Paths::new(root), root);
        // after home::repair_all, which makes a missing Public folder
        if real {
            anathema_update::share::add_on_start(&anathema_update::state::Paths::new(root), anathema_update::home::FIRST_UID);
        }
    }
    #[cfg(not(unix))]
    let _ = root;
}

/// What a person sees now; None when macOS is going down and there was no time to find out. The list of windows comes from a
/// process of its own: it ends or hangs with WindowServer. `ps` took up to a minute in a busy VM, right after a login.
fn look() -> Option<trial::Seen> {
    #[cfg(unix)]
    let stop = anathema_update::down::came;
    #[cfg(not(unix))]
    let stop = || false;
    let answer = |c: &mut std::process::Command, seconds| trial::output_unless(c, std::time::Duration::from_secs(seconds), &stop);
    let ps = |what| answer(std::process::Command::new("/bin/ps").args(["-axo", what]), 3600).unwrap_or_default();
    let ssh = trial::over_ssh(&ps("uid=,command="));
    #[cfg(target_os = "macos")]
    let idle = anathema_update::mac::idle();
    #[cfg(not(target_os = "macos"))]
    let idle = None;
    let ids = trial::login_window(&ps("pid=,comm="));
    #[cfg(unix)]
    let console = std::fs::metadata("/dev/console").map(|m| std::os::unix::fs::MetadataExt::uid(&m)).unwrap_or(0);
    #[cfg(not(unix))]
    let console = 0;
    let seen = match ids {
        None => trial::Seen { session: None, sight: trial::Sight::Nothing, picture: false, ssh, idle },
        Some(ids) => {
            let windows = std::env::current_exe().ok().and_then(|me| {
                let server = ids.split(' ').next()?;
                answer(std::process::Command::new(me).args(["--windows", server]), 20)
            });
            let picture = console >= 501 && windows.as_deref().is_some_and(|w| w.trim() == "picture");
            trial::Seen { session: Some(ids), sight: trial::sight(console, windows.as_deref()), picture, ssh, idle }
        }
    };
    (!stop()).then_some(seen)
}

/// Has launchd take a job whose file was written just now. `load` must never boot it out first, see battery::load.
#[cfg(unix)]
fn load_job(root: &std::path::Path, label: &str, load: impl Fn(&dyn Fn(&[&str]) -> bool) -> bool) {
    // a test root has no launchd
    if root != std::path::Path::new("/") {
        return;
    }
    if !load(&|args| std::process::Command::new("/bin/launchctl").args(args).status().is_ok_and(|s| s.success())) {
        eprintln!("{label}: not loaded, the next start loads it");
    }
}

fn usage() -> ! {
    eprintln!("usage: anathema-update-helper [--root DIR] [--esp IMAGE] [--self-check]");
    std::process::exit(2);
}
