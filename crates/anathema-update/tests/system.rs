//! The exchange of system files, with the power cut before every single change and with any part of the exchanges lost:
//! the next start must end on one whole version, the person's login keychain must be one that version can open, and
//! nothing the person saved may be gone.
#![cfg(unix)]
use anathema_update::firmware::CardSide;
use anathema_rootapply::progress;
use anathema_update::settings::Setting;
use anathema_update::state::Paths;
use serde_json::json;
use anathema_update::system::{AppSide, BootFiles, BT_SOUND, BT_SOUND_OFF, LAUNCHER, LAUNCHER_OFF, Part, Parts, Settled, Stage, System, NO_BOXES};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

const N: usize = 12;
/// settings the update brings: into a file others write in, one of them instead of what the version before had, and into two new files
const PREFS: [&str; 3] = ["Library/Preferences/com.example.plist", "private/var/root/Library/Preferences/com.example.das.plist", "Library/Preferences/FeatureFlags/Domain/Example.plist"];
const KC: &str = "Users/ada/Library/Keychains/login.keychain-db";

/// our own jobs, which the update moves from the one folder to the other, and a person's own beside them
const JOBS: [&str; 2] = ["com.anathema.bootfix", "net.summyt.anathema.updater"];
const THEIRS: &str = "Library/LaunchDaemons/org.example.theirs.plist";
fn job(dir: &str, label: &str) -> String {
    format!("{dir}LaunchDaemons/{label}.plist")
}
const OLD_DIR: &str = "Library/";
const NEW_DIR: &str = "System/Library/";
/// the helper wrote it before the update did, the very file the update brings
const WRITTEN: &str = "System/Library/LaunchDaemons/net.summyt.anathema.battery-empty.plist";

/// Installer Progress, switched off in the version before; what an update makes of it
const APPLES: &str = "<plist version=\"1.0\"><dict><key>Label</key><string>ip</string><key>RunAtLoad</key><true/></dict></plist>";
fn service() -> Vec<u8> {
    progress::on_demand(APPLES.as_bytes()).unwrap().unwrap()
}

const PARTS: &str = "Library/Anathema/Drivers/parts/parts.tgz";
const FIRMWARE: &str = "Library/Anathema/Firmware/macos.firmware";
/// small pictures of the wallpapers, in a folder of Apple's that no version before 0.2.0 has
const PICTURES: &str = "System/Library/Desktop Pictures/.thumbnails";
const PICTURE: [&str; 2] = ["Big Sur Road.heic", "Hello Blue.heic"];

fn sha(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

struct Mac {
    dir: tempfile::TempDir,
    parts: Parts,
    /// the update leaves Installer Progress alone here
    no_progress: bool,
    /// this test puts the plugin for new accounts where it wants
    /// the one of [`PLACES`] a test looks at by itself
    stays: Option<usize>,
    /// its PCI cards
    pci: Vec<(u16, u16)>,
    usb: Vec<(u16, u16)>,
    free: Option<u64>,
}

fn settings() -> Vec<Setting> {
    let s = |i: usize, key: &str, old: serde_json::Value, new, mode| Setting { file: format!("/{}", PREFS[i]), key: key.into(), old: serde_json::from_value(old).unwrap(), new, mode };
    vec![
        s(0, "check", json!([true, "yes"]), Some(json!(false)), 0o644),
        s(0, "more", json!([null]), Some(json!(7)), 0o644),
        s(0, "gone", json!([[1, "a"]]), None, 0o644),
        s(1, "plugged", json!([null]), Some(json!(0.0)), 0o600),
        s(2, "One", json!([null]), Some(json!({"Enabled": false})), 0o644),
        s(2, "Two", json!([null]), Some(json!({"Enabled": false})), 0o644),
    ]
}
fn before_prefs() -> plist::Value {
    let list = plist::Value::Array(vec![1.into(), "a".into()]);
    plist::Value::Dictionary([("check", true.into()), ("gone", list), ("mine", plist::Date::from(std::time::SystemTime::UNIX_EPOCH).into())].into_iter().map(|(k, v): (_, plist::Value)| (k.to_string(), v)).collect())
}

/// The two bundles 0.1.3 has put aside, macOS's plugin for new accounts and Core Audio's for Bluetooth, laid out as they are
/// on its disks: the first four files are in both, the last is only in Bluetooth's.
const PLUGIN: [(&str, &str); 5] = [("Contents/Info.plist", "info"), ("Contents/MacOS/plugin", "program"), ("Contents/_CodeSignature/CodeResources", "seal"),
    ("Contents/version.plist", "version"), ("Contents/Resources/SpatialAudio.loctable", "words")];
/// Bluetooth's languages, each an empty folder in Contents/Resources
const LANGUAGES: [&str; 43] = ["ar", "ca", "cs", "da", "de", "el", "en", "en_AU", "en_CA", "en_GB", "en_PH", "es", "es_419", "es_US", "fi", "fr", "fr_CA", "he", "hi", "hr", "hu", "id", "it", "ja",
    "ko", "ms", "nl", "no", "pl", "pt_BR", "pt_PT", "ro", "ru", "sk", "sl", "sv", "th", "tr", "uk", "vi", "zh_CN", "zh_HK", "zh_TW"];
/// where it was, where it belongs, its name in the list
const PLACES: [(&str, &str, &str); 2] = [(LAUNCHER_OFF, LAUNCHER, "launcher"), (BT_SOUND_OFF, BT_SOUND, "bt_sound")];
fn plugin_files(bluetooth: bool) -> &'static [(&'static str, &'static str)] {
    if bluetooth { &PLUGIN } else { &PLUGIN[..4] }
}
fn plugin_list(bluetooth: bool) -> std::collections::BTreeMap<String, String> {
    plugin_files(bluetooth).iter().map(|(p, t)| (p.to_string(), sha(t.as_bytes()))).collect()
}
fn plugin_empty(bluetooth: bool) -> std::collections::BTreeSet<String> {
    LANGUAGES.iter().filter(|_| bluetooth).map(|l| format!("Contents/Resources/{l}.lproj")).collect()
}
fn plugin_at(root: &Path, place: &str) {
    let bluetooth = [BT_SOUND, BT_SOUND_OFF].contains(&place);
    for d in plugin_empty(bluetooth) {
        fs::create_dir_all(root.join(&place[1..]).join(&d)).unwrap();
        fs::set_permissions(root.join(&place[1..]).join(d), fs::Permissions::from_mode(0o755)).unwrap();
    }
    for &(p, t) in plugin_files(bluetooth) {
        let at = root.join(&place[1..]).join(p);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, t).unwrap();
        fs::set_permissions(&at, fs::Permissions::from_mode(0o755)).unwrap();
    }
    for d in ["", "Contents", "Contents/MacOS", "Contents/_CodeSignature", "Contents/Resources"].into_iter().take(if bluetooth { 5 } else { 4 }) {
        fs::set_permissions(root.join(&place[1..]).join(d), fs::Permissions::from_mode(0o755)).unwrap();
    }
}

impl Mac {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // macOS's temp folder is behind a link
        let r = dir.path().canonicalize().unwrap();
        for d in ["private/var/root/Library/Preferences", "Library/Preferences/FeatureFlags/Domain", "usr/bin", "usr/libexec", "Library/Anathema", "System/Library/Desktop Pictures", "Users/ada/Library/Keychains", "Users/Shared"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        let v = "0.1.3";
        let laid = Paths::new(&r).whole_system().join(v).join("files");
        fs::create_dir_all(laid.join("usr/bin")).unwrap();
        fs::create_dir_all(laid.join("usr/libexec")).unwrap();
        for (p, text) in [(PARTS, "parts"), (FIRMWARE, "firmware")] {
            fs::create_dir_all(laid.join(p).parent().unwrap()).unwrap();
            fs::write(laid.join(p), text).unwrap();
        }
        let mut files = Vec::new();
        fs::create_dir_all(laid.join(PICTURES)).unwrap();
        for p in PICTURE {
            fs::write(laid.join(PICTURES).join(p), p).unwrap();
            files.push(Part { was: None, path: format!("/{PICTURES}/{p}"), old: vec![], new: Some(sha(p.as_bytes())), mode: 0o644, own: false });
        }
        for i in 0..N {
            let (o, n) = (format!("old {i}"), format!("new {i}"));
            fs::write(r.join(format!("usr/bin/p{i}")), &o).unwrap();
            fs::set_permissions(r.join(format!("usr/bin/p{i}")), fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(laid.join(format!("usr/bin/p{i}")), &n).unwrap();
            files.push(Part { was: None, path: format!("/usr/bin/p{i}"), old: vec![sha(b"older"), sha(o.as_bytes())], new: Some(sha(n.as_bytes())), mode: 0, own: false });
        }
        fs::write(laid.join("usr/libexec/added"), "new").unwrap();
        fs::write(r.join("usr/libexec/gone"), "old").unwrap();
        files.push(Part { was: None, path: "/usr/libexec/added".into(), old: vec![], new: Some(sha(b"new")), mode: 0o755, own: false });
        files.push(Part { was: None, path: format!("/{PARTS}"), old: vec![], new: Some(sha(b"parts")), mode: 0o644, own: false });
        files.push(Part { was: None, path: format!("/{FIRMWARE}"), old: vec![], new: Some(sha(b"firmware")), mode: 0o644, own: false });
        files.push(Part { was: None, path: "/usr/libexec/gone".into(), old: vec![sha(b"old")], new: None, mode: 0, own: false });
        for d in [r.join(job(OLD_DIR, "x")), r.join(job(NEW_DIR, "x")), laid.join(job(NEW_DIR, "x"))] {
            fs::create_dir_all(d.parent().unwrap()).unwrap();
        }
        for j in JOBS {
            let (o, n) = (format!("old {j}"), format!("new {j}"));
            fs::write(r.join(job(OLD_DIR, j)), &o).unwrap();
            fs::write(laid.join(job(NEW_DIR, j)), &n).unwrap();
            files.push(Part { was: Some(format!("/{}", job(OLD_DIR, j))), path: format!("/{}", job(NEW_DIR, j)), old: vec![sha(o.as_bytes())], new: Some(sha(n.as_bytes())), mode: 0, own: false });
        }
        for at in [&r, &laid] {
            fs::write(at.join(WRITTEN), "ours").unwrap();
        }
        files.push(Part { was: None, path: format!("/{WRITTEN}"), old: vec![], new: Some(sha(b"ours")), mode: 0o644, own: false });
        for (p, old, new) in [(progress::JOB, None, Some(service())), (progress::OFF, Some(APPLES), None), (progress::SCRIPT, Some("script old"), Some(b"script new".to_vec()))] {
            old.iter().for_each(|o| fs::write(r.join(&p[1..]), o).unwrap());
            new.iter().for_each(|n| fs::write(laid.join(&p[1..]), n).unwrap());
            files.push(Part { was: None, path: p.into(), old: old.iter().map(|o| sha(o.as_bytes())).collect(), new: new.map(|n| sha(&n)), mode: if old.is_none() { 0o644 } else { 0 }, own: false });
        }
        // the helper has taken it away already
        fs::create_dir_all(r.join("usr/local/sbin")).unwrap();
        files.push(Part { was: None, path: "/usr/local/sbin/anathema-bootfix".into(), old: vec![sha(b"script")], new: None, mode: 0, own: false });
        fs::write(r.join(THEIRS), "theirs").unwrap();
        for (off, on, _) in PLACES {
            fs::create_dir_all(r.join(&on[1..]).parent().unwrap()).unwrap();
            plugin_at(&r, off);
        }
        fs::write(r.join(KC), "kc old").unwrap();
        before_prefs().to_file_xml(r.join(PREFS[0])).unwrap();
        fs::set_permissions(r.join(PREFS[0]), fs::Permissions::from_mode(0o640)).unwrap();
        Mac { dir, parts: Parts { format: 1, version: v.into(), files, layer: None, boot: Default::default(), settings: settings(), launcher: plugin_list(false), bt_sound: plugin_list(true), launcher_empty: plugin_empty(false), bt_sound_empty: plugin_empty(true) }, no_progress: false, stays: None, pci: Vec::new(), usb: Vec::new(), free: None }
    }
    fn pref(&self, i: usize) -> Option<plist::Dictionary> {
        fs::read(self.root().join(PREFS[i])).ok().map(|b| plist::from_bytes(&b).unwrap())
    }
    /// a file of settings as macOS or the person writes it
    fn write_pref(&self, i: usize, keys: &[(&str, plist::Value)]) {
        plist::Value::Dictionary(keys.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()).to_file_binary(self.root().join(PREFS[i])).unwrap();
    }
    fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }
    /// Runs f; `cut`: the power goes before that change. Whether it ran to its end, and how many changes it made.
    fn run<T>(&self, session: &str, cut: Option<usize>, f: impl FnOnce(&System) -> T) -> (Option<T>, usize) {
        let before = self.job_places();
        let n = Cell::new(0);
        let step = || {
            if Some(n.get()) == cut {
                std::panic::resume_unwind(Box::new("cut"));
            }
            n.set(n.get() + 1);
        };
        let uid = fs::metadata(self.root()).unwrap().uid();
        let s = System { paths: Paths::new(self.root()), session: session.into(), first_uid: uid, before_write: &step, forget_items: &|u, k| {
            assert_eq!(u, uid);
            fs::write(k, fs::read_to_string(k).unwrap().replace("old", "old, less")).unwrap();
        }, login_list: &|| fs::write(self.root().join("login-list"), "").unwrap(), pmset: &|a| self.pmset(a), apps: AppSide { boxed: &|| self.version_now() == "new", ..NO_BOXES }, cards: CardSide { pci: &|| self.pci.clone(), usb: &|| self.usb.clone(), free: &|_| self.free, list: &firmware::list } };
        let done = catch_unwind(AssertUnwindSafe(|| f(&s))).ok();
        self.each_job_once(before);
        (done, n.get())
    }
    /// SleepDisabled as pmset lists it, kept in the file "sleep-disabled"; no answer while "pmset-dead" is there
    fn pmset(&self, args: &[&str]) -> Option<String> {
        let (at, dead) = (self.root().join("sleep-disabled"), self.root().join("pmset-dead").exists());
        match args {
            _ if dead => None,
            ["-g"] => Some(format!("System-wide power settings:\n SleepDisabled\t\t{}\n", fs::read_to_string(at).unwrap_or("0".into()))),
            ["-a", "disablesleep", v] => fs::write(at, v).ok().map(|()| String::new()),
            _ => panic!("pmset {args:?}"),
        }
    }
    /// is each job in the old folder, is it in the new one
    fn job_places(&self) -> [[bool; 2]; JOBS.len()] {
        JOBS.map(|j| [OLD_DIR, NEW_DIR].map(|d| self.root().join(job(d, j)).exists()))
    }
    /// Whatever happened: launchd finds each of our jobs in one of the two folders (one that somebody had put into both
    /// before stays as it was), and a person's own is as it was.
    fn each_job_once(&self, before: [[bool; 2]; JOBS.len()]) {
        for ((j, there), before) in JOBS.iter().zip(self.job_places()).zip(before) {
            assert!(there[0] != there[1] || (before == [true, true] && there == before), "{j}: old place {}, new place {}, before {before:?}", there[0], there[1]);
        }
        assert_eq!(fs::read_to_string(self.root().join(THEIRS)).unwrap(), "theirs");
    }
    /// which of Installer Progress's three are the new ones
    fn progress(&self) -> [bool; 3] {
        let read = |p: &str| fs::read(self.root().join(&p[1..])).ok();
        let (job, script) = (read(progress::JOB), read(progress::SCRIPT).unwrap());
        assert!(job.is_none() || job == Some(service()));
        assert!(script == b"script old" || script == b"script new");
        [job.is_some(), read(progress::OFF).is_none(), script == b"script new"]
    }
    fn ready(&self) {
        self.run("a", None, |s| s.ready(&self.parts)).0.unwrap().unwrap();
    }
    fn stage(&self) -> Stage {
        self.run("x", None, |s| s.stage()).0.unwrap().unwrap().unwrap().1
    }
    /// is that one of [`PLACES`] aside, is it in its own place
    fn plugin(&self, i: usize) -> [bool; 2] {
        [PLACES[i].0, PLACES[i].1].map(|d| self.root().join(&d[1..]).join(PLUGIN[1].0).exists())
    }
    /// "old" or "new"; a mix fails
    fn version(&self, at: &str) -> &'static str {
        let mut all: Vec<bool> = (0..N).map(|i| fs::read_to_string(self.root().join(format!("usr/bin/p{i}"))).unwrap().starts_with("new")).collect();
        all.push(self.root().join("usr/libexec/added").exists());
        all.push(!self.root().join("usr/libexec/gone").exists());
        all.push(self.root().join(PARTS).exists());
        all.push(self.root().join(FIRMWARE).exists());
        all.extend(PICTURE.map(|p| self.root().join(PICTURES).join(p).exists()));
        if !self.no_progress {
            all.extend(self.progress());
        }
        for j in JOBS {
            let text = |d| fs::read_to_string(self.root().join(job(d, j))).ok();
            let (o, n) = (text(OLD_DIR), text(NEW_DIR));
            assert!(o.is_none() || o.as_deref() == Some(&format!("old {j}")), "{at}: {o:?}");
            assert!(n.is_none() || n.as_deref() == Some(&format!("new {j}")), "{at}: {n:?}");
            all.push(n.is_some());
        }
        assert_eq!(fs::read_to_string(self.root().join(WRITTEN)).unwrap(), "ours");
        let (p, first) = (self.pref(0).unwrap(), before_prefs().into_dictionary().unwrap());
        assert_eq!(p["mine"], first["mine"], "{at}");
        all.push(p["check"] == false.into() && p["more"] == 7.into() && !p.contains_key("gone"));
        all.push(p != first);
        for i in [1, 2] {
            all.push(self.pref(i).is_some());
        }
        for i in (0..PLACES.len()).filter(|i| self.stays != Some(*i)) {
            let [off, on] = self.plugin(i);
            assert!(off != on, "{at}: the plugin aside {off}, in place {on}");
            all.push(on);
        }
        assert!(all.iter().all(|x| *x == all[0]), "{at}: mixed {all:?}");
        if all[0] { "new" } else { "old" }
    }
    /// the system this start runs, by its first program
    fn version_now(&self) -> &'static str {
        if fs::read_to_string(self.root().join("usr/bin/p0")).unwrap().starts_with("new") { "new" } else { "old" }
    }
    fn keychain(&self) -> String {
        fs::read_to_string(self.root().join(KC)).unwrap()
    }
    /// under the name the person is told, and nothing of ours left beside it
    fn has_saved(&self, what: &str) -> bool {
        let all: Vec<_> = fs::read_dir(self.root().join("Users/ada/Library/Keychains")).unwrap().map(|e| e.unwrap()).collect();
        assert!(!all.iter().any(|e| e.file_name().to_string_lossy().starts_with('.')), "{all:?}");
        all.iter().any(|e| e.file_name() == "login-from-0.1.3.keychain-db" && fs::read_to_string(e.path()).unwrap() == what)
    }
}

/// Starts until nothing is left to do.
fn starts(m: &Mac, boot: BootFiles) {
    for i in 0..5 {
        if m.run(&format!("s{i}"), None, |s| s.settle(boot)).0.unwrap().unwrap() == Settled::Nothing {
            return;
        }
    }
    panic!("never ends");
}

/// F with a cut before each of its changes.
fn every_cut(prepare: &dyn Fn(&Mac), f: &dyn Fn(&System), check: &dyn Fn(&Mac, &str)) {
    let all = {
        let m = Mac::new();
        prepare(&m);
        m.run("b", None, |s| f(s)).1
    };
    assert!(all > 3, "{all}");
    for n in 0..all {
        let m = Mac::new();
        prepare(&m);
        assert!(m.run("b", Some(n), |s| f(s)).0.is_none());
        check(&m, &format!("cut before change {n} of {all}"));
    }
}

#[test]
fn exchange_confirm_and_undo() {
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    assert_eq!(m.version("after"), "new");
    assert_eq!(fs::metadata(m.root().join("usr/bin/p0")).unwrap().mode() & 0o777, 0o755);
    starts(&m, BootFiles::New);
    m.run("c", None, |s| s.confirm()).0.unwrap().unwrap();
    fs::write(m.root().join(KC), "kc new").unwrap();
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    assert_eq!(m.version("undone"), "old");
    // still logged in to the new system: its keychain is in use
    assert_eq!(m.run("c", None, |s| s.settle(BootFiles::Old)).0.unwrap().unwrap(), Settled::Nothing);
    assert_eq!(m.keychain(), "kc new");
    starts(&m, BootFiles::Old);
    assert_eq!(m.keychain(), "kc old");
    assert!(m.has_saved("kc new"));
}

/// What this helper does at every start waits until no file is on its way (main.rs).
/// Without the released file in its place, Installer Progress and its script stay, the rest is updated, and the log says so.
#[test]
fn a_job_that_is_not_the_released_one_is_left_out_with_its_script() {
    let states: [(&str, &dyn Fn(&Path)); 4] = [
        ("not on this Mac", &|p| fs::remove_file(p).unwrap()),
        ("not the file of a released version", &|p| fs::write(p, "altered").unwrap()),
        ("", &|p| {
            fs::rename(p, p.with_extension("away")).unwrap();
            symlink(p.with_extension("away"), p).unwrap();
        }),
        ("not a plain file of root's own", &|p| fs::hard_link(p, p.with_extension("second")).unwrap()),
    ];
    for (why, spoil) in states {
        let mut m = Mac::new();
        m.no_progress = true;
        let off = m.root().join(&progress::OFF[1..]);
        spoil(&off);
        let as_it_was = || (fs::symlink_metadata(&off).map(|m| m.len()).ok(), fs::read(&off).ok());
        let before = as_it_was();
        // anathema-core makes neither then
        for p in [progress::JOB, progress::SCRIPT] {
            fs::remove_file(Paths::new(m.root()).whole_system().join("0.1.3/files").join(&p[1..])).unwrap();
        }
        m.ready();
        let log = fs::read_to_string(Paths::new(m.root()).log()).unwrap();
        assert!(log.lines().filter(|l| l.contains("Migration Assistant's part is left out") && l.contains(why)).count() == 1, "{log}");
        m.run("a", None, |s| s.begin(false)).0.unwrap().unwrap();
        m.run("a", None, |s| s.exchange()).0.unwrap().unwrap();
        assert_eq!(m.version(why), "new");
        assert!(m.progress()[0] == false && m.progress()[2] == false && as_it_was() == before, "{why}");
        m.run("b", None, |s| s.undo()).0.unwrap().unwrap();
        starts(&m, BootFiles::Old);
        assert!(m.version(why) == "old" && as_it_was() == before, "{why}");
    }
}

/// The same update once more, when its files are in place.
#[test]
fn a_second_run_finds_everything_there() {
    let mut m = Mac::new();
    let (laid, kept) = (Paths::new(m.root()).whole_system().join("0.1.3/files"), m.root().join("kept"));
    let copy = |from: &Path, to: &Path| assert!(std::process::Command::new("cp").arg("-R").args([from, to]).status().unwrap().success());
    copy(&laid, &kept);
    for session in ["a", "d"] {
        m.ready();
        m.run(session, None, |s| s.begin(false).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!((m.version(session), m.progress()), ("new", [true; 3]));
        starts(&m, BootFiles::New);
        m.run("c", None, |s| s.confirm()).0.unwrap().unwrap();
        if laid.exists() {
            fs::remove_dir_all(&laid).unwrap();
        }
        copy(&kept, &laid);
        // any other file that goes away has to be there for an update, and it is gone by now
        m.parts.files.retain(|f| f.path != "/usr/libexec/gone");
    }
    // the way back from the second goes to what was there before it: the same files
    m.run("e", None, |s| s.undo()).0.unwrap().unwrap();
    starts(&m, BootFiles::Old);
    assert_eq!(m.progress(), [true; 3]);
}

#[test]
fn at_rest_only_when_all_files_are_on_one_side() {
    let m = Mac::new();
    let rest = |s: &System| s.at_rest();
    assert!(m.run("a", None, rest).0.unwrap());
    m.ready();
    assert!(m.run("a", None, rest).0.unwrap());
    m.run("a", None, |s| s.begin(true)).0.unwrap().unwrap();
    assert!(!m.run("a", None, rest).0.unwrap());
    m.run("b", None, |s| s.exchange()).0.unwrap().unwrap();
    assert!(m.run("c", None, rest).0.unwrap());
    // the journal says which way before the first file goes back
    let steps = m.run("c", Some(3), |s| s.undo());
    assert!(steps.0.is_none() && !m.run("d", None, rest).0.unwrap());
    starts(&m, BootFiles::Old);
    assert!(m.run("e", None, rest).0.unwrap());
    fs::write(Paths::new(m.root()).whole_system().join("journal.json"), "x").unwrap();
    assert!(!m.run("e", None, rest).0.unwrap());
}

/// A Mac that has a job in the new place already keeps it there on the way back.
#[test]
fn a_job_in_the_new_place_already_only_changes_there() {
    let m = Mac::new();
    let (old, new) = (m.root().join(job(OLD_DIR, JOBS[0])), m.root().join(job(NEW_DIR, JOBS[0])));
    fs::rename(&old, &new).unwrap();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    assert_eq!(m.version("after"), "new");
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    assert!(!old.exists() && fs::read_to_string(&new).unwrap().starts_with("old"));
}

/// 0.1.2 has no folder for the parts drivers are added with, 0.1.3 none for the cards' firmware. The update makes them, and going back takes them away, but never
/// one with something in it that somebody else put there.
#[test]
fn the_folders_of_driver_parts_and_firmware_come_and_go() {
    for added in [false, true] {
        let m = Mac::new();
        let drivers = m.root().join("Library/Anathema/Drivers");
        let firmware = m.root().join("Library/Anathema/Firmware");
        assert!(!drivers.exists() && !firmware.exists());
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!(fs::read_to_string(m.root().join(PARTS)).unwrap(), "parts");
        assert_eq!(fs::read_to_string(m.root().join(FIRMWARE)).unwrap(), "firmware");
        for d in [drivers.clone(), drivers.join("parts"), firmware.clone()] {
            assert_eq!(fs::metadata(&d).unwrap().mode() & 0o777, 0o755);
        }
        if added {
            fs::write(drivers.join("state.json"), "{}").unwrap();
            fs::write(firmware.join("mine"), "").unwrap();
        }
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert!(!drivers.join("parts").exists());
        assert_eq!((drivers.exists(), firmware.exists()), (added, added));
    }
}

/// 0.2.0 has the small pictures of System Settings' Wallpaper page, in a folder that no version before has.
#[test]
fn the_folder_of_the_wallpapers_small_pictures_comes_and_goes() {
    for added in [false, true] {
        let m = Mac::new();
        let d = m.root().join(PICTURES);
        assert!(!d.exists());
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!(fs::metadata(&d).unwrap().mode() & 0o777, 0o755);
        for p in PICTURE {
            assert_eq!(fs::read_to_string(d.join(p)).unwrap(), p);
            assert_eq!(fs::metadata(d.join(p)).unwrap().mode() & 0o777, 0o644);
        }
        if added {
            fs::write(d.join("theirs"), "").unwrap();
        }
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert_eq!(m.version("undone"), "old");
        assert_eq!(d.exists(), added);
        assert!(d.parent().unwrap().exists());
    }
}

/// The folder may be there: of an update that was given up or taken back, or because the person has added something.
#[test]
fn a_folder_of_small_pictures_that_is_there_already() {
    let refused = |m: &Mac| m.run("a", None, |s| s.ready(&m.parts)).0.unwrap().unwrap_err();
    // with the very file that comes and one of somebody else's: both are there after an undo too
    let m = Mac::new();
    let d = m.root().join(PICTURES);
    fs::create_dir(&d).unwrap();
    fs::write(d.join(PICTURE[0]), PICTURE[0]).unwrap();
    fs::write(d.join("theirs"), "theirs").unwrap();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    assert_eq!(m.version("after"), "new");
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    assert!(d.join(PICTURE[0]).exists() && !d.join(PICTURE[1]).exists());
    assert_eq!(fs::read_to_string(d.join("theirs")).unwrap(), "theirs");
    // another file under the name
    let m = Mac::new();
    let d = m.root().join(PICTURES);
    fs::create_dir(&d).unwrap();
    fs::write(d.join(PICTURE[0]), "another").unwrap();
    assert!(refused(&m).contains("there already"));
    assert_eq!(fs::read_to_string(d.join(PICTURE[0])).unwrap(), "another");
    // a link in its place or on the way to it: nothing is written where it leads
    for on_the_way in [false, true] {
        let m = Mac::new();
        let (d, away) = (m.root().join(PICTURES), m.root().join("Users/Shared"));
        if on_the_way {
            fs::remove_dir(d.parent().unwrap()).unwrap();
            symlink(&away, d.parent().unwrap()).unwrap();
        } else {
            symlink(&away, &d).unwrap();
        }
        assert!(refused(&m).contains("folder is not where it should be"));
        assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
    }
    // a file in its place
    let m = Mac::new();
    fs::write(m.root().join(PICTURES), "x").unwrap();
    assert!(refused(&m).contains(PICTURES));
}

/// Between making the folders and the files, and at any other change of getting ready: the old version goes on, and the
/// next try gets there.
#[test]
fn a_cut_at_every_change_of_getting_ready() {
    let all = {
        let m = Mac::new();
        m.run("a", None, |s| s.ready(&m.parts).unwrap()).1
    };
    let mut alone = 0;
    for n in 0..all {
        let m = Mac::new();
        assert!(m.run("a", Some(n), |s| s.ready(&m.parts).unwrap()).0.is_none());
        let d = m.root().join(PICTURES);
        if d.exists() {
            assert_eq!(fs::read_dir(&d).unwrap().count(), 0, "cut before change {n} of {all}");
            alone += 1;
        }
        starts(&m, BootFiles::Old);
        assert_eq!(m.version("cut"), "old", "cut before change {n} of {all}");
        m.ready();
        m.run("b", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!(m.version("again"), "new", "cut before change {n} of {all}");
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert!(!d.exists(), "cut before change {n} of {all}");
    }
    assert!(alone > 0);
}

/// A disk that gets full at any point of getting ready: said, the old version goes on, and with room again it works.
/// Needs a small disk of its own: `unshare -rm sh -c 'mount -t tmpfs -o nr_inodes=500 x DIR; TMPDIR=DIR PROGRAM --ignored a_full_disk'`
#[test]
#[ignore = "fills the disk of TMPDIR"]
fn a_full_disk_while_getting_ready() {
    let (mut without, mut alone) = (0, 0);
    for free in 0.. {
        let m = Mac::new();
        let d = m.root().join(PICTURES);
        let fill = m.root().join("fill");
        fs::create_dir(&fill).unwrap();
        let n = (0..1_000_000).find(|i| fs::write(fill.join(i.to_string()), "").is_err()).unwrap();
        (0..free).for_each(|i| fs::remove_file(fill.join((n - 1 - i).to_string())).unwrap());
        let done = m.run("a", None, |s| s.ready(&m.parts)).0.unwrap();
        fs::remove_dir_all(&fill).unwrap();
        assert_eq!(m.version("full"), "old", "{free} free");
        if d.exists() {
            assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        }
        if done.is_ok() {
            break;
        }
        assert!(done.unwrap_err().contains("No space left"));
        if d.exists() { alone += 1 } else { without += 1 }
        starts(&m, BootFiles::Old);
        m.ready();
        m.run("b", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!(m.version("again"), "new", "{free} free");
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert!(!d.exists());
    }
    assert!(without > 0 && alone > 0, "{without} without the folder, {alone} with it");
}

#[test]
fn a_cut_at_every_change_of_the_exchange() {
    every_cut(&|m| m.ready(), &|s| s.begin(true).and_then(|_| s.exchange()).unwrap(), &|m, at| {
        let began = m.stage() != Stage::Ready;
        starts(m, BootFiles::New);
        assert_eq!(m.version(at), if began { "new" } else { "old" });
        assert_eq!(m.keychain(), if began { "kc old, less" } else { "kc old" }, "{at}");
    });
}

#[test]
fn a_cut_and_then_the_loader_goes_back() {
    every_cut(&|m| m.ready(), &|s| s.begin(true).and_then(|_| s.exchange()).unwrap(), &|m, at| {
        starts(m, BootFiles::Old);
        assert_eq!((m.version(at), m.keychain().as_str()), ("old", "kc old"), "{at}");
    });
}

#[test]
fn a_cut_at_every_change_of_the_way_back() {
    let prepare = |m: &Mac| {
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        fs::write(m.root().join(KC), "kc new").unwrap();
    };
    every_cut(&prepare, &|s| drop(s.settle(BootFiles::Old).unwrap()), &|m, at| {
        starts(m, BootFiles::Old);
        assert_eq!((m.version(at), m.keychain().as_str()), ("old", "kc old"), "{at}");
        assert!(m.has_saved("kc new"), "{at}: what was saved after the update is gone");
    });
}

#[test]
fn any_part_of_the_exchanges_may_be_lost() {
    let whole = Mac::new();
    whole.ready();
    let (done, steps) = whole.run("a", None, |s| s.begin(true).and_then(|_| s.exchange()));
    done.unwrap().unwrap();
    for mask in (0u32..1 << N).step_by(37) {
        for boot in [BootFiles::New, BootFiles::Old] {
            let m = Mac::new();
            m.ready();
            let mut left = 0;
            // cut before the journal says that all are in place: that is the last change
            m.run("a", Some(steps - 1), |s| s.begin(true).and_then(|_| s.exchange()));
            assert_eq!(m.stage(), Stage::Exchanging);
            assert_eq!(m.version("before"), "new");
            let laid = Paths::new(m.root()).whole_system().join("0.1.3/files/usr/bin");
            for i in (0..N).filter(|i| mask >> i & 1 == 1) {
                let (a, b, t) = (m.root().join(format!("usr/bin/p{i}")), laid.join(format!("p{i}")), laid.join("t"));
                fs::rename(&a, &t).unwrap();
                fs::rename(&b, &a).unwrap();
                fs::rename(&t, &b).unwrap();
                left += 1;
            }
            starts(&m, boot);
            assert_eq!(m.version(&format!("{left} lost")), if boot == BootFiles::New { "new" } else { "old" });
        }
    }
}

#[test]
fn a_wrong_file_stops_it_before_anything_changes() {
    let refuse = |change: &dyn Fn(&mut Mac), word: &str| {
        let mut m = Mac::new();
        change(&mut m);
        let e = m.run("a", None, |s| s.ready(&m.parts)).0.unwrap().unwrap_err();
        assert!(e.contains(word), "{e}");
        assert!(m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().is_err());
        assert_eq!(fs::read_to_string(m.root().join("usr/bin/p0")).unwrap().get(..3), Some("old"));
    };
    let laid = |m: &Mac| Paths::new(m.root()).whole_system().join("0.1.3/files/usr/bin/p3");
    refuse(&|m| fs::write(laid(m), "other").unwrap(), "/usr/bin/p3: could not be prepared correctly");
    refuse(&|m| fs::remove_file(laid(m)).unwrap(), "not prepared");
    refuse(&|m| fs::write(m.root().join("usr/bin/p5"), "old by hand").unwrap(), "/usr/bin/p5: not the file of a released version");
    refuse(&|m| fs::write(m.root().join("usr/libexec/added"), "x").unwrap(), "there already");
    refuse(&|m| {
        fs::rename(m.root().join("usr/bin"), m.root().join("usr/real")).unwrap();
        symlink("real", m.root().join("usr/bin")).unwrap();
        fs::write(m.root().join("usr/bin/p0"), "old 0").unwrap();
    }, "folder");
    refuse(&|m| fs::write(m.root().join(job(NEW_DIR, JOBS[0])), "x").unwrap(), "there twice");
    refuse(&|m| fs::write(m.root().join(job(OLD_DIR, JOBS[0])), "x").unwrap(), "not the file of a released version");
    refuse(&|m| fs::write(m.root().join(WRITTEN), "x").unwrap(), "there already");
    refuse(&|m| {
        symlink("/etc/hosts", laid(m).with_file_name("l")).unwrap();
        fs::rename(laid(m).with_file_name("l"), laid(m)).unwrap();
    }, "not a plain file");
}

#[test]
fn the_list_only_names_system_files() {
    let parse = |path: &str, version: &str| {
        let p = Parts { format: 1, version: "0.1.3".into(), files: vec![Part { was: None, path: path.into(), old: vec![sha(b"a")], new: None, mode: 0, own: false }], layer: None, boot: Default::default(), settings: vec![], launcher: Default::default(), bt_sound: Default::default(), launcher_empty: Default::default(), bt_sound_empty: Default::default() };
        Parts::parse(&serde_json::to_vec(&p).unwrap(), version)
    };
    parse("/usr/bin/a", "0.1.3").unwrap();
    for p in ["/Library/Anathema/Firmware/macos.firmware", "/Library/Anathema/Firmware/macos.firmware.txt", "/Library/Anathema/Drivers/parts/parts.json", "/Library/Anathema/anathema-driver", "/Library/LaunchDaemons/com.anathema.bootfix.plist", "/Library/Preferences/FeatureFlags/Domain/FuseBoard.plist"] {
        parse(p, "0.1.3").unwrap();
    }
    // our jobs move out of /Library/LaunchDaemons and nothing of ours comes there; nobody else's file moves
    let moved = |was: &str, path: &str| {
        let f = Part { was: Some(was.into()), path: path.into(), old: vec![sha(b"a")], new: Some(sha(b"b")), mode: 0, own: false };
        let p = Parts { format: 1, version: "0.1.3".into(), files: vec![f], layer: None, boot: Default::default(), settings: vec![], launcher: Default::default(), bt_sound: Default::default(), launcher_empty: Default::default(), bt_sound_empty: Default::default() };
        Parts::parse(&serde_json::to_vec(&p).unwrap(), "0.1.3")
    };
    let (old, new) = (format!("/{}", job(OLD_DIR, JOBS[0])), format!("/{}", job(NEW_DIR, JOBS[0])));
    moved(&old, &new).unwrap();
    for (was, path) in [(&new, &old), (&old, &old), (&format!("/{THEIRS}"), &format!("/System/{THEIRS}")), (&old, &format!("/{}", job(NEW_DIR, JOBS[1]))), (&"/usr/bin/a".into(), &new), (&"/Library/LaunchDaemons/../../Users/ada/com.anathema.bootfix.plist".into(), &new)] {
        assert!(moved(was, path).is_err(), "{was} {path}");
    }
    let brings = |path: &str| Parts::parse(format!(r#"{{"format":1,"version":"0.1.3","files":[{{"path":"{path}","new":"{}","mode":420}}]}}"#, sha(b"a")).as_bytes(), "0.1.3").is_ok();
    assert!(brings(&new) && !brings(&old) && !brings(&old.to_uppercase().replace("/LIBRARY/LAUNCHDAEMONS", "/Library/LaunchDaemons")));
    // Apple's programs in /Library, these and nothing beside them
    let (applet, scan) = ("/Library/Application Support/Script Editor/Templates/Cocoa-AppleScript Applet.app/Contents", "/Library/Image Capture/Support/LegacyDeviceDiscoveryHelpers/AirScanLegacyDiscovery.app/Contents");
    for p in [format!("{applet}/MacOS/CocoaApplet"), format!("{scan}/MacOS/AirScanLegacyDiscovery"), "/Library/Apple/System/Library/PrivateFrameworks/MobileDevice.framework/Versions/A/AppleMobileSync.app/Contents/MacOS/AppleMobileSync".into()] {
        assert!(brings(&p), "{p}");
    }
    for p in [format!("{applet}/MacOS/other"), format!("{applet}/Info.plist"), format!("{scan}/MacOS/AirScanLegacyDiscovery/x"), "/Library/Application Support/x".into(), "/Library/Image Capture/Devices/x".into()] {
        assert!(!brings(&p), "{p}");
    }
    for p in ["/Library/Anathema/Firmware/x", "/Library/Anathema/Drivers/state.json", "/Library/Anathema/Drivers/added/x", "/Library/Anathema/install.json", "/Library/LaunchDaemons/../../Users/ada/x", "/Library/LaunchDaemons", "/Library/Preferences/com.apple.loginwindow.plist", "/Users/ada/x", "/usr/../Users/ada/x", "/private/var/db/dslocal/nodes/Default/users/ada.plist", "/System/Volumes/Data/Users/x", "usr/bin/a"] {
        assert!(parse(p, "0.1.3").is_err(), "{p}");
    }
    assert!(parse("/usr/bin/a", "0.1.4").is_err());
    // a file that was not there says its mode: nobody could read one without it
    let new = |mode| Parts::parse(format!(r#"{{"format":1,"version":"0.1.3","files":[{{"path":"/usr/bin/a","new":"{}"{mode}}}]}}"#, sha(b"a")).as_bytes(), "0.1.3");
    assert_eq!(new(r#","mode":493"#).unwrap().files[0].mode, 0o755);
    assert!(new("").is_err() && new(r#","mode":73"#).is_err() && new(r#","mode":511"#).is_err());
}

#[test]
fn a_keychain_that_is_a_link_or_has_a_second_name_is_not_copied() {
    for second in [false, true] {
        let m = Mac::new();
        m.ready();
        let (kc, secret) = (m.root().join(KC), m.root().join("secret"));
        fs::write(&secret, "somebody else's").unwrap();
        fs::remove_file(&kc).unwrap();
        if second { fs::hard_link(&secret, &kc).unwrap() } else { symlink(&secret, &kc).unwrap() }
        assert!(m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().is_err());
        assert_eq!(m.version("refused"), "old");
    }
}

/// What 0.1.2's programs kept for themselves in the login keychain, which the new ones would have to ask for: it goes in
/// the first start of the new system, once, and comes back with the old system.
#[test]
fn the_old_programs_own_items_go_before_the_first_login() {
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    m.run("a", None, |s| s.settle(BootFiles::New)).0.unwrap().unwrap();
    assert_eq!(m.keychain(), "kc old", "the old system is still running");
    starts(&m, BootFiles::New);
    assert_eq!(m.keychain(), "kc old, less");
    fs::write(m.root().join(KC), "kc old and new").unwrap();
    starts(&m, BootFiles::New);
    assert_eq!(m.keychain(), "kc old and new", "again");
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    starts(&m, BootFiles::Old);
    assert_eq!(m.keychain(), "kc old");

    // an update of a version whose programs have a lasting name
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(false).and_then(|_| s.exchange())).0.unwrap().unwrap();
    starts(&m, BootFiles::New);
    assert_eq!(m.keychain(), "kc old");
}

#[test]
fn the_tool_is_asked_for_exactly_these_items() {
    use anathema_update::system::{forget_old_items, OLD_ITEMS};
    let d = tempfile::tempdir().unwrap();
    let (tool, said) = (d.path().join("tool"), d.path().join("said"));
    fs::write(&tool, format!("#!/bin/sh\necho \"$HOME $*\" >> {}\n[ $3 != {} ]\n", said.display(), OLD_ITEMS[0][1])).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    let uid = fs::metadata(d.path()).unwrap().uid();
    forget_old_items(tool.to_str().unwrap(), uid, std::path::Path::new("/Users/ada/Library/Keychains/login.keychain-db"));
    let k = "/Users/ada/Library/Keychains/login.keychain-db";
    assert_eq!(fs::read_to_string(said).unwrap(), format!("/Users/ada delete-generic-password -s com.apple.accessibility.guestpass -a deviceUUID {k}\n/Users/ada delete-generic-password -s com.apple.continuity.encryption -a handoff-own-encryption-key {k}\n/Users/ada delete-generic-password -s com.apple.scopedbookmarksagent.xpc.encrypted -l com.apple.scopedbookmarksagent.xpc.encrypted {k}\n"));
}

/// Back on a version whose login window can't ask for name and password: a person who switched that on would be locked out.
#[test]
fn the_way_back_leaves_a_login_window_that_comes() {
    const AGENT: &str = "System/Library/PrivateFrameworks/PlatformSSO.framework/Support/PlatformSSOUIAgent.app/Contents/MacOS/PlatformSSOUIAgent";
    for new in [true, false] {
        let mut m = Mac::new();
        let laid = Paths::new(m.root()).whole_system().join("0.1.3/files").join(AGENT);
        for f in [&laid, &m.root().join(AGENT)] {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
        }
        fs::write(&laid, "agent").unwrap();
        if !new {
            fs::write(m.root().join(AGENT), "agent before").unwrap();
        }
        m.parts.files.push(Part { was: None, path: format!("/{AGENT}"), old: if new { vec![] } else { vec![sha(b"agent before")] }, new: Some(sha(b"agent")), mode: 0o755, own: false });
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        starts(&m, BootFiles::New);
        assert!(!m.root().join("login-list").exists());
        m.run("b", None, |s| s.undo()).0.unwrap().unwrap();
        assert_eq!(m.root().join("login-list").exists(), new);
    }
}

/// The job that switched sleep off goes with the update: the way back switches it on again, but never the person's own setting.
#[test]
fn the_way_back_switches_sleep_on_again_only_where_the_job_switched_it_off() {
    const MARK: &str = "Library/Anathema/anathema-sleep-switch.mark";
    // (mark, setting, pmset dead) before and (mark, setting) after
    let cases = [
        (Some("set 26C62\n"), "1", false, None, "0"),
        (Some("setting\n"), "1", false, None, "0"),
        (Some("setting\n"), "0", false, None, "0"),
        // switched off again by hand: the mark stays, the job tells it from it
        (Some("set 26C62\n"), "0", false, Some("set 26C62\n"), "0"),
        (Some("user\n"), "1", false, Some("user\n"), "1"),
        (None, "1", false, None, "1"),
        (Some("set 26C62\n"), "1", true, Some("set 26C62\n"), "1"),
    ];
    for (mark, on, dead, mark_after, on_after) in cases {
        // a cut at each change, where there is one
        let cuts = if on == on_after { 0 } else { usize::MAX };
        for cut in std::iter::once(None).chain((0..cuts).map(Some)) {
            let m = Mac::new();
            m.ready();
            m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
            starts(&m, BootFiles::New);
            let (at, setting) = (m.root().join(MARK), m.root().join("sleep-disabled"));
            if let Some(t) = mark {
                fs::write(&at, t).unwrap();
            }
            fs::write(&setting, on).unwrap();
            if dead {
                fs::write(m.root().join("pmset-dead"), "").unwrap();
            }
            let whole = m.run("b", cut, |s| s.undo()).0;
            if whole.is_none() {
                m.run("b", None, |s| s.undo()).0.unwrap().unwrap();
            }
            assert_eq!(m.stage(), Stage::Old, "{mark:?} {on}: pmset never stops the way back");
            assert_eq!((fs::read_to_string(&at).ok().as_deref(), fs::read_to_string(&setting).unwrap().as_str()), (mark_after, on_after), "{mark:?} {on} cut {cut:?}");
            if cut.is_some() && whole.is_some() {
                break; // the cut came after the last change
            }
        }
    }
}

/// Only what a released version left there is changed. The person's own value stays, in the update and on the way back.
/// macOS reads an app once: one whose program came later stays unknown to the menu bar, for each person
#[test]
fn apps_whose_program_came_with_the_update_are_made_known_once_to_each_person() {
    let mut m = Mac::new();
    let (r, laid) = (m.root(), Paths::new(m.root()).whole_system().join("0.1.3").join("files"));
    let info = |main: &str| plist::Value::Dictionary([("CFBundleExecutable".to_string(), plist::Value::from(main))].into_iter().collect());
    // the app was there without its program; Helper is not the main program of its app, Had had one
    for (app, main, program, old) in [("Now Playing v2.0", "Now", "Now", false), ("Other", "Other", "Helper", false), ("Had", "Had", "Had", true)] {
        let at = format!("System/Library/CoreServices/{app}.app/Contents");
        for root in [&r, &laid] {
            fs::create_dir_all(root.join(&at).join("MacOS")).unwrap();
        }
        info(main).to_file_xml(r.join(&at).join("Info.plist")).unwrap();
        fs::write(laid.join(&at).join("MacOS").join(program), "new").unwrap();
        if old {
            fs::write(r.join(&at).join("MacOS").join(program), "old").unwrap();
        }
        m.parts.files.push(Part { was: None, path: format!("/{at}/MacOS/{program}"), old: if old { vec![sha(b"old")] } else { vec![] }, new: Some(sha(b"new")), mode: 0o755, own: false });
    }
    m.ready();
    let (asked, there) = (std::cell::RefCell::new(Vec::new()), Cell::new(None));
    let look = |session: &str, uid: Option<u32>, works: bool| {
        there.set(uid);
        let meet = |known: &[u32], apps: &[PathBuf]| {
            let Some(u) = there.get().filter(|u| !known.contains(u)) else { return Ok(None) };
            asked.borrow_mut().push((u, apps.to_vec()));
            if works { Ok(Some(u)) } else { Err("no".into()) }
        };
        let done = m.run(session, None, |s| System { paths: s.paths.clone(), session: s.session.clone(), apps: AppSide { meet: &meet, ..s.apps }, ..*s }.meet_apps()).0.unwrap();
        assert_eq!(done.is_ok(), works);
        asked.take()
    };
    let now = vec![r.join("System/Library/CoreServices/Now Playing v2.0.app")];
    assert_eq!(look("a", Some(501), true), [], "not installed yet");
    m.run("b", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    assert_eq!(look("b", Some(501), true), [], "the old system still runs");
    assert_eq!(look("c", None, true), [], "nobody at the screen");
    assert_eq!(look("c", Some(501), false), [(501, now.clone())]);
    assert_eq!(look("c", Some(501), true), [(501, now.clone())], "once more after a failure");
    m.run("c", None, |s| s.confirm()).0.unwrap().unwrap();
    assert_eq!(look("d", Some(501), true), []);
    assert_eq!(look("d", Some(502), true), [(502, now)]);
    m.run("d", None, |s| s.undo()).0.unwrap().unwrap();
    assert_eq!(look("e", Some(503), true), [], "back on the old system");
}

#[test]
fn a_setting_of_the_persons_own_stays() {
    let m = Mac::new();
    m.write_pref(0, &[("check", "no".into()), ("mine", 1.into())]);
    m.write_pref(1, &[("plugged", 3600.into())]);
    fs::write(m.root().join(PREFS[2]), "damaged").unwrap();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    starts(&m, BootFiles::New);
    let p = m.pref(0).unwrap();
    assert_eq!((&p["check"], &p["mine"], &p["more"], p.len()), (&"no".into(), &1.into(), &7.into(), 3));
    assert_eq!(m.pref(1).unwrap()["plugged"], 3600.into());
    assert_eq!(fs::read_to_string(m.root().join(PREFS[2])).unwrap(), "damaged");
    // what the update wrote, the person has changed since
    m.write_pref(0, &[("check", "no".into()), ("mine", 1.into()), ("more", 8.into())]);
    m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
    starts(&m, BootFiles::Old);
    assert_eq!(m.pref(0).unwrap()["more"], 8.into());
    assert_eq!(m.pref(1).unwrap()["plugged"], 3600.into());
}

/// The version that was running keeps such a file in memory and may write it once more before the restart.
#[test]
fn a_setting_written_over_before_the_restart_is_made_again() {
    let m = Mac::new();
    m.ready();
    m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
    let mode = |i: usize| fs::metadata(m.root().join(PREFS[i])).unwrap().mode() & 0o777;
    assert_eq!([mode(0), mode(1), mode(2)], [0o640, 0o600, 0o644]);
    assert!(fs::read(m.root().join(PREFS[0])).unwrap().starts_with(b"<?xml"));
    m.write_pref(1, &[("uuid", 1.into())]);
    starts(&m, BootFiles::New);
    let p = m.pref(1).unwrap();
    assert_eq!((&p["plugged"], &p["uuid"]), (&0.0.into(), &1.into()));
    // once: from here on it's the person's
    m.write_pref(1, &[("uuid", 1.into())]);
    starts(&m, BootFiles::New);
    assert_eq!(m.pref(1).unwrap().len(), 1);
    m.write_pref(1, &[("plugged", 0.0.into()), ("uuid", 1.into())]);
    m.run("b", None, |s| s.undo()).0.unwrap().unwrap();
    m.write_pref(1, &[("plugged", 0.0.into()), ("uuid", 2.into())]);
    starts(&m, BootFiles::Old);
    let p = m.pref(1).unwrap();
    assert_eq!((p.len(), &p["uuid"]), (1, &2.into()), "macOS has written into it: the file stays, the setting goes");
    assert!(m.pref(2).is_none(), "empty and ours");
}

#[test]
fn the_list_only_names_settings_in_preference_files() {
    let good = settings()[1].clone();
    let parse = |s: Vec<Setting>| {
        let p = Parts { format: 1, version: "0.1.3".into(), files: vec![Part { was: None, path: "/usr/bin/a".into(), old: vec![sha(b"a")], new: None, mode: 0, own: false }], layer: None, boot: Default::default(), settings: s, launcher: Default::default(), bt_sound: Default::default(), launcher_empty: Default::default(), bt_sound_empty: Default::default() };
        Parts::parse(&serde_json::to_vec(&p).unwrap(), "0.1.3")
    };
    parse(settings()).unwrap();
    parse(vec![Setting { file: "/private/var/db/com.apple.xpc.launchd/disabled.plist".into(), ..good.clone() }]).unwrap();
    for f in ["/Library/Preferences/../x.plist", "/Library/Preferences/x", "/Users/ada/Library/Preferences/x.plist", "/private/var/db/dslocal/nodes/Default/users/ada.plist", "/Library/LaunchDaemons/x.plist", "/usr/bin/a"] {
        assert!(parse(vec![Setting { file: f.into(), ..good.clone() }]).is_err(), "{f}");
    }
    let bad = |f: &dyn Fn(&mut Setting)| {
        let mut s = good.clone();
        f(&mut s);
        assert!(parse(vec![s.clone()]).is_err(), "{s:?}");
    };
    bad(&|s| s.key.clear());
    bad(&|s| s.old.clear());
    bad(&|s| s.old = vec![s.new.clone()]);
    bad(&|s| s.new = Some(json!([null])));
    bad(&|s| s.mode = 0o666);
    assert!(parse(vec![good.clone(), good]).is_err());
}

/// The note in Stickies: copied before the first login to the new version, brought along on the way back, wherever the power goes.
#[test]
fn the_persons_notes_come_along_both_ways() {
    let (out, inside) = ("Users/ada/Library/Stickies/note", "Users/ada/Library/Containers/com.apple.Stickies/Data/Library/Stickies/note");
    let read = |m: &Mac, p: &str| fs::read_to_string(m.root().join(p)).unwrap_or_default();
    let updated = |m: &Mac| {
        fs::create_dir_all(m.root().join(out).parent().unwrap()).unwrap();
        fs::write(m.root().join(out), "mine").unwrap();
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        // not while the old version still runs
        m.run("a", None, |s| s.settle(BootFiles::New).and_then(|_| s.boxes_again())).0.unwrap().unwrap();
        assert_eq!(read(m, inside), "");
    };
    let into = |s: &System| s.settle(BootFiles::New).and_then(|_| s.boxes_again()).unwrap();
    every_cut(&updated, &into, &|m, at| {
        m.run("c", None, |s| into(s)).0.unwrap();
        assert_eq!((read(m, inside).as_str(), read(m, out).as_str()), ("mine", "mine"), "{at}");
    });
    let undone = |m: &Mac| {
        updated(m);
        m.run("b", None, |s| into(s)).0.unwrap();
        fs::write(m.root().join(inside), "mine and more").unwrap();
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        // still logged in to the new system
        assert_eq!(read(m, inside), "mine and more");
    };
    every_cut(&undone, &|s| drop(s.settle(BootFiles::Old).unwrap()), &|m, at| {
        starts(m, BootFiles::Old);
        assert_eq!((read(m, out).as_str(), read(m, inside).as_str()), ("mine and more", ""), "{at}");
        assert_eq!(read(m, "Users/ada/Library/Anathema/Kept/0.1.3/Library/Stickies/note"), "mine", "{at}");
    });
}

/// Aside, in place, both, neither: in both only what the update moved itself goes back. The other one moves all the same.
#[test]
fn a_plugin_put_aside_comes_back_only_as_we_know_it() {
    for (i, (aside, place, _)) in PLACES.into_iter().enumerate() {
        let off = |m: &Mac| m.root().join(&aside[1..]);
        let cases: [(&str, &dyn Fn(&mut Mac), [bool; 2]); 9] = [
            ("moved already", &|m| fs::rename(off(m), m.root().join(&place[1..])).unwrap(), [false, true]),
            ("both", &|m| plugin_at(&m.root(), place), [true, true]),
            ("neither", &|m| fs::remove_dir_all(off(m)).unwrap(), [false, false]),
            ("another program", &|m| fs::write(off(m).join(PLUGIN[1].0), "bad").unwrap(), [true, false]),
            ("one more file", &|m| fs::write(off(m).join("Contents/MacOS/more"), "x").unwrap(), [true, false]),
            ("one more folder", &|m| fs::create_dir(off(m).join("Contents/PlugIns")).unwrap(), [true, false]),
            ("a file missing", &|m| fs::remove_file(off(m).join(PLUGIN[0].0)).unwrap(), [true, false]),
            ("anybody can write", &|m| fs::set_permissions(off(m).join(PLUGIN[1].0), fs::Permissions::from_mode(0o777)).unwrap(), [true, false]),
            ("a list without it", &|m| {
                [&mut m.parts.launcher, &mut m.parts.bt_sound][i].clear();
                [&mut m.parts.launcher_empty, &mut m.parts.bt_sound_empty][i].clear();
            }, [true, false]),
        ];
        for (what, change, stays) in cases {
            let mut m = Mac::new();
            m.stays = Some(i);
            change(&mut m);
            m.ready();
            m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
            assert_eq!((m.version(what), m.plugin(i), m.plugin(1 - i)), ("new", stays, [false, true]), "{place}: {what}");
            m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
            assert_eq!((m.version(what), m.plugin(i), m.plugin(1 - i)), ("old", stays, [true, false]), "{place}: {what}");
        }
        // a link where the folder should be
        let mut m = Mac::new();
        m.stays = Some(i);
        fs::rename(off(&m), m.root().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(m.root().join("elsewhere"), off(&m)).unwrap();
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!(m.plugin(i), [true, false]);
    }
}

/// 43 of the 47 folders in Bluetooth's plugin are empty, and up to here the list only had files: every update left it aside.
/// The folders the list names may be there, as plain folders of the right owner that nobody else can write to; no others.
#[test]
fn a_plugin_with_empty_folders_comes_back_only_with_those_we_know() {
    let ca = |m: &Mac| m.root().join(&BT_SOUND_OFF[1..]).join("Contents/Resources/ca.lproj");
    let mode = |p: PathBuf, x| fs::set_permissions(p, fs::Permissions::from_mode(x)).unwrap();
    let goes = |what: &str, change: &dyn Fn(&mut Mac), back: bool| {
        let mut m = Mac::new();
        m.stays = Some(1);
        change(&mut m);
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!((m.version(what), m.plugin(1), m.plugin(0)), ("new", [!back, back], [false, true]), "{what}");
        if back {
            let there: Vec<_> = plugin_empty(true).into_iter().filter(|d| m.root().join(&BT_SOUND[1..]).join(d).is_dir()).collect();
            assert!(there.len() >= LANGUAGES.len() - 1, "{what}: {there:?}");
        }
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert_eq!((m.version(what), m.plugin(1), m.plugin(0)), ("old", [true, false], [true, false]), "{what}");
    };
    goes("as 0.1.3 has it", &|_| {}, true);
    goes("one of the languages missing", &|m| fs::remove_dir(ca(m)).unwrap(), true);
    goes("a list from before the folders were in it", &|m| m.parts.bt_sound_empty.clear(), false);
    goes("an empty folder nobody knows", &|m| fs::create_dir(ca(m).with_file_name("xx.lproj")).unwrap(), false);
    goes("one inside a known one", &|m| fs::create_dir(ca(m).join("more")).unwrap(), false);
    goes("a file in a known one", &|m| fs::write(ca(m).join("more"), "x").unwrap(), false);
    goes("the group can write to one", &|m| mode(ca(m), 0o775), false);
    goes("anybody can write to one", &|m| mode(ca(m), 0o757), false);
    goes("a link instead of one", &|m| {
        fs::rename(ca(m), m.root().join("elsewhere")).unwrap();
        symlink(m.root().join("elsewhere"), ca(m)).unwrap();
    }, false);
    goes("a file instead of one", &|m| {
        fs::remove_dir(ca(m)).unwrap();
        fs::write(ca(m), "").unwrap();
    }, false);
    // only root can give a folder away
    if fs::metadata(Mac::new().root()).unwrap().uid() == 0 {
        goes("one of somebody else's", &|m| std::os::unix::fs::chown(ca(m), Some(1), None).unwrap(), false);
        eprintln!("somebody else's folder: refused");
    }
}

/// 0.1.3's disks: the bytes are right, but another bundle's file is the same one. It gets a file of its own, and whoever
/// writes to the other name later doesn't reach the plugin.
#[test]
fn a_plugin_that_shares_a_file_gets_its_own() {
    for (i, (aside, place, _)) in PLACES.into_iter().enumerate() {
        let file = |m: &Mac, place: &str| m.root().join(&place[1..]).join(PLUGIN[0].0);
        let shared = |m: &Mac| fs::hard_link(file(m, aside), m.root().join("shared")).unwrap();
        let m = Mac::new();
        shared(&m);
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!((m.version("new"), m.plugin(i)), ("new", [false, true]));
        fs::write(m.root().join("shared"), "changed later").unwrap();
        assert_eq!(fs::read_to_string(file(&m, place)).unwrap(), PLUGIN[0].1);
        assert_eq!(fs::metadata(file(&m, place)).unwrap().mode() & 0o7777, 0o755);
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert_eq!((m.version("old"), m.plugin(i)), ("old", [true, false]));

        // other bytes stay refused, and nobody's file is touched
        let mut m = Mac::new();
        m.stays = Some(i);
        shared(&m);
        fs::write(m.root().join("shared"), "bad").unwrap();
        m.ready();
        m.run("a", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
        assert_eq!((m.plugin(i), fs::metadata(m.root().join("shared")).unwrap().nlink()), ([true, false], 2));

        // the power goes at any moment of it: the file is whole, nothing is left in the bundle, the next time it works
        for n in 0.. {
            let m = Mac::new();
            shared(&m);
            let whole = m.run("a", Some(n), |s| s.ready(&m.parts)).0.is_some();
            assert_eq!(fs::read_to_string(file(&m, aside)).unwrap(), PLUGIN[0].1, "cut {n}");
            m.ready();
            m.run("d", None, |s| s.begin(true).and_then(|_| s.exchange())).0.unwrap().unwrap();
            assert_eq!((m.version("new"), m.plugin(i)), ("new", [false, true]), "cut {n}");
            if whole {
                assert!(n > 2, "{n}");
                break;
            }
        }
    }
}

/// The old system waits for the one for ever and spins on the other: before the exchange neither may be there, whatever
/// starts in between.
#[test]
fn the_old_system_never_finds_the_plugins() {
    let m = Mac::new();
    m.ready();
    assert_eq!([0, 1].map(|i| m.plugin(i)), [[true, false]; 2]);
    m.run("a", None, |s| s.begin(true)).0.unwrap().unwrap();
    assert_eq!([0, 1].map(|i| m.plugin(i)), [[true, false]; 2]);
}

#[test]
fn the_list_of_a_plugin_stays_inside_it() {
    for (off, on, name) in PLACES {
        let parse = |file: &str, hash: &str, path: &str| Parts::parse(format!(r#"{{"format":1,"version":"0.1.3","files":[{{"path":"{path}","old":["{h}"]}}],"{name}":{{"{file}":"{hash}"}}}}"#, h = sha(b"a")).as_bytes(), "0.1.3").is_ok();
        let a = sha(b"a");
        assert!(parse("Contents/Info.plist", &a, "/usr/bin/a"));
        for f in ["", "/etc/x", "../x", "Contents/../../x", "Contents//x", "./x"] {
            assert!(!parse(f, &a, "/usr/bin/a"), "{f}");
        }
        assert!(!parse("Contents/Info.plist", "abc", "/usr/bin/a"));
        for d in [off, on] {
            assert!(!parse("Contents/Info.plist", &a, &format!("{d}/Contents/Info.plist")));
        }
        let with = |files: &str, empty: &str| Parts::parse(format!(r#"{{"format":1,"version":"0.1.3","files":[{{"path":"/usr/bin/a","old":["{a}"]}}],"{name}":{{{files}}},"{name}_empty":[{empty}]}}"#).as_bytes(), "0.1.3").is_ok();
        let file = format!(r#""Contents/Info.plist":"{a}""#);
        assert!(with(&file, "") && with(&file, r#""Contents/Resources/ca.lproj","Contents/Resources""#));
        for d in ["", "/etc", "../x", "Contents/../../x", "Contents//x", "./x", "Contents", "Contents/Info.plist"] {
            assert!(!with(&file, &format!("\"{d}\"")), "{d}");
        }
        assert!(!with("", r#""Contents/x""#), "folders of nothing");
        let many = |n: usize| (0..n).map(|i| format!("\"Contents/{i}\"")).collect::<Vec<_>>().join(",");
        assert!(with(&file, &many(64)) && !with(&file, &many(65)));
    }
}

/// The firmware of the Wi-Fi card and of every Bluetooth adapter, which the update adds by itself.
mod firmware {
    use super::*;

    const DIR: &str = "private/var/db/anathema/firmware";
    const CARD: (u16, u16) = (0x8086, 0x06f0);
    const ALL: [&str; 7] = ["LICENCE.b", "LICENCE.w", "b.sfi", "c.sfi", "chip-Notice.txt", "w.pnvm", "w.ucode"];
    /// what every PC gets, whatever is plugged in
    const BT: [&str; 3] = ["LICENCE.b", "b.sfi", "c.sfi"];

    pub fn list() -> serde_json::Value {
        json!({
            "dir": format!("/{DIR}"),
            "licences": [{"name": "LICENCE.w", "sha256": sha(b"terms"), "notices": [{"path": "chip/Notice.txt", "sha256": sha(b"notice")}, {"path": "other/Notice.txt", "sha256": sha(b"other notice")}]},
                         {"name": "LICENCE.b", "sha256": sha(b"terms b")}, {"name": "LICENCE.n", "sha256": sha(b"terms n"), "dir": "/private/var/db/nvclean"}],
            "files": [{"file": "w.ucode", "path": "chip/w.ucode", "sha256": sha(b"ucode"), "licence": "LICENCE.w"}, {"file": "w.pnvm", "path": "chip/w.pnvm", "sha256": sha(b"pnvm"), "licence": "LICENCE.w"},
                      {"file": "other.ucode", "path": "other/w.ucode", "sha256": sha(b"other"), "licence": "LICENCE.w"},
                      {"file": "b.sfi", "path": "b.sfi", "sha256": sha(b"pnvm"), "licence": "LICENCE.b"}, {"file": "c.sfi", "path": "c.sfi", "sha256": sha(b"second"), "licence": "LICENCE.b"}, {"file": "n.bin", "path": "n.bin", "sha256": sha(b"nnn"), "licence": "LICENCE.n"}],
            "cards": [{"kexts": ["AnathemaWiFi", "AnxWiFi80211"], "pci": ["8086:06f0"], "files": ["w.ucode", "w.pnvm"]},
                      {"kexts": ["AnathemaWiFi", "AnxWiFi80211"], "pci": ["8086:2723"], "files": ["other.ucode"]},
                      {"kexts": ["AnathemaWiFi", "AnxWiFi80211"], "pci": ["8086:7000"], "on": false, "files": ["other.ucode"]},
                      {"kexts": ["AnathemaBTFirmware"], "usb": ["8086:06f0"], "files": ["b.sfi", "c.sfi"]},
                      {"kexts": ["AnathemaWiFi", "AnxWiFi80211"], "usb": ["0bda:b812", "0bda:0000-00ff"], "files": ["other.ucode"]}, {"kexts": ["NVClean"], "pci": ["10de:2480-24ff"], "files": ["n.bin"]}],
        })
    }

    fn all() -> Vec<Vec<u8>> {
        [&b"terms"[..], b"notice", b"other notice", b"terms b", b"terms n", b"ucode", b"pnvm", b"other", b"nnn", b"second"].map(<[u8]>::to_vec).to_vec()
    }

    /// A Mac with these cards whose update brings `pack`.
    fn mac(pci: &[(u16, u16)], pack: Vec<u8>) -> Mac {
        let mut m = Mac::new();
        m.pci = pci.to_vec();
        fs::create_dir_all(m.root().join("private/var/db")).unwrap();
        fs::write(Paths::new(m.root()).whole_system().join("0.1.3/files").join(FIRMWARE), &pack).unwrap();
        m.parts.files.iter_mut().find(|f| f.path == format!("/{FIRMWARE}")).unwrap().new = Some(sha(&pack));
        m
    }
    fn good(pci: &[(u16, u16)]) -> Mac {
        mac(pci, anathema_mediapack::firmware::build(&all()).unwrap())
    }
    fn there(m: &Mac) -> Vec<String> {
        let mut n: Vec<String> = fs::read_dir(m.root().join(DIR)).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        n.sort();
        n
    }
    fn forward(s: &System) {
        s.begin(true).and_then(|_| s.exchange()).unwrap()
    }
    fn update(m: &Mac) {
        m.ready();
        m.run("a", None, forward).0.unwrap();
        assert_eq!(m.version("updated"), "new");
    }
    fn undo(m: &Mac) {
        m.run("c", None, |s| s.undo()).0.unwrap().unwrap();
        assert_eq!(m.version("undone"), "old");
    }
    /// what the log says of it
    fn log(m: &Mac) -> String {
        let r = m.root();
        let at = Paths::new(&r).log();
        fs::read_to_string(at).unwrap().lines().filter(|l| l.contains("irmware")).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn the_card_finds_its_firmware_at_the_first_start_and_going_back_leaves_nothing() {
        let m = good(&[(0x1af4, 0x1000), CARD]);
        update(&m);
        assert_eq!(there(&m), ALL, "{}", log(&m));
        assert_eq!(fs::read(m.root().join(DIR).join("w.ucode")).unwrap(), b"ucode");
        let mode = |p: PathBuf| fs::metadata(p).unwrap().mode() & 0o7777;
        assert_eq!((mode(m.root().join(DIR).join("w.ucode")), mode(m.root().join(DIR))), (0o644, 0o755));
        undo(&m);
        assert!(m.root().join("private/var/db").exists() && !m.root().join("private/var/db/anathema").exists());
    }

    /// No card, one the list doesn't have, one that is switched off there, a graphics card: those get nothing. Bluetooth
    /// gets all its files nevertheless, for an adapter plugged in later.
    #[test]
    fn without_a_card_only_bluetooths_files_are_added() {
        for pci in [&[][..], &[(0x8086, 0x1234)], &[(0x8086, 0x7000)], &[(0x10de, 0x2488)]] {
            let m = good(pci);
            update(&m);
            assert_eq!(there(&m), BT, "{pci:x?} {}", log(&m));
            assert!(!m.root().join("private/var/db/nvclean").exists(), "{pci:x?}");
            undo(&m);
            assert!(!m.root().join("private/var/db/anathema").exists(), "{pci:x?}");
        }
    }

    /// A USB stick is known by its own id; a range of ids names none.
    #[test]
    fn a_usb_wifi_stick_finds_its_firmware() {
        for (usb, found) in [((0x0bda, 0xb812), true), ((0x0bda, 0x0001), false)] {
            let mut m = good(&[]);
            m.usb = vec![usb];
            update(&m);
            assert_eq!(there(&m).iter().any(|f| f == "other.ucode"), found, "{usb:x?} {:?} {}", there(&m), log(&m));
            undo(&m);
            assert!(!m.root().join("private/var/db/anathema").exists());
        }
    }

    /// Of the many Bluetooth files, one that is there with something else in it keeps only itself away.
    #[test]
    fn another_bluetooth_file_stays_and_the_rest_is_added() {
        let m = good(&[]);
        fs::create_dir_all(m.root().join(DIR)).unwrap();
        fs::write(m.root().join(DIR).join("b.sfi"), "another version").unwrap();
        update(&m);
        assert_eq!(there(&m), BT, "{}", log(&m));
        assert_eq!(fs::read(m.root().join(DIR).join("b.sfi")).unwrap(), b"another version");
        undo(&m);
        assert_eq!(fs::read(m.root().join(DIR).join("b.sfi")).unwrap(), b"another version");
        assert!(!m.root().join(DIR).join("c.sfi").exists());
    }

    /// Whatever is wrong, the update comes to its end, nothing of the firmware is there, and the log says why.
    #[test]
    fn a_fault_here_is_no_fault_of_the_update() {
        let pack = || anathema_mediapack::firmware::build(&all()).unwrap();
        let without = |gone: &[u8]| anathema_mediapack::firmware::build(&all().into_iter().filter(|f| f != gone).collect::<Vec<_>>()).unwrap();
        let mut changed = pack();
        let at = changed.windows(5).rposition(|w| w == b"ucode").unwrap();
        changed[at] ^= 1;
        let mut index = pack();
        index[70] ^= 1;
        for (what, pack) in [("a changed file", changed), ("a changed index", index), ("no licence", without(b"terms")), ("no notice", without(b"notice")), ("a file missing", without(b"pnvm")), ("cut off", pack()[..70_000].to_vec()), ("empty", Vec::new()), ("no pack", b"firmware".to_vec())] {
            let m = mac(&[CARD], pack);
            update(&m);
            assert!(!there(&m).iter().any(|f| f.starts_with("w.")), "{what}: {:?}", there(&m));
            assert!(log(&m).contains("firmware added, the app offers it"), "{what}: {}", log(&m));
            undo(&m);
        }
        let mut m = good(&[CARD]);
        m.free = Some(100 << 20);
        update(&m);
        assert!(!m.root().join("private/var/db/anathema").exists() && log(&m).contains("almost full"), "{}", log(&m));
    }

    #[test]
    fn never_through_a_link_nor_into_a_folder_others_can_write() {
        for (what, below) in [("the folder", "private/var/db/anathema/firmware"), ("the one above", "private/var/db/anathema")] {
            let m = good(&[CARD]);
            let (at, away) = (m.root().join(below), m.root().join("away"));
            fs::create_dir_all(&away).unwrap();
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            symlink(&away, &at).unwrap();
            update(&m);
            assert_eq!(fs::read_dir(&away).unwrap().count(), 0, "{what}");
            assert!(log(&m).contains("no firmware added"), "{what}: {}", log(&m));
            undo(&m);
            assert!(fs::symlink_metadata(&at).unwrap().is_symlink());
        }
        let m = good(&[CARD]);
        fs::create_dir_all(m.root().join(DIR)).unwrap();
        fs::set_permissions(m.root().join(DIR), fs::Permissions::from_mode(0o777)).unwrap();
        update(&m);
        assert!(there(&m).is_empty(), "{:?}", there(&m));
    }

    /// What was there before stays as it was, on the way there and back.
    #[test]
    fn files_that_were_there_stay() {
        let m = good(&[CARD]);
        fs::create_dir_all(m.root().join(DIR)).unwrap();
        for (n, b) in [("LICENCE.w", "terms"), ("w.ucode", "ucode"), ("mine", "mine")] {
            fs::write(m.root().join(DIR).join(n), b).unwrap();
        }
        update(&m);
        assert_eq!(there(&m), ["LICENCE.b", "LICENCE.w", "b.sfi", "c.sfi", "chip-Notice.txt", "mine", "w.pnvm", "w.ucode"]);
        undo(&m);
        // w.ucode was there without its notice; the texts stay as long as a file is under them
        assert_eq!(there(&m), ["LICENCE.w", "chip-Notice.txt", "mine", "w.ucode"]);

        let m = good(&[CARD]);
        fs::create_dir_all(m.root().join(DIR)).unwrap();
        fs::write(m.root().join(DIR).join("w.ucode"), "another version").unwrap();
        update(&m);
        assert_eq!(there(&m), ["LICENCE.b", "b.sfi", "c.sfi", "w.ucode"], "{}", log(&m));
        assert_eq!(fs::read(m.root().join(DIR).join("w.ucode")).unwrap(), b"another version");
    }

    /// The button may add another card's files under the same licence later: going back leaves them, and the maker's texts.
    #[test]
    fn a_licence_stays_while_files_are_under_it() {
        let m = good(&[CARD]);
        update(&m);
        fs::write(m.root().join(DIR).join("other.ucode"), "other").unwrap();
        undo(&m);
        assert_eq!(there(&m), ["LICENCE.w", "chip-Notice.txt", "other.ucode"]);
    }

    #[test]
    fn a_cut_at_every_change() {
        let count = |ready: &dyn Fn(&Mac), f: &dyn Fn(&System)| {
            let m = good(&[CARD]);
            ready(&m);
            m.run("b", None, |s| f(s)).1
        };
        let there_and_back: [(&dyn Fn(&Mac), &dyn Fn(&System)); 2] = [(&|m| m.ready(), &forward), (&update, &|s| s.undo().unwrap())];
        for (way, (ready, f)) in there_and_back.into_iter().enumerate() {
            let changes = count(ready, f);
            assert!(changes > 20, "{changes}");
            for n in 0..changes {
                for boot in [BootFiles::New, BootFiles::Old] {
                    let m = good(&[CARD]);
                    ready(&m);
                    assert!(m.run("b", Some(n), |s| f(s)).0.is_none());
                    starts(&m, boot);
                    let at = format!("way {way}, cut before change {n} of {changes}, {}", if boot == BootFiles::New { "new" } else { "old" });
                    // all of it with the new system, nothing with the old one, no half-written file ever
                    match m.version(&at) {
                        "new" => assert_eq!(there(&m), ALL, "{at}: {}", log(&m)),
                        _ => assert!(!m.root().join("private/var/db/anathema").exists(), "{at}: {:?}", there(&m)),
                    }
                }
            }
        }
    }

    /// A step that ends the helper each time must not keep the Mac from its new system.
    #[test]
    fn a_step_that_never_ends_is_left_out() {
        let m = good(&[CARD]);
        m.ready();
        m.run("a", None, |s| s.begin(true)).0.unwrap().unwrap();
        for i in 0..2 {
            let dies = || -> Vec<(u16, u16)> { std::panic::resume_unwind(Box::new("dies")) };
            let r = m.run(&format!("d{i}"), None, |s| System { paths: s.paths.clone(), session: s.session.clone(), cards: CardSide { pci: &dies, ..s.cards }, ..*s }.exchange());
            assert!(r.0.is_none());
            assert_eq!(m.stage(), Stage::Exchanging);
        }
        starts(&m, BootFiles::New);
        assert_eq!(m.version("after"), "new");
        assert!(!m.root().join("private/var/db/anathema").exists() && log(&m).contains("never came to an end"), "{}", log(&m));
    }

    /// The list as it is shipped: each Wi-Fi card gets all its files, each with its licence, and nobody else's.
    #[test]
    fn every_wifi_card_of_the_real_list() {
        let raw = anathema_firmware::ours();
        let list = anathema_firmware::List::of(&raw);
        let mut n = 0;
        for c in raw["cards"].as_array().unwrap().iter().filter(|c| c["on"] != false && c["kexts"].as_array().unwrap().iter().any(|k| k == "AnxWiFi80211")) {
            let id = c["pci"][0].as_str().unwrap();
            let (v, d) = id.split_once(':').unwrap();
            let hex = |t: &str| u16::from_str_radix(&t[..4], 16).unwrap();
            let got = anathema_firmware::for_cards(&raw, "AnxWiFi80211", &[(hex(v), hex(d))], &[]);
            let places: Vec<_> = got.iter().flat_map(|s| list.get(s).unwrap().1).collect();
            for f in c["files"].as_array().unwrap() {
                assert!(places.iter().any(|p| p.name == f.as_str().unwrap()), "{id}: {f}");
            }
            for p in &places {
                assert!(p.part.is_none_or(|x| x == "Wi-Fi card"), "{id}: {} is for a {:?}", p.name, p.part);
                assert!(places.iter().any(|l| l.part.is_none() && l.name == p.licence), "{id}: {} without {}", p.name, p.licence);
            }
            n += 1;
        }
        assert!(n > 20, "{n}");
    }

    /// The list as it is shipped: all of Bluetooth, each file with its licence, and each USB Wi-Fi stick's files.
    #[test]
    fn bluetooth_and_usb_sticks_of_the_real_list() {
        let raw = anathema_firmware::ours();
        let list = anathema_firmware::List::of(&raw);
        let places: Vec<_> = anathema_firmware::for_driver(&raw, "AnathemaBTFirmware").iter().flat_map(|s| list.get(s).unwrap().1).collect();
        let bt = |p: &&&anathema_firmware::Place| p.part == Some("Bluetooth adapter");
        assert!(places.iter().filter(bt).count() > 100);
        for p in places.iter().filter(bt) {
            assert!(places.iter().any(|l| l.part.is_none() && l.name == p.licence), "{} without {}", p.name, p.licence);
        }
        let stick = anathema_firmware::for_cards(&raw, "AnxWiFi80211", &[], &[(0x0bda, 0xb812)]);
        assert!(stick.iter().any(|s| list.part(s) == Some("Wi-Fi card")));
    }
}

/// Bluetooth's job got root with the version that brought /usr/libexec/anathema-bluetooth. The program up to 0.1.4 lies in /Library/Anathema, where
/// an update of the system doesn't reach and one of the app may have put the new one: started as root the old one would stay root.
#[test]
fn bluetooths_root_job_never_meets_the_program_of_a_version_before() {
    const OLD_AT: &str = "Library/Anathema/anathema-btstub";
    const NEW_AT: &str = "usr/libexec/anathema-bluetooth";
    const BT: &str = "System/Library/LaunchDaemons/com.anathema.btstub.plist";
    const TOOL: &str = "System/Library/LaunchDaemons/com.anathema.bluetool.plist";
    let guest = |f: &str| fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/m27/r273/pipeline/guest").join(f)).unwrap();
    let (program, bt, tool) = (guest("anathema-btstub"), guest("com.anathema.btstub.plist"), guest("com.anathema.bluetool.plist"));
    // what 0.1.3 and 0.1.4 have
    let before = format!("<plist version=\"1.0\"><dict><key>ProgramArguments</key><array><string>/{OLD_AT}</string></array><key>UserName</key><string>nobody</string></dict></plist>");
    // each file comes from the kit, or the update would bring a job without its program
    let kit = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/release/kit-files.txt")).unwrap();
    for f in [NEW_AT, BT, TOOL] {
        assert!(kit.contains(&format!("\nfiles/{f}\trepo ")), "{f} is not in kit-files.txt");
    }
    // the user, the program's path and what lies there, of each of the two jobs that is there
    let jobs = |m: &Mac| -> Vec<(bool, String, Option<Vec<u8>>)> {
        let read = |j: &str| plist::Value::from_file(m.root().join(j)).ok().and_then(plist::Value::into_dictionary);
        [BT, TOOL].iter().filter_map(|j| read(j)).map(|d| {
            let at = d["ProgramArguments"].as_array().unwrap()[0].as_string().unwrap()[1..].to_string();
            (!d.contains_key("UserName"), at.clone(), fs::read(m.root().join(at)).ok())
        }).collect()
    };
    for app_is_new in [false, true] {
        let in_the_app_folder = if app_is_new { program.clone() } else { b"the program of 0.1.4".to_vec() };
        let mac = || {
            let mut m = Mac::new();
            let laid = Paths::new(&m.root()).whole_system().join("0.1.3/files");
            fs::write(m.root().join(OLD_AT), &in_the_app_folder).unwrap();
            fs::write(m.root().join(BT), &before).unwrap();
            for (f, new, old, mode) in [(BT, &bt, vec![sha(before.as_bytes())], 0), (TOOL, &tool, vec![], 0o644), (NEW_AT, &program, vec![], 0o755)] {
                fs::write(laid.join(f), new).unwrap();
                m.parts.files.push(Part { was: None, path: format!("/{f}"), old, new: Some(sha(new)), mode, own: f == NEW_AT });
            }
            m.ready();
            m
        };
        let old = vec![(false, OLD_AT.to_string(), Some(in_the_app_folder.clone()))];
        let new = vec![(true, NEW_AT.to_string(), Some(program.clone())), (false, NEW_AT.to_string(), Some(program.clone()))];
        let go = |m: &Mac, cut| m.run("a", cut, |s| s.begin(true).and_then(|_| s.exchange()).unwrap()).1;
        let back = |m: &Mac, cut| m.run("c", cut, |s| s.undo().unwrap()).1;
        // the old one never as root, at no moment
        let safe = |m: &Mac, at: &str| for (root, path, there) in jobs(m) {
            assert!(!root || path == NEW_AT && there.is_none_or(|t| t == program), "{at}: root runs /{path}");
        };
        let m = mac();
        assert_eq!(jobs(&m), old);
        let steps = go(&m, None);
        assert_eq!(jobs(&m), new);
        assert_eq!(fs::metadata(m.root().join(NEW_AT)).unwrap().mode() & 0o7777, 0o755);
        let steps_back = back(&m, None);
        assert_eq!(jobs(&m), old);
        assert!(!m.root().join(NEW_AT).exists());
        for n in 0..steps {
            let m = mac();
            go(&m, Some(n));
            safe(&m, &format!("cut {n} of {steps}"));
            starts(&m, BootFiles::Old);
            assert_eq!(jobs(&m), old, "cut {n} of {steps}");
        }
        for n in 0..steps_back {
            let m = mac();
            go(&m, None);
            back(&m, Some(n));
            safe(&m, &format!("cut {n} of {steps_back} on the way back"));
            starts(&m, BootFiles::Old);
            assert_eq!(jobs(&m), old, "cut {n} of {steps_back} on the way back");
        }
    }
}
