//! The update of the whole system through the helper's own starts, as launchd makes them: boot files, system files and
//! login keychain must end on one version, whenever the power goes and whoever takes the update back.
#![cfg(unix)]
mod common;
use anathema_update::state::Paths;
use anathema_update::system::{Part, Parts, Stage, System};
use anathema_update::updater::{Outcome, Updater};
use anathema_xboot::update::Outcome as Loader;
use common::image::{start, Image};
use common::*;
use std::cell::Cell;
use std::fs;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

const N: usize = 6;
const V: &str = "0.2.0";
const KC: &str = "Users/ada/Library/Keychains/login.keychain-db";

struct Pc {
    env: Env,
    mem: Mem,
    boot: Vec<u8>,
}

impl Pc {
    /// The new boot files are in place, the new system files prepared; not restarted yet.
    fn new() -> Pc {
        let env = Env::new();
        for d in ["usr/bin", "Users/ada/Library/Keychains"] {
            fs::create_dir_all(env.root().join(d)).unwrap();
        }
        let root = env.root().canonicalize().unwrap();
        let laid = Paths::new(&root).whole_system().join(V).join("files/usr/bin");
        fs::create_dir_all(&laid).unwrap();
        let mut files = Vec::new();
        for i in 0..N {
            fs::write(root.join(format!("usr/bin/p{i}")), "old").unwrap();
            fs::write(laid.join(format!("p{i}")), "new").unwrap();
            files.push(Part { path: format!("/usr/bin/p{i}"), old: vec![sha_hex(b"old")], new: Some(sha_hex(b"new")), mode: 0 });
        }
        fs::write(root.join(KC), "kc old").unwrap();
        let mem = standard_image();
        let pc = Pc { env, boot: snapshot(&mem)["anathema/xkc.bin"].clone(), mem };
        pc.system("one", None, |s| s.ready(&Parts { format: 1, version: V.into(), files }).unwrap());
        let (up, dir) = (standard_update(), pc.env.staged("up"));
        write_update(&dir, &manifest_json(V, Some("0.1.0"), &up), &up);
        assert_eq!(pc.helper("one", None, |u| u.apply(dir.to_str().unwrap())).0, Some(Outcome::Done));
        pc
    }
    fn system<T>(&self, session: &str, cut: Option<usize>, f: impl FnOnce(&System) -> T) -> (Option<T>, usize) {
        let n = Cell::new(0);
        let s = System { paths: Paths::new(self.env.root()), session: session.into(), first_uid: 501, before_write: &|| step(&n, cut) };
        (catch_unwind(AssertUnwindSafe(|| f(&s))).ok(), n.get())
    }
    /// One run of the helper; `cut`: the power goes before that change to the volume. Its result, changes, restarts.
    fn helper<T>(&self, session: &str, cut: Option<usize>, f: impl FnOnce(&Updater) -> T) -> (Option<T>, usize, usize) {
        let (n, restarts, op) = (Cell::new(0), Cell::new(0), Opener::new(self.mem.clone()));
        let (count, again) = (|| step(&n, cut), || restarts.set(restarts.get() + 1));
        let mut u = Updater::new(self.env.root(), key().verifying_key(), &op);
        (u.session, u.before_write, u.restart) = (session.into(), &count, &again);
        (catch_unwind(AssertUnwindSafe(|| f(&u))).ok(), n.get(), restarts.get())
    }
    /// Loader and helper at every start until nobody restarts any more. How often that was.
    fn starts(&self) -> usize {
        for i in 0..6 {
            start(&mut Image(self.mem.clone()));
            if self.helper(&format!("start {i}"), None, |u| u.process_queue()).2 == 0 {
                return i;
            }
        }
        panic!("restarts for ever");
    }
    fn is(&self, new: bool, at: &str) {
        let all: Vec<bool> = (0..N).map(|i| fs::read(self.env.root().join(format!("usr/bin/p{i}"))).unwrap() == b"new").collect();
        assert_eq!(all, [new; N], "{at}: system files");
        assert_eq!(snapshot(&self.mem)["anathema/xkc.bin"] != self.boot, new, "{at}: boot files");
        assert_eq!(self.env.install()["system"], if new { V } else { "0.1.0" }, "{at}: record");
        assert!(!snapshot(&self.mem).contains_key("anathema/update-pending"), "{at}: still pending");
    }
    fn keychain(&self) -> String {
        fs::read_to_string(self.env.root().join(KC)).unwrap()
    }
}

fn step(n: &Cell<usize>, cut: Option<usize>) {
    if Some(n.get()) == cut {
        resume_unwind(Box::new("cut"));
    }
    n.set(n.get() + 1);
}

#[test]
fn a_cut_exchange_is_finished_at_the_next_start_and_only_then_confirmed() {
    let all = Pc::new().system("one", None, |s| s.exchange().unwrap()).1;
    assert!(all > N, "{all}");
    // the first change is the copy of a keychain: before the journal says so, nothing has begun
    for n in 2..all {
        let pc = Pc::new();
        assert!(pc.system("one", Some(n), |s| s.exchange()).0.is_none());
        // launchd may start the helper again before the restart
        assert_eq!(pc.helper("one", None, |u| u.process_queue()).2, 0);
        assert_eq!(pc.starts(), 1, "cut {n}: one more restart, no more");
        pc.is(true, &format!("cut {n}"));
        assert_eq!(pc.system("x", None, |s| s.stage()).0.unwrap().unwrap().unwrap().1, Stage::Confirmed);
    }
}

#[test]
fn when_the_loader_goes_back_the_system_follows() {
    let pc = Pc::new();
    pc.system("one", None, |s| s.exchange().unwrap());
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
fn a_cut_at_every_change_of_the_undo() {
    let prepare = || {
        let pc = Pc::new();
        pc.system("one", None, |s| s.exchange().unwrap());
        assert_eq!(pc.starts(), 0);
        pc.is(true, "updated");
        fs::write(pc.env.root().join(KC), "kc new").unwrap();
        pc
    };
    let (r, all, _) = prepare().helper("two", None, |u| u.rollback());
    assert_eq!(r, Some(Outcome::Done));
    assert!(all > N, "{all}");
    for n in (1..all).map(Some).chain([None]) {
        let pc = prepare();
        assert_eq!(pc.helper("two", n, |u| u.rollback()).0.is_none(), n.is_some());
        pc.starts();
        pc.is(false, &format!("cut {n:?}"));
        assert_eq!(pc.keychain(), "kc old", "cut {n:?}");
    }
}

#[test]
fn when_a_file_cannot_be_replaced_the_boot_files_go_back_too() {
    let pc = Pc::new();
    assert!(pc.system("one", Some(5), |s| s.exchange()).0.is_none());
    fs::remove_file(pc.env.root().join("usr/bin/p5")).unwrap();
    fs::write(pc.env.root().join("usr/bin/p5"), "old").unwrap();
    pc.starts();
    pc.is(false, "after the failure");
}
