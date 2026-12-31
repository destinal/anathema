//! The update of the whole system (0.1.2 to 0.1.3): over a thousand files change places with prepared ones at
//! the first start with the new kernel, then the Mac restarts once more. This is the exchange, its journal and the way back; who makes the files is not
//! this file's business: it takes only files with exactly the hash the signed list names.
//!
//! * Old and new file change places in one step (`RENAME_SWAP`), so none is ever missing, and the replaced ones lie in
//!   the prepared ones' folder: going back needs no space and no copying.
//! * Which files have changed places is read from their inode numbers, never from a counter, so a power cut may keep
//!   any part of the exchanges. The journal only says which way to go.
//! * The new system stores the login keychain in a way the old one can't open (seen on 0.1.2). A copy is made before
//!   the exchange and put back on the way back; what was saved since then stays beside it in a file of its own.
//! * Up to 0.1.2 macOS knew our translated programs by the hash of the program alone, and so their keychain items belong
//!   to exactly that build ([`OLD_ITEMS`]). The new ones are strangers to them, and macOS would ask for the login
//!   password in a window nobody can make sense of. The programs make these items themselves when they are missing, so
//!   they go before the first login. From then on a program is known by its name and as a part of the system, and what
//!   it saves outlives every later update. Nothing gets access to an item it had none to.

use crate::firmware::{Added, CardSide, PACK};
use crate::home;
use crate::layer::{Layer, JOB};
use crate::programs::{path_ok, sync_dir};
use crate::boxes::{self, App, Mover};
use crate::settings::{self, Setting};
use crate::state::{log_line, write_atomic, Paths};
use crate::updater::{fe, private_dir};
use anathema_rootapply::progress;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::CStr;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{chown, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const PARTS_MAX: usize = 8192;
const KEYCHAIN: &CStr = c"login.keychain-db";
/// being written / whole and about to change places with the login keychain, or the one that was there
const KEYCHAIN_PART: &CStr = c".anathema-keychain.part";
const KEYCHAIN_SWAP: &CStr = c".anathema-keychain";
const KEYCHAIN_MAX: u64 = 256 << 20;

/// Without this program the login window that asks for name and password never comes: macOS waits for its answer. 0.1.0 to
/// 0.1.2 don't have it.
const NAME_AND_PASSWORD: &str = "/System/Library/PrivateFrameworks/PlatformSSO.framework/Support/PlatformSSOUIAgent.app/Contents/MacOS/PlatformSSOUIAgent";

/// What the programs of 0.1.0 to 0.1.2 kept for themselves in a login keychain, as `security` finds it: exactly these, by
/// service and account (the last has none: service and label). A random name for this Mac (Accessibility), Handoff's own key
/// (sharingd), and the key of remembered file permissions (ScopedBookmarkAgent). The person has typed in none of it, and
/// macOS wrote no creator into them. talagentd replaces its own by itself.
pub const OLD_ITEMS: [[&str; 4]; 3] = [
    ["-s", "com.apple.accessibility.guestpass", "-a", "deviceUUID"],
    ["-s", "com.apple.continuity.encryption", "-a", "handoff-own-encryption-key"],
    ["-s", "com.apple.scopedbookmarksagent.xpc.encrypted", "-l", "com.apple.scopedbookmarksagent.xpc.encrypted"],
];

/// The signed list: every file that differs between the versions the update is for and the new one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parts {
    pub format: u32,
    pub version: String,
    pub files: Vec<Part>,
    /// the Metal layer of the update's kext collection, when this Mac may not have it yet
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Layer>,
    /// sha256 of the boot files the new system was started with, by their place on the boot partition ([`BOOT_FILES`])
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub boot: BTreeMap<String, String>,
    /// single keys in preference files (`settings`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
    /// sha256 of every file of [`LAUNCHER`], by its place in it, when the version before has it in [`LAUNCHER_OFF`]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub launcher: BTreeMap<String, String>,
    /// the same for [`BT_SOUND`] and [`BT_SOUND_OFF`]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bt_sound: BTreeMap<String, String>,
    /// the folders of [`LAUNCHER`] that lead to no file of its list. Any other such folder is refused
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub launcher_empty: BTreeSet<String>,
    /// the same for [`BT_SOUND`]: its languages are empty folders
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub bt_sound_empty: BTreeSet<String>,
}

/// What a start stands on beside the kext collection, which every update of the whole system brings. One of another
/// build is no small thing: with xcp3.bin of a test build configd crashed and every start ended in a restart.
/// xargs.txt and xpatch-amd belong to the PC.
pub const BOOT_FILES: [&str; 6] =
    ["EFI/BOOT/BOOTX64.EFI", "anathema/xcp.bin", "anathema/xcp2.bin", "anathema/xcp3.bin", "anathema/xmark.bin", "anathema/xkernel"];

/// Places of ours and of the installer outside the system's own folders: jobs and switches.
const MORE_PLACES: [&str; 3] = ["/Library/LaunchDaemons/", "/Library/LaunchAgents/", "/Library/Preferences/FeatureFlags/"];

/// Up to 0.1.3 our background jobs were in /Library/LaunchDaemons, where Settings lists each as a login item of an
/// "Unknown Developer" that the person can switch off. The update that brings 0.2.0 moves them ([`Part::was`]), taking it
/// back moves them back. Everything else in that folder is somebody else's.
const OLD_JOBS: &str = "/Library/LaunchDaemons/";
const JOBS: &str = "/System/Library/LaunchDaemons/";
pub const OUR_JOBS: [&str; 12] = [
    "com.anathema.bootfix",
    "com.anathema.bootlog",
    "com.anathema.necp",
    "com.anathema.netdetect",
    "net.summyt.anathema.battery-empty",
    "net.summyt.anathema.brightness",
    "net.summyt.anathema.driver",
    "net.summyt.anathema.login-audio",
    "net.summyt.anathema.metalshaders",
    "net.summyt.anathema.sleep-switch",
    "net.summyt.anathema.updater",
    "net.summyt.anathema.wifi-return",
];

/// macOS's own plugin that brings the Setup Assistant to a new account. Our installer up to 0.1.3 put it aside, because logins
/// waited for it for ever; 0.2.0 leaves it where macOS has it. So it comes back with the new files and goes aside again with
/// them, never earlier: the old system must not find it. This one folder and no other, and only when it holds exactly
/// the files the signed list names and no folder it doesn't know; any other stays where it is ([`System::is_aside`]).
pub const LAUNCHER_OFF: &str = "/System/Library/CoreServices/UAUPlugins.off/MiniLauncherPlugin.bundle";
pub const LAUNCHER: &str = "/System/Library/CoreServices/UAUPlugins/MiniLauncherPlugin.bundle";
/// Core Audio's plug-in for Bluetooth: without it a headset connects and is no sound device. Up to 0.1.3 our installer put
/// it aside, because nobody had the name of its service and coreaudiod asked for it without a pause. Since 0.2.0
/// com.anathema.btstub has that name when there is no adapter. It comes back and goes aside again as the one above.
pub const BT_SOUND_OFF: &str = "/usr/local/disabled/BTAudioHALPlugin.driver";
pub const BT_SOUND: &str = "/System/Library/Audio/Plug-Ins/HAL/BTAudioHALPlugin.driver";

/// A bundle of macOS's that versions before had in another place.
struct Aside {
    off: &'static str,
    on: &'static str,
    /// what the person misses without it
    without: &'static str,
}
const ASIDE: [Aside; 2] = [
    Aside { off: LAUNCHER_OFF, on: LAUNCHER, without: "new accounts may not get the Setup Assistant" },
    Aside { off: BT_SOUND_OFF, on: BT_SOUND, without: "Bluetooth headphones and speakers play nothing" },
];
const ASIDE_FILES: usize = 16;
/// Bluetooth's has 43 languages
const ASIDE_EMPTY: usize = 64;
/// What the signed list says is in such a bundle: its files with their sha256, and the folders that lead to none of them.
#[derive(Clone, Copy)]
struct Inside<'a> {
    files: &'a BTreeMap<String, String>,
    empty: &'a BTreeSet<String>,
}
impl Inside<'_> {
    /// Does this folder lead to one of the files? "" is the bundle.
    fn leads(&self, folder: &str) -> bool {
        self.files.keys().any(|f| folder.is_empty() || f.strip_prefix(folder).is_some_and(|r| r.starts_with('/')))
    }
}
impl Aside {
    fn name(&self) -> &'static str {
        self.on.rsplit_once('/').unwrap().1
    }
}
impl Parts {
    /// in the order of [`ASIDE`]
    fn aside(&self) -> [Inside<'_>; 2] {
        [Inside { files: &self.launcher, empty: &self.launcher_empty }, Inside { files: &self.bt_sound, empty: &self.bt_sound_empty }]
    }
}

/// The label, when this is the file of one of our jobs in `folder`. APFS ignores case.
fn our_job(p: &str, folder: &str) -> Option<&'static str> {
    let p = p.to_lowercase();
    let name = p.strip_prefix(&folder.to_lowercase())?.strip_suffix(".plist")?;
    OUR_JOBS.into_iter().find(|j| *j == name)
}

/// What drivers are added with, there since 0.1.3: the parts the kext collection is joined from, which have to be of the same
/// version as the collection, and the program that joins them.
const DRIVER_FILES: [&str; 3] = ["/Library/Anathema/Drivers/parts/parts.tgz", "/Library/Anathema/Drivers/parts/parts.json", "/Library/Anathema/anathema-driver"];

/// The firmware of Wi-Fi, Bluetooth and graphics cards with its licences, there since 0.2.0 (KEPT in crates/anathema-core/src/firmware.rs):
/// a card that is put in later starts without a download.
const FIRMWARE_FILES: [&str; 2] = ["/Library/Anathema/Firmware/macos.firmware", "/Library/Anathema/Firmware/macos.firmware.txt"];

/// Apple's programs outside the system's own folders, translated since 0.2.0; their bundles have always been there. These two
/// files only: everything else around them is the user's or other makers'.
const LIBRARY_PROGRAMS: [&str; 2] = [
    "/Library/Application Support/Script Editor/Templates/Cocoa-AppleScript Applet.app/Contents/MacOS/CocoaApplet",
    "/Library/Image Capture/Support/LegacyDeviceDiscoveryHelpers/AirScanLegacyDiscovery.app/Contents/MacOS/AirScanLegacyDiscovery",
];

/// The small pictures of the wallpapers on System Settings' Wallpaper page, there since 0.2.0: Apple's, each Mac takes them
/// from Apple's download.
const THUMBNAILS: &str = "/System/Library/Desktop Pictures/.thumbnails";

/// The only folders an update makes, for the files right in them; an outer one first.
const FOLDERS: [&str; 4] = ["/Library/Anathema/Drivers", "/Library/Anathema/Drivers/parts", "/Library/Anathema/Firmware", THUMBNAILS];

/// Those that have to be there for one of these files.
fn folders<'a>(files: impl Iterator<Item = &'a str> + Clone) -> impl DoubleEndedIterator<Item = &'static str> {
    let one = |p: &str| DRIVER_FILES.contains(&p) || FIRMWARE_FILES.contains(&p) || Path::new(p).parent() == Some(Path::new(THUMBNAILS));
    FOLDERS.into_iter().filter(move |d| files.clone().any(|p| one(p) && Path::new(p).starts_with(d)))
}

/// What this helper takes away by itself when it finds it: the programs root ran from /usr/local and the installer
/// stick's job (helpers.rs).
fn our_leftover(p: &str) -> bool {
    p.starts_with("/usr/local/sbin/anathema-") || p.starts_with("/usr/local/m27/") || p == "/Library/LaunchDaemons/m27.installer.plist"
}

fn place_ok(p: &str) -> bool {
    path_ok(p) || DRIVER_FILES.contains(&p) || FIRMWARE_FILES.contains(&p) || LIBRARY_PROGRAMS.contains(&p) || MORE_PLACES.iter().any(|d| p.strip_prefix(d).is_some_and(|r| path_ok(&format!("/usr/{r}"))))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub path: String,
    /// where the version before has it: one of our own jobs, see [`OUR_JOBS`]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// sha256 the file on the Mac may have now; empty: there is none
    #[serde(default)]
    pub old: Vec<String>,
    /// sha256 of the new file; none: the file goes away
    #[serde(default)]
    pub new: Option<String>,
    /// for a file that wasn't there, which has to say it: launchd starts no program without x; a replaced one keeps
    /// owner and mode
    #[serde(default)]
    pub mode: u32,
    /// one of our own programs, which runs without being on the list of system programs: so it was in the installation
    /// the update is made from, and it gets no more rights here (check-kit.py: only a file we hand out can be one)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    Ready,
    Exchanging,
    /// all new files are in place, not confirmed
    New,
    Confirmed,
    GoingBack,
    Old,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    path: String,
    /// where it was before the exchange, when that was another place
    #[serde(default, skip_serializing_if = "Option::is_none")]
    was: Option<String>,
    /// inode numbers; 0: there is no such file
    old: u64,
    new: u64,
}

/// Where a file of the update stands, by its inode numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Old,
    /// the old file in the new place: only with [`Entry::was`]
    Between,
    New,
    /// something else wrote there
    Lost,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Home {
    name: String,
    uid: u32,
    sha256: String,
    mode: u32,
    done: bool,
}

/// How far the persons' data is on its way between the places of a version without containers and the containers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Boxes {
    /// both versions have containers, or neither
    #[default]
    Same,
    /// to be copied before anybody logs in to the new version
    Waiting,
    /// begun or done; the way back has to bring it along
    In,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    version: String,
    stage: Stage,
    /// the start in which the update was installed: until the next one nobody has used the new system
    #[serde(default)]
    begun_in: String,
    /// the start in which the files went back: the person may still be logged in to the new system
    #[serde(default)]
    back_in: String,
    /// the start in which the new files came: only its restart is left to do, whatever wakes the helper before that
    #[serde(default)]
    moved_in: String,
    files: Vec<Entry>,
    homes: Vec<Home>,
    /// [`OLD_ITEMS`] are still to go
    #[serde(default)]
    old_items: bool,
    /// see firmware.rs
    #[serde(default)]
    firmware: Added,
    #[serde(default)]
    settings: Vec<settings::Change>,
    /// the next start looks at them once more
    #[serde(default)]
    look_again: bool,
    #[serde(default)]
    boxes: Boxes,
    /// the persons whose LaunchServices knows the programs that came with the update, see [`System::meet_apps`]
    #[serde(default)]
    met: Vec<u32>,
    /// the inode number of the folder that comes from [`LAUNCHER_OFF`]; 0: none does
    #[serde(default)]
    launcher: u64,
    /// the same for [`BT_SOUND_OFF`]
    #[serde(default)]
    bt_sound: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootFiles {
    New,
    /// the loader went back to them, or the update never changed them
    Old,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Nothing,
    /// files under running programs have changed: restart now
    Restart,
}

/// [`OLD_ITEMS`] out of one login keychain, with the system's own tool (`tool`) and the rights of the person it belongs
/// to. It needs no password and shows no window: before the first login nobody could answer one. What can't be taken out
/// stays, and macOS asks.
pub fn forget_old_items(tool: &str, uid: u32, keychain: &Path) {
    use std::os::unix::process::CommandExt;
    let Some(home) = keychain.ancestors().nth(3) else { return };
    for item in OLD_ITEMS {
        let mut c = std::process::Command::new(tool);
        c.arg("delete-generic-password").args(item).arg(keychain);
        c.env_clear().env("HOME", home).current_dir("/").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // SAFETY: no arguments
        if unsafe { libc::geteuid() } == 0 {
            c.uid(uid).gid(20); // staff
        }
        let Ok(mut child) = c.spawn() else { return };
        for i in 0..100 {
            match child.try_wait() {
                Ok(None) if i < 99 => std::thread::sleep(std::time::Duration::from_millis(200)),
                Ok(Some(_)) => break,
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }
}

const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

/// [`AppSide::meet`] on the Mac itself.
pub fn meet(known: &[u32], apps: &[PathBuf]) -> Result<Option<u32>, String> {
    let uid = fs::metadata("/dev/console").map_err(|e| format!("/dev/console: {e}"))?.uid();
    if uid < crate::home::FIRST_UID || known.contains(&uid) {
        return Ok(None);
    }
    // in the person's session and with their rights: LaunchServices keeps one list for each
    let mut c = std::process::Command::new("/bin/launchctl");
    c.args(["asuser", &uid.to_string(), "/usr/bin/sudo", "-n", "-H", "-u", &format!("#{uid}"), LSREGISTER, "-f"]).args(apps).current_dir("/");
    crate::trial::output_within(&mut c, std::time::Duration::from_secs(60)).ok_or(format!("LaunchServices did not take the new apps for user {uid}"))?;
    // it has asked before and doesn't ask again; launchd starts it anew
    let _ = std::process::Command::new("/usr/bin/pkill").args(["-U", &uid.to_string(), "-x", "MenuBarAgent"]).status();
    Ok(Some(uid))
}

/// See [`System::found`].
struct Found {
    old: Option<fs::Metadata>,
    here: PathBuf,
    was: Option<String>,
}

pub struct System<'a> {
    pub paths: Paths,
    /// this start's id
    pub session: String,
    pub first_uid: u32,
    /// called before each change: the tests cut the power there
    pub before_write: &'a dyn Fn(),
    /// takes [`OLD_ITEMS`] out of the login keychain at this path, as the person with this user id
    pub forget_items: &'a dyn Fn(u32, &Path),
    /// the login window shows the list of accounts from the next start on
    pub login_list: &'a dyn Fn(),
    /// runs pmset, see [`crate::sleep_switch::take_back`]
    pub pmset: &'a dyn Fn(&[&str]) -> Option<String>,
    pub apps: AppSide<'a>,
    pub cards: CardSide<'a>,
}

/// What the containers of apps need to know of the running Mac.
#[derive(Clone, Copy)]
pub struct AppSide<'a> {
    /// this start puts apps into containers
    pub boxed: &'a dyn Fn() -> bool,
    /// where the apps of the person with this home folder lie
    pub folders: &'a dyn Fn(&Path) -> Vec<PathBuf>,
    pub running: &'a dyn Fn(&Path) -> bool,
    /// tells LaunchServices about these apps for the person at the screen; None: nobody is there, or one of those in the
    /// list
    pub meet: &'a dyn Fn(&[u32], &[PathBuf]) -> Result<Option<u32>, String>,
}

/// A Mac without containers.
pub const NO_BOXES: AppSide<'static> = AppSide { boxed: &|| false, folders: &|_| Vec::new(), running: &|_| false, meet: &|_, _| Ok(None) };

impl Parts {
    pub fn parse(b: &[u8], version: &str) -> Result<Parts, String> {
        let p: Parts = serde_json::from_slice(b).map_err(|e| format!("the list of files: {e}"))?;
        if p.format != 1 || p.version != version || p.files.is_empty() || p.files.len() > PARTS_MAX {
            return Err("the list of files does not belong to this update".into());
        }
        let hash = |h: &String| h.len() == 64 && h.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        let mut seen = std::collections::BTreeSet::new();
        for f in &p.files {
            // APFS ignores case
            if !place_ok(&f.path) || !seen.insert(f.path.to_lowercase()) {
                return Err(format!("{} is not the place of a system file, or there twice", f.path));
            }
            if !f.old.iter().chain(&f.new).all(hash) || (f.old.is_empty() && f.new.is_none()) || f.mode & !0o755 != 0 || (f.old.is_empty() && f.mode & 0o644 != 0o644) {
                return Err(format!("{}: bad entry", f.path));
            }
            if f.new.is_some() && our_job(&f.path, OLD_JOBS).is_some() {
                return Err(format!("{}: our jobs are not there any more", f.path));
            }
            if let Some(w) = &f.was {
                let job = our_job(w, OLD_JOBS);
                if job.is_none() || job != our_job(&f.path, JOBS) || f.old.is_empty() || f.new.is_none() || !seen.insert(w.to_lowercase()) {
                    return Err(format!("{} can't come from {w}", f.path));
                }
            }
        }
        if p.boot.iter().any(|(f, h)| !BOOT_FILES.contains(&f.as_str()) || !hash(h)) {
            return Err("the list of boot files: bad entry".into());
        }
        let inside = |f: &String| path_ok(&format!("/usr/{f}"));
        for (a, list) in ASIDE.iter().zip(p.aside()) {
            if list.files.len() > ASIDE_FILES || list.files.iter().any(|(f, h)| !inside(f) || !hash(h)) {
                return Err(format!("{}: bad entry", a.on));
            }
            // without files there is no bundle to know, and what leads to a file or is one is no empty folder
            let empty = |d: &String| inside(d) && !list.files.is_empty() && !list.files.contains_key(d) && !list.leads(d);
            if list.empty.len() > ASIDE_EMPTY || !list.empty.iter().all(empty) {
                return Err(format!("{}: bad folder", a.on));
            }
            if !list.files.is_empty() && p.files.iter().any(|f| [a.on, a.off].iter().any(|d| f.path.to_lowercase().starts_with(&d.to_lowercase()))) {
                return Err(format!("{}: there twice", a.on));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for s in &p.settings {
            s.check()?;
            if !seen.insert((s.file.to_lowercase(), &s.key)) || p.files.iter().any(|f| f.path.eq_ignore_ascii_case(&s.file)) {
                return Err(format!("{} in {}: there twice", s.key, s.file));
            }
        }
        // the script without the service does no harm, the service without the script does
        let named = |q: &str| p.files.iter().find(|f| f.path == q);
        if let Some(j) = named(progress::JOB) {
            let whole = j.old.is_empty() && j.new.is_some() && named(progress::OFF).is_some_and(|f| f.new.is_none()) && named(progress::SCRIPT).is_some_and(|f| f.new.is_some());
            if !whole {
                return Err(format!("{} can't come alone", progress::JOB));
            }
        }
        if let Some(l) = &p.layer {
            l.check()?;
            if !p.files.iter().any(|f| f.path == JOB && f.new.is_some()) {
                return Err(format!("the Metal layer comes without {JOB}"));
            }
        }
        Ok(p)
    }
}

pub(crate) fn sha256(mut f: impl Read) -> io::Result<String> {
    let (mut h, mut b) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        match f.read(&mut b)? {
            0 => return Ok(format!("{:x}", h.finalize())),
            n => h.update(&b[..n]),
        }
    }
}

/// A plain file, never what a link points to.
fn plain(p: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_file() => Ok(Some(m)),
        Ok(_) => Err(format!("{} is not a plain file", p.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// The inode number of a folder; 0: there is none, or something else.
fn folder_ino(p: &Path) -> u64 {
    fs::symlink_metadata(p).map_or(0, |m| if m.is_dir() { m.ino() } else { 0 })
}

/// Whether `dir` holds exactly the files of `list` and no folder it doesn't know, all of `uid` and written by nobody but
/// them. Gives the files that have another name too. An empty folder of the list that is missing does no harm.
fn known_files(dir: &Path, list: Inside, uid: u32) -> Result<Vec<PathBuf>, String> {
    let (mut left, mut found, mut linked) = (vec![dir.to_path_buf()], 0, Vec::new());
    while let Some(at) = left.pop() {
        let m = fs::symlink_metadata(&at).map_err(fe)?;
        let name = at.strip_prefix(dir).ok().and_then(Path::to_str).ok_or("a name nobody can read")?;
        if m.uid() != uid || m.mode() & 0o022 != 0 {
            return Err(format!("{name:?} can be written by others"));
        }
        if m.is_dir() {
            // every folder leads to a file of the list or is in it, so there can't be many
            if !list.leads(name) && !list.empty.contains(name) {
                return Err(format!("{name:?} is not known"));
            }
            for e in fs::read_dir(&at).map_err(fe)? {
                left.push(e.map_err(fe)?.path());
            }
            continue;
        }
        let want = list.files.get(name).ok_or_else(|| format!("{name:?} is not known"))?;
        if !m.is_file() || sha256(File::open(&at).map_err(fe)?).map_err(fe)? != *want {
            return Err(format!("{name:?} is another one"));
        }
        if m.nlink() != 1 {
            linked.push(at);
        }
        found += 1;
    }
    if found == list.files.len() { Ok(linked) } else { Err("files are missing".into()) }
}

/// [`known_files`], and none of them has a name anywhere else, through which it could change later.
fn holds_exactly(dir: &Path, list: Inside, uid: u32) -> Result<(), String> {
    match known_files(dir, list, uid)?.first() {
        None => Ok(()),
        Some(at) => Err(format!("{:?} has another name too", at.strip_prefix(dir).unwrap_or(at))),
    }
}

/// Puts a file of its own, with the same bytes, where `at` shares one with another name. The other name keeps its file.
/// `aside` is on the same volume and belongs to the update, so a power cut leaves nothing in the system's folder.
fn own_file(at: &Path, aside: &Path, before_write: &dyn Fn()) -> Result<(), String> {
    let m = plain(at)?.ok_or("it is gone")?;
    let bytes = fs::read(at).map_err(fe)?;
    match fs::remove_file(aside) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(fe(e)),
        _ => {}
    }
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(aside).map_err(fe)?;
    f.write_all(&bytes).map_err(fe)?;
    chown(aside, Some(m.uid()), Some(m.gid())).map_err(fe)?;
    f.set_permissions(fs::Permissions::from_mode(m.mode() & 0o7777)).map_err(fe)?;
    f.sync_all().map_err(fe)?;
    before_write();
    fs::rename(aside, at).map_err(fe)?;
    sync_dir(at.parent().unwrap())
}

fn ino(p: &Path) -> Result<u64, String> {
    Ok(plain(p)?.map_or(0, |m| m.ino()))
}

fn swap_at(dir: &File, a: &CStr, b: &CStr) -> io::Result<()> {
    let fd = dir.as_raw_fd();
    // SAFETY: an open folder and NUL terminated names
    #[cfg(target_os = "macos")]
    let r = unsafe { libc::renameatx_np(fd, a.as_ptr(), fd, b.as_ptr(), libc::RENAME_SWAP) } as i64;
    #[cfg(target_os = "linux")]
    let r = unsafe { libc::syscall(libc::SYS_renameat2, fd, a.as_ptr(), fd, b.as_ptr(), libc::RENAME_EXCHANGE) } as i64;
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

pub(crate) fn swap(a: &Path, b: &Path) -> Result<(), String> {
    let c = |p: &Path| home::cstr(p.to_str().unwrap_or_default());
    let root = File::open("/").map_err(fe)?;
    let (x, y) = (std::path::absolute(a).map_err(fe)?, std::path::absolute(b).map_err(fe)?);
    swap_at(&root, &c(&x).map_err(fe)?, &c(&y).map_err(fe)?).map_err(|e| format!("{}: {e}", b.display()))
}

fn rename_at(dir: &File, a: &CStr, b: &CStr) -> io::Result<()> {
    // SAFETY: an open folder and NUL terminated names
    match unsafe { libc::renameat(dir.as_raw_fd(), a.as_ptr(), dir.as_raw_fd(), b.as_ptr()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `to` gets the extended attributes and access list of `from`.
#[cfg(target_os = "macos")]
fn attributes(from: &Path, to: &Path) -> Result<(), String> {
    extern "C" {
        fn copyfile(a: *const libc::c_char, b: *const libc::c_char, s: *mut libc::c_void, f: u32) -> i32;
    }
    let c = |p: &Path| home::cstr(p.to_str().unwrap_or_default()).map_err(fe);
    // SAFETY: NUL terminated paths; 1 | 4 = COPYFILE_ACL | COPYFILE_XATTR
    match unsafe { copyfile(c(from)?.as_ptr(), c(to)?.as_ptr(), std::ptr::null_mut(), 1 | 4) } {
        0 => Ok(()),
        _ => Err(format!("{}: {}", to.display(), io::Error::last_os_error())),
    }
}
#[cfg(not(target_os = "macos"))]
fn attributes(_: &Path, _: &Path) -> Result<(), String> {
    Ok(())
}

/// Flags like "restricted" would stand in the way of the exchange, so the new file gets them afterwards.
#[cfg(target_os = "macos")]
fn flags(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::macos::fs::MetadataExt as _;
    let of = |p: &Path| fs::symlink_metadata(p).map(|m| m.st_flags()).map_err(fe);
    let want = of(from)?;
    if of(to)? == want {
        return Ok(());
    }
    let c = home::cstr(to.to_str().unwrap_or_default()).map_err(fe)?;
    // SAFETY: a NUL terminated path
    match unsafe { libc::chflags(c.as_ptr(), want) } {
        0 => Ok(()),
        _ => Err(format!("{}: {}", to.display(), io::Error::last_os_error())),
    }
}
#[cfg(not(target_os = "macos"))]
fn flags(_: &Path, _: &Path) -> Result<(), String> {
    Ok(())
}

impl System<'_> {
    /// Where the files of `version` are laid ready, as they lie on the volume.
    pub fn prepared(&self, version: &str) -> PathBuf {
        self.paths.whole_system().join(version).join("files")
    }
    fn homes(&self, version: &str) -> PathBuf {
        self.paths.whole_system().join(version).join("keychains")
    }
    fn journal(&self) -> Result<Option<Journal>, String> {
        match fs::read(self.paths.whole_system().join("journal.json")) {
            Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("the journal of the system update: {e}")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(fe(e)),
        }
    }
    fn save(&self, j: &Journal) -> Result<(), String> {
        (self.before_write)();
        let dir = self.paths.whole_system();
        write_atomic(&dir.join("journal.json"), &serde_json::to_vec(j).map_err(fe)?, 0o600).map_err(fe)?;
        sync_dir(&dir)
    }
    pub fn stage(&self) -> Result<Option<(String, Stage)>, String> {
        Ok(self.journal()?.map(|j| (j.version, j.stage)))
    }

    /// No file is on its way: nothing was begun, or all are on one side. A journal nobody can read says nothing of the kind.
    pub fn at_rest(&self) -> bool {
        self.stage().is_ok_and(|s| !matches!(s, Some((_, Stage::Exchanging | Stage::GoingBack))))
    }

    /// Whether the update in the journal was begun since this start.
    pub fn begun_here(&self) -> Result<bool, String> {
        Ok(!self.session.is_empty() && self.journal()?.is_some_and(|j| j.begun_in == self.session))
    }

    /// Whether this start's kexts can be another version's than the ones on the boot partition.
    pub(crate) fn touched_here(&self) -> Result<bool, String> {
        Ok(!self.session.is_empty() && self.journal()?.is_some_and(|j| j.begun_in == self.session || j.back_in == self.session))
    }

    /// The last look before the exchange, while nothing has changed yet: every prepared file has the hash the signed
    /// list names, every file on the Mac is one the list knows. The first that isn't stops the update by name.
    pub fn ready(&self, parts: &Parts) -> Result<(), String> {
        self.ready_saying(parts, &|_| ())
    }

    /// Why this Mac can't get Installer Progress's service ([`progress`]). anathema-core has left out the same (prepare.rs); had
    /// it found another state, a file is missing here and nothing is changed.
    fn progress_left_out(&self, parts: &Parts) -> Option<String> {
        let one = |p: &str| parts.files.iter().find(|f| f.path == p);
        let (new, off) = (one(progress::JOB)?.new.as_ref()?, one(progress::OFF).map_or(&[][..], |f| &f.old));
        progress::find(&self.paths.system("/"), off, new).err()
    }

    /// What is on the Mac where the update has `p`, if the list knows it; only looks. None: something of ours that is gone already.
    fn found(&self, p: &Part, root: &Path) -> Result<Option<Found>, String> {
        let at = self.paths.system(&p.path);
        let why = |w: &str| format!("{}: {w}", p.path);
        // a folder on the way that is a link would lead somewhere the list does not name
        let folder = at.parent().unwrap();
        if fs::canonicalize(folder).ok() != Some(root.join(p.path[1..].rsplit_once('/').map_or("", |x| x.0))) {
            return Err(why("its folder is not where it should be"));
        }
        let mut old = plain(&at)?;
        let (mut here, mut was) = (at.clone(), None);
        if let Some(w) = &p.was {
            here = self.paths.system(w);
            if fs::canonicalize(here.parent().unwrap()).ok() != Some(root.join(&OLD_JOBS[1..OLD_JOBS.len() - 1])) {
                return Err(why("the folder it was in is not where it should be"));
            }
            match (plain(&here)?, &old) {
                (Some(_), Some(_)) => return Err(why("there twice, in the old place too")),
                // in the new place already
                (None, _) => here = at.clone(),
                (m, None) => (old, was) = (m, Some(w.clone())),
            }
        }
        // the helper has written some of our own files before the update did (battery.rs, helpers.rs): the very file
        // that comes is as good as an old one, and what should go may be gone
        let known = |h: &String| p.old.contains(h) || p.new.as_ref() == Some(h);
        match &old {
            None if !p.old.is_empty() && p.new.is_none() && (our_leftover(&p.path) || p.path == progress::OFF) => {
                return Ok(None);
            }
            None if !p.old.is_empty() => return Err(why("not on this Mac")),
            Some(m) if m.nlink() != 1 => return Err(why("the same file has another name too")),
            Some(_) if !known(&sha256(File::open(&here).map_err(fe)?).map_err(fe)?) => {
                return Err(why(if p.old.is_empty() { "there already" } else { "not the file of a released version" }));
            }
            _ => {}
        }
        Ok(Some(Found { old, here, was }))
    }

    /// The part of [`System::ready_saying`] that needs nothing prepared: every file on the Mac is one the list knows. It
    /// changes nothing, so an update this Mac can't take is refused before an hour of work, and looked at again at the end.
    pub(crate) fn old_files_fit(&self, parts: &Parts) -> Result<(), String> {
        let root = fs::canonicalize(self.paths.system("/")).map_err(fe)?;
        let left_out = self.progress_left_out(parts);
        for p in &parts.files {
            // a file that only comes, into a folder that only comes
            let missing = p.old.is_empty() && self.paths.system(&p.path).parent().is_some_and(|f| fs::symlink_metadata(f).is_err());
            if missing || left_out.is_some() && progress::TOGETHER.contains(&p.path.as_str()) {
                continue;
            }
            self.found(p, &root)?;
        }
        Ok(())
    }

    /// `say`: how much is done, 0 to 1. It reads all of both systems, which takes minutes.
    pub fn ready_saying(&self, parts: &Parts, say: &dyn Fn(f64)) -> Result<(), String> {
        if let Some(j) = self.journal()?.filter(|j| !matches!(j.stage, Stage::Ready | Stage::Confirmed | Stage::Old)) {
            return Err(format!("the update to {} is not finished", j.version));
        }
        let dir = self.prepared(&parts.version);
        let root = fs::canonicalize(self.paths.system("/")).map_err(fe)?;
        for d in folders(parts.files.iter().filter(|p| p.new.is_some()).map(|p| p.path.as_str())) {
            let (name, d) = (d, self.paths.system(d));
            if fs::symlink_metadata(&d).is_err() {
                // the same as for a file: a link on the way would lead somewhere else
                if fs::canonicalize(d.parent().unwrap()).ok() != Some(root.join(name[1..].rsplit_once('/').unwrap().0)) {
                    return Err(format!("{name}: its folder is not where it should be"));
                }
                (self.before_write)();
                fs::create_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
                fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).map_err(fe)?;
            }
        }
        let left_out = self.progress_left_out(parts);
        if let Some(why) = &left_out {
            self.note(&parts.version, &format!("Migration Assistant's part is left out: {why}"));
        }
        let mut files = Vec::new();
        for (i, p) in parts.files.iter().enumerate() {
            say(i as f64 / parts.files.len() as f64);
            if left_out.is_some() && progress::TOGETHER.contains(&p.path.as_str()) {
                continue;
            }
            let new = dir.join(&p.path[1..]);
            let why = |w: &str| format!("{}: {w}", p.path);
            let Some(Found { old, here, was }) = self.found(p, &root)? else {
                if plain(&new)?.is_some() {
                    return Err(why("prepared, but it should go away"));
                }
                continue;
            };
            let laid = plain(&new)?;
            if let Some(want) = &p.new {
                let f = laid.as_ref().ok_or_else(|| why("not prepared")).and_then(|_| File::open(&new).map_err(fe))?;
                if sha256(&f).map_err(fe)? != *want {
                    return Err(why("could not be prepared correctly"));
                }
                (self.before_write)();
                if let Some(o) = &old {
                    attributes(&here, &new)?;
                    chown(&new, Some(o.uid()), Some(o.gid())).map_err(fe)?;
                    fs::set_permissions(&new, o.permissions()).map_err(fe)?;
                } else {
                    // launchd takes nothing from a file that is somebody else's
                    // SAFETY: no arguments
                    let me = unsafe { libc::geteuid() };
                    chown(&new, Some(me), (me == 0).then_some(0)).map_err(fe)?;
                    fs::set_permissions(&new, fs::Permissions::from_mode(p.mode)).map_err(fe)?;
                }
                f.sync_all().map_err(fe)?;
            } else if laid.is_some() {
                return Err(why("prepared, but it should go away"));
            } else {
                private_dir(new.parent().unwrap()).map_err(fe)?;
            }
            files.push(Entry { path: p.path.clone(), was, old: old.map_or(0, |m| m.ino()), new: laid.map_or(0, |m| m.ino()) });
        }
        let settings = settings::plan(&parts.settings, &|p| self.paths.system(p), &|w| self.note(&parts.version, &w));
        let [launcher, bt_sound] = [0, 1].map(|i| {
            self.is_aside(&ASIDE[i], parts.aside()[i], &parts.version, &root).unwrap_or_else(|e| {
                self.note(&parts.version, &format!("{} stays as it is, {}: {e}", ASIDE[i].name(), ASIDE[i].without));
                0
            })
        });
        self.save(&Journal { version: parts.version.clone(), stage: Stage::Ready, begun_in: String::new(), back_in: String::new(), moved_in: String::new(), files, homes: Vec::new(), old_items: false, settings, look_again: false, boxes: Boxes::Same, met: Vec::new(), launcher, bt_sound, firmware: Added::default() })
    }

    /// Before the first change to the boot partition: the login keychains are copied, and from now on the next start
    /// brings the system files to the side the boot files are on, whatever happens until then. `old_items`: the version
    /// that goes knows its programs by their hash alone, and its apps don't live in containers.
    pub fn begin(&self, old_items: bool) -> Result<(), String> {
        let mut j = self.journal()?.filter(|j| j.stage == Stage::Ready).ok_or("no update is ready")?;
        j.homes = self.keep_keychains(&j.version)?;
        j.old_items = old_items;
        j.boxes = if old_items { Boxes::Waiting } else { Boxes::Same };
        j.begun_in = self.session.clone();
        j.look_again = !j.settings.is_empty();
        j.stage = Stage::Exchanging;
        self.save(&j)
    }

    /// The new files take their places, after [`System::begin`]. Goes on after a power cut; when it can't, everything
    /// goes back.
    pub fn exchange(&self) -> Result<(), String> {
        let mut j = self.journal()?.ok_or("no update is ready")?;
        if j.stage != Stage::Exchanging {
            return Err("no update is ready".into());
        }
        // the start that does this can be days after the click: an undo must not lose what was saved in between
        let renewed = match self.untouched() {
            Ok(true) => self.keep_keychains(&j.version).and_then(|h| {
                j.homes = h;
                self.save(&j)
            }),
            Ok(false) => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(e) = renewed.and_then(|()| self.move_all(&j, true)) {
            log_line(&self.paths, &format!("system update {}: {e}, going back", j.version));
            j.back_in = self.session.clone();
            self.go_back(&mut j)?;
            return Err(e);
        }
        self.already_asked();
        // after .skipbuddy, or who has an account would be asked like a new one
        self.turn_aside(&j, true);
        let brought = j.files.iter().any(|f| f.path == PACK && f.new != 0);
        let mut added = std::mem::take(&mut j.firmware);
        let said = self.add_firmware(brought, &mut added, &|a| self.save(&Journal { firmware: a.clone(), ..j.clone() }));
        self.note(&j.version, &said);
        j.firmware = added;
        j.stage = Stage::New;
        j.moved_in = self.session.clone();
        self.save(&j)
    }

    /// Versions before 0.2.0 kept macOS's Setup Assistant away from everybody; from then on a new account gets it, as on a Mac.
    /// Whoever has logged in before is no new account: .skipbuddy in the home is Apple's own way to leave one out. The person
    /// can write there, so it is only ever made new, never through a link. Without it they are asked once, no reason to go back.
    fn already_asked(&self) {
        let Ok(users) = File::open(self.paths.users()) else { return };
        let device = users.metadata().map(|m| m.dev()).ok();
        for e in fs::read_dir(self.paths.users()).into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let Some(home) = home::cstr(&name).ok().and_then(|n| home::open_at(&users, &n, home::dir_flags(), 0).ok()) else { continue };
            let Ok(m) = home.metadata() else { continue };
            // the first login makes the login keychain
            let logged_in = || self.keychain_dir(&name, Some(m.uid())).is_some_and(|(d, uid)| matches!(Self::read_own(&d, KEYCHAIN, uid), Ok(Some(_))));
            if name.eq_ignore_ascii_case("Shared") || m.uid() < self.first_uid || Some(m.dev()) != device || !logged_in() {
                continue;
            }
            (self.before_write)();
            let made = home::open_at(&home, c".skipbuddy", libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o600)
                .and_then(|f| std::os::unix::fs::fchown(&f, Some(m.uid()), Some(m.gid())));
            match made {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => log_line(&self.paths, &format!("Setup Assistant may ask {name} once: {e}")),
                _ => {}
            }
        }
    }

    pub fn confirm(&self) -> Result<(), String> {
        match self.journal()? {
            Some(j) if j.stage == Stage::New => self.save(&Journal { stage: Stage::Confirmed, ..j }),
            _ => Ok(()),
        }
    }

    /// LaunchServices reads an app once and looks again when macOS has another build number, which our updates don't
    /// change: an app whose program came with the update stays one without a program, and what asks for it (the menu bar)
    /// gets error -10814. It keeps its list per person and only answers one who is logged in.
    pub fn meet_apps(&self) -> Result<(), String> {
        let Some(mut j) = self.journal()? else { return Ok(()) };
        if !matches!(j.stage, Stage::New | Stage::Confirmed) || j.begun_in == self.session {
            return Ok(());
        }
        let apps: Vec<PathBuf> = j.files.iter().filter(|f| f.old == 0 && f.new != 0).filter_map(|f| self.app_of(&f.path)).collect();
        if apps.is_empty() {
            return Ok(());
        }
        let Some(uid) = (self.apps.meet)(&j.met, &apps)? else { return Ok(()) };
        j.met.push(uid);
        self.save(&j)?;
        self.note(&j.version, &format!("{} new apps made known to user {uid}", apps.len()));
        Ok(())
    }

    /// The app whose main program this is.
    fn app_of(&self, program: &str) -> Option<PathBuf> {
        let (app, name) = program.split_once(".app/Contents/MacOS/")?;
        let app = self.paths.root().join(format!("{}.app", app.trim_start_matches('/')));
        let info = plist::Value::from_file(app.join("Contents/Info.plist")).ok()?;
        (info.as_dictionary()?.get("CFBundleExecutable")?.as_string()? == name).then_some(app)
    }

    /// The person wants the earlier version back. The keychains follow at the next start, before anybody logs in.
    /// Goes on with one that was cut short.
    pub fn undo(&self) -> Result<(), String> {
        let there = |j: &Journal| !matches!(j.stage, Stage::Ready | Stage::Old);
        let mut j = self.journal()?.filter(there).ok_or("there is nothing to undo")?;
        j.back_in = self.session.clone();
        self.go_back(&mut j)
    }

    /// At every start: finishes what a power cut left, and follows the loader when it went back.
    pub fn settle(&self, boot: BootFiles) -> Result<Settled, String> {
        let Some(mut j) = self.journal()? else { return Ok(Settled::Nothing) };
        let done = match (j.stage, boot) {
            (Stage::Exchanging, BootFiles::New) => {
                // also when it had to go back: files under running programs have changed either way
                if let Err(e) = self.exchange() {
                    log_line(&self.paths, &format!("system update {}: {e}", j.version));
                }
                Settled::Restart
            }
            (Stage::New, BootFiles::New) if !self.session.is_empty() && j.moved_in == self.session => Settled::Restart,
            (Stage::GoingBack, _) | (Stage::Exchanging | Stage::New | Stage::Confirmed, BootFiles::Old) => {
                // what runs now may still store the keychains the new way, so they too wait for the next start
                j.back_in = self.session.clone();
                self.go_back(&mut j)?;
                Settled::Restart
            }
            _ => Settled::Nothing,
        };
        if j.stage == Stage::Old && j.back_in != self.session && j.homes.iter().any(|h| !h.done) {
            self.keychains_back(&mut j)?;
        }
        if done == Settled::Nothing && j.begun_in != self.session {
            match (j.stage, j.boxes) {
                (Stage::New | Stage::Confirmed, Boxes::Waiting) if (self.apps.boxed)() => {
                    self.boxes_in(&j.version, true);
                    j.boxes = Boxes::In;
                    self.save(&j)?;
                }
                (Stage::Old, Boxes::In) if j.back_in != self.session => {
                    if self.boxes_out(&j.version) {
                        j.boxes = Boxes::Same;
                        self.save(&j)?;
                    }
                }
                _ => {}
            }
        }
        let resting = matches!((j.stage, &j.begun_in, &j.back_in), (Stage::New, at, _) | (Stage::Old, _, at) if *at != self.session);
        if j.look_again && done == Settled::Nothing && resting {
            // a service of the version that ran then has written its file back since
            match self.turn_settings(&j, j.stage == Stage::New) {
                Ok(0) => {}
                Ok(n) => self.note(&j.version, &format!("{n} settings made again")),
                Err(e) => self.note(&j.version, &e),
            }
            j.look_again = false;
            self.save(&j)?;
        }
        if j.stage == Stage::New && done == Settled::Nothing && j.old_items && j.begun_in != self.session {
            for h in &j.homes {
                (self.before_write)();
                (self.forget_items)(h.uid, &self.paths.users().join(&h.name).join("Library/Keychains/login.keychain-db"));
            }
            j.old_items = false;
            self.save(&j)?;
            log_line(&self.paths, &format!("system update {}: old programs' own keychain items taken out of {} keychains", j.version, j.homes.len()));
        }
        Ok(done)
    }

    /// At every start, after [`System::settle`]: data that came later (a home of a version without containers, restored or
    /// copied to this one), and what could not be copied the first time.
    pub fn boxes_again(&self) -> Result<(), String> {
        let j = self.journal()?;
        if (self.apps.boxed)() && !j.as_ref().is_some_and(|j| j.boxes == Boxes::Waiting || matches!(j.stage, Stage::Exchanging | Stage::GoingBack)) {
            self.boxes_in(&j.map_or("restored".into(), |j| j.version), false);
        }
        Ok(())
    }

    /// `f` for the home of every person: the folder, its owner's boxed apps, the owner.
    fn each_home(&self, version: &str, f: &dyn Fn(&Mover, &[App], u32)) {
        let Ok(users) = File::open(self.paths.users()) else { return };
        for e in fs::read_dir(self.paths.users()).into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let Some(home) = home::cstr(&name).ok().and_then(|n| home::open_at(&users, &n, home::dir_flags(), 0).ok()) else { continue };
            let Some(uid) = home.metadata().ok().map(|m| m.uid()).filter(|u| *u >= self.first_uid) else { continue };
            if name.eq_ignore_ascii_case("Shared") {
                continue;
            }
            let say = |w: String| log_line(&self.paths, &format!("app data of {name}: {w}"));
            let apps = boxes::apps(&(self.apps.folders)(&e.path()));
            f(&Mover { home, version: version.into(), before_write: self.before_write, running: self.apps.running, say: &say }, &apps, uid);
        }
    }

    /// For [`System::settle`] and for tests in macOS.
    pub fn boxes_in(&self, version: &str, first: bool) {
        self.each_home(version, &|m, apps, uid| {
            let at = self.paths.boxes(uid);
            let mut done: BTreeSet<String> = fs::read(&at).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            if let Err(e) = m.move_in(apps, first, &mut done, &|d| write_atomic(&at, &serde_json::to_vec(d)?, 0o600)) {
                (m.say)(format!("not looked through: {e}"));
            }
        });
    }

    pub fn boxes_out(&self, version: &str) -> bool {
        let whole = std::cell::Cell::new(true);
        self.each_home(version, &|m, apps, uid| match m.move_out(apps) {
            Ok(true) => {
                (self.before_write)();
                let _ = fs::remove_file(self.paths.boxes(uid));
            }
            Ok(false) => whole.set(false),
            Err(e) => {
                whole.set(false);
                (m.say)(format!("not brought back: {e}"));
            }
        });
        whole.get()
    }

    fn go_back(&self, j: &mut Journal) -> Result<(), String> {
        let never_ran = j.stage == Stage::Exchanging && self.untouched().unwrap_or(false) || !self.session.is_empty() && j.begun_in == self.session;
        j.stage = Stage::GoingBack;
        j.look_again = !j.settings.is_empty();
        if never_ran {
            // the new system never ran: the keychains are as the old one left them, with what was saved since the copy
            j.homes.clear();
            j.boxes = Boxes::Same;
        }
        self.save(j)?;
        self.turn_aside(j, false);
        self.move_all(j, false)?;
        self.firmware_back(&j.firmware);
        // one with something of the person's in it stays
        for d in folders(j.files.iter().filter(|f| f.old == 0).map(|f| f.path.as_str())).rev() {
            let _ = fs::remove_dir(self.paths.system(d));
        }
        if j.files.iter().any(|f| f.path == NAME_AND_PASSWORD && f.old == 0) {
            // switched on since the update, it would lock everybody out
            (self.login_list)();
        }
        if !never_ran {
            match crate::sleep_switch::take_back(self.paths.root(), self.before_write, self.pmset) {
                Ok(false) => {}
                Ok(true) => self.note(&j.version, "sleep is switched on again"),
                // no reason to stop half way
                Err(e) => self.note(&j.version, &format!("sleep stays switched off: {e}")),
            }
        }
        j.stage = Stage::Old;
        self.save(j)
    }

    /// The inode number of the folder that will come from `a.off`, 0 when there is nothing to do.
    fn is_aside(&self, a: &Aside, list: Inside, version: &str, root: &Path) -> Result<u64, String> {
        if list.files.is_empty() {
            return Ok(0);
        }
        let (off, on) = (self.paths.system(a.off), self.paths.system(a.on));
        if fs::symlink_metadata(&on).is_ok() {
            // the person or an update before has brought it back; what is beside it is nobody's business
            return Ok(0);
        }
        for (at, place) in [(&off, a.off), (&on, a.on)] {
            // a link on the way would lead somewhere else
            if fs::canonicalize(at.parent().unwrap()).ok() != Some(root.join(place[1..].rsplit_once('/').unwrap().0)) {
                return Err(format!("{place}: its folder is not where it should be"));
            }
        }
        let uid = fs::metadata(on.parent().unwrap()).map_err(fe)?.uid();
        match folder_ino(&off) {
            0 => Err("it is in neither place".into()),
            n => {
                // 0.1.3's disks have such a file: version.plist, whose bytes other bundles have too
                for at in known_files(&off, list, uid)? {
                    (self.before_write)();
                    own_file(&at, &self.prepared(version).with_extension("own"), &self.before_write)?;
                }
                holds_exactly(&off, list, uid).map(|()| n)
            }
        }
    }

    /// One rename each, so a power cut leaves it in one of the two places, and the next start does it again or not. No
    /// reason to stop an update or the way back: without them only what [`Aside::without`] says is missing.
    fn turn_aside(&self, j: &Journal, forward: bool) {
        for (a, ino) in ASIDE.iter().zip([j.launcher, j.bt_sound]) {
            let (off, on) = (self.paths.system(a.off), self.paths.system(a.on));
            let (from, to) = if forward { (off, on) } else { (on, off) };
            if ino == 0 || folder_ino(&from) != ino {
                continue;
            }
            if fs::symlink_metadata(&to).is_ok() {
                self.note(&j.version, &format!("{} is in both places and stays as it is", a.name()));
                continue;
            }
            (self.before_write)();
            let moved = fs::rename(&from, &to).map_err(fe).and_then(|()| sync_dir(to.parent().unwrap())).and_then(|()| sync_dir(from.parent().unwrap()));
            if let Err(e) = moved {
                self.note(&j.version, &format!("{}: {e}", a.name()));
            }
        }
    }

    fn note(&self, version: &str, what: &str) {
        log_line(&self.paths, &format!("system update {version}: {what}"));
    }

    fn turn_settings(&self, j: &Journal, forward: bool) -> Result<usize, String> {
        settings::turn(&j.settings, forward, &|p| self.paths.system(p), self.before_write, &|w| self.note(&j.version, &w))
    }

    /// Every file is still on the old side.
    pub fn untouched(&self) -> Result<bool, String> {
        let Some(j) = self.journal()? else { return Ok(true) };
        for f in &j.files {
            if self.at(&j, f)? != At::Old {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn at(&self, j: &Journal, f: &Entry) -> Result<At, String> {
        let now = (ino(&self.paths.system(&f.path))?, ino(&self.prepared(&j.version).join(&f.path[1..]))?);
        let Some(was) = &f.was else {
            return Ok(if now == (f.old, f.new) { At::Old } else if now == (f.new, f.old) { At::New } else { At::Lost });
        };
        Ok(match (ino(&self.paths.system(was))?, now) {
            (o, (0, n)) if (o, n) == (f.old, f.new) => At::Old,
            (0, n) if n == (f.old, f.new) => At::Between,
            (0, n) if n == (f.new, f.old) => At::New,
            _ => At::Lost,
        })
    }

    /// This start will move files: known from the journal alone, before anything else is looked at.
    pub fn will_move(&self) -> bool {
        self.journal().ok().flatten().is_some_and(|j| match j.stage {
            Stage::Exchanging => j.begun_in != self.session,
            Stage::GoingBack => j.back_in != self.session,
            _ => false,
        })
    }
    fn move_all(&self, j: &Journal, forward: bool) -> Result<(), String> {
        let dir = self.prepared(&j.version);
        let mut moved = 0;
        for f in &j.files {
            let (at, by) = (self.paths.system(&f.path), dir.join(&f.path[1..]));
            let now = self.at(j, f)?;
            let (from, to) = if forward { (At::Old, At::New) } else { (At::New, At::Old) };
            let mv = |a: &Path, b: &Path| fs::rename(a, b).map_err(|e| format!("{}: {e}", f.path));
            if let (Some(was), true) = (&f.was, now == from || now == At::Between) {
                // two steps, each a single rename: the job is in one of the two folders at any time, never in both or none,
                // and one of them starts this helper
                let was = self.paths.system(was);
                if now == At::Old {
                    (self.before_write)();
                    mv(&was, &at)?;
                }
                if now != At::Between || forward {
                    (self.before_write)();
                    swap(&by, &at)?;
                }
                if !forward {
                    (self.before_write)();
                    mv(&at, &was)?;
                }
                moved += 1;
            } else if now == from {
                (self.before_write)();
                match (f.old, f.new) {
                    (0, _) if forward => mv(&by, &at)?,
                    (0, _) => mv(&at, &by)?,
                    (_, 0) if forward => mv(&at, &by)?,
                    (_, 0) => mv(&by, &at)?,
                    _ => swap(&by, &at)?,
                }
                moved += 1;
            } else if now != to {
                if forward {
                    return Err(format!("{} was changed by something else", f.path));
                }
                // not ours any more: what is there stays
                log_line(&self.paths, &format!("{} was changed by something else and stays as it is", f.path));
                continue;
            }
            if f.old != 0 && f.new != 0 {
                let old_place = f.was.as_ref().filter(|_| !forward).map(|w| self.paths.system(w));
                flags(&by, old_place.as_deref().unwrap_or(&at))?;
            }
        }
        let set = self.turn_settings(j, forward)?;
        self.note(&j.version, &format!("{moved} of {} files changed places, {set} of {} settings, {}", j.files.len(), j.settings.len(), if forward { "forward" } else { "back" }));
        // one for the whole volume: a thousand single ones take minutes, and no order among the exchanges is needed
        #[cfg(target_os = "linux")]
        // SAFETY: an open folder
        unsafe { libc::syncfs(File::open(self.paths.system("/")).map_err(fe)?.as_raw_fd()) };
        #[cfg(not(target_os = "linux"))]
        // SAFETY: no arguments
        unsafe { libc::sync() };
        Ok(())
    }

    /// Each account's folder of keychains, opened name by name without following links: the person can write there.
    fn keychain_dir(&self, name: &str, uid: Option<u32>) -> Option<(File, u32)> {
        let users = File::open(self.paths.users()).ok()?;
        let home = home::open_at(&users, &home::cstr(name).ok()?, home::dir_flags(), 0).ok()?;
        let owner = home.metadata().ok()?.uid();
        if owner < self.first_uid || uid.is_some_and(|u| u != owner) {
            return None;
        }
        Some((home::walk(&home, "Library/Keychains").ok()?, owner))
    }

    fn read_own(dir: &File, name: &CStr, uid: u32) -> Result<Option<(Vec<u8>, u32)>, String> {
        let f = match home::open_at(dir, name, libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC, 0) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("a login keychain can't be read: {e}")),
        };
        let m = f.metadata().map_err(fe)?;
        // a second name of somebody else's file must not end up in this person's folder
        if !m.is_file() || m.uid() != uid || m.nlink() != 1 || m.len() > KEYCHAIN_MAX {
            return Err("a login keychain is not a plain file of its owner".into());
        }
        let mut b = Vec::new();
        f.take(KEYCHAIN_MAX).read_to_end(&mut b).map_err(fe)?;
        Ok(Some((b, m.mode() & 0o777)))
    }

    fn keep_keychains(&self, version: &str) -> Result<Vec<Home>, String> {
        let dir = self.homes(version);
        private_dir(&dir).map_err(fe)?;
        let mut out = Vec::new();
        for e in fs::read_dir(self.paths.users()).map_err(fe)? {
            let Ok(name) = e.map_err(fe)?.file_name().into_string() else { continue };
            let Some((d, uid)) = self.keychain_dir(&name, None) else { continue };
            let Some((data, mode)) = Self::read_own(&d, KEYCHAIN, uid).map_err(|e| format!("{name}: {e}"))? else { continue };
            (self.before_write)();
            write_atomic(&dir.join(uid.to_string()), &data, 0o600).map_err(fe)?;
            out.push(Home { name, uid, sha256: sha256(&data[..]).map_err(fe)?, mode, done: false });
        }
        sync_dir(&dir)?;
        Ok(out)
    }

    fn keychains_back(&self, j: &mut Journal) -> Result<(), String> {
        for i in 0..j.homes.len() {
            let h = j.homes[i].clone();
            if h.done {
                continue;
            }
            match self.keychain_back(&j.version, &h) {
                Ok(()) => {
                    j.homes[i].done = true;
                    self.save(j)?;
                }
                // one account must not keep the others from theirs; tried again at the next start
                Err(e) => log_line(&self.paths, &format!("login keychain of {}: {e}", h.name)),
            }
        }
        Ok(())
    }

    fn keychain_back(&self, version: &str, h: &Home) -> Result<(), String> {
        let (dir, _) = self.keychain_dir(&h.name, Some(h.uid)).ok_or("its folder is gone")?;
        let sha = |n: &CStr| Self::read_own(&dir, n, h.uid)?.map(|x| sha256(&x.0[..]).map_err(fe)).transpose();
        if sha(KEYCHAIN_SWAP)?.is_none() {
            if sha(KEYCHAIN)?.as_ref() == Some(&h.sha256) {
                return Ok(());
            }
            let data = fs::read(self.homes(version).join(h.uid.to_string())).map_err(fe)?;
            if sha256(&data[..]).map_err(fe)? != h.sha256 {
                return Err("the copy is damaged".into());
            }
            (self.before_write)();
            // SAFETY: an open folder and a NUL terminated name
            unsafe { libc::unlinkat(dir.as_raw_fd(), KEYCHAIN_PART.as_ptr(), 0) };
            let how = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            let mut f = home::open_at(&dir, KEYCHAIN_PART, how, 0o600).map_err(fe)?;
            f.write_all(&data).map_err(fe)?;
            f.set_permissions(fs::Permissions::from_mode(h.mode)).map_err(fe)?;
            std::os::unix::fs::fchown(&f, Some(h.uid), None).map_err(fe)?;
            f.sync_all().map_err(fe)?;
            (self.before_write)();
            rename_at(&dir, KEYCHAIN_PART, KEYCHAIN_SWAP).map_err(fe)?;
        }
        // whole now: either still the copy, or, after a cut, already the newer one
        if sha(KEYCHAIN_SWAP)?.as_ref() == Some(&h.sha256) {
            (self.before_write)();
            match swap_at(&dir, KEYCHAIN_SWAP, KEYCHAIN) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    rename_at(&dir, KEYCHAIN_SWAP, KEYCHAIN).map_err(fe)?;
                    return dir.sync_all().map_err(fe);
                }
                r => r.map_err(fe)?,
            }
            dir.sync_all().map_err(fe)?;
        }
        let free = (1..100).map(|n| if n == 1 { format!("login-from-{version}.keychain-db") } else { format!("login-from-{version}-{n}.keychain-db") });
        for name in free {
            let c = home::cstr(&name).map_err(fe)?;
            if Self::read_own(&dir, &c, h.uid).is_ok_and(|x| x.is_none()) {
                (self.before_write)();
                rename_at(&dir, KEYCHAIN_SWAP, &c).map_err(fe)?;
                return dir.sync_all().map_err(fe);
            }
        }
        Err("too many earlier copies".into())
    }
}
