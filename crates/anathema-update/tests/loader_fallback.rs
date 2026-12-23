//! The helper and the loader agree on the ESP: the real loader check runs on the image the real helper wrote.
mod common;
use anathema_update::updater::{Outcome, Updater};
use anathema_xboot::update::Outcome as Loader;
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
