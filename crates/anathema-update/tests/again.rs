//! One more start on trial for drivers left out after failed starts: what the loader and the updater make of it, and a
//! power cut after every write.
mod common;
use anathema_update::updater::{arm_retry, Outcome, Updater};
use anathema_xboot::update::{Esp, Outcome as Loader, MAX_TRIES, PENDING};
use common::image::{start, Image};
use common::*;

const KC: &str = "anathema/xkc.bin";

fn updater<'a>(env: &Env, op: &'a Opener, session: &str) -> Updater<'a> {
    let mut u = Updater::new(env.root(), key().verifying_key(), op);
    u.session = session.into();
    u
}

/// A boot partition after the drivers were left out: the collection without them, no record. And the one with them.
fn left_out() -> (Mem, Vec<u8>, Vec<u8>) {
    let before = standard_image();
    let with: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let without = snapshot(&before)[KC].clone();
    // Free entries in the folder, so that it does not grow while the button works. A folder that grows as the power goes can
    // lose its new cluster with any writer of this partition, and `mend` repairs files only.
    let fs = fatfs::FileSystem::new(before.clone(), fatfs::FsOptions::new()).unwrap();
    let pads: Vec<String> = (0..32).map(|i| format!("anathema/pad{i}")).collect();
    pads.iter().for_each(|p| drop(fs.root_dir().create_file(p).unwrap()));
    pads.iter().for_each(|p| fs.root_dir().remove(p).unwrap());
    fs.unmount().unwrap();
    (before, with, without)
}

fn kc(m: &Mem) -> Vec<u8> {
    snapshot(m)[KC].clone()
}

#[test]
fn a_good_start_keeps_the_drivers() {
    let (env, (before, with, without)) = (Env::new(), left_out());
    let op = Opener::new(before.deep_clone());
    arm_retry(&op, "one", "AnathemaRadeon", &with).unwrap();
    assert_eq!((kc(&op.mem), snapshot(&op.mem)["anathema/xkc.bin.prev"].clone()), (with.clone(), without));
    assert!(!snapshot(&op.mem).contains_key("anathema/xkc.bin.try"));
    // the same start: nothing is judged
    assert_eq!(updater(&env, &op, "one").confirm(), Outcome::Nothing);
    let mut esp = Image(op.mem.clone());
    assert!(esp.exists(PENDING) == Some(true));
    assert_eq!(start(&mut esp), Loader::Counted(MAX_TRIES));
    assert_eq!(updater(&env, &op, "two").confirm(), Outcome::Done);
    assert_eq!((start(&mut esp), kc(&op.mem)), (Loader::Nothing, with));
}

#[test]
fn one_bad_start_leaves_them_out_again_for_good() {
    let (env, (before, with, without)) = (Env::new(), left_out());
    let op = Opener::new(before);
    arm_retry(&op, "one", "AnathemaRadeon", &with).unwrap();
    let mut esp = Image(op.mem.clone());
    // one start with them, and the next is already without
    assert_eq!((start(&mut esp), start(&mut esp)), (Loader::Counted(MAX_TRIES), Loader::RolledBack));
    assert_eq!(kc(&op.mem), without);
    updater(&env, &op, "three").confirm();
    assert!(env.status()["message"].as_str().unwrap().starts_with("This PC didn't start with its graphics driver"), "{}", env.status());
    assert_eq!((start(&mut esp), kc(&op.mem)), (Loader::Nothing, without));
    assert!(!snapshot(&op.mem).contains_key("anathema/xkc.bin.prev"));
}

#[test]
fn not_twice() {
    let (before, with, _) = left_out();
    let op = Opener::new(before);
    arm_retry(&op, "one", "AnathemaRadeon", &with).unwrap();
    let armed = snapshot(&op.mem);
    assert!(arm_retry(&op, "one", "AnathemaRadeon", b"another").is_err());
    assert_eq!(snapshot(&op.mem), armed);
}

/// The power goes while it is set up: the next start works, and then either the drivers get their start and a bad one
/// takes them out, or nothing happened and it can be done again. Never "they work" for a start without them.
#[test]
fn no_cut_between_the_button_and_the_restart_does_harm() {
    let (env, (before, with, without)) = (Env::new(), left_out());
    let op = Opener::new(before.deep_clone());
    arm_retry(&op, "one", "AnathemaRadeon", &with).unwrap();
    let (mut tried, mut not) = (0, 0);
    let which = |k: &[u8]| if k == with { "with" } else { "without" };
    cuts(&before, &op, &mut |at, m, _| {
        let bad = m.deep_clone();
        // a good start
        let env = Env::new();
        let (mut esp, op) = (Image(m.clone()), Opener::new(m.clone()));
        start(&mut esp);
        let now = kc(m);
        assert!(now == with || now == without, "{at}");
        updater(&env, &op, "after").confirm();
        let (next, then) = (start(&mut esp), kc(m));
        assert!(next == Loader::Nothing && then == now, "{at}: {next:?}, collection {} then {}, files {:?}, record {:?}", which(&now), which(&then), snapshot(m).iter().map(|(k, v)| (k.clone(), v.len())).collect::<Vec<_>>(), snapshot(m).get("anathema/update-pending").map(|p| String::from_utf8_lossy(p).into_owned()));
        if now == with {
            tried += 1;
        } else {
            not += 1;
            let said = std::fs::read_to_string(env.root().join("Library/Anathema/Updates/status.json")).unwrap_or_default();
            assert!(!said.contains("new drivers") && !said.contains("graphics"), "{at}: {said}");
            arm_retry(&op, "two", "AnathemaRadeon", &with).unwrap_or_else(|e| panic!("{at}: {e}"));
            assert!(kc(m) == with, "{at}");
        }
        // bad starts, every one of them
        let mut esp = Image(bad.clone());
        let mut n = 0;
        while start(&mut esp) != Loader::Nothing {
            n += 1;
            assert!(n < 5, "{at}");
        }
        assert_eq!(kc(&bad), without, "{at}");
    });
    assert!(tried > 0 && not > 0, "{tried} {not}");
}

/// What the drive can hold after a cut at each write of the log (as in power_cut.rs).
fn cuts(start: &Mem, op: &Opener, see: &mut dyn FnMut(&str, &Mem, &[Option<Vec<u8>>])) {
    let log = op.log.lock().unwrap();
    let (kept, mut open) = (start.deep_clone(), Vec::<&Write1>::new());
    let put = |m: &Mem, w: &Write1| m.data.lock().unwrap()[w.at as usize..][..w.data.len()].copy_from_slice(&w.data);
    let mut seen = 0;
    for (n, w) in log.iter().enumerate() {
        let Some(w) = w else {
            open.drain(..).for_each(|w| put(&kept, w));
            continue;
        };
        open.push(w);
        for only in [false, true] {
            let m = kept.deep_clone();
            open.iter().filter(|x| !only || std::ptr::eq(**x, w)).for_each(|x| put(&m, x));
            see(&format!("cut at {n}{}", if only { ", the writes before it lost" } else { "" }), &m, &w.files);
            seen += 1;
        }
    }
    assert!(seen > 20, "{seen}");
}
