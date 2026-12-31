//! The helper and the loader agree on the ESP: the real loader check runs on the image the real helper wrote.
mod common;
use anathema_update::blockdev::Dev;
use anathema_update::esp::EspOpener;
use anathema_update::trial::{End, Trial};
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
    installed_with("AnathemaALC,AnathemaMSK", 0)
}

fn installed_with(names: &str, tries: u32) -> (Env, Mem, Vec<u8>) {
    let (env, mem) = (Env::new(), standard_image());
    let v = env.install()["system"].as_str().unwrap().to_string();
    let mut esp = Image(mem.clone());
    assert!(esp.write("anathema/xkc.bin.prev", b"without the new drivers"));
    let pending = format!("version={v}\nprevious={v}\ntries={tries}\ntarget=anathema/xkc.bin\nnew-drivers={names}\nend\n");
    assert!(esp.write("anathema/update-pending", pending.as_bytes()));
    let all = esp.read("anathema/xkc.bin").unwrap();
    (env, mem, all)
}

#[test]
fn new_drivers_that_do_not_start_go_and_the_user_is_told() {
    let (env, mem, all) = with_new_drivers();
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
    assert_eq!(env.status()["message"], "The last start with this PC's new drivers didn't work, so Anathema left them out this time. It tries them once more at the next restart. The network port may not work.");
    // the second and last time
    assert_eq!(snapshot(&mem)["anathema/xkc.bin"], all);
    assert_eq!((start(&mut esp), start(&mut esp)), (Loader::Counted(3), Loader::RolledBack));
    assert_eq!(updater(&env, &op, "after the second").confirm(), Outcome::Done);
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

const WITHOUT: &[u8] = b"without the new drivers";

/// One start in macOS: what the helper does, with somebody getting in, nobody, or no picture at all.
fn helper(env: &Env, op: &Opener, session: &str, seen: Trial) -> (Vec<Outcome>, usize) {
    let (asked, restarts) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let trial = |_: &dyn Fn()| {
        asked.set(asked.get() + 1);
        if seen == Trial::Passed { Trial::Passed } else { Trial::Stuck }
    };
    let restart = || restarts.set(restarts.get() + 1);
    let mut u = updater(env, op, session);
    (u.trial, u.restart) = (&trial, &restart);
    let o = u.process_queue();
    assert_eq!(asked.get(), 1, "{session}: nobody was waited for");
    (o, restarts.get())
}

/// The power went in the very first start of a new installation: the graphics driver is back after the next restart.
#[test]
fn a_graphics_driver_left_out_after_one_bad_start_comes_back_by_itself() {
    let (env, mem, all) = installed_with("AnathemaRadeon", 2);
    let op = Opener::new(mem.clone());
    let mut esp = Image(mem.clone());
    assert_eq!((start(&mut esp), start(&mut esp)), (Loader::Counted(3), Loader::RolledBack));
    assert_eq!(snapshot(&mem)["anathema/xkc.bin"], WITHOUT);
    assert_eq!(helper(&env, &op, "without", Trial::Passed), (vec![Outcome::Done], 0));
    let said = env.status()["message"].as_str().unwrap().to_string();
    assert_eq!(said, "The last start with this PC's new drivers didn't work, so Anathema left them out this time. It tries them once more at the next restart. Until then the screen is drawn without the graphics card, which is slower.");
    let files = snapshot(&mem);
    assert_eq!((&files["anathema/xkc.bin"], files[SPARE].as_slice()), (&all, WITHOUT));
    assert!(!files.contains_key("anathema/update-rolled-back"));
    // the helper runs again before the restart
    assert_eq!(updater(&env, &op, "without").process_queue(), [Outcome::Nothing]);
    assert!(snapshot(&mem).contains_key("anathema/update-pending"));
    assert_eq!(start(&mut esp), Loader::Counted(3));
    assert_eq!(helper(&env, &op, "with again", Trial::Passed), (vec![Outcome::Done], 0));
    // no note any more that the driver is left out
    assert_eq!(env.status()["state"], "confirmed");
    assert_eq!(start(&mut esp), Loader::Nothing);
    let files = snapshot(&mem);
    assert_eq!((&files["anathema/xkc.bin"], files[SPARE].as_slice()), (&all, WITHOUT));
}

/// The driver really is at fault: it had two starts, and then never again one.
#[test]
fn a_graphics_driver_that_fails_twice_stays_out() {
    let (env, mem, _) = installed_with("AnathemaRadeon", 2);
    let op = Opener::new(mem.clone());
    let mut esp = Image(mem.clone());
    for session in ["first", "second"] {
        assert_eq!((start(&mut esp), start(&mut esp)), (Loader::Counted(3), Loader::RolledBack), "{session}");
        assert_eq!(helper(&env, &op, session, Trial::Passed), (vec![Outcome::Done], 0));
    }
    assert_eq!(env.status()["message"], "This PC didn't start with its graphics driver, so Anathema went on without it. The screen is drawn without the graphics card, which is slower.");
    let files = snapshot(&mem);
    assert_eq!(files["anathema/xkc.bin"], WITHOUT);
    assert!(!files.keys().any(|k| k.contains("update-") || k.contains(".prev")), "{:?}", files.keys());
    assert_eq!(start(&mut esp), Loader::Nothing);
}

/// macOS runs and the screen stays dark: the helper running proves nothing, whoever sits there switches off.
#[test]
fn a_first_start_with_a_dark_screen_is_not_a_good_one() {
    let (env, mem, _) = installed_with("AnathemaALC,NVClean", 2);
    let op = Opener::new(mem.clone());
    let mut esp = Image(mem.clone());
    assert_eq!(start(&mut esp), Loader::Counted(3));
    // no login window: restarted, and the loader counts that start
    assert_eq!(helper(&env, &op, "dark", Trial::Stuck), (vec![Outcome::Done], 1));
    assert_eq!(start(&mut esp), Loader::RolledBack);
    // none without them either: they are not at fault, nothing is decided and the PC doesn't restart for ever
    assert_eq!(helper(&env, &op, "dark without", Trial::Stuck), (vec![Outcome::Failed], 0));
    assert_eq!((start(&mut esp), &snapshot(&mem)["anathema/xkc.bin"][..]), (Loader::Nothing, WITHOUT));
    assert_eq!(helper(&env, &op, "good without", Trial::Passed), (vec![Outcome::Done], 0));
    assert!(env.status()["message"].as_str().unwrap().ends_with("once more at the next restart. Until then the screen is drawn without the graphics card, which is slower. The network port may not work."));
}

/// A start that ends in order while it is on trial. `kept`: whether the drive had been told to keep everything at the end.
fn ends(env: &Env, mem: &Mem, session: &str, end: End) -> (Vec<Outcome>, bool) {
    struct Drive<'a>(Opener, &'a std::cell::RefCell<Vec<u8>>, Mem);
    impl EspOpener for Drive<'_> {
        fn open(&self) -> Result<Box<dyn Dev>, String> {
            self.0.open()
        }
        fn settle(&self) -> Result<(), String> {
            self.1.replace(self.2.data.lock().unwrap().clone());
            Ok(())
        }
    }
    let on_the_drive = std::cell::RefCell::new(mem.data.lock().unwrap().clone());
    let drive = Drive(Opener::new(mem.clone()), &on_the_drive, mem.clone());
    let trial = |_: &dyn Fn()| Trial::Down(end);
    let mut u = Updater::new(env.root(), key().verifying_key(), &drive);
    (u.session, u.trial) = (session.into(), &trial);
    let o = u.process_queue();
    let kept = *on_the_drive.borrow() == *mem.data.lock().unwrap();
    (o, kept)
}

/// Whoever installs, looks around for half a minute and shuts down has had a good start.
#[test]
fn a_shutdown_soon_after_the_login_keeps_the_graphics_driver() {
    let (env, mem, all) = installed_with("NVClean", 2);
    let mut esp = Image(mem.clone());
    assert_eq!(start(&mut esp), Loader::Counted(3));
    assert_eq!(ends(&env, &mem, "short", End::Good), (vec![Outcome::Done], true));
    for _ in 0..3 {
        assert_eq!(start(&mut esp), Loader::Nothing);
    }
    assert_eq!(snapshot(&mem)["anathema/xkc.bin"], all);
}

/// The same in the start without the driver: the next one has it again.
#[test]
fn a_short_start_without_the_graphics_driver_brings_it_back() {
    let (env, mem, all) = installed_with("NVClean", 2);
    let mut esp = Image(mem.clone());
    assert_eq!((start(&mut esp), start(&mut esp)), (Loader::Counted(3), Loader::RolledBack));
    // nobody logged in: still without, and still not for good
    assert_eq!(ends(&env, &mem, "nobody", End::Open).0, [Outcome::Nothing]);
    assert_eq!((start(&mut esp), &snapshot(&mem)["anathema/xkc.bin"][..]), (Loader::Nothing, WITHOUT));
    assert_eq!(ends(&env, &mem, "short", End::Good), (vec![Outcome::Done], true));
    assert_eq!(start(&mut esp), Loader::Counted(3));
    assert_eq!(snapshot(&mem)["anathema/xkc.bin"], all);
    assert_eq!(ends(&env, &mem, "short again", End::Good), (vec![Outcome::Done], true));
    assert_eq!(start(&mut esp), Loader::Nothing);
}

/// Shut down at the login window as often as you like: neither good nor bad. With nothing on the screen it is a bad start.
#[test]
fn a_shutdown_before_the_login_uses_no_start_up() {
    let (env, mem, _) = installed_with("AnathemaHSW", 2);
    let mut esp = Image(mem.clone());
    for n in 0..4 {
        assert_eq!(start(&mut esp), Loader::Counted(3), "{n}");
        assert_eq!(ends(&env, &mem, &format!("start {n}"), End::Open), (vec![Outcome::Nothing], true));
    }
    assert_eq!(start(&mut esp), Loader::Counted(3));
    assert_eq!(ends(&env, &mem, "black", End::Bad).0, [Outcome::Nothing]);
    assert_eq!(start(&mut esp), Loader::RolledBack);
}

/// Half an hour at the login window with nobody there: that one start does not count, but the driver has not three more.
#[test]
fn a_quiet_first_start_gives_the_graphics_driver_its_one_start_back() {
    let (env, mem, _) = installed_with("AnathemaHSW", 2);
    let op = Opener::new(mem.clone());
    let mut esp = Image(mem.clone());
    for session in ["one night", "another"] {
        assert_eq!(start(&mut esp), Loader::Counted(3));
        let trial = |nobody: &dyn Fn()| {
            nobody();
            nobody();
            Trial::Asked
        };
        let mut u = updater(&env, &op, session);
        let once = std::cell::Cell::new(false);
        let trial = |n: &dyn Fn()| if once.replace(true) { Trial::Stuck } else { trial(n) };
        u.trial = &trial;
        u.process_queue();
        assert!(String::from_utf8(snapshot(&mem)["anathema/update-pending"].clone()).unwrap().contains("\ntries=2\n"));
    }
    assert_eq!((start(&mut esp), start(&mut esp)), (Loader::Counted(3), Loader::RolledBack));
}

/// The message has other words for a graphics driver: the names are those of the installer's list.
#[test]
fn the_graphics_drivers_are_those_of_the_installer() {
    let list = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../anathema-core/data/kexts.json")).unwrap();
    let list: serde_json::Value = serde_json::from_str(&list).unwrap();
    let rows = list["kexts"].as_array().or(list.as_array()).unwrap();
    let of: Vec<&str> = rows.iter().filter(|k| k["screen"] == true).map(|k| k["kext"].as_str().unwrap()).collect();
    assert_eq!(of, anathema_update::updater::GRAPHICS);
}

const SPARE: &str = "anathema/xkc.bin.prev";
const RECORD: &str = "anathema/update-undo";

/// A fresh install as the installer leaves it: a spare copy of the kext collection and its record.
fn fresh() -> (Env, Mem, Vec<u8>) {
    let (env, mem) = (Env::new(), standard_image());
    let mut esp = Image(mem.clone());
    let good = esp.read("anathema/xkc.bin").unwrap();
    assert!(esp.write(SPARE, &good));
    assert!(esp.write(RECORD, b"version=0.1.0\nprevious=0.1.0\ntries=0\ntarget=anathema/xkc.bin\nend\n"));
    (env, mem, good)
}

fn apply_only(env: &Env, op: &Opener, version: &str, only: &str) {
    let mut files = standard_update();
    files.push(UpFile { name: "xkernel", target: "esp:anathema/xkernel", component: "kernel", data: vec![14u8; 900] });
    files.retain(|f| f.name == only);
    let dir = env.staged(version);
    write_update(&dir, &manifest_json(version, Some("0.1.0"), &files), &files);
    assert_eq!(updater(env, op, "before-restart").apply(dir.to_str().unwrap()), Outcome::Done, "{}", env.status());
}

fn damage(mem: &Mem, good: &[u8]) -> Loader {
    let mut esp = Image(mem.clone());
    assert!(esp.write("anathema/xkc.bin", b"damaged"));
    let o = undo_damaged(&mut esp, |kc| kc == good, &mut String::new());
    assert!(o != Loader::RolledBack || take_back(&mut esp, &mut String::new()));
    o
}

/// An update with nothing but a loader leaves the spare copy usable, and using it does not touch that update.
#[test]
fn an_update_without_a_kext_collection_keeps_the_spare_copy() {
    let (env, mem, good) = fresh();
    let op = Opener::new(mem.clone());
    apply_only(&env, &op, "0.2.0", "BOOTX64.EFI");
    assert_eq!(start(&mut Image(mem.clone())), Loader::Counted(1));
    assert_eq!(updater(&env, &op, "after-restart").confirm(), Outcome::Done);
    assert!(!snapshot(&mem).contains_key("anathema/update-pending"));
    let new_loader = snapshot(&mem)["efi/boot/bootx64.efi"].clone();

    assert_eq!(damage(&mem, &good), Loader::RolledBack);
    assert_eq!(updater(&env, &op, "after-fallback").confirm(), Outcome::Done);
    assert_eq!(env.status()["message"], "A startup file was damaged, so Anathema put its spare copy back.");
    assert_eq!(env.install()["system"], "0.2.0");
    let files = snapshot(&mem);
    assert_eq!((&files["anathema/xkc.bin"], &files["efi/boot/bootx64.efi"]), (&good, &new_loader));
    assert!(!files.contains_key(RECORD) && !files.contains_key(SPARE));
    // the update itself can still be undone
    assert_eq!(updater(&env, &op, "after-fallback").rollback(), Outcome::Done);
    assert_eq!(env.install()["system"], "0.1.0");
}

/// While that update is unconfirmed, everything goes back to before it.
#[test]
fn a_damaged_collection_during_an_unconfirmed_loader_update_undoes_both() {
    let (env, mem, good) = fresh();
    let op = Opener::new(mem.clone());
    let loader = snapshot(&mem)["efi/boot/bootx64.efi"].clone();
    apply_only(&env, &op, "0.2.0", "BOOTX64.EFI");
    assert_eq!(start(&mut Image(mem.clone())), Loader::Counted(1));
    assert_eq!(damage(&mem, &good), Loader::RolledBack);
    assert_eq!(updater(&env, &op, "after-fallback").confirm(), Outcome::Done);
    assert_eq!(env.status()["message"], "The startup files of 0.2.0 were damaged, so Anathema went back to 0.1.0.");
    assert_eq!(env.install()["system"], "0.1.0");
    let files = snapshot(&mem);
    assert_eq!((&files["anathema/xkc.bin"], &files["efi/boot/bootx64.efi"]), (&good, &loader));
    assert_eq!(files.keys().filter(|k| k.contains(".prev") || k.contains("update-")).count(), 0, "{:?}", files.keys());
}

/// Undoing such an update, by the loader or by the user, leaves the spare copy usable too.
#[test]
fn undoing_an_update_without_a_kext_collection_keeps_the_spare_copy() {
    for by_loader in [true, false] {
        let (env, mem, good) = fresh();
        let op = Opener::new(mem.clone());
        let before = snapshot(&mem);
        apply_only(&env, &op, "0.2.0", "BOOTX64.EFI");
        let mut esp = Image(mem.clone());
        if by_loader {
            for n in 1..=3 {
                assert_eq!(start(&mut esp), Loader::Counted(n));
            }
            assert_eq!(start(&mut esp), Loader::RolledBack);
            assert_eq!(updater(&env, &op, "after-fallback").confirm(), Outcome::Done);
            assert_eq!(env.status()["message"], "Update 0.2.0 did not start, so Anathema went back to 0.1.0.");
        } else {
            assert_eq!(start(&mut esp), Loader::Counted(1));
            assert_eq!(updater(&env, &op, "after-restart").confirm(), Outcome::Done);
            assert_eq!(updater(&env, &op, "after-restart").rollback(), Outcome::Done);
        }
        assert_eq!(snapshot(&mem), before, "by_loader {by_loader}");
        assert_eq!(damage(&mem, &good), Loader::RolledBack);
        assert_eq!(updater(&env, &op, "after-damage").confirm(), Outcome::Done);
        assert_eq!(env.status()["message"], "A startup file was damaged, so Anathema put its spare copy back.");
        assert_eq!(env.install()["system"], "0.1.0");
    }
}

/// The spare copy fits the installed kernel and is a copy of the installed collection: an update of either ends it.
#[test]
fn an_update_of_the_kernel_or_the_collection_ends_the_spare_copy() {
    let (env, mem, good) = fresh();
    let op = Opener::new(mem.clone());
    apply_only(&env, &op, "0.2.0", "xkernel");
    assert!(!snapshot(&mem).contains_key(RECORD));
    assert_eq!(damage(&mem, &good), Loader::Nothing);

    let (env, mem, good) = fresh();
    let op = Opener::new(mem.clone());
    apply_only(&env, &op, "0.2.0", "xkc.bin");
    assert!(!snapshot(&mem).contains_key(RECORD));
    assert_eq!(start(&mut Image(mem.clone())), Loader::Counted(1));
    assert_eq!(updater(&env, &op, "after-restart").confirm(), Outcome::Done);
    // now it is the record of that update
    assert!(String::from_utf8(snapshot(&mem)[RECORD].clone()).unwrap().starts_with("version=0.2.0\nprevious=0.1.0\n"));
    assert_eq!(damage(&mem, &good), Loader::RolledBack);
    assert_eq!(updater(&env, &op, "after-fallback").confirm(), Outcome::Done);
    assert_eq!(env.install()["system"], "0.1.0");
}

/// The boot partition as macOS has it mounted: its device is busy, its files can be written over.
struct Busy<'a>(&'a Mem, bool);
impl EspOpener for Busy<'_> {
    fn open(&self) -> Result<Box<dyn Dev>, String> {
        Err(anathema_update::esp::MOUNTED.into())
    }
    fn mounted(&self) -> Result<Option<Box<dyn anathema_update::mounted::Mounted>>, String> {
        Ok(Some(Box::new(Files(self.0.clone(), self.1))))
    }
}
struct Files(Mem, bool);
impl anathema_update::mounted::Mounted for Files {
    fn read(&self, path: &str, _: u64) -> std::io::Result<Option<Vec<u8>>> {
        Ok(snapshot(&self.0).get(path).cloned())
    }
    fn write_over(&self, path: &str, at: u64, new: &[u8]) -> std::io::Result<()> {
        if self.1 {
            return Err(std::io::Error::from_raw_os_error(30));
        }
        let mut all = snapshot(&self.0)[path].clone();
        all[at as usize..][..new.len()].copy_from_slice(new);
        assert!(Image(self.0.clone()).write(path, &all));
        Ok(())
    }
}

/// Somebody has the EFI partition mounted at every start: a good update must not be taken back for that.
#[test]
fn an_update_that_works_is_kept_while_the_boot_partition_is_mounted() {
    for read_only in [false, true] {
        let (env, mem) = (Env::new(), standard_image());
        let op = Opener::new(mem.clone());
        apply(&env, &op, "0.2.0");
        let new = snapshot(&mem)["anathema/xkc.bin"].clone();
        let mut esp = Image(mem.clone());
        for n in 0..6 {
            let went = start(&mut esp);
            if read_only {
                assert!(n < 3 || went != Loader::Counted(1), "nothing could be written, and yet it counts anew");
            } else {
                assert_eq!(went, Loader::Counted(1), "start {n}");
            }
            let busy = Busy(&mem, read_only);
            let mut u = Updater::new(env.root(), key().verifying_key(), &busy);
            u.session = format!("start-{n}");
            assert_eq!(u.confirm(), Outcome::Failed);
        }
        if !read_only {
            assert_eq!(start(&mut esp), Loader::Counted(1));
            assert_eq!(updater(&env, &op, "without the mount").confirm(), Outcome::Done);
            assert_eq!((env.status()["state"].clone(), start(&mut esp)), ("confirmed".into(), Loader::Nothing));
            assert!(snapshot(&mem)["anathema/xkc.bin"] == new);
        }
    }
}

/// Mounted or not, a graphics driver that has not shown a desktop yet is on trial: else a dark start would pass for a good one.
#[test]
fn a_new_graphics_driver_is_on_trial_while_the_boot_partition_is_mounted() {
    let (env, mem, _) = installed_with("AnathemaRadeon", 0);
    let mut esp = Image(mem.clone());
    assert_eq!(start(&mut esp), Loader::Counted(1));
    let asked = std::cell::Cell::new(0);
    let dark = |_: &dyn Fn()| {
        asked.set(asked.get() + 1);
        Trial::Stuck
    };
    let (busy, nothing) = (Busy(&mem, false), || {});
    let before = snapshot(&mem);
    let mut u = Updater::new(env.root(), key().verifying_key(), &busy);
    (u.session, u.trial, u.restart) = ("dark".into(), &dark, &nothing);
    u.process_queue();
    assert_eq!(asked.get(), 1, "nobody waited for a desktop");
    assert!(snapshot(&mem) == before, "a dark start was taken for a good one");
}
