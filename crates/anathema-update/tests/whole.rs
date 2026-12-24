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
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::os::unix::fs::PermissionsExt;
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
const JOB: &str = "Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist";

fn with_mark(mut kc: Vec<u8>, mark: &str) -> Vec<u8> {
    kc.extend(format!("\0/Library/Anathema/Vulkan-{mark}/lib\0").bytes());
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
    let (v, m, b) = (format!("/Library/Anathema/Vulkan-{mark}/lib"), format!("/Library/Anathema/Metal-{mark}"), format!("/System/Library/Extensions/AnathemaMetal-{mark}.bundle/Contents"));
    [(format!("{v}/libvulkan_virtio.dylib"), 0o755), (format!("{v}/libvulkan_lvp.dylib"), 0o755), (format!("{m}/metalshaders"), 0o755), (format!("{m}/pipelines.txt"), 0o644), (format!("{b}/MacOS/AnathemaMetalGate"), 0o755), (format!("{b}/Frameworks/libanametal.dylib"), 0o755)]
        .into_iter()
        .map(|(p, mode)| (p.clone(), p.into_bytes(), mode))
        .chain([(format!("{v}/libvulkan.1.dylib"), b"libvulkan_lvp.dylib".to_vec(), 0), (format!("{v}/libvulkan.dylib"), b"libvulkan.1.dylib".to_vec(), 0)])
        .collect()
}
/// the installed boot files that are not among the standard ones
fn boot_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![("anathema/xcp3.bin", vec![33; 900]), ("anathema/xcp.bin", vec![35; 300]), ("anathema/xcp2.bin", vec![36; 300]), ("anathema/xmark.bin", vec![37; 300])]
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

struct Pc {
    env: Env,
    mem: Mem,
    started: Cell<usize>,
    /// the update that is tried now is the one from VERSIONS[step] to the next
    step: Cell<usize>,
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
        fs::write(env.root().join(JOB), OLD).unwrap();
        put_layer(&env.root(), OLD, true);
        fs::create_dir_all(env.root().join(format!("Library/Anathema/Shaders-{OLD}/card"))).unwrap();
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (*p, d.as_slice())).collect();
        let pc = Pc { env, mem: make_fat(fatfs::FatType::Fat16, 16, &refs), started: Cell::new(0), step: Cell::new(0) };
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
        parts.push(json!({"path": format!("/{JOB}"), "old": [sha_hex(marks[0].as_bytes())], "new": sha_hex(marks[1].as_bytes())}));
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
        (u.session, u.before_write, u.restart) = (session.into(), &step, &again);
        (catch_unwind(AssertUnwindSafe(|| f(&u))).ok(), restarts.get())
    }
    fn apply(&self, power: isize) -> Option<Outcome> {
        let dir = self.env.staged("up");
        self.helper("one", power, |u| u.apply(dir.to_str().unwrap())).0
    }
    fn stage_now(&self) -> Option<Stage> {
        let s = System { paths: Paths::new(self.env.root()), session: String::new(), first_uid: 501, before_write: &|| (), forget_items: &|_, _| (), login_list: &|| (), apps: anathema_update::system::NO_BOXES };
        s.stage().unwrap().map(|x| x.1)
    }
    /// The loader, with what it is about to start looked at. False: it went back and resets.
    fn loader(&self) -> bool {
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
        self.layers_of(&[kc]);
        true
    }
    /// Every mark in these collections has its folders, whole.
    fn layers_of(&self, kcs: &[Vec<u8>]) -> BTreeSet<String> {
        let mut marks = BTreeSet::new();
        kcs.iter().for_each(|b| anathema_update::layer::marks_in(b, &mut marks));
        for m in &marks {
            for (p, d, mode) in layer(m) {
                let at = self.env.root().join(&p[1..]);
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
            if self.helper(&format!("start {}", self.started.get()), ALL, |u| u.process_queue()).1 == 0 {
                self.only_needed_layers();
                return i;
            }
        }
        panic!("restarts for ever");
    }
    fn is(&self, new: bool, at: &str) {
        let s = self.step.get();
        let b = s as u8;
        let all: Vec<bool> = (0..N).map(|i| fs::read(self.at(i)).unwrap() == p(i, b + 1)).collect();
        assert_eq!(all, [new; N], "{at}: system files");
        let on = snapshot(&self.mem);
        let boot = [on["efi/boot/bootx64.efi"] == fake_loader(11 + b, 4000), on["anathema/xkc.bin"][0] == 12 + b, on["anathema/xcp3.bin"] == [34 + b; 900]];
        assert_eq!(boot, [new; 3], "{at}: boot files");
        assert_eq!(self.env.install()["system"], VERSIONS[s + new as usize], "{at}: record");
        assert!(!on.contains_key("anathema/update-pending"), "{at}: still pending");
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

#[test]
fn an_update_without_a_cut_takes_one_restart() {
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert_eq!(pc.stage_now(), Some(Stage::New));
    // launchd may start the helper again before the restart
    assert_eq!(pc.helper("one", ALL, |u| u.process_queue()).1, 0);
    assert_eq!(pc.stage_now(), Some(Stage::New));
    assert_eq!(pc.starts(), 0);
    pc.is(true, "updated");
    assert_eq!(pc.keychain(), "kc old");
    // what the app's question before an undo goes by
    assert_eq!(pc.env.install()["previous"]["keychain"], true);
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    assert!(pc.env.install()["previous"].is_null());
}

#[test]
fn a_cut_at_every_write_of_the_whole_update() {
    let pc = Pc::new();
    let all = writes(&pc, |u| assert_eq!(u.apply(pc.env.staged("up").to_str().unwrap()), Outcome::Done));
    let [old, new, finished] = [0; 3].map(AtomicUsize::new);
    each(all, |n| {
        let pc = Pc::new();
        assert_eq!(pc.apply(n), None, "cut {n} of {all}");
        // what the drive holds by then says which way it goes
        let moved = fs::read(pc.at(0)).unwrap() == p(0, 1);
        let restarts = pc.starts();
        assert!(restarts <= 1, "cut {n}: {restarts} restarts");
        let is_new = pc.env.install()["system"] == V;
        assert!(is_new || !moved, "cut {n}: the exchange had begun and was given up");
        pc.is(is_new, &format!("cut {n} of {all}"));
        assert_eq!(pc.keychain(), "kc old", "cut {n}");
        if is_new {
            new.fetch_add(1, SeqCst);
            finished.fetch_add(restarts, SeqCst);
        } else {
            old.fetch_add(1, SeqCst);
            // the person tries again
            if n % 16 == 0 {
                assert_eq!(pc.helper("again", ALL, |u| u.apply(pc.env.staged("up").to_str().unwrap())).0, Some(Outcome::Done), "after cut {n}: {}", pc.env.status());
                assert_eq!(pc.starts(), 0);
                pc.is(true, &format!("second try after cut {n}"));
            }
        }
    });
    let [old, new, finished] = [old, new, finished].map(|x| x.into_inner());
    println!("{all} cuts: {old} old, {new} new, {finished} of them with one more restart");
    assert!(old > 100 && new > N && finished >= N, "{old} {new} {finished}");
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
    // a login that nobody confirmed has already changed the keychain
    fs::write(pc.env.root().join(KC), "kc new").unwrap();
    for n in 1..=3 {
        assert_eq!(start(&mut Image(pc.mem.clone())), Loader::Counted(n));
    }
    assert_eq!(pc.starts(), 1);
    pc.is(false, "after the loader");
    assert_eq!(pc.keychain(), "kc old");
    assert_eq!(pc.env.status()["state"], "rolled-back");
}

#[test]
fn a_cut_at_every_write_of_the_undo() {
    let prepare = || {
        let pc = Pc::new();
        assert_eq!(pc.apply(ALL), Some(Outcome::Done));
        assert_eq!(pc.starts(), 0);
        pc.is(true, "updated");
        fs::write(pc.env.root().join(KC), "kc new").unwrap();
        pc
    };
    let all = writes(&prepare(), |u| assert_eq!(u.rollback(), Outcome::Done));
    assert!(all > 100, "{all}");
    each(all + 1, |n| {
        let n = if n == all { ALL } else { n };
        let pc = prepare();
        assert_eq!(pc.helper("undo", n, |u| u.rollback()).0.is_none(), n != ALL);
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
    let other = |pc: &Pc| {
        fs::remove_file(pc.at(N - 1)).unwrap();
        fs::write(pc.at(N - 1), p(N - 1, 0)).unwrap();
    };
    let half = |pc: &Pc| fs::read(pc.at(1)).unwrap() == p(1, 1);
    // seen while installing
    let pc = Pc::new();
    let done = Cell::new(false);
    let (pw, dir) = (Power::new(ALL), pc.env.staged("up"));
    let disk = Disk(pc.mem.clone(), &pw);
    let step = || {
        if !done.get() && half(&pc) {
            done.set(true);
            other(&pc);
        }
    };
    let mut u = Updater::new(pc.env.root(), key().verifying_key(), &disk);
    (u.session, u.before_write) = ("one".into(), &step);
    assert_eq!(u.apply(dir.to_str().unwrap()), Outcome::Failed);
    assert!(done.get());
    assert!(pc.env.status()["message"].as_str().unwrap().contains("the previous version was restored"), "{}", pc.env.status());
    pc.is(false, "given up while installing");
    assert_eq!(pc.starts(), 0);
    pc.is(false, "and after the next start");
    // seen at the start after a cut in the middle of the exchange
    let pc = Pc::new();
    let all = writes(&pc, |u| assert_eq!(u.apply(pc.env.staged("up").to_str().unwrap()), Outcome::Done));
    let cut = |n: isize| {
        let pc = Pc::new();
        assert_eq!(pc.apply(n), None);
        pc
    };
    let pc = (0..all).rev().map(cut).find(|pc| half(pc) && fs::read(pc.at(N - 1)).unwrap() == p(N - 1, 0)).unwrap();
    other(&pc);
    pc.starts();
    pc.is(false, "given up at the start after a cut");
}

#[test]
fn only_a_login_confirms() {
    use anathema_update::trial::Trial;
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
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
    assert_eq!(pc2.starts(), 0);
    pc2.is(true, "a login");
}

/// A request in the first minute after the login is answered at once, and the update is confirmed in the same start all the same.
#[test]
fn a_request_during_the_trial() {
    use anathema_update::trial::Trial;
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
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
    };
    type Shown = (Option<String>, Sight);
    // (sees, over ssh, the last time a key was pressed) by the time; also: how often it said that nobody came
    let all = |f: &dyn Fn(u64) -> Shown, ssh: &dyn Fn(u64) -> bool, key: &dyn Fn(u64) -> Option<u64>| {
        (time.set(0), nobody.set(0));
        let look = || {
            let (t, (session, sight)) = (time.get(), f(time.get()));
            Seen { session, sight, ssh: ssh(t), idle: key(t).map(|k| std::time::Duration::from_secs(20 + t - k)) }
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

/// A PC that nobody sits at is started again and again: the update stays, and is still not called good. People who can't
/// get in still have their three starts.
#[test]
fn a_start_without_people_does_not_count() {
    use anathema_update::trial::Trial;
    let pc = Pc::new();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done));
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
    assert_eq!(pc.starts(), 0);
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
    assert_eq!(pc.starts(), 0);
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
    assert_eq!(pc.starts(), 0);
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
    assert_eq!(pc.starts(), 0);
    pc.is(true, "the second update");
    // back and forward again
    assert_eq!(pc.helper("undo", ALL, |u| u.rollback()).0, Some(Outcome::Done));
    pc.starts();
    pc.is(false, "the second update undone");
    fs::create_dir_all(pc.laid("")).unwrap();
    pc.hand_over(&hashes(&[2]));
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert_eq!(pc.starts(), 0);
    pc.is(true, "the second update again");
    // a program that was replaced here, but has another place too, stays on the list
    fs::write(pc.env.root().join("usr/bin/copy"), p(2, 1)).unwrap();
    fs::set_permissions(pc.env.root().join("usr/bin/copy"), fs::Permissions::from_mode(0o755)).unwrap();
    pc.next();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert_eq!(kcs(), (vec![2, 3], vec![2, 3]));
    let l = listed(&snapshot(&pc.mem)["anathema/xkc.bin"]);
    assert!(l.contains(&cdhash(&p(2, 1))) && !l.contains(&cdhash(&p(1, 1))));
    assert_eq!(pc.starts(), 0);
    pc.is(true, "the third update");
}

#[test]
fn a_cut_at_every_write_of_the_next_update_and_of_its_undo() {
    let pc = updated();
    let all = writes(&pc, |u| assert_eq!(u.apply(pc.env.staged("up").to_str().unwrap()), Outcome::Done));
    each(all, |n| {
        let pc = updated();
        assert_eq!(pc.apply(n), None, "cut {n} of {all}");
        assert!(pc.starts() <= 1, "cut {n}");
        pc.is(pc.env.install()["system"] == VERSIONS[2], &format!("cut {n} of {all}"));
    });
    let undo = || {
        let pc = updated();
        assert_eq!(pc.apply(ALL), Some(Outcome::Done));
        assert_eq!(pc.starts(), 0);
        pc
    };
    let all = writes(&undo(), |u| assert_eq!(u.rollback(), Outcome::Done));
    each(all, |n| {
        let pc = undo();
        assert_eq!(pc.helper("undo", n, |u| u.rollback()).0, None);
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
    fs::write(folder(&pc).join(format!("Library/Anathema/Vulkan-{NEW}/lib/libvulkan_lvp.dylib")), "other").unwrap();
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
mkdir -p "$7/usr/bin" "$9/boot"; cp "$3"/made/p* "$7/usr/bin/"; mkdir -p "$7/Library/LaunchDaemons"; cp "$3/made/job" "$7/Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist"; cp "$3/made/xkc.bin" "$9/boot/"; echo run >> "$9/runs""#;

#[test]
fn the_mac_makes_the_new_files_itself() {
    let pc = Pc::new();
    fs::remove_dir_all(pc.laid("")).unwrap();
    let folder = Paths::new(pc.env.root()).whole_system().join(V);
    let before = snapshot(&pc.mem);
    let hand = |script: &str, xcp3: u8| {
        let parts = (0..N).map(|i| json!({"path": format!("/usr/bin/p{i}"), "old": [sha_hex(&p(i, 0))], "new": sha_hex(&p(i, 1))})).chain([json!({"path": format!("/{JOB}"), "old": [sha_hex(OLD.as_bytes())], "new": sha_hex(NEW.as_bytes())})]).collect::<Vec<_>>();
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
    assert_eq!(unsafe { libc::kill(-pid, 0) }, -1, "something still runs");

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

    hand(MAKES, 34);
    assert_eq!(prepare(), Outcome::Done, "{}", status());
    assert_eq!(status()["action"], "prepare");
    pc.is(false, "prepared");
    assert!(snapshot(&pc.mem) == before, "the boot partition is as it was");
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", status());

    // now the folder has the old files, which nothing may touch
    assert_eq!(prepare(), Outcome::Failed);
    assert_eq!(pc.starts(), 0);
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
    let lib = pc.env.root().join(format!("Library/Anathema/Vulkan-{NEW}/lib"));
    fs::create_dir_all(&lib).unwrap();
    fs::write(lib.join("libvulkan_evil.dylib"), "not ours").unwrap();
    assert_eq!(pc.apply(ALL), Some(Outcome::Done), "{}", pc.env.status());
    assert!(!lib.join("libvulkan_evil.dylib").exists());
    assert_eq!(pc.starts(), 0);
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
