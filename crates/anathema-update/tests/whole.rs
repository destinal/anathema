//! The update of the whole system as a Mac goes through it: the app's request, then loader and helper at every start.
//! Boot files, system files and login keychain must end on one version, wherever the power goes and whoever takes the
//! update back. And at no start may the loader meet a pair of files that does not start: a new loader with an old
//! collection, or a collection whose list lacks a program that is on the disk.
#![cfg(unix)]
mod common;
use anathema_update::state::Paths;
use anathema_update::system::{Stage, System};
use anathema_update::updater::{Outcome, Updater};
use anathema_xboot::update::{Esp, Outcome as Loader};
use common::image::{start, Image};
use common::power::*;
use common::*;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering::SeqCst};

const N: usize = 4;
/// 0.2.0 replaces build 0 of the programs by build 1, 0.3.0 that by build 2, and so on ([`Pc::step`])
const VERSIONS: [&str; 4] = ["0.1.0", "0.2.0", "0.3.0", "0.4.0"];
const V: &str = VERSIONS[1];
const KC: &str = "Users/ada/Library/Keychains/login.keychain-db";
const ALL: isize = isize::MAX;

fn p(i: usize, build: u8) -> Vec<u8> {
    program(&format!("com.apple.p{i}"), build, "anchor apple")
}
fn hashes(builds: &[u8]) -> Vec<[u8; 20]> {
    builds.iter().flat_map(|b| (0..N).map(|i| cdhash(&p(i, *b)))).collect()
}

/// The Metal layer's marks: of the version before, and of the update.
const OLD: &str = "0123456789abcdef";
const NEW: &str = "fedcba9876543210";
const MARKS: [&str; 4] = [OLD, NEW, "00112233445566aa", "00112233445566bb"];
const JOB: &str = "System/Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist";
/// where the version before has it; the first update moves it
const OLD_JOB: &str = "Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist";
/// a person's own job beside it
const THEIRS: &str = "Library/LaunchDaemons/org.example.theirs.plist";

fn with_mark(mut kc: Vec<u8>, mark: &str) -> Vec<u8> {
    kc.extend(format!("\0/System/Library/Extensions/AnathemaMetal-{mark}.bundle/Contents/MacOS/AnathemaMetalGate\0").bytes());
    kc
}
fn old_kc() -> Vec<u8> {
    with_mark(standard_files()[1].1.clone(), OLD)
}
fn new_kc(list: &[[u8; 20]]) -> Vec<u8> {
    kc_of(0, list)
}
fn kc_of(step: usize, list: &[[u8; 20]]) -> Vec<u8> {
    with_mark(collection(12 + step as u8, list), MARKS[step + 1])
}
/// path, what is in it, mode; the last two are links, one to the other
fn layer(mark: &str) -> Vec<(String, Vec<u8>, u32)> {
    let (v, m, b) = (format!("/System/Library/Extensions/AnathemaMetal-{mark}.bundle/Contents/Resources/Vulkan/lib"), format!("/Library/Anathema/Metal-{mark}"), format!("/System/Library/Extensions/AnathemaMetal-{mark}.bundle/Contents"));
    [(format!("{v}/libvulkan_virtio.dylib"), 0o755), (format!("{v}/libvulkan_lvp.dylib"), 0o755), (format!("{m}/metalshaders"), 0o755), (format!("{m}/pipelines.txt"), 0o644), (format!("{b}/MacOS/AnathemaMetalGate"), 0o755), (format!("{b}/Frameworks/libanametal.dylib"), 0o755)]
        .into_iter()
        .map(|(p, mode)| (p.clone(), p.into_bytes(), mode))
        .chain([(format!("{v}/libvulkan.1.dylib"), b"libvulkan_lvp.dylib".to_vec(), 0), (format!("{v}/libvulkan.dylib"), b"libvulkan.1.dylib".to_vec(), 0)])
        .collect()
}
/// the installed boot files that are not among the standard ones
fn boot_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![(MENU_FILE, MENU.into()), ("anathema/xcp3.bin", vec![33; 900]), ("anathema/xcp.bin", vec![35; 300]), ("anathema/xcp2.bin", vec![36; 300]), ("anathema/xmark.bin", vec![37; 300])]
}
/// the ones the new system was started with: loader and xcp3.bin come with the update
fn boot_json(step: usize) -> serde_json::Value {
    let h = |b: &[u8]| sha_hex(b);
    let old = |p: &str| h(&boot_files().into_iter().chain(standard_files()).find(|f| f.0 == p).unwrap().1);
    json!({"EFI/BOOT/BOOTX64.EFI": h(&fake_loader(11 + step as u8, 4000)), "anathema/xcp3.bin": h(&[34 + step as u8; 900]), "anathema/xcp.bin": old("anathema/xcp.bin"),
        "anathema/xcp2.bin": old("anathema/xcp2.bin"), "anathema/xmark.bin": old("anathema/xmark.bin"), "anathema/xkernel": old("anathema/xkernel")})
}
fn layer_json(mark: &str) -> serde_json::Value {
    let files: Vec<_> = layer(mark).into_iter().map(|(p, d, mode)| if mode == 0 { json!({"path": p, "link": String::from_utf8(d).unwrap()}) } else { json!({"path": p, "sha256": sha_hex(&d), "mode": mode}) }).collect();
    json!({"mark": mark, "files": files})
}
fn put_layer(root: &std::path::Path, mark: &str, links: bool) {
    for (p, d, mode) in layer(mark).into_iter().filter(|x| links || x.2 != 0) {
        let at = root.join(&p[1..]);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        if mode == 0 {
            std::os::unix::fs::symlink(String::from_utf8(d).unwrap(), &at).unwrap();
        } else {
            fs::write(&at, d).unwrap();
            fs::set_permissions(&at, fs::Permissions::from_mode(if links { mode } else { 0o600 })).unwrap();
        }
    }
}

/// Windows is first in this PC's start menu, as its installer wrote it.
const MENU: &str = "default=other\nname=Windows on a drive\npart=0102030405060708090a0b0c0d0e0f10\npath=\\EFI\\Microsoft\\Boot\\bootmgfw.efi\n";
const MENU_FILE: &str = "anathema/start.cfg";

struct Pc {
    env: Env,
    mem: Mem,
    started: Cell<usize>,
    /// how often the helper did its own work of a start
    begun: Cell<usize>,
    /// the collection the running kernel came with: the one list of programs it goes by until the next start
    runs: RefCell<Vec<u8>>,
    /// the update that is tried now is the one from VERSIONS[step] to the next
    step: Cell<usize>,
    /// somebody is logged in when the files are to be moved
    person: Cell<bool>,
    free: Cell<u64>,
    /// somebody else fills the drive: it is full as soon as this file is there
    fills: RefCell<Option<PathBuf>>,
}

impl Pc {
    /// 0.1.0, whose collection knows no list, with the new system files prepared and the update handed over.
    fn new() -> Pc {
        let pc = Pc::with_list(&hashes(&[0, 1]));
        fs::write(pc.env.root().join(KC), "kc old").unwrap();
        pc
    }
    fn with_list(list: &[[u8; 20]]) -> Pc {
        let env = Env::new();
        for d in ["usr/bin", "Users/ada/Library/Keychains"] {
            fs::create_dir_all(env.root().join(d)).unwrap();
        }
        let mut files = standard_files();
        files.extend(boot_files());
        files[1].1 = old_kc();
        fs::create_dir_all(env.root().join("Library/LaunchDaemons")).unwrap();
        fs::create_dir_all(env.root().join("System/Library/LaunchDaemons")).unwrap();
        fs::write(env.root().join(OLD_JOB), OLD).unwrap();
        fs::write(env.root().join(THEIRS), "theirs").unwrap();
        put_layer(&env.root(), OLD, true);
        fs::create_dir_all(env.root().join(format!("Library/Anathema/Shaders-{OLD}/card"))).unwrap();
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (*p, d.as_slice())).collect();
        let pc = Pc { env, mem: make_fat(fatfs::FatType::Fat16, 16, &refs), started: Cell::new(0), begun: Cell::new(0), runs: RefCell::new(old_kc()), step: Cell::new(0), person: Cell::new(false), free: Cell::new(3 << 30), fills: RefCell::new(None) };
        fs::create_dir_all(pc.laid("")).unwrap();
        for i in 0..N {
            fs::write(pc.at(i), p(i, 0)).unwrap();
        }
        pc.hand_over(list);
        pc
    }
    fn hand_over(&self, list: &[[u8; 20]]) {
        let (s, mut parts) = (self.step.get(), Vec::new());
        let (v, build, marks) = (VERSIONS[s + 1], s as u8, &MARKS[s..]);
        for i in 0..N {
            fs::write(self.laid(&format!("p{i}")), p(i, build + 1)).unwrap();
            parts.push(json!({"path": format!("/usr/bin/p{i}"), "old": [sha_hex(&p(i, build))], "new": sha_hex(&p(i, build + 1))}));
        }
        let whole = Paths::new(self.env.root()).whole_system().join(v);
        let job = whole.join("files").join(JOB);
        fs::create_dir_all(job.parent().unwrap()).unwrap();
        fs::write(job, marks[1]).unwrap();
        let mut e = json!({"path": format!("/{JOB}"), "old": [sha_hex(marks[0].as_bytes())], "new": sha_hex(marks[1].as_bytes())});
        if s == 0 {
            e["was"] = format!("/{OLD_JOB}").into();
        }
        parts.push(e);
        put_layer(&whole.join("kit/layer"), marks[1], false);
        let parts = serde_json::to_vec(&json!({"format": 1, "version": v, "files": parts, "layer": layer_json(marks[1]), "boot": boot_json(s)})).unwrap();
        self.stage(v, vec![
            UpFile { name: "BOOTX64.EFI", target: "esp:EFI/BOOT/BOOTX64.EFI", component: "loader", data: fake_loader(11 + build, 4000) },
            UpFile { name: "xcp3.bin", target: "esp:anathema/xcp3.bin", component: "other", data: vec![34 + build; 900] },
            UpFile { name: "parts.json", target: "system:parts.json", component: "system", data: parts },
            UpFile { name: "xkc.bin", target: "esp:anathema/xkc.bin", component: "kexts", data: kc_of(s, list) },
        ]);
    }
    /// The update before is in place; the next one is prepared and handed over, its list knows only its own programs.
    fn next(&self) {
        self.step.set(self.step.get() + 1);
        fs::create_dir_all(self.laid("")).unwrap();
        self.hand_over(&hashes(&[self.step.get() as u8 + 1]));
    }
    /// The builds of the programs a collection lists.
    fn builds(kc: &[u8]) -> Vec<u8> {
        let l = listed(kc);
        (0..5).filter(|b| hashes(&[*b]).iter().all(|h| l.contains(h))).collect()
    }
    fn stage(&self, version: &str, up: Vec<UpFile>) {
        write_update(&self.env.staged("up"), &manifest_json(version, Some("0.1.0"), &up), &up);
    }
    fn at(&self, i: usize) -> PathBuf {
        self.env.root().join(format!("usr/bin/p{i}"))
    }
    fn laid(&self, f: &str) -> PathBuf {
        Paths::new(self.env.root()).whole_system().join(VERSIONS[self.step.get() + 1]).join("files/usr/bin").join(f)
    }
    /// One run of the helper with so many writes of power, to whichever disk. None: cut off. And how often it restarted.
    fn helper<T>(&self, session: &str, power: isize, f: impl FnOnce(&Updater) -> T) -> (Option<T>, usize) {
        let (pw, restarts) = (Power::new(power), Cell::new(0));
        let (disk, step, again) = (Disk(self.mem.clone(), &pw), || pw.write(), || restarts.set(restarts.get() + 1));
        let mut u = Updater::new(self.env.root(), key().verifying_key(), &disk);
        let (at_first, held) = (self.new_ones(), Cell::new(false));
        let hold = || {
            assert_eq!(self.new_ones(), at_first, "files moved while people could log in");
            held.set(true);
            !self.person.get()
        };
        let free = |_: &std::path::Path| Some(if self.fills.borrow().as_ref().is_some_and(|f| f.exists()) { 499_999_999 } else { self.free.get() });
        (u.session, u.before_write, u.restart, u.hold, u.free) = (session.into(), &step, &again, &hold, &free);
        // the helper's own work at a start writes files the update lists
        let begins = || {
            assert!([0, N].contains(&self.new_ones()), "at work while files are on their way");
            assert!(!matches!(self.stage_now(), Some(Stage::Exchanging | Stage::GoingBack)));
            self.begun.set(self.begun.get() + 1);
        };
        u.each_start = &begins;
        let r = (catch_unwind(AssertUnwindSafe(|| f(&u))).ok(), restarts.get());
        self.programs_may_run();
        // launchd starts what lies there: wherever the power went, the job is in one of the two places
        assert_eq!([JOB, OLD_JOB].iter().filter(|j| self.env.root().join(j).exists()).count(), 1, "a job twice or not at all");
        assert_eq!(fs::read_to_string(self.env.root().join(THEIRS)).unwrap(), "theirs");
        r
    }
    /// macOS starts programs all the time, for a restart too. One the running kernel does not list is refused, and then
    /// nothing but the power switch helps (seen on 0.1.3).
    fn programs_may_run(&self) {
        let kc = self.runs.borrow();
        if *kc == old_kc() {
            return; // 0.1.0 asks nobody
        }
        let l = listed(&kc);
        assert!((0..N).all(|i| l.contains(&cdhash(&fs::read(self.at(i)).unwrap()))), "the running kernel refuses a program");
    }
    fn new_ones(&self) -> usize {
        (0..N).filter(|i| fs::read(self.at(*i)).unwrap() == p(*i, self.step.get() as u8 + 1)).count()
    }
    fn apply(&self, power: isize) -> Option<Outcome> {
        let dir = self.env.staged("up");
        self.helper("one", power, |u| u.apply(dir.to_str().unwrap())).0
    }
    fn stage_now(&self) -> Option<Stage> {
        let s = System { paths: Paths::new(self.env.root()), session: String::new(), first_uid: 501, before_write: &|| (), forget_items: &|_, _| (), login_list: &|| (), pmset: &|_| None, apps: anathema_update::system::NO_BOXES, cards: anathema_update::firmware::NO_CARDS };
        s.stage().unwrap().map(|x| x.1)
    }
    fn menu_changed(&self) -> bool {
        self.env.root().join("Library/Anathema/Updates/other-first").exists()
    }
    /// A start with an update or an undo half done must not end in the other system.
    fn menu(&self) {
        let on = snapshot(&self.mem);
        let under_way = ["anathema/update-pending", "anathema/update-rolled-back"].iter().any(|f| on.contains_key(*f));
        let says = String::from_utf8(on[MENU_FILE].clone()).unwrap();
        if under_way || matches!(self.stage_now(), Some(Stage::Exchanging | Stage::GoingBack | Stage::New)) {
            assert_eq!(says, MENU.replace("default=other", "default=macos"), "{:?}: the PC starts the other system", self.stage_now());
        }
    }
    /// The loader, with what it is about to start looked at. False: it went back and resets.
    fn loader(&self) -> bool {
        self.menu();
        let mut esp = Image(self.mem.clone());
        let loader = esp.read("EFI/BOOT/BOOTX64.EFI").unwrap() == fake_loader(11 + self.step.get() as u8, 4000);
        if start(&mut esp) == Loader::RolledBack {
            return false;
        }
        let kc = esp.read("anathema/xkc.bin").unwrap();
        let (s, listing) = (self.step.get() as u8, kc != old_kc());
        // a collection's first bytes say whose it is
        assert!(listing && kc[0] == 12 + s || !loader && esp.read("anathema/xcp3.bin").unwrap() == [33 + s; 900], "a new loader or new policies with the old collection");
        if listing {
            assert!((0..N).all(|i| listed(&kc).contains(&cdhash(&fs::read(self.at(i)).unwrap()))), "a program is not on the list");
        }
        self.layers_of(std::slice::from_ref(&kc));
        self.runs.replace(kc);
        true
    }
    /// Every mark in these collections has its folders, whole.
    fn layers_of(&self, kcs: &[Vec<u8>]) -> BTreeSet<String> {
        let mut marks = BTreeSet::new();
        kcs.iter().for_each(|b| anathema_update::layer::marks_in(b, &mut marks));
        for m in &marks {
            for (p, d, mode) in layer(m) {
                let mut at = self.env.root().join(&p[1..]);
                // a layer from before the drivers were in the bundle, all of it or none
                let before = self.env.root().join(format!("Library/Anathema/Vulkan-{m}"));
                if let (true, Some((_, r))) = (before.is_dir(), p.split_once("/Resources/Vulkan/")) {
                    at = before.join(r);
                }
                if mode == 0 {
                    assert_eq!(fs::read_link(&at).unwrap().to_str().unwrap().as_bytes(), d);
                } else {
                    assert_eq!(fs::read(&at).unwrap(), d, "{p}");
                    assert_eq!(fs::metadata(&at).unwrap().permissions().mode() & 0o7777, mode, "{p}");
                }
            }
            assert!(self.env.root().join(format!("Library/Anathema/Shaders-{m}")).is_dir());
        }
        marks
    }
    /// The marks of the folders on the disk; "." for what is left under a temporary name.
    fn marks_here(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for d in ["Library/Anathema", "System/Library/Extensions"] {
            for n in fs::read_dir(self.env.root().join(d)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()) {
                if n.starts_with('.') {
                    out.insert(".".into());
                } else if let Some((_, m)) = n.split_once('-').filter(|x| ["Vulkan", "Metal", "Shaders", "AnathemaMetal"].contains(&x.0)) {
                    out.insert(m.trim_end_matches(".bundle").into());
                }
            }
        }
        out
    }
    /// After the last restart: the layers of all collections on the boot partition, and no other.
    fn only_needed_layers(&self) {
        let on: Vec<Vec<u8>> = snapshot(&self.mem).into_iter().filter(|(p, _)| p.starts_with("anathema/")).map(|x| x.1).collect();
        let named = self.layers_of(&on);
        if self.stage_now().is_some() {
            assert_eq!(self.marks_here(), named);
        }
    }
    /// Loader and helper until nobody restarts any more. How many restarts the helper asked for.
    fn starts(&self) -> usize {
        for i in 0..8 {
            while !self.loader() {}
            self.started.set(self.started.get() + 1);
            let begun = self.begun.get();
            let restarts = self.helper(&format!("start {}", self.started.get()), ALL, |u| u.process_queue()).1;
            assert!(self.begun.get() - begun <= 1, "the work of a start done twice");
            if restarts == 0 {
                assert_eq!(self.begun.get() - begun, 1, "the work of a start left out");
                self.only_needed_layers();
                return i;
            }
        }
        panic!("restarts for ever");
    }
    fn is(&self, new: bool, at: &str) {
        // an undo gone on with after a power cut counts the start it ends in: the menu is as before one start later
        if self.menu_changed() {
            assert_eq!(self.starts(), 0, "{at}: not at an end");
        }
        let s = self.step.get();
        let b = s as u8;
        let all: Vec<bool> = (0..N).map(|i| fs::read(self.at(i)).unwrap() == p(i, b + 1)).collect();
        assert_eq!(all, [new; N], "{at}: system files");
        let on = snapshot(&self.mem);
        let boot = [on["efi/boot/bootx64.efi"] == fake_loader(11 + b, 4000), on["anathema/xkc.bin"][0] == 12 + b, on["anathema/xcp3.bin"] == [34 + b; 900]];
        assert_eq!(boot, [new; 3], "{at}: boot files");
        assert_eq!(self.env.install()["system"], VERSIONS[s + new as usize], "{at}: record");
        assert!(!on.contains_key("anathema/update-pending"), "{at}: still pending");
        assert_eq!(String::from_utf8(on[MENU_FILE].clone()).unwrap(), MENU, "{at}: the start menu's settings");
        if self.stage_now().is_some_and(|s| s != Stage::Ready) {
            let now = self.stage_now().unwrap();
            // given up before it began: the journal is still the one of the update before
            let before = !new && s > 0 && now == Stage::Confirmed;
            assert!(now == if new { Stage::Confirmed } else { Stage::Old } || before, "{at}: {now:?}");
        }
    }
    fn keychain(&self) -> String {
        fs::read_to_string(self.env.root().join(KC)).unwrap()
    }
}

/// `f` for each of 0..all, on every processor: each has a Mac of its own.
/// How many writes a run may need fewer than the counted one: fatfs writes a directory entry only when its time, which goes
/// in steps of 2 s, has changed, so the count depends on the clock (247 to 252 seen for one undo).
const CLOCK: isize = 16;

/// A run cut at write `n` of `all`: it was cut off, or it needed fewer writes than counted and got through as it should.
fn cut_due<T: PartialEq + std::fmt::Debug>(got: Option<T>, through: T, n: isize, all: isize) {
    if let Some(got) = got {
        assert!(n + CLOCK >= all, "finished although the power was to go after {n} of {all} writes");
        assert_eq!(got, through, "cut {n} of {all}");
    }
}

fn each(all: isize, f: impl Fn(isize) + Sync) {
    let next = AtomicIsize::new(0);
    let some = || while let Some(n) = Some(next.fetch_add(1, SeqCst)).filter(|n| *n < all) { f(n) };
    std::thread::scope(|s| (0..std::thread::available_parallelism().map_or(1, |n| n.get())).for_each(|_| drop(s.spawn(some))));
}

/// Writes to both disks in a run of `f` that gets through.
fn writes(pc: &Pc, f: impl FnOnce(&Updater)) -> isize {
    let pw = Power::new(ALL);
    let (disk, step) = (Disk(pc.mem.clone(), &pw), || pw.write());
    let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
    (u.session, u.before_write) = ("count".into(), &step);
    f(&u);
    ALL - pw.left.load(SeqCst)
}

/// The loader's count of starts that nobody confirmed.
fn tries(pc: &Pc) -> Option<char> {
    String::from_utf8(snapshot(&pc.mem).get("anathema/update-pending")?.clone()).unwrap().split_once("\ntries=")?.1.chars().next()
}

/// macOS can't start from a full drive, whatever its version (tzinit fails, the kernel panics): seen in a VM.
#[test]
fn a_full_drive_is_never_sent_into_a_restart() {
    let pc = Pc::new();
    let says = |what: &str| assert!(pc.env.status()["message"].as_str().unwrap().contains(what), "{}", pc.env.status());
    let full = 23 << 20;
    pc.free.set(full);
    let before = snapshot(&pc.mem);
    assert_eq!(pc.apply(ALL), Some(Outcome::Failed));
    says("Nothing was changed");
    assert!(snapshot(&pc.mem) == before, "the boot files changed");
    pc.free.set(3 << 30);
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    // full only now: people get in and can make room, however often they try
    pc.free.set(full);
    for session in ["two", "3rd", "4th", "5th"] {
        assert!(pc.loader(), "{session}: the loader gave the update up");
        assert_eq!(pc.helper(session, ALL, |u| u.process_queue()), (Some(vec![Outcome::Nothing]), 0), "{session}");
        assert_eq!((pc.stage_now(), pc.new_ones(), tries(&pc)), (Some(Stage::Exchanging), 0, Some('0')), "{session}");
        says("is not finished yet");
    }
    pc.free.set(3 << 30);
    assert!(pc.loader());
    assert_eq!(pc.helper("6th", ALL, |u| u.process_queue()).1, 1);
    says("is installed");
    pc.starts();
    pc.is(true, "with room again");
    // an undo restarts too
    pc.free.set(full);
    let requests = Paths::new(pc.env.root()).requests();
    fs::create_dir_all(&requests).unwrap();
    fs::write(requests.join("undo.json"), r#"{"action":"rollback"}"#).unwrap();
    assert_eq!(pc.helper("undo", ALL, |u| u.process_queue()), (Some(vec![Outcome::Failed]), 0));
    says("Nothing was changed");
    pc.is(true, "no undo on a full drive");
}

/// Automatic login is as fast as the helper: what the person has open must not go with a restart nobody told them of.
#[test]
fn with_somebody_logged_in_the_files_wait_for_the_next_start() {
    for undo in [false, true] {
        let pc = Pc::new();
        assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
        pc.person.set(true);
        // more often than the loader lets an update try
        for session in ["two", "3rd", "4th", "5th", "6th"] {
            assert!(pc.loader(), "{session}: the loader gave the update up");
            for _ in 0..2 {
                assert_eq!(pc.helper(session, ALL, |u| u.process_queue()), (Some(vec![Outcome::Nothing]), 0), "{session}");
            }
            assert_eq!((pc.stage_now(), pc.new_ones(), tries(&pc)), (Some(Stage::Exchanging), 0, Some('0')), "{session}");
        }
        fs::write(pc.env.root().join(KC), "kc with a password saved since").unwrap();
        if undo {
            assert_eq!(pc.helper("6th", ALL, |u| u.rollback()).0, Some(Outcome::Done));
            assert!(pc.loader());
            pc.helper("7th", ALL, |u| u.process_queue());
            assert_eq!((pc.stage_now(), pc.new_ones()), (Some(Stage::Old), 0));
        } else {
            pc.person.set(false);
            assert!(pc.loader());
            assert_eq!(pc.helper("7th", ALL, |u| u.process_queue()).1, 1);
            assert_eq!((pc.stage_now(), pc.new_ones()), (Some(Stage::New), N));
        }
        assert_eq!(pc.keychain(), "kc with a password saved since");
    }
}

/// After a cut in the middle there is no waiting: one half of each system is worse than the question to restart.
#[test]
fn half_moved_files_do_not_wait_for_anybody() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert!(pc.loader());
    let mut power = 1;
    while pc.new_ones() == 0 {
        pc.helper("two", power, |u| u.process_queue());
        power += 1;
    }
    assert!(pc.new_ones() < N);
    pc.person.set(true);
    assert!(pc.loader());
    assert_eq!(pc.helper("3rd", ALL, |u| u.process_queue()).1, 1);
    assert_eq!((pc.stage_now(), pc.new_ones()), (Some(Stage::New), N));
}

/// Setup Assistant must not ask people who have had their account since before the update.
#[test]
fn who_has_logged_in_before_is_not_asked_again() {
    use std::os::unix::fs::symlink;
    let pc = Pc::new();
    let r = |s: &str| pc.env.root().join("Users").join(s);
    let person = |name: &str| {
        fs::create_dir_all(r(name).join("Library/Keychains")).unwrap();
        fs::write(r(name).join("Library/Keychains/login.keychain-db"), "kc").unwrap();
    };
    for name in ["bea", "carl", "dora", "Shared", "elsewhere"] {
        person(name);
    }
    fs::write(r("carl/.skipbuddy"), "carl's own").unwrap();
    symlink("target", r("dora/.skipbuddy")).unwrap();
    fs::create_dir_all(r("neverin/Library")).unwrap();
    fs::rename(r("elsewhere"), pc.env.root().join("elsewhere")).unwrap();
    symlink("../elsewhere", r("linked")).unwrap();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert!(!r("ada/.skipbuddy").exists(), "the old system needs none");
    assert!(pc.loader());
    assert_eq!(pc.helper("two", ALL, |u| u.process_queue()).1, 1);
    for name in ["ada", "bea"] {
        let m = fs::symlink_metadata(r(name).join(".skipbuddy")).unwrap_or_else(|e| panic!("{name}: {e}"));
        let home = fs::metadata(r(name)).unwrap();
        assert!(m.is_file() && m.len() == 0 && m.mode() & 0o777 == 0o600 && (m.uid(), m.gid()) == (home.uid(), home.gid()), "{name}");
    }
    assert_eq!(fs::read(r("carl/.skipbuddy")).unwrap(), b"carl's own");
    assert!(fs::symlink_metadata(r("dora/.skipbuddy")).unwrap().is_symlink() && !r("dora/target").exists());
    for name in ["neverin", "Shared", "linked"] {
        assert!(!r(name).join(".skipbuddy").exists(), "{name}");
    }
}

#[test]
fn an_update_without_a_cut_takes_two_restarts() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    let nothing_moved = |at: &str| {
        assert_eq!(pc.stage_now(), Some(Stage::Exchanging), "{at}");
        assert!((0..N).all(|i| fs::read(pc.at(i)).unwrap() == p(i, 0)), "{at}: a system file changed under the old kernel");
    };
    nothing_moved("installed");
    // launchd may start the helper again before the restart
    assert_eq!(pc.helper("one", ALL, |u| u.process_queue()), (Some(vec![Outcome::Nothing]), 0));
    nothing_moved("the helper again");
    // the first start changes the files over, and is no proof of anything
    assert!(pc.loader());
    assert_eq!(pc.helper("two", ALL, |u| u.process_queue()).1, 1);
    assert_eq!((pc.stage_now(), tries(&pc)), (Some(Stage::New), Some('0')));
    // woken once more before the PC is down: no login counts yet, only the restart is left
    assert_eq!(pc.helper("two", ALL, |u| u.process_queue()).1, 1);
    assert_ne!(pc.env.status()["state"], "confirmed");
    assert_eq!(pc.starts(), 0);
    assert!(!pc.menu_changed());
    pc.is(true, "updated");
    assert_eq!(pc.keychain(), "kc old");
    // what the app's question before an undo goes by
    assert_eq!(pc.env.install()["previous"]["keychain"], true);
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    assert!(pc.env.install()["previous"].is_null());
    assert!(pc.menu_changed());
    pc.starts();
    assert!(!pc.menu_changed());
    pc.is(false, "undone");
}

#[test]
fn a_cut_at_every_write_of_the_whole_update() {
    let pc = Pc::new();
    let all = writes(&pc, |u| assert_eq!(u.apply(pc.env.staged("up").to_str().unwrap()), Outcome::Done));
    let [old, new, finished] = [0; 3].map(AtomicUsize::new);
    each(all, |n| {
        let pc = Pc::new();
        cut_due(pc.apply(n), Outcome::Done, n, all);
        // what the drive holds by then says which way it goes
        let moved = fs::read(pc.at(0)).unwrap() == p(0, 1);
        assert!(!moved, "cut {n}: moved under the old kernel");
        let restarts = pc.starts();
        assert!(restarts <= 1, "cut {n}: {restarts} restarts");
        let is_new = pc.env.install()["system"] == V;
        pc.is(is_new, &format!("cut {n} of {all}"));
        assert_eq!(pc.keychain(), "kc old", "cut {n}");
        // the app shows what stands there, and nobody works on it any more
        let says = fs::read_to_string(pc.env.root().join("Library/Anathema/Updates/status.json")).unwrap_or_default();
        assert!(!says.contains("\"working\""), "cut {n}: {says}");
        if is_new {
            new.fetch_add(1, SeqCst);
            finished.fetch_add(restarts, SeqCst);
        } else {
            old.fetch_add(1, SeqCst);
            assert!(says.contains("was interrupted"), "cut {n}: {says}");
            // the person tries again
            if n % 16 == 0 {
                assert_eq!(pc.helper("again", ALL, |u| u.apply(pc.env.staged("up").to_str().unwrap())).0, Some(Outcome::Done), "after cut {n}: {}", pc.env.status());
                assert_eq!(pc.starts(), 1);
                pc.is(true, &format!("second try after cut {n}"));
            }
        }
    });
    let [old, new, finished] = [old, new, finished].map(|x| x.into_inner());
    println!("{all} cuts: {old} old, {new} new, {finished} of them with one more restart");
    // the last writes are the record's: all else is done, and the next start goes on
    assert!(old > 100 && new > 0 && finished == new, "{old} {new} {finished}");
}

/// The start that changes the files over, cut at every write, once and at every start.
#[test]
fn a_cut_at_every_write_of_the_exchange() {
    let installed = || {
        let pc = Pc::new();
        assert_eq!(pc.apply(ALL), Some(Outcome::Done));
        assert!(pc.loader());
        pc
    };
    let first = installed();
    let all = writes(&first, |u| drop(u.process_queue()));
    assert_eq!(first.stage_now(), Some(Stage::New));
    let [mixed, back] = [0; 2].map(AtomicUsize::new);
    each(all, |n| {
        let pc = installed();
        cut_due(pc.helper("two", n, |u| u.process_queue()).0.map(|o| o.iter().all(|o| *o == Outcome::Done)), true, n, all);
        let moved = (0..N).filter(|i| fs::read(pc.at(*i)).unwrap() == p(*i, 1)).count();
        mixed.fetch_add((moved > 0 && moved < N) as usize, SeqCst);
        assert!(pc.starts() <= 1, "cut {n}");
        pc.is(true, &format!("cut {n} of {all}"));
        // the power goes at every start: the loader gives up, and all is as it was
        let pc = installed();
        for i in 0..8 {
            if pc.helper(&format!("again {i}"), n.min(3), |u| u.process_queue()).0.is_some() || !pc.loader() {
                break;
            }
        }
        pc.starts();
        let new = pc.env.install()["system"] == V;
        pc.is(new, &format!("cut {n} of {all} again and again"));
        back.fetch_add(!new as usize, SeqCst);
    });
    let (mixed, back) = (mixed.into_inner(), back.into_inner());
    println!("{all} cuts: {mixed} with files of both versions, {back} given up by the loader");
    assert!(mixed >= N - 1 && back > 0, "{mixed} {back}");
}

/// Without the number of this start the helper could take the old kernel for the new one.
#[test]
fn no_exchange_when_starts_cannot_be_told_apart() {
    let pc = Pc::new();
    assert_eq!(pc.helper("", ALL, |u| u.apply(pc.env.staged("up").to_str().unwrap())).0, Some(Outcome::Failed));
    assert!(pc.env.status()["message"].as_str().unwrap().contains("Nothing was changed"), "{}", pc.env.status());
    assert_eq!(pc.starts(), 0);
    pc.is(false, "refused");
}

/// The boot partition takes no more writes from the n-th on, or not that one.
#[test]
fn a_boot_partition_that_fails_leaves_the_old_system() {
    let count = Opener::new(Pc::new().mem);
    let run = |pc: &Pc, op: &Opener| {
        let mut u = Updater::new(pc.env.root(), key().verifying_key(), op);
        u.session = "one".into();
        u.apply(pc.env.staged("up").to_str().unwrap())
    };
    let pc = Pc::new();
    assert_eq!(run(&pc, &Opener { mem: pc.mem.clone(), writes: count.writes.clone(), ..Opener::new(pc.mem.clone()) }), Outcome::Done);
    let all = count.writes.load(SeqCst);
    let failed = AtomicUsize::new(0);
    each(all as isize, |n| {
        let n = n as usize;
        for for_good in [false, true] {
            let pc = Pc::new();
            let (at, from) = if for_good { (None, Some(n)) } else { (Some(n), None) };
            let op = Opener { fail_at: at, fail_from: from, ..Opener::new(pc.mem.clone()) };
            let o = run(&pc, &op);
            let at = format!("write {n} of {all} fails, for good {for_good}");
            if o == Outcome::Failed && !for_good {
                assert!((0..N).all(|i| fs::read(pc.at(i)).unwrap() == p(i, 0)), "{at}");
            }
            pc.starts();
            let new = pc.env.install()["system"] == V;
            pc.is(new, &at);
            assert!(!(new && o == Outcome::Failed && !for_good), "{at}: said to have failed, and is there");
            failed.fetch_add((o == Outcome::Failed) as usize, SeqCst);
        }
    });
    let failed = failed.into_inner();
    assert!(failed > 50, "{failed}");
}

#[test]
fn when_the_loader_goes_back_the_system_follows() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    // saved after the click: an undo keeps it
    fs::write(pc.env.root().join(KC), "kc old, one more").unwrap();
    assert!(pc.loader());
    assert_eq!(pc.helper("two", ALL, |u| u.process_queue()).1, 1);
    // a login that nobody confirmed has already changed the keychain
    fs::write(pc.env.root().join(KC), "kc new").unwrap();
    for n in 1..=3 {
        assert_eq!(start(&mut Image(pc.mem.clone())), Loader::Counted(n));
    }
    assert_eq!(pc.starts(), 1);
    pc.is(false, "after the loader");
    assert_eq!(pc.keychain(), "kc old, one more");
    assert_eq!(pc.env.status()["state"], "rolled-back");
}

#[test]
fn a_cut_at_every_write_of_the_undo() {
    let prepare = || {
        let pc = Pc::new();
        assert_eq!(pc.apply(ALL), Some(Outcome::Done));
        assert_eq!(pc.starts(), 1);
        pc.is(true, "updated");
        fs::write(pc.env.root().join(KC), "kc new").unwrap();
        pc
    };
    let all = writes(&prepare(), |u| assert_eq!(u.rollback(), Outcome::Done));
    assert!(all > 100, "{all}");
    each(all + 1, |n| {
        let n = if n == all { ALL } else { n };
        let pc = prepare();
        let got = pc.helper("undo", n, |u| u.rollback()).0;
        match n {
            ALL => assert_eq!(got, Some(Outcome::Done)),
            _ => cut_due(got, Outcome::Done, n, all),
        }
        pc.starts();
        if pc.env.install()["system"] == V {
            // cut before anything was written down: as if nobody had asked
            assert!(n < 12, "cut {n}: the undo was forgotten");
            pc.is(true, &format!("cut {n}"));
            return;
        }
        pc.is(false, &format!("cut {n} of {all}"));
        assert_eq!(pc.keychain(), "kc old", "cut {n}");
    });
}

/// Undone before the restart: nobody has used the new system, so what the keychain holds is the old system's.
#[test]
fn an_undo_before_the_restart_leaves_the_keychain_alone() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    fs::write(pc.env.root().join(KC), "kc old, one login more").unwrap();
    assert_eq!(pc.helper("one", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    assert_eq!(pc.starts(), 0);
    pc.is(false, "undone at once");
    assert_eq!(pc.keychain(), "kc old, one login more");
}

#[test]
fn when_a_file_cannot_be_replaced_the_boot_files_go_back_too() {
    // Made beside it, so both exist for a moment. Deleted first, the new one can get the old one's inode number on Linux
    // (seen on XFS; APFS doesn't give a number twice), and to the updater it's the same file.
    let other = |pc: &Pc| {
        let (at, beside) = (pc.at(N - 1), pc.env.root().join("usr/beside"));
        fs::write(&beside, p(N - 1, 0)).unwrap();
        assert_ne!(fs::metadata(&beside).unwrap().ino(), fs::metadata(&at).unwrap().ino());
        fs::rename(beside, at).unwrap();
    };
    let half = |pc: &Pc| fs::read(pc.at(1)).unwrap() == p(1, 1);
    // seen at the start that changes the files over
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    assert!(pc.loader());
    let done = Cell::new(false);
    let pw = Power::new(ALL);
    let disk = Disk(pc.mem.clone(), &pw);
    let step = || {
        if !done.get() && half(&pc) {
            done.set(true);
            other(&pc);
        }
    };
    let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
    (u.session, u.before_write) = ("two".into(), &step);
    u.process_queue();
    assert!(done.get());
    assert_eq!(pc.stage_now(), Some(Stage::Old));
    assert!(pc.starts() <= 1);
    pc.is(false, "given up at the start");
    let status = pc.env.status();
    assert_eq!(status["state"], "rolled-back");
    assert!(status["message"].as_str().unwrap().contains("could not be put in place, so Anathema went back to 0.1.0"), "{status}");
    // seen at the start after a cut in the middle of the exchange
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    assert!(pc.loader());
    let all = writes(&pc, |u| drop(u.process_queue()));
    let cut = |n: isize| {
        let pc = Pc::new();
        assert_eq!(pc.apply(ALL), Some(Outcome::Done));
        assert!(pc.loader());
        cut_due(pc.helper("two", n, |u| u.process_queue()).0.map(|o| o.iter().all(|o| *o == Outcome::Done)), true, n, all);
        pc
    };
    let pc = (0..all).rev().map(cut).find(|pc| half(pc) && fs::read(pc.at(N - 1)).unwrap() == p(N - 1, 0)).unwrap();
    other(&pc);
    pc.starts();
    pc.is(false, "given up at the start after a cut");
}

/// Written again under its own inode number, which is what a file system that gives numbers again looks like: the updater
/// can't tell, and all ends on one side, not some files on each.
#[test]
fn a_file_written_again_under_its_number_goes_with_the_others() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    assert!(pc.loader());
    let (done, pw) = (Cell::new(false), Power::new(ALL));
    let disk = Disk(pc.mem.clone(), &pw);
    let step = || {
        if !done.get() && fs::read(pc.at(1)).unwrap() == p(1, 1) {
            done.set(true);
            assert_eq!(fs::read(pc.at(N - 1)).unwrap(), p(N - 1, 0), "its turn is still to come");
            fs::write(pc.at(N - 1), p(N - 1, 0)).unwrap();
        }
    };
    let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
    (u.session, u.before_write) = ("two".into(), &step);
    u.process_queue();
    assert!(done.get());
    assert_eq!(pc.stage_now(), Some(Stage::New));
    pc.starts();
    pc.is(true, "written again");
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    pc.starts();
    pc.is(false, "undone");
}

/// Installed, and started once: the new files are in place, and the next start is the first one people see.
fn changed_over(pc: &Pc) {
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert!(pc.loader());
    assert_eq!(pc.helper("change over", ALL, |u| u.process_queue()).1, 1);
}

#[test]
fn only_a_login_confirms() {
    use anathema_update::trial::Trial;
    let pc = Pc::new();
    changed_over(&pc);
    let run = |n: usize| {
        let (disk_power, asked, restarts) = (Power::new(ALL), Cell::new(0), Cell::new(0));
        let trial = |_: &dyn Fn()| {
            asked.set(asked.get() + 1);
            Trial::Stuck
        };
        let restart = || restarts.set(restarts.get() + 1);
        let disk = Disk(pc.mem.clone(), &disk_power);
        let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
        (u.session, u.trial, u.restart) = (format!("s{n}"), &trial, &restart);
        u.process_queue();
        (asked.get(), restarts.get())
    };
    for n in 0..3 {
        assert!(pc.loader(), "start {n}");
        assert_eq!(run(n), (1, 1), "nobody has to press the button for the next start");
        assert_eq!(pc.stage_now(), Some(Stage::New));
    }
    assert!(!pc.loader(), "the fourth start is the old version's");
    pc.starts();
    pc.is(false, "nobody ever got in");
    // and with a login, once
    let pc2 = Pc::new();
    assert_eq!(pc2.apply(ALL), Some(Outcome::Done));
    assert_eq!(pc2.starts(), 1);
    pc2.is(true, "a login");
}

/// A request in the first minute after the login is answered at once, and the update is confirmed in the same start all the same.
#[test]
fn a_request_during_the_trial() {
    use anathema_update::trial::Trial;
    let pc = Pc::new();
    changed_over(&pc);
    assert!(pc.loader());
    let (disk_power, asked) = (Power::new(ALL), Cell::new(0));
    let request = pc.env.root().join("Library/Anathema/Updates/requests/one.json");
    let trial = |_: &dyn Fn()| {
        asked.set(asked.get() + 1);
        if asked.get() > 1 {
            return Trial::Passed;
        }
        fs::create_dir_all(request.parent().unwrap()).unwrap();
        fs::write(&request, "{\"action\":\"cancel-build\"}").unwrap();
        Trial::Asked
    };
    let disk = Disk(pc.mem.clone(), &disk_power);
    let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
    (u.session, u.trial, u.owner_ok) = ("later".into(), &trial, &|_| true);
    u.process_queue();
    assert!(!request.exists());
    assert_eq!(asked.get(), 2);
    pc.is(true, "confirmed after the request");
}

#[test]
fn who_got_in() {
    use anathema_update::trial::{login_window, over_ssh, sight, usable, watch, Seen, Sight, Trial};
    let ps = "  1 /sbin/launchd\n 88 /System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer\n 90 /System/Library/CoreServices/loginwindow.app/Contents/MacOS/loginwindow\n";
    assert_eq!(login_window(ps).as_deref(), Some("88 90"));
    assert_eq!(login_window("1 /sbin/launchd\n88 /x/WindowServer\n"), None);
    // what 0.1.2 showed: the list of accounts, "Name and password" without its service (nothing drawn), a desktop
    let own = [(88, 1280.0, 800.0), (88, 1280.0, 800.0), (88, 28.0, 40.0)];
    assert!(!usable(&own, 88));
    assert!(usable(&[own[0], (314, 1280.0, 800.0)], 88));
    assert!(!usable(&[own[0], (400, 154.0, 30.0)], 88));
    for (console, windows, s) in [
        (0, Some("window\n"), Sight::LoginWindow),
        (0, Some("nothing\n"), Sight::Nothing),
        (0, Some("unknown\n"), Sight::Unknown),
        (0, None, Sight::Unknown),
        (248, Some("window"), Sight::LoginWindow), // Setup Assistant's own account
        (501, Some("window"), Sight::Desktop),
        (501, None, Sight::Desktop),
        (501, Some("nothing"), Sight::Unknown),
        (501, Some("picture\n"), Sight::Desktop),
    ] {
        assert_eq!(sight(console, windows), s, "{console} {windows:?}");
    }

    assert_eq!(sight(0, Some("no screen\n")), Sight::NoScreen);
    // `ps` on 0.1.2 with a single command, with a terminal, before the password, and without anybody
    assert!(over_ssh("    0     1 sshd-session: ada [postauth]  \n  501   sshd-session: ada@notty  \n"));
    assert!(over_ssh("  502 sshd-session: bob@ttys000  \n"));
    assert!(!over_ssh("    0 sshd-session: ada [priv]\n   75 sshd-session: ada [net]\n    0 sshd-session: ada@notty\n  501 grep sshd-session: a@b\n  501 -zsh\n"));

    let (time, nobody) = (Cell::new(0), Cell::new(0));
    let nap = |d: std::time::Duration| {
        time.set(time.get() + d.as_secs());
        assert!(time.get() < 100_000, "for ever");
        None
    };
    type Shown = (Option<String>, Sight);
    // (sees, over ssh, the last time a key was pressed) by the time; also: how often it said that nobody came
    let all = |f: &dyn Fn(u64) -> Shown, ssh: &dyn Fn(u64) -> bool, key: &dyn Fn(u64) -> Option<u64>| {
        (time.set(0), nobody.set(0));
        let look = || {
            let (t, (session, sight)) = (time.get(), f(time.get()));
            Some(Seen { session, sight, picture: sight == Sight::Desktop, ssh: ssh(t), idle: key(t).map(|k| std::time::Duration::from_secs(20 + t - k)) })
        };
        (watch(&look, &|| time.get() >= 50_000, &|| nobody.set(nobody.get() + 1), &nap), time.get(), nobody.get())
    };
    let when = |f: &dyn Fn(u64) -> Shown| {
        let (end, at, _) = all(f, &|_| false, &|_| Some(0));
        (end, at)
    };
    let ids = || Some("88 90".to_string());
    // a login at once, and one the next morning
    assert_eq!(when(&|t| if t < 40 { (None, Sight::Nothing) } else if t < 70 { (ids(), Sight::LoginWindow) } else { (ids(), Sight::Desktop) }), (Trial::Passed, 130));
    assert_eq!(when(&|t| (ids(), if t < 40_000 { Sight::LoginWindow } else { Sight::Desktop })), (Trial::Passed, 40_060));
    // nobody logs in: never a restart, also when the window goes to sleep or nobody can say what is there
    assert_eq!(when(&|_| (ids(), Sight::LoginWindow)).0, Trial::Asked);
    assert_eq!(when(&|t| (ids(), if t % 40 < 30 { Sight::LoginWindow } else { Sight::Nothing })).0, Trial::Asked);
    assert_eq!(when(&|t| (ids(), if t < 60 { Sight::LoginWindow } else { Sight::Nothing })).0, Trial::Asked);
    assert_eq!(when(&|_| (ids(), Sight::Unknown)).0, Trial::Asked);
    assert_eq!(when(&|_| (ids(), Sight::NoScreen)).0, Trial::Asked);
    // both processes there, no window
    assert_eq!(when(&|t| (if t < 40 { None } else { ids() }, Sight::Nothing)), (Trial::Stuck, 340));
    // a slow PC
    assert_eq!(when(&|t| (ids(), if t < 280 { Sight::Nothing } else if t < 300 { Sight::LoginWindow } else { Sight::Desktop })), (Trial::Passed, 360));
    // never there, and there only until the next crash
    assert_eq!(when(&|_| (None, Sight::Nothing)), (Trial::Stuck, 895));
    assert_eq!(when(&|t| (Some(format!("{} 90", t / 60)), if t % 60 < 20 { Sight::Nothing } else { Sight::LoginWindow })), (Trial::Stuck, 895));
    // the desktop goes back to the login window a few times
    assert_eq!(when(&|t| (Some(format!("{} 90", t / 50)), if t < 500 && t % 50 < 25 { Sight::LoginWindow } else { Sight::Desktop })).0, Trial::Asked);

    // a PC used only over ssh: one short command counts, as soon as the login window has stood for two minutes
    let window = |_| (ids(), Sight::LoginWindow);
    let short = |t| t == 30;
    assert_eq!(all(&window, &short, &|_| Some(0)), (Trial::Passed, 120, 0));
    assert_eq!(all(&window, &|t| t == 9_000, &|_| Some(0)), (Trial::Passed, 9_000, 1));
    assert_eq!(all(&|_| (ids(), Sight::NoScreen), &short, &|_| Some(0)), (Trial::Passed, 120, 0));
    // a screen without a login window: whoever sits there can't get in. No restart under the one who works over ssh
    let stuck = |_| (ids(), Sight::Nothing);
    assert_eq!(all(&stuck, &short, &|_| Some(0)), (Trial::Stuck, 300, 0));
    assert_eq!(all(&stuck, &|t| t < 2_000, &|_| Some(0)), (Trial::Stuck, 2_000, 0));
    assert_eq!(all(&|_| (None, Sight::Nothing), &|_| true, &|_| Some(0)).0, Trial::Asked);
    // nobody came: said once, after half an hour. Not when somebody typed and didn't get in, or when that can't be known
    assert_eq!(all(&window, &|_| false, &|_| Some(0)), (Trial::Asked, 50_000, 1));
    assert_eq!(all(&window, &|_| false, &|t| Some(if t < 60 { 0 } else { 60 })), (Trial::Asked, 50_000, 0));
    assert_eq!(all(&window, &|_| false, &|_| None), (Trial::Asked, 50_000, 0));
    time.set(0);
}

/// A system update and shutdowns before the trial is over: with nobody in as often as you like, with somebody in once.
#[test]
fn an_update_and_early_shutdowns() {
    use anathema_update::trial::{End, Trial};
    let pc = Pc::new();
    changed_over(&pc);
    let run = |n: usize, end: End| {
        let power = Power::new(ALL);
        let trial = |_: &dyn Fn()| Trial::Down(end);
        let restart = || panic!("macOS is on its way down already");
        let disk = Disk(pc.mem.clone(), &power);
        let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
        (u.session, u.trial, u.restart) = (format!("s{n}"), &trial, &restart);
        u.process_queue()
    };
    for n in 0..6 {
        assert!(pc.loader(), "start {n}");
        assert_eq!(run(n, End::Open), [Outcome::Nothing]);
        assert_eq!(pc.stage_now(), Some(Stage::New));
    }
    assert!(pc.loader());
    assert_eq!(run(7, End::Good), [Outcome::Done]);
    assert_eq!(pc.stage_now(), Some(Stage::Confirmed));
    assert_eq!(pc.starts(), 0);
    pc.is(true, "somebody got in");
}

/// macOS is shut down in order while the start is still on trial.
#[test]
fn an_early_end_in_order() {
    use anathema_update::trial::{watch, Down, End, Seen, Sight, Sight::*, Trial};
    type Look = (u32, Sight, bool, bool); // the login window's processes (0: missing), what is seen, the desktop picture, over ssh
    let ends = |looks: &[Look], after: u64, touched: bool| {
        let n = Cell::new(0);
        let look = || {
            let (ids, sight, picture, ssh) = *looks.get(n.replace(n.get() + 1))?;
            Some(Seen { session: (ids != 0).then(|| ids.to_string()), sight, picture, ssh, idle: None })
        };
        let end = |cut: usize| {
            n.set(0);
            let nap = |_| (n.get() == looks.len() + cut).then_some(Down { after: std::time::Duration::from_secs(after), touched });
            match watch(&look, &|| false, &|| panic!("nobody?"), &nap) {
                Trial::Down(e) => e,
                t => panic!("{t:?}"),
            }
        };
        // between two looks, and in one that is given up because launchd does not wait for it
        let e = end(0);
        assert_eq!(end(1), e, "{looks:?}");
        e
    };
    let (none, window, desktop) = ((0, Nothing, false, false), (1, LoginWindow, false, false), (1, Desktop, true, false));
    // a login, a short look around, Shut Down in the menu; the person is logged out before launchd says anything
    assert_eq!(ends(&[none, window, desktop], 60, false), End::Good);
    assert_eq!(ends(&[none, window, desktop, desktop, (1, Unknown, false, false), (0, Nothing, false, false)], 60, false), End::Good);
    // nobody logged in
    assert_eq!(ends(&[none, window], 60, true), End::Open);
    assert_eq!(ends(&[none, window, window], 9_000, false), End::Open);
    // black after the login: windows and no picture, or no answer
    assert_eq!(ends(&[none, window, (1, Desktop, false, false)], 60, true), End::Open);
    // automatic login: the picture can be drawn on a screen that shows nothing
    assert_eq!(ends(&[none, desktop, desktop], 600, false), End::Open);
    assert_eq!(ends(&[none, desktop, desktop], 600, true), End::Good);
    // thrown out again: WindowServer crashed under the desktop, once and again and again
    assert_eq!(ends(&[window, desktop, (2, LoginWindow, false, false)], 60, true), End::Open);
    assert_eq!(ends(&[window, (2, LoginWindow, false, false), (3, Desktop, true, false)], 60, true), End::Bad);
    // over ssh somebody got in, but that says nothing about a screen without a window
    assert_eq!(ends(&[none, (1, LoginWindow, false, true), window], 600, false), End::Good);
    assert_eq!(ends(&[none, (1, Nothing, false, true)], 600, false), End::Bad);
    assert_eq!(ends(&[(1, NoScreen, false, true)], 60, false), End::Open);
    // never anything to log in at, and an end that came before there could be
    assert_eq!(ends(&[none, none], 120, true), End::Bad);
    assert_eq!(ends(&[none], 119, false), End::Open);
    // in the look that would have been one too many: macOS is on its way down, nobody restarts it
    assert_eq!(ends(&vec![none; 179], 900, false), End::Bad);
}

/// A PC that nobody sits at is started again and again: the update stays, and is still not called good. People who can't
/// get in still have their three starts.
#[test]
fn a_start_without_people_does_not_count() {
    let pc = Pc::new();
    changed_over(&pc);
    let run = |n: usize, somebody: bool| {
        let power = Power::new(ALL);
        let trial = |nobody: &dyn Fn()| {
            if !somebody {
                (nobody(), nobody());
            }
            panic!("the PC is switched off");
        };
        let disk = Disk(pc.mem.clone(), &power);
        let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
        (u.session, u.trial) = (format!("s{n}"), &trial);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| u.process_queue())).is_err());
        assert_eq!(pc.stage_now(), Some(Stage::New));
    };
    for n in 0..8 {
        assert!(pc.loader(), "quiet start {n}");
        run(n, false);
    }
    for n in 8..11 {
        assert!(pc.loader(), "start {n}");
        run(n, true);
    }
    assert!(!pc.loader(), "three starts with somebody who can't get in");
    pc.starts();
    pc.is(false, "nobody got in");
}

/// 0.3.0 changes only boot files and stands on the system files of 0.2.0: those stay, also when 0.3.0 is undone.
#[test]
fn a_later_update_of_the_boot_files_keeps_the_system() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    assert_eq!(pc.starts(), 1);
    pc.stage("0.3.0", vec![UpFile { name: "xkc.bin", target: "esp:anathema/xkc.bin", component: "kexts", data: collection(12, &[]) }]);
    assert_eq!(pc.helper("later", ALL, |u| u.apply(pc.env.staged("up").to_str().unwrap())).0, Some(Outcome::Done), "{}", pc.env.status());
    let new = |at: &str| assert!((0..N).all(|i| fs::read(pc.at(i)).unwrap() == p(i, 1)), "{at}: the system files went back");
    assert_eq!(pc.starts(), 0);
    new("0.3.0");
    assert_eq!(pc.env.install()["system"], "0.3.0");
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    assert_eq!(pc.starts(), 0);
    new("0.3.0 undone");
    pc.is(true, "0.3.0 undone");
}

/// An update that was undone stays in the journal. The next one, of whatever kind, must not be taken for it.
#[test]
fn after_an_undo_a_later_update_is_left_alone() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    assert_eq!(pc.starts(), 1);
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    pc.starts();
    pc.is(false, "undone");
    pc.stage("0.3.0", vec![UpFile { name: "xargs.txt", target: "esp:anathema/xargs.txt", component: "boot-args", data: b"-v\n".to_vec() }]);
    assert_eq!(pc.helper("later", ALL, |u| u.apply(pc.env.staged("up").to_str().unwrap())).0, Some(Outcome::Done), "{}", pc.env.status());
    assert_eq!(pc.starts(), 0);
    assert_eq!(pc.env.install()["system"], "0.3.0");
}

/// 0.2.0 on 0.1.0, and then the next ones: their lists know neither the programs that are there nor those before.
fn updated() -> Pc {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
    assert_eq!(pc.starts(), 1);
    pc.is(true, "the first update");
    pc.next();
    pc
}

#[test]
fn the_next_update_goes_on_an_updated_mac_and_so_does_the_one_after() {
    let pc = updated();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    let kcs = || { let on = snapshot(&pc.mem); (Pc::builds(&on["anathema/xkc.bin"]), Pc::builds(&on["anathema/xkc.bin.prev"])) };
    assert_eq!(kcs(), (vec![1, 2], vec![1, 2]), "build 0 is gone from the disk");
    assert_eq!(pc.starts(), 1);
    pc.is(true, "the second update");
    // back and forward again
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    pc.starts();
    pc.is(false, "the second update undone");
    fs::create_dir_all(pc.laid("")).unwrap();
    pc.hand_over(&hashes(&[2]));
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert_eq!(pc.starts(), 1);
    pc.is(true, "the second update again");
    // a program that was replaced here, but has another place too, stays on the list
    fs::write(pc.env.root().join("usr/bin/copy"), p(2, 1)).unwrap();
    fs::set_permissions(pc.env.root().join("usr/bin/copy"), fs::Permissions::from_mode(0o755)).unwrap();
    pc.next();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert_eq!(kcs(), (vec![2, 3], vec![2, 3]));
    let l = listed(&snapshot(&pc.mem)["anathema/xkc.bin"]);
    assert!(l.contains(&cdhash(&p(2, 1))) && !l.contains(&cdhash(&p(1, 1))));
    assert_eq!(pc.starts(), 1);
    pc.is(true, "the third update");
}

#[test]
fn a_cut_at_every_write_of_the_next_update_and_of_its_undo() {
    let pc = updated();
    let all = writes(&pc, |u| assert_eq!(u.apply(pc.env.staged("up").to_str().unwrap()), Outcome::Done));
    each(all, |n| {
        let pc = updated();
        cut_due(pc.apply(n), Outcome::Done, n, all);
        assert!(pc.starts() <= 1, "cut {n}");
        pc.is(pc.env.install()["system"] == VERSIONS[2], &format!("cut {n} of {all}"));
    });
    let undo = || {
        let pc = updated();
        assert_eq!(pc.apply(ALL), Some(Outcome::Done));
        assert_eq!(pc.starts(), 1);
        pc
    };
    let all = writes(&undo(), |u| assert_eq!(u.rollback(), Outcome::Done));
    each(all, |n| {
        let pc = undo();
        cut_due(pc.helper("undo", n, |u| u.rollback()).0, Outcome::Done, n, all);
        pc.starts();
        pc.is(pc.env.install()["system"] == VERSIONS[2], &format!("undo, cut {n} of {all}"));
    });
}

/// The new kexts do not start: the earlier collection starts with the new programs in place.
#[test]
fn when_the_loader_goes_back_from_the_next_update_the_programs_are_listed() {
    let pc = updated();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    for n in 1..=3 {
        assert_eq!(start(&mut Image(pc.mem.clone())), Loader::Counted(n));
    }
    assert_eq!(pc.starts(), 1);
    pc.is(false, "after the loader");
}

/// Each of these would end in a Mac that does not start. Nothing is written, on neither disk.
#[test]
fn an_update_that_does_not_fit_changes_nothing() {
    let refused = |what: &str, pc: &Pc, says: &str| {
        let before = snapshot(&pc.mem);
        assert_eq!(pc.apply(ALL), Some(Outcome::Failed), "{what}");
        let m = pc.env.status()["message"].as_str().unwrap().to_string();
        assert!(m.contains(says) && m.contains("Nothing was changed"), "{what}: {m}");
        assert_eq!(snapshot(&pc.mem), before, "{what}");
        assert_eq!(pc.starts(), 0, "{what}");
        pc.is(false, what);
    };
    refused("the list lacks the old programs", &Pc::with_list(&hashes(&[1])), "/usr/bin/p0 is not on the list");
    refused("the list lacks the new programs", &Pc::with_list(&hashes(&[0])), "/usr/bin/p0 is not on the list");
    refused("no list", &Pc::with_list(&[]), "no whole list");
    let folder = |pc: &Pc| Paths::new(pc.env.root()).whole_system().join(V).join("kit/layer");
    let pc = Pc::new();
    fs::write(folder(&pc).join(format!("System/Library/Extensions/AnathemaMetal-{NEW}.bundle/Contents/Resources/Vulkan/lib/libvulkan_lvp.dylib")), "other").unwrap();
    refused("a driver is another one", &pc, "libvulkan_lvp.dylib is not as it should be");
    let pc = Pc::new();
    fs::set_permissions(pc.env.root().join("Library/Anathema"), fs::Permissions::from_mode(0o775)).unwrap();
    refused("others can write where the drivers go", &pc, "can be changed by others than root");
    let pc = Pc::new();
    fs::remove_file(pc.laid("p2")).unwrap();
    refused("a file is not prepared", &pc, "/usr/bin/p2: not prepared");
    let pc = Pc::new();
    fs::write(pc.at(1), p(1, 7)).unwrap();
    refused("a program of another version", &pc, "/usr/bin/p1 is not on the list");
    // our own programs are on no list, in the installation the update comes from neither
    let ours = hashes(&[0, 1]).split_off(1).into_iter().filter(|h| *h != hashes(&[1])[0]).collect::<Vec<_>>();
    refused("one of ours, and nobody says so", &Pc::with_list(&ours), "/usr/bin/p0 is not on the list");
    let pc = Pc::with_list(&ours);
    let at = pc.env.staged("up").join("parts.json");
    let mut parts: serde_json::Value = serde_json::from_slice(&fs::read(&at).unwrap()).unwrap();
    parts["files"][0]["own"] = json!(true);
    pc.stage(V, vec![
        UpFile { name: "BOOTX64.EFI", target: "esp:EFI/BOOT/BOOTX64.EFI", component: "loader", data: fake_loader(11, 4000) },
        UpFile { name: "xcp3.bin", target: "esp:anathema/xcp3.bin", component: "other", data: vec![34; 900] },
        UpFile { name: "parts.json", target: "system:parts.json", component: "system", data: serde_json::to_vec(&parts).unwrap() },
        UpFile { name: "xkc.bin", target: "esp:anathema/xkc.bin", component: "kexts", data: new_kc(&ours) },
    ]);
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    // a set that never started together: this one ended in a restart at every start
    let with = |change: &dyn Fn(&mut serde_json::Value), xcp3: Option<Vec<u8>>| {
        let pc = Pc::new();
        let mut parts: serde_json::Value = serde_json::from_slice(&fs::read(pc.env.staged("up").join("parts.json")).unwrap()).unwrap();
        change(&mut parts);
        let mut up = vec![
            UpFile { name: "BOOTX64.EFI", target: "esp:EFI/BOOT/BOOTX64.EFI", component: "loader", data: fake_loader(11, 4000) },
            UpFile { name: "parts.json", target: "system:parts.json", component: "system", data: serde_json::to_vec(&parts).unwrap() },
            UpFile { name: "xkc.bin", target: "esp:anathema/xkc.bin", component: "kexts", data: new_kc(&hashes(&[0, 1])) },
        ];
        up.extend(xcp3.map(|data| UpFile { name: "xcp3.bin", target: "esp:anathema/xcp3.bin", component: "other", data }));
        pc.stage(V, up);
        pc
    };
    refused("xcp3.bin of another build", &with(&|_| (), Some(vec![99; 381])), "anathema/xcp3.bin is not the one the update was tried with");
    refused("xcp3.bin left out, and this Mac's is older", &with(&|_| (), None), "anathema/xcp3.bin is not the one the update was tried with");
    refused("a list that names no boot files", &with(&|p| drop(p.as_object_mut().unwrap().remove("boot")), Some(vec![34; 900])), "does not say which EFI/BOOT/BOOTX64.EFI");
    refused("this Mac's xcp2.bin is another one", &with(&|p| p["boot"]["anathema/xcp2.bin"] = json!(sha_hex(b"x")), Some(vec![34; 900])), "anathema/xcp2.bin is not the one");
    // this Mac's list can't be read
    let pc = Pc::new();
    let mut files = standard_files();
    files[1].1 = collection(2, &hashes(&[0]));
    let at = files[1].1.windows(4).position(|w| w == b"ANTC").unwrap();
    files[1].1[at + 40] ^= 1;
    files.extend(boot_files());
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (*p, d.as_slice())).collect();
    let pc = Pc { mem: make_fat(fatfs::FatType::Fat16, 16, &refs), ..pc };
    assert_eq!(pc.apply(ALL), Some(Outcome::Failed));
    assert!((0..N).all(|i| fs::read(pc.at(i)).unwrap() == p(i, 0)));
}

/// A kit whose program is `script` (in the place of `anathema-core`), with what it needs beside it.
fn kit(script: &str) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    let mut put = |name: String, mode: u32, data: &[u8]| {
        let mut h = tar::Header::new_gnu();
        h.set_mode(mode);
        h.set_size(data.len() as u64);
        b.append_data(&mut h, name, data).unwrap();
    };
    put("bin/anathema-core".into(), 0o755, format!("#!/bin/sh\n{script}").as_bytes());
    (0..N).for_each(|i| put(format!("made/p{i}"), 0o644, &p(i, 1)));
    put("made/xkc.bin".into(), 0o644, &new_kc(&hashes(&[0, 1])));
    layer(NEW).into_iter().filter(|x| x.2 != 0).for_each(|(p, d, _)| put(format!("layer{p}"), 0o644, &d));
    put("made/job".into(), 0o644, NEW.as_bytes());
    b.into_inner().unwrap()
}

/// arguments: prepare --kit K --parts P --out O --work D ...
const MAKES: &str = r#"[ "$1 $2 $4 $6 $8" = "prepare --kit --parts --out --work" ] || exit 9
echo '{"event":"prepare","phase":"fetch","done":1000000000,"total":4000000000}'
mkdir -p "$7/usr/bin" "$9/boot"; cp "$3"/made/p* "$7/usr/bin/"; mkdir -p "$7/System/Library/LaunchDaemons"; cp "$3/made/job" "$7/System/Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist"; cp "$3/made/xkc.bin" "$9/boot/"; echo run >> "$9/runs""#;

/// Whether the process group is gone. Killed, its members are still there until launchd (init) has taken note.
fn gone(pid: i32) -> bool {
    // SAFETY: only asks whether the group is still there
    let gone = || unsafe { libc::kill(-pid, 0) } == -1;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !gone() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    gone()
}

#[test]
fn the_mac_makes_the_new_files_itself() {
    let pc = Pc::new();
    fs::remove_dir_all(pc.laid("")).unwrap();
    let folder = Paths::new(pc.env.root()).whole_system().join(V);
    let before = snapshot(&pc.mem);
    let hand = |script: &str, xcp3: u8| {
        let parts = (0..N).map(|i| json!({"path": format!("/usr/bin/p{i}"), "old": [sha_hex(&p(i, 0))], "new": sha_hex(&p(i, 1))})).chain([json!({"path": format!("/{JOB}"), "was": format!("/{OLD_JOB}"), "old": [sha_hex(OLD.as_bytes())], "new": sha_hex(NEW.as_bytes())})]).collect::<Vec<_>>();
        pc.stage(V, vec![
            UpFile { name: "BOOTX64.EFI", target: "esp:EFI/BOOT/BOOTX64.EFI", component: "loader", data: fake_loader(11, 4000) },
            UpFile { name: "xcp3.bin", target: "esp:anathema/xcp3.bin", component: "other", data: vec![xcp3; 900] },
            UpFile { name: "parts.json", target: "system:parts.json", component: "system", data: serde_json::to_vec(&json!({"format": 1, "version": V, "files": parts, "layer": layer_json(NEW), "boot": boot_json(0)})).unwrap() },
            UpFile { name: "kit.tar", target: "system:kit.tar", component: "system", data: kit(script) },
            UpFile { name: "xkc.bin", target: "esp:anathema/xkc.bin", component: "kexts", data: new_kc(&hashes(&[0, 1])) },
        ]);
        // the update can't bring it: Apple's kexts are in it
        fs::remove_file(pc.env.staged("up").join("xkc.bin")).unwrap();
    };
    let dir = pc.env.staged("up");
    let prepare = || pc.helper("one", ALL, |u| u.prepare(dir.to_str().unwrap())).0.unwrap();
    let status = || -> serde_json::Value { serde_json::from_slice(&fs::read(Paths::new(pc.env.root()).status()).unwrap()).unwrap() };

    // made for other boot files: said at once, not after the long work
    hand(MAKES, 35);
    assert_eq!(prepare(), Outcome::Failed);
    let said = status()["message"].as_str().unwrap().to_string();
    assert!(said.contains("anathema/xcp3.bin is not the one the update was tried with") && said.contains("Nothing was prepared"), "{said}");
    assert!(!folder.join("kit/bin").exists() && !folder.join("keep/runs").exists(), "the work began");
    assert!(!Paths::new(pc.env.root()).work().join("incoming").exists(), "the refused kit is still there");

    // a system the list does not know: said then too, and nothing on the Mac is touched
    let own = pc.env.root().join("usr/bin/p0");
    let was = fs::read(&own).unwrap();
    fs::write(&own, "altered").unwrap();
    hand(MAKES, 34);
    assert_eq!(prepare(), Outcome::Failed);
    let said = status()["message"].as_str().unwrap().to_string();
    assert!(said.contains("/usr/bin/p0: not the file of a released version") && said.contains("Nothing was prepared"), "{said}");
    assert!(!folder.join("kit/bin").exists() && !folder.join("keep/runs").exists(), "the work began");
    assert!(!Paths::new(pc.env.root()).work().join("incoming").exists(), "the refused kit is still there");
    assert_eq!(fs::read(&own).unwrap(), b"altered");
    fs::write(&own, was).unwrap();

    // stopped, with everything it started
    hand("echo $$ > \"$9/pid\"; sleep 600 & wait", 34);
    let requests = Paths::new(pc.env.root()).requests();
    fs::create_dir_all(&requests).unwrap();
    std::thread::scope(|s| {
        let h = s.spawn(|| {
            while !fs::read_to_string(folder.join("keep/pid")).is_ok_and(|p| p.ends_with('\n')) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            fs::write(requests.join("stop.json"), r#"{"action":"stop-prepare"}"#).unwrap();
        });
        assert_eq!(prepare(), Outcome::Nothing);
        h.join().unwrap();
    });
    assert_eq!(status()["step"], "stopped");
    let pid: i32 = fs::read_to_string(folder.join("keep/pid")).unwrap().trim().parse().unwrap();
    // SAFETY: only asks whether the group is still there
    assert!(gone(pid), "something still runs");

    // the power went in the middle: the record says "working" and nobody is left who works
    let cut = json!({"state": "working", "action": "prepare", "version": V, "message": "Preparing the new system.", "step": "translate", "progress": 0.503, "at": "2026-12-24T21:07:21Z"});
    fs::write(Paths::new(pc.env.root()).status(), cut.to_string()).unwrap();
    pc.starts();
    let s = status();
    assert_eq!((&s["state"], &s["step"], &s["version"]), (&json!("done"), &json!("stopped"), &json!(V)), "the app would go on showing half a bar");
    assert_ne!(s["at"], cut["at"]);

    // it can't: said in its own words
    hand(r#"echo '{"event":"error","text":"This update needs 9 GB of free space, and there are 3 GB"}'; exit 1"#, 34);
    assert_eq!(prepare(), Outcome::Failed);
    assert_eq!(status()["message"], "This update needs 9 GB of free space, and there are 3 GB. Your system is unchanged.");
    assert_eq!(pc.apply(ALL), Some(Outcome::Failed), "nothing was prepared");

    // too little room: the app gets the number to wait for, and what would only be made again makes way
    let full = "There is too little free space on this PC, so getting the update ready stopped. What is done so far is kept, and your PC works as before.";
    let begin = r#"mkdir -p "$9/work" "$9/originals"; touch "$9/work/x" "$9/originals/x"; echo '{"event":"room","need":9,"needs":5000000000,"free":8}'"#;
    let says = |why: &str| {
        let s = status();
        assert_eq!((&s["state"], &s["message"], &s["version"]), (&json!("failed"), &json!(full), &json!(V)), "{why}");
        let room = s["room"].as_u64().unwrap();
        assert!((5_100_000_000..5_110_000_000).contains(&room), "{why}: {room}");
        assert!(!folder.join("kit").exists() && !folder.join("keep/work").exists() && folder.join("keep/originals/x").exists(), "{why}");
    };
    hand(&format!(r#"{begin}; echo '{{"event":"error","code":"no-space","text":"free up 1 GB more"}}'; exit 1"#), 34);
    assert_eq!(prepare(), Outcome::Failed);
    says("its program says so");
    // somebody else fills the drive in the middle of a long step
    hand(&format!("{begin}; echo $$ > \"$9/pid\"; sleep 20 & wait; exit 1"), 34);
    // not before its program has said what it needs, however long that takes on a busy machine
    fs::remove_file(folder.join("keep/pid")).unwrap();
    pc.fills.replace(Some(folder.join("keep/pid")));
    assert_eq!(prepare(), Outcome::Failed);
    says("the drive fills up");
    let pid: i32 = fs::read_to_string(folder.join("keep/pid")).unwrap().trim().parse().unwrap();
    assert!(gone(pid), "its program goes on");
    pc.fills.replace(None);

    hand(MAKES, 34);
    assert_eq!(prepare(), Outcome::Done, "{}", status());
    assert_eq!(status()["action"], "prepare");
    assert!(status()["room"].is_null());
    pc.is(false, "prepared");
    assert!(snapshot(&pc.mem) == before, "the boot partition is as it was");
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", status());

    // now the folder belongs to the installed update, and later has the old files: nothing may touch it
    assert_eq!(prepare(), Outcome::Failed);
    assert_eq!(pc.starts(), 1);
    assert_eq!(prepare(), Outcome::Failed);
    assert_eq!(fs::read_to_string(folder.join("keep/runs")).unwrap(), "run\n");
    pc.is(true, "installed");
    assert_eq!(pc.stage_now(), Some(Stage::Confirmed));
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    pc.starts();
    pc.is(false, "undone");
}

/// A folder with the new mark that is there already is not trusted, and one goes when no collection has its mark.
#[test]
fn folders_of_the_metal_layer_come_whole_and_go_when_nothing_names_them() {
    let pc = Pc::new();
    let lib = pc.env.root().join(format!("System/Library/Extensions/AnathemaMetal-{NEW}.bundle/Contents/Resources/Vulkan/lib"));
    fs::create_dir_all(&lib).unwrap();
    fs::write(lib.join("libvulkan_evil.dylib"), "not ours").unwrap();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert!(!lib.join("libvulkan_evil.dylib").exists());
    assert_eq!(pc.starts(), 1);
    assert_eq!(pc.marks_here(), [OLD, NEW].map(String::from).into(), "the way back needs the old one");
    // the shader job has worked meanwhile; undone, its folder goes too, and the old one's is as it was
    fs::write(pc.env.root().join(format!("Library/Anathema/Shaders-{NEW}/x")), "x").unwrap();
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    assert_eq!(pc.helper("undo", ALL, |u| u.process_queue()).1, 0);
    assert!(pc.marks_here().contains(NEW), "still in use until the restart");
    pc.starts();
    pc.is(false, "undone");
    assert_eq!(pc.marks_here(), [OLD].map(String::from).into());
    assert!(pc.env.root().join(format!("Library/Anathema/Shaders-{OLD}/card")).is_dir());
}

/// An installation whose drivers are still outside the bundle can be updated and go back; such a folder that no collection asks for goes.
#[test]
fn the_drivers_old_place_still_counts_and_is_cleaned_up() {
    let pc = Pc::new();
    let ours = pc.env.root().join("Library/Anathema");
    let inside = |m: &str| pc.env.root().join(format!("System/Library/Extensions/AnathemaMetal-{m}.bundle/Contents/Resources/Vulkan"));
    let old = ours.join(format!("Vulkan-{OLD}"));
    fs::rename(inside(OLD), &old).unwrap();
    let left = ours.join(format!("Vulkan-{}", MARKS[3]));
    fs::create_dir_all(left.join("lib")).unwrap();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert_eq!(pc.starts(), 1);
    assert!(inside(NEW).join("lib/libvulkan_lvp.dylib").is_file() && !ours.join(format!("Vulkan-{NEW}")).exists());
    assert!(old.is_dir(), "the way back needs it");
    assert!(!left.exists());
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    pc.starts();
    pc.is(false, "undone");
    assert!(old.join("lib/libvulkan_lvp.dylib").is_file());
    // an update that keeps the layer: its collection finds the drivers in the old place, or it is refused
    for (there, end) in [(true, Outcome::Done), (false, Outcome::Failed)] {
        let pc = Pc::new();
        let bundle = pc.env.root().join(format!("System/Library/Extensions/AnathemaMetal-{OLD}.bundle/Contents/Resources/Vulkan"));
        fs::rename(bundle, pc.env.root().join(if there { format!("Library/Anathema/Vulkan-{OLD}") } else { "Library/Anathema/away".into() })).unwrap();
        let mut list: serde_json::Value = serde_json::from_slice(&fs::read(pc.env.staged("up").join("parts.json")).unwrap()).unwrap();
        list["layer"] = json!(null);
        pc.stage(V, vec![
            UpFile { name: "BOOTX64.EFI", target: "esp:EFI/BOOT/BOOTX64.EFI", component: "loader", data: fake_loader(11, 4000) },
            UpFile { name: "xcp3.bin", target: "esp:anathema/xcp3.bin", component: "other", data: vec![34; 900] },
            UpFile { name: "parts.json", target: "system:parts.json", component: "system", data: serde_json::to_vec(&list).unwrap() },
            UpFile { name: "xkc.bin", target: "esp:anathema/xkc.bin", component: "kexts", data: with_mark(collection(12, &hashes(&[0, 1])), OLD) },
        ]);
        assert_eq!(pc.apply(ALL), Some(end), "drivers in the old place: {there}: {}", pc.env.status());
        let m = pc.env.status()["message"].as_str().unwrap().to_string();
        assert!(there || m.contains("is missing") && m.contains("Nothing was changed"), "{m}");
    }
}

/// An update whose kexts would find no Metal layer is refused; so is one whose layer is another build's.
#[test]
fn collection_and_metal_layer_belong_together() {
    for (what, layer, kc, says) in [
        ("no layer", None, new_kc(&hashes(&[0, 1])), "is missing"),
        ("another layer", Some(NEW), with_mark(collection(12, &hashes(&[0, 1])), OLD), "does not belong"),
    ] {
        let pc = Pc::new();
        let mut list: serde_json::Value = serde_json::from_slice(&fs::read(pc.env.staged("up").join("parts.json")).unwrap()).unwrap();
        list["layer"] = layer.map_or(json!(null), layer_json);
        pc.stage(V, vec![
            UpFile { name: "BOOTX64.EFI", target: "esp:EFI/BOOT/BOOTX64.EFI", component: "loader", data: fake_loader(11, 4000) },
            UpFile { name: "xcp3.bin", target: "esp:anathema/xcp3.bin", component: "other", data: vec![34; 900] },
            UpFile { name: "parts.json", target: "system:parts.json", component: "system", data: serde_json::to_vec(&list).unwrap() },
            UpFile { name: "xkc.bin", target: "esp:anathema/xkc.bin", component: "kexts", data: kc },
        ]);
        assert_eq!(pc.apply(ALL), Some(Outcome::Failed), "{what}");
        let m = pc.env.status()["message"].as_str().unwrap().to_string();
        assert!(m.contains(says) && m.contains("Nothing was changed"), "{what}: {m}");
        assert_eq!(pc.marks_here(), [OLD].map(String::from).into(), "{what}");
    }
}

/// Settings somebody wrote while the update went in (the installer's stick) stay, and so do those with macOS first.
#[test]
fn the_start_menu_keeps_what_others_wrote() {
    let write = |pc: &Pc, text: &str| {
        let mut disk = pc.mem.clone();
        let fs = fatfs::FileSystem::new(&mut disk, fatfs::FsOptions::new()).unwrap();
        let mut f = fs.root_dir().create_file(MENU_FILE).unwrap();
        f.truncate().unwrap();
        std::io::Write::write_all(&mut f, text.as_bytes()).unwrap();
    };
    let says = |pc: &Pc| String::from_utf8(snapshot(&pc.mem)[MENU_FILE].clone()).unwrap();
    let theirs = MENU.replace("default=other", "default=macos").replace("Windows on a drive", "Windows 11");
    for (at_first, later) in [(MENU, Some(theirs.as_str())), (&theirs, None), ("unread=a drive\nwhy=read\ndefault=ask\n", None)] {
        let pc = Pc::new();
        write(&pc, at_first);
        assert_eq!(pc.apply(ALL), Some(Outcome::Done));
        if let Some(l) = later {
            write(&pc, l);
        }
        let want = says(&pc);
        assert_eq!(want, later.unwrap_or(at_first));
        // straight to the loader: what the settings must say meanwhile is for the other tests
        for i in 0..3 {
            assert_ne!(start(&mut Image(pc.mem.clone())), Loader::RolledBack);
            pc.runs.replace(snapshot(&pc.mem)["anathema/xkc.bin"].clone());
            pc.helper(&format!("start {i}"), ALL, |u| u.process_queue());
        }
        assert_eq!(pc.env.status()["state"], "confirmed");
        assert_eq!(says(&pc), want);
        assert!(!pc.menu_changed());
    }
}
