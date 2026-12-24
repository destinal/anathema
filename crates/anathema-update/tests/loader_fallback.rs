//! The helper and the loader agree on the ESP: the real loader check runs on the image the real helper wrote.
mod common;
use anathema_update::updater::{Outcome, Updater};
use anathema_xboot::update::{on_screen, take_back, undo_damaged, Esp, Outcome as Loader};
use common::image::{start, Image};
use common::*;

fn updater<'a>(env: &Env, op: &'a Opener, session: &str) -> Updater<'a> {
    let mut u = Updater::new(env.root(), key().verifying_key(), op);
    u.session = session.into();
    u
}

fn apply(env: &Env, op: &Opener, version: &str) {
    let files = standard_update();
    let dir = env.staged(version);
    write_update(&dir, &manifest_json(version, Some("0.1.0"), &files), &files);
    assert_eq!(updater(env, op, "before-restart").apply(dir.to_str().unwrap()), Outcome::Done);
}

#[test]
fn an_update_that_never_boots_is_undone_and_reported() {
    let env = Env::new();
    let mem = standard_image();
    let before = snapshot(&mem);
    let op = Opener::new(mem.clone());
    apply(&env, &op, "0.2.0");

    let mut esp = Image(mem.clone());
    for n in 1..=3 {
        assert_eq!(start(&mut esp), Loader::Counted(n));
    }
    assert_eq!(start(&mut esp), Loader::RolledBack);
    assert!(on_screen(&mut esp).starts_with("The last system update did not start"));

    let u = updater(&env, &op, "after-fallback");
    assert_eq!(u.confirm(), Outcome::Done);
    let st = env.status();
    assert_eq!(st["state"], "rolled-back");
    assert_eq!(st["message"], "Update 0.2.0 did not start, so Anathema went back to 0.1.0.");
    assert_eq!(env.install()["system"], "0.1.0");
    assert!(env.install()["previous"].is_null());
    assert_eq!(snapshot(&mem), before);
    // and there is nothing left to undo
    assert_eq!(u.confirm(), Outcome::Nothing);
    assert_eq!(u.rollback(), Outcome::Failed);
}

#[test]
fn only_a_restart_confirms_an_update() {
    let env = Env::new();
    let mem = standard_image();
    let op = Opener::new(mem.clone());
    apply(&env, &op, "0.2.0");

    // launchd can start the helper again before the restart: that proves nothing
    assert_eq!(updater(&env, &op, "before-restart").confirm(), Outcome::Nothing);
    assert!(snapshot(&mem).contains_key("anathema/update-pending"));

    assert_eq!(start(&mut Image(mem.clone())), Loader::Counted(1));
    assert_eq!(updater(&env, &op, "after-restart").confirm(), Outcome::Done);
    assert_eq!(env.status()["state"], "confirmed");
    assert!(!snapshot(&mem).contains_key("anathema/update-pending"));
    assert_eq!(start(&mut Image(mem.clone())), Loader::Nothing);
}

/// Months after a good update the kext collection turns out damaged: the loader goes back to the set from before it.
#[test]
fn a_damaged_kext_collection_goes_back_to_the_files_before_the_last_update() {
    let env = Env::new();
    let mem = standard_image();
    let before = snapshot(&mem);
    let op = Opener::new(mem.clone());
    apply(&env, &op, "0.2.0");
    let mut esp = Image(mem.clone());
    let mut log = String::new();
    assert_eq!(start(&mut esp), Loader::Counted(1));
    assert_eq!(updater(&env, &op, "after-restart").confirm(), Outcome::Done);
    assert_eq!(start(&mut esp), Loader::Nothing);

    let old = before["anathema/xkc.bin"].clone();
    // an earlier collection that is damaged too is no use, and then nothing changes
    let good = snapshot(&mem);
    assert_eq!(undo_damaged(&mut esp, |_| false, &mut log), Loader::Nothing);
    assert_eq!(snapshot(&mem), good);
    assert_eq!(undo_damaged(&mut esp, |kc| kc == old, &mut log), Loader::RolledBack, "{log}");
    assert!(take_back(&mut esp, &mut log), "{log}");

    let u = updater(&env, &op, "after-fallback");
    assert_eq!(u.confirm(), Outcome::Done);
    assert_eq!(env.status()["message"], "The startup files of 0.2.0 were damaged, so Anathema went back to 0.1.0.");
    assert_eq!(env.install()["system"], "0.1.0");
    assert_eq!(snapshot(&mem), before);
}

/// The installer's spare copy: the version stays, and the message does not call it an earlier one.
#[test]
fn the_spare_copy_of_a_fresh_install_is_not_an_earlier_version() {
    let env = Env::new();
    let mem = standard_image();
    let op = Opener::new(mem.clone());
    let v = env.install()["system"].as_str().unwrap().to_string();
    let mut esp = Image(mem.clone());
    let good = esp.read("anathema/xkc.bin").unwrap();
    assert!(esp.write("anathema/xkc.bin.prev", &good) && esp.write("anathema/xkc.bin", b"damaged"));
    assert!(esp.write("anathema/update-undo", format!("version={v}\nprevious={v}\ntries=0\ntarget=anathema/xkc.bin\nend\n").as_bytes()));
    assert_eq!(undo_damaged(&mut esp, |kc| kc == good, &mut String::new()), Loader::RolledBack);
    assert!(take_back(&mut esp, &mut String::new()));
    assert_eq!(updater(&env, &op, "after").confirm(), Outcome::Done);
    assert_eq!(env.status()["message"], "A startup file was damaged, so Anathema put its spare copy back.");
    assert_eq!(env.install()["system"], v.as_str());
    assert_eq!(esp.read("anathema/xkc.bin").unwrap(), good);
}

/// A fresh installation with drivers that no real PC has run: the installer writes the pending file, no update does.
fn with_new_drivers() -> (Env, Mem, Vec<u8>) {
    let (env, mem) = (Env::new(), standard_image());
    let v = env.install()["system"].as_str().unwrap().to_string();
    let mut esp = Image(mem.clone());
    assert!(esp.write("anathema/xkc.bin.prev", b"without the new drivers"));
    let pending = format!("version={v}\nprevious={v}\ntries=0\ntarget=anathema/xkc.bin\nnew-drivers=AnathemaALC,AnathemaMSK\nend\n");
    assert!(esp.write("anathema/update-pending", pending.as_bytes()));
    let all = esp.read("anathema/xkc.bin").unwrap();
    (env, mem, all)
}

#[test]
fn new_drivers_that_do_not_start_go_and_the_user_is_told() {
    let (env, mem, _) = with_new_drivers();
    let (op, install) = (Opener::new(mem.clone()), env.install());
    let mut esp = Image(mem.clone());
    for n in 1..=3 {
        assert_eq!(start(&mut esp), Loader::Counted(n));
    }
    assert_eq!(start(&mut esp), Loader::RolledBack);
    let marker = String::from_utf8(esp.read("anathema/update-rolled-back").unwrap()).unwrap();
    assert!(marker.contains("\nnew-drivers=AnathemaALC,AnathemaMSK\n"), "{marker}");
    assert_eq!(on_screen(&mut esp), "macOS did not start with a new driver, so Anathema goes on without its new\ndrivers.");
    assert_eq!(updater(&env, &op, "after").confirm(), Outcome::Done);
    assert_eq!(env.status()["message"], "This PC didn't start with a new driver, so Anathema went on without its new drivers. The network port may not work.");
    assert_eq!(env.install(), install);
    let files = snapshot(&mem);
    assert_eq!(files["anathema/xkc.bin"], b"without the new drivers");
    assert!(!files.keys().any(|k| k.contains("update-") || k.contains(".prev")), "{:?}", files.keys());
    assert_eq!(updater(&env, &op, "after").confirm(), Outcome::Nothing);
}

#[test]
fn new_drivers_that_start_are_kept_without_a_message() {
    let (env, mem, all) = with_new_drivers();
    let (op, install) = (Opener::new(mem.clone()), env.install());
    let mut esp = Image(mem.clone());
    assert_eq!(start(&mut esp), Loader::Counted(1));
    assert_eq!(updater(&env, &op, "after").confirm(), Outcome::Done);
    assert!(!env.root().join("Library/Anathema/Updates/status.json").exists());
    assert_eq!((env.install(), start(&mut esp)), (install.clone(), Loader::Nothing));
    // from now on the smaller collection is the spare
    assert_eq!(esp.read("anathema/xkc.bin").unwrap(), all);
    assert_eq!(undo_damaged(&mut esp, |kc| kc == b"without the new drivers", &mut String::new()), Loader::RolledBack);
    assert!(on_screen(&mut esp).starts_with("The files macOS starts from were damaged"));
    assert!(take_back(&mut esp, &mut String::new()));
    assert_eq!(updater(&env, &op, "later").confirm(), Outcome::Done);
    assert_eq!(env.status()["message"], "A startup file was damaged, so Anathema put its spare copy back. It has no new drivers, so the network port may not work.");
    assert_eq!(env.install(), install);
}
