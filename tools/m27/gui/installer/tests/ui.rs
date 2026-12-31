//! The installer driven the way a person drives it, against the simulated PC and the fake core: no screen, no
//! disk, no network. Each test starts from a fresh installer.

use anathema_installer::app::{Dialog, Screen};
use anathema_installer::backend::Cmd;
use anathema_installer::model::*;
use anathema_installer::shots::Stage;
use egui::Key;
use std::sync::atomic::Ordering;

const PASSWORD: &str = "Tr0ub4dor&3-zebra";

fn stage(scenario: &str) -> Stage {
    let mut st = Stage::new(scenario, 1280, 800).expect("scenario");
    st.app.backend.send(Cmd::NetAuto);
    st.settle();
    st
}

fn log_text(st: &Stage) -> String {
    st.app.backend.state(|s| s.log.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n"))
}

/// Walks from the first screen to the disk screen by clicking, agreeing to the licence on the way.
fn to_disk_screen(st: &mut Stage) {
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert!(st.click("Begin"));
    // a working cable needs no screen: the network step is passed over
    assert_eq!(st.app.screen, Screen::ThisPc);
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    assert!(st.click("Next"));
    assert_eq!(st.app.screen, Screen::Licence);
    st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
    assert!(st.click("Agree"));
    assert_eq!(st.app.screen, Screen::Disk);
    st.wait("the disks", |s| s.disks_loaded).unwrap();
}

/// "Install…" on the drive screen. Choosing a drive starts a look for other systems on it, and until that ends the
/// button asks a different question, so a busy PC is waited for.
fn press_install(st: &mut Stage) {
    st.wait("the look for other systems", |s| !matches!(s.other, OtherSystem::Looking)).unwrap();
    assert!(st.click("Install…"));
}

/// Past the region page. The simulated PC gives no sure time zone, so one is chosen first.
fn region_next(st: &mut Stage) {
    assert_eq!(st.app.screen, Screen::Region);
    if !st.widget("Next").is_some_and(|w| w.enabled) {
        assert!(st.click("Choose the time zone"));
        st.settle();
        st.type_text("new york");
        st.key(Key::Enter, 0.05);
        st.settle();
    }
    assert!(st.click("Next"));
}

/// From the disk screen to a filled-in account, without pressing Install.
fn erase_and_fill_account(st: &mut Stage) {
    assert!(st.click("500 GB Samsung drive"));
    press_install(st);
    assert!(matches!(st.app.dialog, Dialog::Erase(_)));
    // the question has to be on the screen for a moment before "erase" is taken; the further frames are for a busy PC,
    // where the one right after the wait can still be without the question's buttons
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    region_next(st);
    assert_eq!(st.app.screen, Screen::Account);
    assert!(st.click("Full name"));
    st.type_text("Ada Lovelace");
    assert!(st.click("Password"));
    st.type_text(PASSWORD);
    assert!(st.click("Repeat password"));
    st.type_text(PASSWORD);
}

/// From the disk screen to the running installation.
fn confirm_and_fill_account(st: &mut Stage) {
    erase_and_fill_account(st);
    assert!(st.click("Install"));
    assert_eq!(st.app.screen, Screen::Install);
}

#[test]
fn a_whole_installation_by_clicking() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    let i = st.app.backend.state(|s| s.install.clone());
    assert_eq!(i.phase, Phase::Done, "{:?}", i.failure);
    assert!(i.stages.iter().all(|s| s.state == StageState::Done));
    assert_eq!(i.user, "ada", "the account name follows the full name");
    assert_eq!(st.app.screen, Screen::Done);
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 1);
    let log = log_text(&st);
    assert!(log.contains("the licence was agreed to on the screen"), "{log}");
    assert!(log.contains("was confirmed on the screen"));
    // the licence digest shown is the one the download was bound to
    assert!(log.contains("--accept-license --license-sha256"));
    // translated with the fast backend: asked for by name, and confirmed by the core
    assert!(log.contains("--aot-backend cranelift"), "{log}");
    let tr = st.app.backend.state(|s| s.translator.clone());
    assert_eq!((tr.backend.as_str(), tr.confirmed, tr.problem), ("cranelift", true, None));
}

#[test]
fn the_translation_backend_is_cranelift_and_is_reported() {
    use anathema_installer::debug::DebugShared;
    use anathema_installer::runner::Wake;
    let st = stage("speed=900");
    let tr = st.app.backend.state(|s| s.translator.clone());
    assert_eq!(tr.backend, "cranelift", "the start-up self-test must find and choose the fast backend");
    assert!(tr.available.iter().any(|b| b == "cranelift"));
    assert!(log_text(&st).contains("self-test: programs are translated with the cranelift backend"));
    let debug = DebugShared::detached(st.app.backend.clone(), Wake::new());
    let state = debug.request(serde_json::json!({"cmd": "state"}));
    assert_eq!(state["translator"]["backend"], "cranelift", "the debug port reports it");
}

#[test]
fn nothing_starts_without_the_licence_or_the_confirmation() {
    let mut st = stage("speed=900");
    st.wait("the network", |s| s.net.ready()).unwrap();
    st.app.go(Screen::Disk);
    st.wait("the disks", |s| s.disks_loaded).unwrap();
    assert!(st.click("500 GB Samsung drive"));
    // no agreement: the way on is shut
    assert!(!st.widget("Install…").unwrap().enabled);
    st.click("Install…");
    assert_eq!(st.app.dialog, Dialog::None);
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Idle);
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0);
}

#[test]
fn the_installer_stick_and_small_disks_cannot_be_chosen() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    for label in ["31 GB SanDisk USB drive", "60 GB Kingston drive"] {
        let w = st.widget(label).unwrap_or_else(|| panic!("{label} is listed, with its reason"));
        assert!(!w.enabled, "{label}");
        st.click(label);
        assert!(st.app.chosen_disk().is_none(), "{label} must not be selectable");
    }
    assert!(!st.widget("Install…").unwrap().enabled);
}

#[test]
fn a_swapped_disk_is_not_erased() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    press_install(&mut st);
    // between the choice and the confirmation the disk is replaced by another with the same name
    st.sim.swap_disk();
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    st.wait("the refusal", |s| s.install.phase == Phase::Failed).unwrap();
    let f = st.app.backend.state(|s| s.install.failure.clone()).unwrap();
    assert!(!f.disk_erased);
    assert!(f.text.contains("Nothing was erased"), "{}", f.text);
    assert!(said_about_the_drive(&st).iter().all(|s| !s.contains("already") && !s.contains("no system")), "{:?}", said_about_the_drive(&st));
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0);
}

/// Starts an installation on the first drive that fails while the drive is prepared.
fn failed_start(scenario: &str) -> Stage {
    let mut st = stage(scenario);
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    press_install(&mut st);
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    st.wait("the failure", |s| s.install.phase == Phase::Failed).unwrap();
    st
}

/// Everything the installer says about whether the drive was erased, on every screen that says it.
fn said_about_the_drive(st: &Stage) -> Vec<String> {
    let f = st.app.snap.install.failure.clone();
    let mut v = vec![st.app.failed_note().to_string(), st.app.stopped_note().to_string(), st.app.stop_question(), st.app.power_question().to_string(), anathema_installer::screens::failure_words(f.as_ref()).1];
    v.extend(f.map(|f| format!("{} {}", f.text, f.hint)));
    v
}

#[test]
fn a_drive_that_was_not_written_to_is_never_called_erased() {
    let mut st = failed_start("speed=900,prepare=early");
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0);
    for round in ["failed", "stopped"] {
        assert!(!st.app.snap.install.failure.as_ref().unwrap().disk_erased);
        for s in said_about_the_drive(&st) {
            assert!(!s.contains("erased") && !s.contains("no system"), "{round}: {s}");
        }
        assert!(st.app.failed_note().starts_with("Nothing on the drive was changed") && st.app.stopped_note().starts_with("Nothing on the drive was changed"));
        assert_eq!(st.app.power_question(), "Nothing on this PC has been changed.");
        st.app.backend.send(Cmd::InstallStop);
        st.wait("the stop", |s| s.install.phase == Phase::Stopped).unwrap();
    }
}

#[test]
fn a_drive_that_may_have_been_written_to_is_never_called_untouched() {
    let untouched = |s: &str| s.contains("Nothing on") || s.contains("Nothing was") || s.contains("nothing on");
    let check = |st: &Stage, when: &str| {
        let f = st.app.snap.install.failure.clone().unwrap();
        assert!(f.disk_erased, "{when}: {f:?}");
        for s in said_about_the_drive(st) {
            assert!(!untouched(&s), "{when}: {s}");
        }
    };
    let mut st = failed_start("speed=900,prepare=late");
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 1);
    assert_eq!(st.app.snap.install.failure.as_ref().unwrap().hint, "The drive may already have been erased.");
    check(&st, "after the first attempt");
    // "Try again", and now the first look refuses the drive: that attempt writes nothing, but the one before it did
    st.sim.swap_disk();
    st.app.backend.send(Cmd::InstallRetry);
    st.wait("the refusal", |s| s.install.phase == Phase::Failed && s.install.failure.as_ref().is_some_and(|f| f.code == "prepare-check")).unwrap();
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 1);
    check(&st, "after the second attempt");
    st.app.backend.send(Cmd::InstallStop);
    st.wait("the stop", |s| s.install.phase == Phase::Stopped).unwrap();
    check(&st, "after the stop");
}

#[test]
fn a_hasty_answer_does_not_erase() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    press_install(&mut st);
    // Enter, Space and a click on the red button, all within the first second
    for _ in 0..3 {
        st.key(Key::Enter, 0.05);
        st.key(Key::Space, 0.05);
        st.click("Erase and install");
    }
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Idle);
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0);
    assert_ne!(st.app.screen, Screen::Region);
}

/// A tiny deterministic generator: the fuzz must be the same on every run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        (self.next() % 1_000_000) as f64 / 1e6
    }
}

/// Someone sits on the keyboard and a cat walks over the mouse for the whole installation. It must end exactly
/// as it would have: installed, nothing stopped, the PC not switched off.
#[test]
fn stray_input_during_an_installation_does_not_change_its_outcome() {
    let keys = [Key::Enter, Key::Space, Key::Escape, Key::Tab, Key::ArrowDown, Key::ArrowUp, Key::ArrowLeft, Key::ArrowRight, Key::Backspace, Key::Delete, Key::A, Key::Q, Key::Y, Key::N, Key::F1, Key::F4, Key::F12, Key::Home, Key::End, Key::PageDown];
    let mut dialogs_seen = 0;
    for seed in 1..=5u64 {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
        // slow enough that a busy machine (frames take longer, the fake core does not) still gets its input in
        let mut st = stage("speed=160");
        to_disk_screen(&mut st);
        // the download stands until enough has been thrown at it: a busy PC draws few frames in the time it takes
        st.sim.hold_download();
        confirm_and_fill_account(&mut st);
        let mut frames = 0u64;
        while st.app.backend.state(|s| s.install.phase) == Phase::Running {
            let mut events = vec![];
            for _ in 0..1 + rng.below(3) {
                let modifiers = egui::Modifiers { shift: rng.below(4) == 0, ctrl: rng.below(6) == 0, alt: rng.below(6) == 0, ..Default::default() };
                match rng.below(10) {
                    0..=4 => {
                        let key = keys[rng.below(keys.len() as u64) as usize];
                        // held keys repeat: half of the presses are repeats
                        events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: rng.below(2) == 0, modifiers });
                        events.push(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
                    }
                    5 => events.push(egui::Event::Text(["x", " ", "yes", "\n", "stop"][rng.below(5) as usize].to_string())),
                    6 => events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, rng.unit() as f32 * 400.0 - 200.0), phase: egui::TouchPhase::Move, modifiers }),
                    _ => {
                        // a click: half of them on a real control, the others anywhere
                        let ws = st.app.last_widgets.clone();
                        let p = if !ws.is_empty() && rng.below(2) == 0 {
                            let w = &ws[rng.below(ws.len() as u64) as usize];
                            egui::pos2((w.x + w.w / 2.0) / st.ppp, (w.y + w.h / 2.0) / st.ppp)
                        } else {
                            egui::pos2(rng.unit() as f32 * 1280.0 / st.ppp, rng.unit() as f32 * 800.0 / st.ppp)
                        };
                        events.push(egui::Event::PointerMoved(p));
                        events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers });
                        events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers });
                    }
                }
            }
            // never as long as the quiet a destructive answer needs
            let dt = 0.02 + rng.unit() * 1.4;
            st.step_dt(events, dt);
            if st.app.dialog != Dialog::None {
                dialogs_seen += 1;
            }
            frames += 1;
            if frames == 40 {
                st.sim.release_download();
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            assert!(frames < 200_000, "the installation never ended");
        }
        let i = st.app.backend.state(|s| s.install.clone());
        assert_eq!(i.phase, Phase::Done, "seed {seed}: {:?}", i.failure);
        assert!(i.stages.iter().all(|s| s.state == StageState::Done), "seed {seed}");
        assert_eq!(st.sim.power_request(), None, "seed {seed}: the PC was switched off or restarted");
        assert_eq!(st.sim.erased.load(Ordering::SeqCst), 1, "seed {seed}");
        assert!(!log_text(&st).contains("stopping the installation was confirmed"), "seed {seed}");
        assert!(frames > 30, "seed {seed}: the fuzz hardly ran ({frames} frames)");
    }
    assert!(dialogs_seen > 0, "the stray input never even opened a question: the test proves nothing");
}

/// The page turns to "macOS is installed" by itself, and "Restart" is then what Return presses and where "Stop
/// installing" was. A key or a click that was meant for the page before must not restart the PC.
#[test]
fn what_was_pressed_as_the_installation_ended_does_not_restart_the_pc() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    let t = std::time::Instant::now();
    // no frame while it runs: the next one is the first that knows of the end
    while st.app.backend.state(|s| s.install.phase) == Phase::Running {
        assert!(t.elapsed().as_secs() < 120, "the installation never ended");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(st.app.screen, Screen::Install);
    st.key(egui::Key::Enter, 0.05);
    assert_eq!(st.app.screen, Screen::Done);
    assert!(st.click("Restart"));
    // Requests are carried out by another thread, on a busy PC long after the click, but in order: this one, which no
    // button here makes, comes first if neither of the two was taken.
    st.app.backend.send(Cmd::Power { off: true });
    // whoever has seen the page is obeyed at once
    st.step_dt(vec![], 1.0);
    assert!(st.click("Restart"));
    let t = std::time::Instant::now();
    while st.sim.power_requests().len() < 2 {
        assert!(t.elapsed().as_secs() < 60, "Restart, pressed by somebody who has seen the page, did nothing");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(st.sim.power_requests(), [true, false], "a key or a click for the page before restarted the PC");
}

/// Opens "Stop installing?" and waits until its answer is taken. The question is longer once the drive has been written
/// to, and its buttons move down with it: it is opened after that, or on a busy PC "Stop" moves between the frame a
/// click is aimed by and the click, and the installation runs on.
fn open_stop_question(st: &mut Stage) {
    st.wait("the first write", |s| !s.written.is_empty()).unwrap();
    assert!(st.click("Stop installing"));
    assert_eq!(st.app.dialog, Dialog::Stop);
    st.step_dt(vec![], 2.5);
    st.settle();
}

#[test]
fn a_held_key_cannot_stop_the_installation_but_a_person_can() {
    let mut st = stage("speed=4");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    open_stop_question(&mut st);
    // the safe answer has the focus; Tab moves to "Stop", then Enter is leaned on for ten seconds
    st.key(Key::Tab, 0.1);
    let m = egui::Modifiers::default();
    st.step_dt(vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: m }], 0.1);
    for _ in 0..100 {
        st.step_dt(vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: true, modifiers: m }], 0.1);
    }
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Running);
    assert!(!log_text(&st).contains("stopping the installation was confirmed"));
    // a person: opens the question, reads it, and answers
    if st.app.dialog == Dialog::None {
        open_stop_question(&mut st);
    }
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Stop"), "after two quiet seconds the answer is taken");
    st.wait("the stop", |s| s.install.phase == Phase::Stopped).unwrap();
}

#[test]
fn passwords_never_reach_logs_events_or_the_debug_port() {
    use anathema_installer::debug::DebugShared;
    use anathema_installer::runner::Wake;
    let wifi_key = "wifi-key-0123456789";
    let mut st = stage("net=wifi,speed=900,leak");
    st.wait("the scan", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.nets.is_empty()).unwrap();
    let debug = DebugShared::detached(st.app.backend.clone(), Wake::new());
    st.run.debug = Some(debug.clone());
    // a Wi-Fi password that is wrong, then the right one
    let net = st.app.backend.state(|s| s.net.wifi.nets[2].clone());
    st.app.backend.send(Cmd::WifiJoin(net.clone(), wifi_key.into()));
    st.wait("the refusal", |s| s.net.wifi.error.is_some()).unwrap();
    st.app.backend.send(Cmd::WifiJoin(net, "correct horse".into()));
    st.wait("the network", |s| s.net.ready()).unwrap();
    to_disk_screen_from_welcome(&mut st);
    confirm_and_fill_account(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done);

    let mut everything = log_text(&st);
    everything += &st.app.backend.state(|s| s.events.iter().map(|(_, e)| e.clone()).collect::<Vec<_>>().join("\n"));
    for cmd in ["state", "ui", "events", "logs", "sys", "hello"] {
        everything += &debug.request(serde_json::json!({"cmd": cmd})).to_string();
    }
    // typing through the port is not echoed back
    everything += &debug.request(serde_json::json!({"cmd": "input", "events": [{"type": "text", "text": PASSWORD}]})).to_string();
    for secret in [PASSWORD, wifi_key, "correct horse"] {
        assert!(!everything.contains(secret), "{secret:?} leaked");
    }
    // the misbehaving core did print the password three times: each was cut out
    assert!(everything.matches("[hidden]").count() >= 3, "the leak scenario did not run");
}

/// The log on the drive itself, the copy on the USB drive and the log on the screen: no name, no network, no serial number in
/// any of them, and still of use. The core says the names on purpose here.
#[test]
fn names_networks_and_serial_numbers_are_in_no_log() {
    for (k, (user, full)) in [("jörg", "Jörg \"Jo\" Müller-Lüdenscheidt"), ("test", "The Test"), ("ada", "Ada Lovelace")].into_iter().enumerate() {
        let dir = std::env::temp_dir().join(format!("anathema-names-{}-{k}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut st = stage(&format!("net=wifi,speed=900,leak,logdir={}", dir.display()));
        st.wait("the scan", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.nets.is_empty()).unwrap();
        let net = st.app.backend.state(|s| s.net.wifi.nets[2].clone());
        st.app.backend.send(Cmd::WifiJoin(net.clone(), "correct horse".into()));
        st.wait("the network", |s| s.net.ready()).unwrap();
        to_disk_screen_from_welcome(&mut st);
        let disk = st.app.backend.state(|s| s.disks.iter().find(|d| d.serial == "S4EVNX0M512345").cloned()).unwrap();
        let licence_sha256 = st.app.backend.state(|s| match &s.licence { Licence::Ready { sha256, .. } => sha256.clone(), _ => panic!("no licence") });
        st.app.backend.send(Cmd::InstallStart { disk, licence_sha256, macos: None, place: Place::Whole });
        st.app.backend.send(Cmd::InstallAccount(Account { user: user.into(), full_name: full.into(), password: PASSWORD.into(), ..Default::default() }));
        st.wait("the end", |s| s.install.log_copy.is_some()).unwrap();
        assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done);
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap();
        let (own, kernel) = (read("installer.log"), read("kernel.log"));
        let copy = st.sim.saved_logs.lock().unwrap().last().unwrap().1.clone();
        // "test" is also a word of our own, in lines from before anybody typed it
        let since = |t: &str| t[t.find("--user [account name]").unwrap()..].to_string();
        // the hardware report is written with the saved log and may be posted anywhere
        let report = st.sim.saved_reports.lock().unwrap().last().unwrap().clone();
        for (what, text) in [("drive", &since(&own)), ("kernel", &kernel), ("copy", &copy), ("screen", &since(&log_text(&st))), ("hardware report", &report)] {
            for name in [user, full, "Müller", "Lüdenscheidt", "Lovelace", &net.ssid, "S4EVNX0M512345", "4C530001230512117483", PASSWORD] {
                let found = text.split(|c: char| !c.is_alphanumeric()).any(|w| w == name) || (name.len() > 5 && text.contains(name));
                assert!(!found, "{name:?} in the log ({what}):\n{}", text.lines().filter(|l| l.contains(name)).collect::<Vec<_>>().join("\n"));
            }
        }
        for text in [&own, &kernel, &copy] {
            assert!(text.starts_with(anathema_installer::private::HEADER));
        }
        for kept in ["--user [account name] --password-stdin", "/Users/[account name]/Library, 4096 bytes", "Samsung", "wifi: joining a network"] {
            assert!(own.contains(kept) && copy.contains(kept), "{kept:?} is missing:\n{own}");
        }
        assert!(kernel.contains("Samsung [serial number], 500 GB"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

fn to_disk_screen_from_welcome(st: &mut Stage) {
    assert!(st.click("Begin"));
    if st.app.screen == Screen::Network {
        assert!(st.click("Next"));
    }
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    assert!(st.click("Next"));
    st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
    assert!(st.click("Agree"));
    st.wait("the disks", |s| s.disks_loaded).unwrap();
}

#[test]
fn a_shown_password_is_still_hidden_from_the_debug_port() {
    use anathema_installer::render::encode_png;
    let mut st = stage("speed=4");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    press_install(&mut st);
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    region_next(&mut st);
    assert!(st.click("Password"));
    st.type_text(PASSWORD);
    // the user chooses to see what they type: on their screen it shows
    assert!(st.click("Show the passwords"));
    st.settle();
    let fields: Vec<_> = st.app.last_widgets.iter().filter(|w| w.kind == "password").cloned().collect();
    assert_eq!(fields.len(), 2, "both password fields are known as such, shown or not");
    let masks: Vec<(usize, usize, usize, usize)> = fields.iter().map(|w| (w.x as usize, w.y as usize, w.w.ceil() as usize, w.h.ceil() as usize)).collect();
    let png = encode_png(st.canvas.width, st.canvas.height, &st.canvas.pixels, &masks);
    let dec = png::Decoder::new(std::io::Cursor::new(&png));
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut buf).unwrap();
    for (x, y, w, h) in masks {
        for yy in y..y + h {
            for xx in x..x + w {
                let p = &buf[(yy * st.canvas.width + xx) * 3..][..3];
                assert!(p == [0x30, 0x30, 0x34] || p == [0x24, 0x24, 0x28], "a pixel of a password field got through at {xx},{yy}: {p:?}");
            }
        }
    }
    // and on the real canvas the field is not blank: there was something to hide
    let (x, y, w, h) = (fields[0].x as usize, fields[0].y as usize, fields[0].w as usize, fields[0].h as usize);
    let lit = (y..y + h).flat_map(|yy| (x..x + w).map(move |xx| (xx, yy))).filter(|&(xx, yy)| st.canvas.pixels[yy * st.canvas.width + xx][1] > 0xc0).count();
    assert!(lit > 50, "the shown password should be drawn on the PC's own screen");
}

#[test]
fn a_cable_that_leads_nowhere_still_offers_wifi() {
    // the cable gives an address, but Apple can't be reached over it: the page said "No Wi-Fi adapter was found in this PC."
    for net in ["nodns", "blocked"] {
        let mut st = stage(&format!("net={net},speed=900"));
        st.wait("the scan", |s| !s.net.wifi.nets.is_empty()).unwrap();
        assert!(st.click("Begin"));
        assert_eq!(st.app.screen, Screen::Network);
        // the list is below what this screen shows at once
        for _ in 0..3 {
            st.key(egui::Key::PageDown, 0.1);
            st.settle();
        }
        assert!(st.click("FRITZ!Box 7590 KL"));
        st.settle();
        assert!(st.widget("Password").is_some());
    }
}

#[test]
fn the_network_wizard_appears_only_when_the_cable_fails() {
    // a cable that works: never asked
    let mut st = stage("net=wired,speed=900");
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert!(st.click("Begin"));
    assert_eq!(st.app.screen, Screen::ThisPc);
    // no cable: the wizard, with the Wi-Fi networks already found
    let mut st = stage("net=wifi,speed=900");
    st.wait("the scan", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.nets.is_empty()).unwrap();
    assert!(st.click("Begin"));
    assert_eq!(st.app.screen, Screen::Network);
    assert!(!st.widget("Next").unwrap().enabled);
    assert!(st.click("FRITZ!Box 7590 KL"));
    assert!(st.click("Password"));
    st.type_text("correct horse");
    assert!(st.click("Join"));
    st.wait("the network", |s| s.net.ready()).unwrap();
    st.settle();
    assert!(st.widget("Next").unwrap().enabled);
    // manual settings, with a mistake first
    let mut st = stage("net=nodhcp,speed=900");
    st.wait("the attempt", |s| s.net.phase == NetPhase::Offline).unwrap();
    assert!(st.click("Begin"));
    assert!(st.click("Settings by hand"));
    assert!(st.click("IP address"));
    st.type_text("10.20.0.57");
    assert!(st.click("Router"));
    st.type_text("10.20.0");
    assert!(st.click("Use these settings"));
    assert_eq!(st.app.backend.state(|s| s.net.phase.clone()), NetPhase::Offline, "a router address with three numbers is not sent");
    // the mistake is pointed out under the field; the user goes back to it
    assert!(st.click("Router"));
    st.key(Key::End, 0.05);
    st.type_text(".1");
    assert!(st.click("Use these settings"));
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert_eq!(st.app.backend.state(|s| s.net.ip.dns.clone()), "10.20.0.1", "an empty DNS field means the router");
}

/// The router restarts: the link is back long before anything hands out addresses. The installer goes on asking and is
/// connected again without anybody touching it, by cable and by Wi-Fi.
#[test]
fn a_connection_that_was_lost_comes_back_by_itself() {
    for net in ["wired", "wifi"] {
        let mut st = stage(&format!("net={net},speed=900"));
        if net == "wifi" {
            st.wait("the scan", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.nets.is_empty()).unwrap();
            assert!(st.click("Begin"));
            assert!(st.click("FRITZ!Box 7590 KL"));
            assert!(st.click("Password"));
            st.type_text("correct horse");
            assert!(st.click("Join"));
        }
        st.wait("the network", |s| s.net.ready()).unwrap();
        st.sim.no_link.store(true, Ordering::SeqCst);
        st.sim.no_answer.store(true, Ordering::SeqCst);
        st.wait("the loss", |s| s.net.phase == NetPhase::Offline).unwrap();
        st.sim.no_link.store(false, Ordering::SeqCst);
        st.wait("the attempt without an answer", |s| s.net.phase == NetPhase::Offline && s.net.problem.as_deref().is_some_and(|p| p.contains("keeps asking"))).unwrap();
        st.sim.no_answer.store(false, Ordering::SeqCst);
        st.wait("the late answer", |s| s.net.ready()).unwrap();
        if net == "wifi" {
            assert_eq!(st.app.backend.state(|s| s.net.wifi.connected.clone()).as_deref(), Some("FRITZ!Box 7590 KL"));
        }
        // a short drop, with an answer at once
        st.sim.no_link.store(true, Ordering::SeqCst);
        st.wait("the second loss", |s| s.net.phase == NetPhase::Offline).unwrap();
        st.sim.no_link.store(false, Ordering::SeqCst);
        st.wait("the connection", |s| s.net.ready()).unwrap();
    }
}

/// The drive could not be prepared and another one is chosen: the login typed for it is the one that is installed.
#[test]
fn a_login_typed_again_for_another_drive_is_the_one_that_counts() {
    let mut st = stage("speed=900,prepare=late");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    st.wait("the failure", |s| s.install.phase == Phase::Failed).unwrap();
    st.sim.swap_disk();
    assert!(st.click("Try again"));
    st.wait("the drive to be refused", |s| s.install.failure.as_ref().is_some_and(|f| f.code == "prepare-check")).unwrap();
    assert!(st.click("Choose another drive"));
    st.wait("the stop", |s| s.install.phase == Phase::Stopped).unwrap();
    assert!(st.click("Look again"));
    st.settle();
    if st.app.disk_choice.is_none() {
        assert!(st.click("500 GB Samsung drive"));
    }
    press_install(&mut st);
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    region_next(&mut st);
    assert_eq!(st.app.screen, Screen::Account);
    assert!(st.click("User name"));
    st.key(Key::End, 0.05);
    st.type_text("2");
    assert!(st.click("Install"));
    st.wait("the new login", |s| s.install.user == "ada2").unwrap();
}

/// The plug falls out in the middle of an installation, and is put back.
#[test]
fn a_laptop_that_loses_its_power_adapter_says_so_while_it_installs() {
    let mut st = stage("speed=20");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    assert_eq!(st.app.screen, Screen::Install);
    st.sim.unplugged.store(true, Ordering::SeqCst);
    st.wait("the battery to be noticed", |s| s.hw.on_battery == Some(true)).unwrap();
    assert!(st.app.backend.state(|s| s.install.phase == Phase::Running));
    st.sim.unplugged.store(false, Ordering::SeqCst);
    st.wait("the power to be noticed", |s| s.hw.on_battery != Some(true)).unwrap();
}

/// The router is away for a while in the middle of the download: the installation waits, goes on by itself and finishes,
/// by cable and by Wi-Fi.
#[test]
fn a_download_outlasts_a_lost_connection_without_a_click() {
    for net in ["wired", "wifi"] {
        let mut st = stage(&format!("net={net},speed=100"));
        if net == "wifi" {
            st.wait("the scan", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.nets.is_empty()).unwrap();
            assert!(st.click("Begin"));
            assert!(st.click("FRITZ!Box 7590 KL"));
            assert!(st.click("Password"));
            st.type_text("correct horse");
            assert!(st.click("Join"));
            st.wait("the network", |s| s.net.ready()).unwrap();
            st.app.go(Screen::Welcome);
        }
        to_disk_screen(&mut st);
        st.sim.hold_download();
        confirm_and_fill_account(&mut st);
        st.wait("the download", |s| s.install.stages.iter().any(|x| x.id == "download" && x.done > 0)).unwrap();
        st.sim.set_internet(false);
        st.sim.no_link.store(true, Ordering::SeqCst);
        let waiting = |s: &State| s.install.stages.iter().any(|x| x.id == "download" && x.note == anathema_installer::backend::NO_NET);
        st.wait("the wait", waiting).unwrap();
        // far longer than it asks a server that does not answer: 10 minutes are 6 seconds here
        st.wait("the loss to be seen", |s| s.net.phase == NetPhase::Offline).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(8));
        st.settle();
        assert!(st.app.backend.state(waiting) && st.app.backend.state(|s| s.install.phase == Phase::Running));
        assert!(st.widget("Network settings").is_some());
        st.sim.set_internet(true);
        st.sim.no_link.store(false, Ordering::SeqCst);
        st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
        assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done, "{:?}", st.app.backend.state(|s| s.install.failure.clone()));
        assert_eq!(st.sim.erased.load(Ordering::SeqCst), 1);
    }
}

/// A phone that is unplugged and plugged in again comes back as another interface, switched off. (The installer never
/// switched it on, so it never saw it again: people had to restart and lost the download.)
#[test]
fn a_phone_that_is_plugged_in_again_is_used_again_and_the_download_goes_on() {
    for quick in [false, true] {
        let mut st = stage("net=phone,speed=100");
        st.wait("the phone's connection", |s| s.net.ready()).unwrap();
        to_disk_screen(&mut st);
        st.sim.hold_download();
        st.sim.keep_trying();
        confirm_and_fill_account(&mut st);
        st.wait("the download", |s| s.install.stages.iter().any(|x| x.id == "download" && x.done > 0)).unwrap();
        st.sim.set_internet(false);
        st.sim.plug_phone(false);
        if quick {
            // back before anybody looked: the same name, the link is there as soon as it is switched on, but no address
            st.sim.plug_phone(true);
        } else {
            st.wait("the loss", |s| s.net.phase == NetPhase::Offline).unwrap();
            st.settle();
            assert_eq!(st.app.backend.state(|s| s.net.lost.clone()), Some(Lost::Phone));
            let says = |st: &Stage| st.app.backend.state(|s| s.net.missing_words(true)).unwrap().0;
            assert_eq!(says(&st), "Phone disconnected.");
            // the way to another network is offered right away, not when the download gives up
            assert!(st.widget("Network settings").is_some());
            // it charges, and shares nothing: Android switches that off
            st.sim.phone_charging.store(true, Ordering::SeqCst);
            st.wait("the phone to be seen", |s| s.net.phone).unwrap();
            st.settle();
            assert_eq!(says(&st), "The phone is plugged in, but isn’t sharing its connection.");
            st.sim.plug_phone(true);
        }
        st.wait("the new interface", |s| s.net.phase == NetPhase::Online && s.net.active_index == 12).unwrap();
        st.sim.set_internet(true);
        st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
        assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done, "{:?}", st.app.backend.state(|s| s.install.failure.clone()));
        assert_eq!(st.sim.erased.load(Ordering::SeqCst), 1);
        assert_eq!(st.app.backend.state(|s| s.net.lost.clone()), None);
    }
}

/// The phone stays away and a cable takes its place.
#[test]
fn a_cable_takes_over_from_a_phone_that_is_gone() {
    let mut st = stage("net=phone,speed=100");
    st.wait("the phone's connection", |s| s.net.ready()).unwrap();
    st.sim.plug_phone(false);
    st.wait("the loss", |s| s.net.phase == NetPhase::Offline).unwrap();
    st.sim.cable_too.store(true, Ordering::SeqCst);
    st.wait("the cable", |s| s.net.ready()).unwrap();
    assert_eq!(st.app.backend.state(|s| s.net.active.clone()).as_deref(), Some("enp3s0"));
}

/// The link is there, but nothing beyond the router answers: it asks for ten minutes and then says so, and the way to the
/// network page leads back.
#[test]
fn a_connection_without_an_answer_is_given_up_after_a_while() {
    let mut st = stage("speed=100");
    to_disk_screen(&mut st);
    st.sim.hold_download();
    confirm_and_fill_account(&mut st);
    st.wait("the download", |s| s.install.stages.iter().any(|x| x.id == "download" && x.done > 0)).unwrap();
    st.sim.set_internet(false);
    st.wait("the failure", |s| s.install.phase == Phase::Failed).unwrap();
    assert_eq!(st.app.backend.state(|s| s.install.failure.clone()).unwrap().code, "fetch");
    assert!(st.click("Network settings"));
    assert_eq!(st.app.screen, Screen::Network);
    assert!(st.click("Next"));
    assert_eq!(st.app.screen, Screen::Install);
    st.sim.set_internet(true);
    assert!(st.click("Try again"));
    // until the answer to the click is taken up, the installation still counts as failed
    st.wait("the end", |s| s.install.phase == Phase::Done).unwrap();
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done);
}

/// Stopping works while it waits.
#[test]
fn an_installation_that_waits_for_the_network_can_be_stopped() {
    let mut st = stage("speed=100");
    to_disk_screen(&mut st);
    st.sim.hold_download();
    confirm_and_fill_account(&mut st);
    st.wait("the download", |s| s.install.stages.iter().any(|x| x.id == "download" && x.done > 0)).unwrap();
    st.sim.set_internet(false);
    st.sim.no_link.store(true, Ordering::SeqCst);
    st.wait("the loss", |s| s.net.phase == NetPhase::Offline).unwrap();
    st.app.backend.send(Cmd::InstallStop);
    st.wait("the stop", |s| s.install.phase == Phase::Stopped).unwrap();
}

/// Settings made by hand are used again when the cable is back, not thrown away for automatic ones.
#[test]
fn settings_by_hand_survive_a_lost_link() {
    let mut st = stage("net=nodhcp,speed=900");
    st.wait("the attempt", |s| s.net.phase == NetPhase::Offline).unwrap();
    assert!(st.click("Begin"));
    assert!(st.click("Settings by hand"));
    assert!(st.click("IP address"));
    st.type_text("10.20.0.57");
    assert!(st.click("Router"));
    st.type_text("10.20.0.1");
    assert!(st.click("Use these settings"));
    st.wait("the network", |s| s.net.ready()).unwrap();
    // the watch looks every two seconds
    std::thread::sleep(std::time::Duration::from_secs(3));
    st.sim.no_link.store(true, Ordering::SeqCst);
    st.wait("the loss", |s| s.net.phase == NetPhase::Offline).unwrap();
    st.sim.no_link.store(false, Ordering::SeqCst);
    st.wait("the network again", |s| s.net.ready()).unwrap();
    assert_eq!(st.app.backend.state(|s| (s.net.ip.address.clone(), s.net.manual)), ("10.20.0.57".to_string(), true));
}

/// Settings by hand are taken while the installer is still looking for Wi-Fi networks. (They were dropped without a
/// word: the scan that follows a failed automatic attempt held the network guard for as long as it ran.)
#[test]
fn settings_by_hand_work_while_wifi_is_still_being_scanned() {
    let mut st = stage("net=nodhcp,speed=900,slowscan");
    st.wait("the attempt", |s| s.net.phase == NetPhase::Offline).unwrap();
    st.wait("the scan to begin", |s| s.net.wifi.scanning).unwrap();
    assert!(st.click("Begin"));
    assert!(st.click("Settings by hand"));
    assert!(st.click("IP address"));
    st.type_text("10.20.0.57");
    assert!(st.click("Router"));
    st.type_text("10.20.0.1");
    assert!(st.app.backend.state(|s| s.net.wifi.scanning), "the scan is still running when the settings are sent");
    assert!(st.click("Use these settings"));
    st.sim.release_wifi();
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert_eq!(st.app.backend.state(|s| s.net.ip.address.clone()), "10.20.0.57");
}

/// Settings by hand sent while the installer is still joining a Wi-Fi network are used when that attempt ends.
/// (They were dropped without a word: the join held the network guard and nothing waited for it. The list and the
/// Join button are switched off during a join, "Settings by hand" is not.)
#[test]
fn settings_by_hand_sent_during_a_wifi_join_are_used_next() {
    let mut st = stage("net=nodhcp,speed=900,slowjoin");
    st.wait("the attempt", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.nets.is_empty()).unwrap();
    assert!(st.click("Begin"));
    assert!(st.click("FRITZ!Box 7590 KL"));
    assert!(st.click("Password"));
    // a wrong password: the join takes its time before it is refused
    st.type_text("not the password");
    assert!(st.click("Join"));
    st.wait("the join to begin", |s| s.net.wifi.joining.is_some()).unwrap();
    assert!(!st.widget("Join").unwrap().enabled, "a second Join cannot be sent during a join");
    // the person gives up on Wi-Fi and enters the cable's settings
    assert!(st.click("Back"));
    assert!(st.click("Settings by hand"));
    assert!(st.click("IP address"));
    st.type_text("10.20.0.57");
    assert!(st.click("Router"));
    st.type_text("10.20.0.1");
    assert!(st.app.backend.state(|s| s.net.wifi.joining.is_some()), "the join is still under way when the settings are sent");
    assert!(st.click("Use these settings"));
    st.sim.release_wifi();
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert_eq!(st.app.backend.state(|s| s.net.ip.address.clone()), "10.20.0.57");
}

/// The menu bar names the debug port only when the boot parameter opened it, and names the kind of connection.
#[test]
fn the_debug_note_is_there_only_when_the_parameter_opened_the_port() {
    let bar = |st: &Stage| st.app.last_widgets.iter().find(|w| w.kind == "status").map(|w| w.label.clone()).expect("the menu bar's status");
    let mut st = stage("net=wired");
    st.wait("the connection check", |s| s.net.phase == NetPhase::Online && s.net.apple == Reach::Ok).unwrap();
    st.step(vec![]);
    assert!(st.debug.is_none() && st.app.debug_note.is_none());
    assert!(!bar(&st).contains("Remote help"), "{}", bar(&st));
    assert!(bar(&st).ends_with("Connected by Ethernet"), "{}", bar(&st));

    // a parameter without a token opens nothing and says nothing
    let wake = anathema_installer::runner::Wake::new();
    let backend = st.app.backend.clone();
    anathema_installer::debug::start_from_param(Some("127.0.0.1:0"), &backend, &wake, &mut st);
    st.step(vec![]);
    assert!(st.debug.is_none() && !bar(&st).contains("Remote help"), "{}", bar(&st));

    // with a token it opens, the bar says so, and the token is not in it
    anathema_installer::debug::start_from_param(Some("127.0.0.1:0,s3cret-token"), &backend, &wake, &mut st);
    st.step(vec![]);
    assert!(st.debug.is_some());
    assert!(bar(&st).starts_with("Remote help is on"), "{}", bar(&st));
    assert!(!bar(&st).contains("s3cret"), "{}", bar(&st));

    let mut wifi = stage("net=wifi");
    wifi.wait("the network wizard", |s| s.net.phase != NetPhase::Auto).unwrap();
    wifi.step(vec![]);
    assert!(!bar(&wifi).contains("Ethernet"), "{}", bar(&wifi));
}

/// A newer core ends its steps itself and runs some side by side: two stages are active at once for a while, each
/// ends when the core says so, and the installation finishes with every stage done. The kernel it makes beside the
/// extraction neither ends the unpacking nor opens the startup files, which come last.
#[test]
fn steps_that_run_side_by_side_are_followed() {
    let mut st = stage("speed=200,sidebyside");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    let mut both = false;
    let mut frames = 0u32;
    while st.app.backend.state(|s| s.install.phase) == Phase::Running {
        st.step_dt(vec![], 0.05);
        let active: Vec<&str> = st.app.backend.state(|s| s.install.stages.iter().filter(|x| x.state == StageState::Active).map(|x| x.id).collect());
        both |= active.contains(&"translate") && active.contains(&"assemble");
        // a stage behind the running ones is never left open
        assert!(!(active.contains(&"download") && active.contains(&"translate")), "{active:?}");
        assert!(!(active.contains(&"boot") && active.len() > 1), "{active:?}");
        frames += 1;
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(frames < 200_000, "the installation never ended");
    }
    let i = st.app.backend.state(|s| s.install.clone());
    assert_eq!(i.phase, Phase::Done, "{:?}", i.failure);
    assert!(i.stages.iter().all(|s| s.state == StageState::Done));
    // seen on a frame, or (on a busy machine the frames are few) told by the log: the next stage began before the
    // translation was reported done
    let log = log_text(&st);
    let (begun, done) = (log.find("stage: Putting the system together"), log.find("stage done: Preparing macOS for this PC"));
    assert!(both || matches!((begun, done), (Some(b), Some(d)) if b < d), "translating and putting together never ran at the same time");
    let (startup, saved) = (log.find("stage: Preparing the startup files"), log.find("stage done: Saving macOS to the drive"));
    assert!(matches!((saved, startup), (Some(v), Some(b)) if v < b), "the startup files were begun before the volume was written: {log}");
}

/// A PC that runs hot is slowed down by the installer itself, told so in plain words, and given back at full speed.
#[test]
fn a_hot_pc_is_slowed_and_the_user_is_told() {
    let mut st = stage("speed=200,hot");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    let (mut slowed, mut told) = (false, false);
    let mut frames = 0u32;
    while st.app.backend.state(|s| s.install.phase) == Phase::Running {
        st.step_dt(vec![], 0.05);
        let c = st.app.backend.state(|s| s.install.cooling);
        if c.active() {
            slowed = true;
            assert!(st.sim.speed.load(Ordering::SeqCst) < 100 || c.paused, "the processor was not actually held back: {c:?}");
            told |= st.app.screen == Screen::Install && log_text(&st).contains("cooling:");
        }
        frames += 1;
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(frames < 200_000, "the installation never ended");
    }
    let i = st.app.backend.state(|s| s.install.clone());
    assert_eq!(i.phase, Phase::Done, "{:?}", i.failure);
    assert!(slowed && told, "slowed {slowed}, told {told}");
    assert_eq!(st.sim.speed.load(Ordering::SeqCst), 100, "the PC was not given back at full speed");
    assert!(!i.cooling.active());
}

/// An Intel processor the macOS kernel has no entry for (12th generation and later): the installation would run to
/// its end, erase the drive, and macOS would then start nothing. The installer warns on "Check this PC" and makes the
/// safe choice the main button; it does not forbid going on.
#[test]
fn a_processor_the_kernel_does_not_know_gets_a_warning_and_a_safe_main_button() {
    let mut st = stage("newcpu");
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert!(st.click("Begin"));
    assert_eq!(st.app.screen, Screen::ThisPc);
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    st.settle();
    let warn = st.app.wont_start().expect("a warning for this processor");
    assert!(warn.why.starts_with("macOS most likely doesn’t start on this processor"), "{}", warn.why);
    assert!(warn.why.contains("i5-13400"), "the processor is named: {}", warn.why);
    // there is no plain "Next": the two buttons are the safe one and the deliberate one
    assert!(st.widget("Next").is_none());
    assert!(st.widget("Shut down").is_some() && st.widget("Try anyway").is_some());
    // looking at the warning changes nothing and records nothing
    st.settle();
    assert_eq!(st.app.screen, Screen::ThisPc);
    assert!(!st.app.tried_anyway);
    assert!(st.app.backend.state(|s| s.hw.continued_despite.is_empty()));
    assert!(!log_text(&st).contains("continued despite"));
}

/// "Try anyway" goes on, the log and the state say so with the processor's family and model, and the erase question
/// repeats the warning in one line.
#[test]
fn try_anyway_goes_on_is_recorded_and_the_erase_question_says_it_again() {
    let mut st = stage("newcpu");
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert!(st.click("Begin"));
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    st.settle();
    assert!(st.click("Try anyway"));
    assert_eq!(st.app.screen, Screen::Licence);
    assert!(st.app.tried_anyway);
    let log = log_text(&st);
    assert!(log.contains("continued despite the warning on Check this PC") && log.contains("i5-13400") && log.contains("family 6 model 0xbf"), "{log}");
    let kept = st.app.backend.state(|s| s.hw.continued_despite.clone());
    assert_eq!(kept.len(), 1);
    assert!(kept[0].contains("family 6 model 0xbf"), "{kept:?}");
    st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
    assert!(st.click("Agree"));
    assert_eq!(st.app.screen, Screen::Disk);
    st.wait("the disks", |s| s.disks_loaded).unwrap();
    // the warning is still what the erase question will say
    assert_eq!(st.app.wont_start().map(|w| w.short), Some("macOS most likely doesn’t start on this PC’s processor.".to_string()));
}

/// A Pentium or Celeron without AVX: macOS stops at its first program every time (seen with 26C62 on a Haswell and a
/// Skylake without AVX). The installer says so and has no way on, by button or by key, so no drive is ever erased.
#[test]
fn a_processor_without_avx_is_refused_before_anything_is_erased() {
    let mut st = stage("noavx");
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert!(st.click("Begin"));
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    st.settle();
    let no = st.app.wont_start().expect("a refusal");
    assert!(no.refused && no.why.contains("G1820") && no.why.contains("AVX"), "{}", no.why);
    assert!(st.widget("Next").is_none() && st.widget("Try anyway").is_none());
    assert!(st.widget("Shut down").is_some() && st.widget("Save a hardware report").is_some());
    st.app.act(anathema_installer::app::Act::TryAnyway, 0.0);
    st.settle();
    assert_eq!(st.app.screen, Screen::ThisPc);
    assert!(!st.app.tried_anyway);
    // looked at from the network page it is the same
    assert!(st.click("Back"));
    st.settle();
    assert_ne!(st.app.screen, Screen::Licence);
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0);
}

/// The sample PC (a Haswell Intel) sees no warning and the plain "Next".
#[test]
fn a_known_processor_sees_no_warning() {
    let mut st = stage("");
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert!(st.click("Begin"));
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    st.settle();
    assert!(st.app.wont_start().is_none());
    assert!(st.widget("Try anyway").is_none());
    assert!(st.click("Next"));
    assert_eq!(st.app.screen, Screen::Licence);
    assert!(st.app.backend.state(|s| s.hw.continued_despite.is_empty()));
}

#[test]
fn a_full_name_the_core_would_refuse_is_refused_on_the_account_screen() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    press_install(&mut st);
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    region_next(&mut st);
    assert_eq!(st.app.screen, Screen::Account);
    assert!(st.click("Full name"));
    // a control character, as a paste could bring one in
    st.type_text("Ada\u{7}");
    assert!(st.click("Password"));
    st.type_text(PASSWORD);
    assert!(st.click("Repeat password"));
    st.type_text(PASSWORD);
    assert!(st.click("Install"));
    assert_eq!(st.app.screen, Screen::Account);
    // counted as the core counts, in characters and not bytes: 81 are one too many, 80 are taken
    assert!(st.click("Full name"));
    st.key(Key::End, 0.05);
    st.key(Key::Backspace, 0.05);
    st.type_text(&"é".repeat(78));
    assert!(st.click("Install"));
    assert_eq!(st.app.screen, Screen::Account);
    assert!(st.click("Full name"));
    st.key(Key::End, 0.05);
    st.key(Key::Backspace, 0.05);
    assert!(st.click("Install"));
    assert_eq!(st.app.screen, Screen::Install);
}

/// Apple's own names are taken in any spelling: the drive does not tell Shared from shared, and the core would stop at the
/// very end.
#[test]
fn a_user_name_macos_has_already_is_refused_on_the_account_screen() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    confirm_and_fill_account_as(&mut st, "Shared");
    assert_eq!(st.app.screen, Screen::Account);
    assert!(st.click("User name"));
    st.key(Key::End, 0.05);
    st.type_text("1");
    assert!(st.click("Install"));
    assert_eq!(st.app.screen, Screen::Install);
}

fn confirm_and_fill_account_as(st: &mut Stage, user: &str) {
    assert!(st.click("500 GB Samsung drive"));
    press_install(st);
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    region_next(st);
    assert!(st.click("User name"));
    st.type_text(user);
    assert!(st.click("Full name"));
    st.type_text("Ada Lovelace");
    assert!(st.click("Password"));
    st.type_text(PASSWORD);
    assert!(st.click("Repeat password"));
    st.type_text(PASSWORD);
    assert!(st.click("Install"));
}

// ---- installing beside other systems, starting over, the log on the stick, a blank USB drive -------------------------

/// A taller window, for the scenarios that list more drives than fit in 800 pixels.
fn tall_stage(scenario: &str) -> Stage {
    let mut st = Stage::new(scenario, 1280, 1600).expect("scenario");
    st.app.backend.send(Cmd::NetAuto);
    st.settle();
    st
}

fn fill_account(st: &mut Stage) {
    region_next(st);
    assert_eq!(st.app.screen, Screen::Account);
    assert!(st.click("Full name"));
    st.type_text("Ada Lovelace");
    assert!(st.click("Password"));
    st.type_text(PASSWORD);
    assert!(st.click("Repeat password"));
    st.type_text(PASSWORD);
    assert!(st.click("Install"));
    assert_eq!(st.app.screen, Screen::Install);
}

#[test]
fn free_space_next_to_windows_is_offered_and_installing_there_erases_nothing() {
    let mut st = stage("speed=900,room");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    // keeping what is there is the default; erasing is a deliberate second choice
    let place = st.app.chosen_place();
    let Place::Beside(region) = place else { panic!("expected beside, got {place:?}") };
    assert_eq!(region.partition, None);
    assert!(region.size >= REGION_MIN);
    assert!(st.widget("Erase the whole drive and use all of it. Everything on it is deleted.").is_some());
    press_install(&mut st);
    let Dialog::Beside(d, r) = st.app.dialog.clone() else { panic!("{:?}", st.app.dialog) };
    assert_eq!((d.id.as_str(), r), ("nvme0n1", region));
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Install next to it"));
    fill_account(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    let i = st.app.backend.state(|s| s.install.clone());
    assert_eq!(i.phase, Phase::Done, "{:?}", i.failure);
    assert!(matches!(i.place, Place::Beside(_)));
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0, "nothing was erased");
    assert_eq!(st.sim.beside.load(Ordering::SeqCst), 1);
    assert!(log_text(&st).contains("installing beside what is on"));
    // the firmware took our entry at the end of its boot order: the Done screen names it in the boot menu
    assert_eq!(i.boot_entry, Some(BootEntry::Listed { number: 4 }));
    assert_eq!(after_beside_text(i.boot_entry.as_ref()), "Everything else on the drive was left as it was. macOS starts now. Later, pick it in your PC’s boot menu (F12 on most PCs). After this, your PC may start macOS first. To keep your other system as the default, put it first in the BIOS boot order.");
}

#[test]
fn the_done_screen_says_what_the_firmware_really_took() {
    for (scenario, expect, never) in [
        ("speed=900,room,bootentry=once", "may be missing there", "Later, pick it in your PC’s boot menu."),
        ("speed=900,room,bootentry=none", "couldn’t tell this PC to open macOS", "macOS starts now"),
    ] {
        let mut st = stage(scenario);
        to_disk_screen(&mut st);
        assert!(st.click("500 GB Samsung drive"));
        press_install(&mut st);
        st.step_dt(vec![], 2.5);
        st.settle();
        assert!(st.click("Install next to it"));
        fill_account(&mut st);
        st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
        let i = st.app.backend.state(|s| s.install.clone());
        // a firmware that refuses our entry does not fail the installation
        assert_eq!(i.phase, Phase::Done, "{scenario}: {:?}", i.failure);
        let text = after_beside_text(i.boot_entry.as_ref());
        assert!(text.starts_with("Everything else on the drive was left as it was.") && text.contains(expect) && !text.contains(never), "{scenario}: {text}");
        assert!(text.ends_with(anathema_installer::model::AFTER_BESIDE) && !text.contains("always did"), "{scenario}: {text}");
    }
}

#[test]
fn a_place_that_is_gone_after_looking_again_is_never_turned_into_erasing_the_drive() {
    let mut st = stage("speed=900,room");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    let Place::Beside(region) = st.app.chosen_place() else { panic!("expected beside") };
    assert_eq!(st.app.beside_region.as_ref(), Some(&region));
    // the free space that was chosen is not where it was any more (somebody used it, or the drive changed)
    st.app.beside_region = Some(moved(&region));
    st.step_dt(vec![], 0.1);
    assert!(st.app.disk_choice.is_none(), "the drive is no longer chosen");
    assert!(st.app.beside.is_none() && st.app.beside_region.is_none());
    // and "Install…" opens no question at all, least of all the one that erases the whole drive
    st.click("Install…");
    assert!(matches!(st.app.dialog, Dialog::None), "{:?}", st.app.dialog);
}

fn moved(r: &anathema_installer::model::Region) -> anathema_installer::model::Region {
    anathema_installer::model::Region { start: r.start + (1 << 30), size: r.size, partition: r.partition, replaces: r.replaces.clone() }
}

#[test]
fn the_whole_drive_is_still_a_choice_and_asks_its_own_question() {
    let mut st = stage("speed=900,room");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    assert!(st.click("Erase the whole drive and use all of it. Everything on it is deleted."));
    assert_eq!(st.app.chosen_place(), Place::Whole);
    press_install(&mut st);
    assert!(matches!(st.app.dialog, Dialog::Erase(_)));
}

#[test]
fn a_drive_without_enough_free_space_is_only_offered_as_a_whole_drive() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    assert_eq!(st.app.chosen_place(), Place::Whole);
    assert!(st.widget("Erase the whole drive and use all of it. Everything on it is deleted.").is_none(), "nothing to choose between");
    press_install(&mut st);
    assert!(matches!(st.app.dialog, Dialog::Erase(_)));
}

#[test]
fn a_free_space_just_too_small_is_said_with_both_sizes() {
    let mut st = tall_stage("speed=900,tight");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    st.wait("the look for other systems", |s| !matches!(s.other, OtherSystem::Looking)).unwrap();
    st.settle();
    let d = st.app.chosen_disk().unwrap();
    assert!(d.regions().is_empty(), "{:?}", d.regions());
    assert!(d.short_of_room().is_some_and(|f| f > REGION_MIN - GIB && f < REGION_MIN), "{:?}", d.short_of_room());
    let said = page(&st);
    assert!(said.contains("The free space on this drive is 87 GB, but installing next to Windows needs 88 GB."), "{said}");
    // a drive with no free space worth naming says nothing of it
    let mut st = tall_stage("speed=900");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    st.settle();
    assert!(!page(&st).contains("The free space on this drive"), "{}", page(&st));
}

#[test]
fn free_space_in_pieces_names_the_largest_and_the_total() {
    let mut st = tall_stage("speed=900,tight=two");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    st.wait("the look for other systems", |s| !matches!(s.other, OtherSystem::Looking)).unwrap();
    st.settle();
    assert!(st.app.chosen_disk().unwrap().regions().is_empty());
    let said = page(&st);
    assert!(said.replace('\n', " ").contains("The largest free space in one piece on this drive is 60 GB (114 GB free in 2 pieces), but installing next to Windows needs 88 GB in one piece."), "{said}");
    // where one of the pieces is big enough it is offered, and nothing is said to be short
    let mut st = tall_stage("speed=900,tight=wide");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    st.settle();
    let d = st.app.chosen_disk().unwrap();
    assert_eq!(d.regions().len(), 1, "{:?}", d.regions());
    assert_eq!(human_size(d.regions()[0].size), "110 GB");
    assert!(!page(&st).contains("free space in one piece"), "{}", page(&st));
}

#[test]
fn an_unfinished_installation_can_be_erased_after_a_confirmation_and_nothing_else_is() {
    let mut st = tall_stage("speed=900,unfinished");
    to_disk_screen(&mut st);
    let unfinished: Vec<String> = st.app.snap.disks.iter().filter(|d| d.is_unfinished()).map(|d| d.id.clone()).collect();
    assert_eq!(unfinished, vec!["sdb"], "only the drive that holds nothing but our own partitions");
    assert!(st.click("Start over…"));
    let Dialog::StartOver(d) = st.app.dialog.clone() else { panic!("{:?}", st.app.dialog) };
    assert_eq!(d.id, "sdb");
    // the answer is not taken at once
    assert!(st.click("Erase it"));
    assert_eq!(st.sim.unfinished_erased.load(Ordering::SeqCst), 0, "a click straight after the question opens is not an answer");
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase it"));
    st.wait("the erase", |s| matches!(s.start_over, StartOver::Done(_) | StartOver::Failed(..))).unwrap();
    assert_eq!(st.app.backend.state(|s| s.start_over.clone()), StartOver::Done("sdb".into()));
    assert_eq!(st.sim.unfinished_erased.load(Ordering::SeqCst), 1);
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0, "no whole-drive erase happened");
    assert!(st.app.power_question().starts_with("What the installer already changed"), "{}", st.app.power_question());
    assert!(log_text(&st).contains("erasing the unfinished installation on"));
}

/// Issue #609: the size dialog's "Done" took the focus back on every frame, so nothing could be typed.
#[test]
fn a_size_of_ones_own_can_be_typed() {
    let mut st = tall_stage("speed=900");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    st.settle();
    assert!(st.click("Change"), "{:?}", st.app.screen);
    assert_eq!(st.app.dialog, Dialog::Size);
    assert!(st.click("Another size"));
    st.settle();
    assert!(st.click("Size in GB"));
    st.settle();
    for _ in 0..4 {
        st.key(Key::Backspace, 0.05);
    }
    st.type_text("100");
    st.settle();
    assert_eq!(st.app.macos_size, Some(100_000_000_000));
    assert!(st.click("Done"));
    assert_eq!(st.app.dialog, Dialog::None);
    assert_eq!(st.app.chosen_layout().unwrap().macos, 100_000_000_000 / GIB * GIB);
}

#[test]
fn a_finished_installation_with_a_damaged_boot_partition_is_not_called_unfinished() {
    let mut st = tall_stage("speed=900,damaged");
    to_disk_screen(&mut st);
    assert!(st.widget("Start over…").is_none());
    let d = st.app.snap.disks.iter().find(|d| d.id == "sdb").cloned().unwrap();
    assert!(d.looks_damaged() && !d.is_unfinished(), "the card says so (screen 20i)");
    // erasing the whole drive is still possible, and the question says that somebody's macOS goes
    let lost = anathema_installer::screens::what_is_lost(&d).join(" ");
    assert!(lost.contains("macOS, and everything stored in it") && !lost.contains("never finished"), "{lost}");
}

#[test]
fn a_drive_with_unrecognised_data_is_not_called_empty_and_can_still_be_erased_after_the_question() {
    use anathema_installer::screens::{contents, what_is_lost, UNRECOGNISED};
    let of = |scenario: &str| {
        let mut st = tall_stage(scenario);
        to_disk_screen(&mut st);
        let d = st.app.snap.disks.iter().find(|d| d.id == "sdb").cloned().unwrap();
        (st, d)
    };
    let (_, empty) = of("speed=900");
    assert_eq!(contents(&empty), "Empty");
    assert!(what_is_lost(&empty).is_empty());
    let (mut st, d) = of("speed=900,unrecognised");
    assert_eq!(contents(&d), UNRECOGNISED);
    assert!(what_is_lost(&d)[0].contains("may be encrypted"));
    assert!(st.click(&d.friendly()));
    st.step_dt(vec![], 0.1);
    press_install(&mut st);
    assert!(matches!(st.app.dialog, Dialog::Erase(_)), "{:?}", st.app.dialog);
}

#[test]
fn only_a_blank_usb_drive_is_a_target_and_the_installer_stick_never() {
    let mut st = tall_stage("speed=900,blankusb");
    to_disk_screen(&mut st);
    let by = |id: &str| st.app.snap.disks.iter().find(|d| d.id == id).cloned().unwrap();
    assert_eq!(by("sde").refusal, None, "an empty USB drive is allowed");
    assert_eq!(by("sdd").refusal, Some(Refusal::BootMedium), "the stick the installer started from never is");
    assert!(st.click("128 GB Kingston USB drive"));
    assert_eq!(st.app.chosen_place(), Place::Whole);
    press_install(&mut st);
    assert!(matches!(st.app.dialog, Dialog::Erase(_)));
}

#[test]
fn the_log_is_copied_to_the_stick_when_it_ends_and_has_no_password_in_it() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    st.wait("the copy", |s| s.install.log_copy.is_some()).unwrap();
    let saved = st.sim.saved_logs.lock().unwrap().clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].0, "done");
    assert!(saved[0].1.contains("installation finished"), "the log of the whole installation");
    assert!(!saved[0].1.contains(PASSWORD), "no password in it");
    let i = st.app.backend.state(|s| s.install.clone());
    assert!(matches!(i.log_copy, Some(Ok(ref name)) if name.ends_with("-done.log")), "{:?}", i.log_copy);
}

#[test]
fn a_stopped_installation_also_leaves_its_log_on_the_stick() {
    let mut st = stage("speed=4");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    open_stop_question(&mut st);
    assert!(st.click("Stop"));
    st.wait("the stop", |s| s.install.phase == Phase::Stopped).unwrap();
    assert!(st.app.stopped_note().starts_with("The drive was erased") && st.app.power_question().starts_with("The drive was erased"));
    st.wait("the copy", |s| s.install.log_copy.is_some()).unwrap();
    let saved = st.sim.saved_logs.lock().unwrap().clone();
    assert_eq!(saved.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), vec!["stopped"]);
    assert!(!saved[0].1.contains(PASSWORD));
}

#[test]
fn a_pc_without_a_stick_finishes_all_the_same() {
    let mut st = stage("speed=900,nostick");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    st.wait("the copy attempt", |s| s.install.log_copy.is_some()).unwrap();
    let i = st.app.backend.state(|s| s.install.clone());
    assert_eq!(i.phase, Phase::Done);
    assert!(matches!(i.log_copy, Some(Err(_))));
    assert!(log_text(&st).contains("the log could not be copied to the installer's USB drive"));
}

/// Somebody who presses the button slowly, or a PC that takes a second to draw a picture: it is a press all the same.
#[test]
fn a_button_held_down_for_a_while_is_still_pressed() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    press_install(&mut st);
    st.step_dt(vec![], 2.5);
    st.settle();
    let w = st.widget("Erase and install").unwrap();
    let p = egui::pos2((w.x + w.w / 2.0) / st.ppp, (w.y + w.h / 2.0) / st.ppp);
    st.click_at(p, 1.5);
    assert_eq!(st.app.screen, Screen::Region);
}

/// The line about the download changes its words while somebody fills in the fields under it. A field that moves away from
/// under the mouse sends the password into another one.
#[test]
fn the_login_fields_stay_where_they_are_while_the_download_goes_on() {
    for (scenario, w, h) in [("speed=300", 1280, 800), ("speed=300", 1024, 768), ("media,speed=300", 1280, 800), ("media,speed=300", 1024, 768)] {
        let mut st = Stage::new(scenario, w, h).expect("scenario");
        st.app.backend.send(Cmd::NetAuto);
        st.settle();
        to_disk_screen(&mut st);
        assert!(st.click("500 GB Samsung drive"));
        press_install(&mut st);
        st.step_dt(vec![], 2.5);
        st.settle();
        assert!(st.click("Erase and install"));
        region_next(&mut st);
        let at = |st: &Stage| st.widget("Password").map(|w| (w.x, w.y)).expect("the password field");
        let (first, mut looks) = (at(&st), 0);
        let done = |s: &State| s.install.stages.iter().any(|s| s.id == "download" && s.state == StageState::Done);
        while !st.app.backend.state(done) {
            assert_ne!(st.app.backend.state(|s| s.install.phase), Phase::Failed);
            st.step_dt(vec![], 0.05);
            assert_eq!(at(&st), first, "{scenario} {w}x{h}: moved after {looks} pictures");
            looks += 1;
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        st.settle();
        assert_eq!(at(&st), first, "{scenario} {w}x{h}: moved at the end");
    }
}

/// The USB drive has a copy of macOS: a PC with no network at all installs from it.
#[test]
fn a_copy_on_the_usb_drive_installs_without_a_network() {
    let mut st = stage("net=none,media,speed=900");
    st.wait("the network attempt", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.scanning).unwrap();
    assert!(st.click("Begin"));
    assert_eq!(st.app.screen, Screen::Network);
    assert!(st.widget(anathema_installer::screens::OFFLINE_OK).is_some());
    assert_eq!(st.app.headline(), "Internet is optional.");
    assert!(st.widget("Next").unwrap().enabled);
    assert!(st.click("Next"));
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    assert!(st.click("Next"));
    st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
    assert!(st.click("Agree"));
    st.wait("the disks", |s| s.disks_loaded).unwrap();
    // the drive it started from is still no target
    assert!(st.app.backend.state(|s| s.disks.iter().any(|d| d.refusal == Some(Refusal::BootMedium))));
    confirm_and_fill_account(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    let i = st.app.backend.state(|s| s.install.clone());
    assert_eq!(i.phase, Phase::Done, "{:?}", i.failure);
    let log = log_text(&st);
    // both fetches were given the drive: the licence preview and the installation's
    assert_eq!(log.matches("fake core: taking macOS from /dev/sim-usb").count(), 2, "{log}");
    assert!(log.contains("--accept-license --license-sha256") && log.contains("--media /dev/sim-usb"), "{log}");
    assert!(log.contains("stage: Copying macOS from the USB drive…"), "{log}");
    assert_eq!(i.stages.iter().find(|s| s.id == "download").unwrap().title, "Copying macOS from the USB drive…");
}

#[test]
fn without_a_copy_the_network_is_still_needed() {
    let mut st = stage("net=none,speed=900");
    st.wait("the network attempt", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.scanning).unwrap();
    assert!(st.click("Begin"));
    assert_eq!(st.app.screen, Screen::Network);
    assert!(st.widget(anathema_installer::screens::OFFLINE_OK).is_none());
    assert_eq!(st.app.headline(), "Get online.");
    assert!(!st.widget("Next").unwrap().enabled);
}

/// With a connection the network screen is passed over as ever, and the drive is used all the same.
#[test]
fn a_connected_pc_still_copies_from_the_drive() {
    let mut st = stage("media,speed=900");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done);
    assert!(log_text(&st).contains("--media /dev/sim-usb"));
}

/// The core's plain failure says nothing about the network: without one, "try again" alone would go round in circles.
#[test]
fn an_unexplained_failure_without_a_network_asks_for_one() {
    use anathema_installer::screens::offline_retry;
    let f = |code: &str| Failure { code: code.into(), ..Default::default() };
    assert!(offline_retry(Some(&f("failed"))).unwrap().contains("Ethernet"));
    assert!(offline_retry(Some(&f("space"))).is_none());
    assert!(offline_retry(Some(&f("media"))).is_none(), "that one says it already");
}

/// With another system in the PC the person says which one starts, before the last confirmation, and the Done screen
/// says what the PC kept of it.
#[test]
fn another_system_is_named_and_the_person_chooses_which_one_starts() {
    for (pick_mac, never) in [(false, "starts when you turn on this PC. For Windows"), (true, "as before")] {
        let mut st = stage("speed=900,room,other");
        to_disk_screen(&mut st);
        assert!(st.click("500 GB Samsung drive"));
        st.wait("the look for other systems", |s| matches!(s.other, anathema_installer::model::OtherSystem::Named { .. })).unwrap();
        st.settle();
        press_install(&mut st);
        assert!(matches!(st.app.dialog, Dialog::Which(_)), "{:?}", st.app.dialog);
        assert_eq!(st.app.start_choice, anathema_installer::model::Start::Other, "keeping what starts today is preselected");
        if pick_mac {
            assert!(st.click("macOS. Pick Windows on Samsung SSD 870 in the boot menu when you want it."));
        }
        assert!(st.click("Continue"));
        assert!(matches!(st.app.dialog, Dialog::Beside(..)), "{:?}", st.app.dialog);
        st.step_dt(vec![], 2.5);
        st.settle();
        assert!(st.click("Install next to it"));
        fill_account(&mut st);
        st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
        let i = st.app.backend.state(|s| s.install.clone());
        let o = i.outcome.expect("an outcome");
        assert_eq!(o.asked == anathema_installer::model::Start::MacOs, pick_mac);
        let first = anathema_installer::model::installed_other_first(&o, "HP");
        assert_eq!(first.is_some(), !pick_mac, "its own words only where the other system still starts first");
        let said = first.unwrap_or_else(|| anathema_installer::model::start_text(&o, "HP"));
        assert!(said.contains("press Esc, then F9") && !said.contains(never), "{said}");
        if !pick_mac {
            assert!(said.starts_with("When you restart, this PC starts Windows on Samsung SSD 870, as before. To start macOS: turn on the PC, press Esc, then F9, choose Anathema, and then choose macOS before the ten seconds are over."), "{said}");
        }
        assert_eq!(said.contains("If your PC starts Windows on Samsung SSD 870 anyway"), pick_mac, "only with macOS first: {said}");
        // Windows encrypted by BitLocker is said on the same screen, and only then
        let plain = st.canvas.png();
        st.app.backend.sh.set(|s| s.disks.iter_mut().flat_map(|d| &mut d.parts).for_each(|p| p.fs = "BitLocker".into()));
        st.settle();
        assert_ne!(plain, st.canvas.png());
    }
}

#[test]
fn with_two_windows_that_cannot_be_told_apart_the_person_says_which() {
    use anathema_installer::model::OtherSystem;
    let mut st = stage("speed=900,room,twowindows");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    st.wait("the look for other systems", |s| matches!(s.other, OtherSystem::Several(_))).unwrap();
    st.settle();
    assert!(st.click("Install…"));
    st.click("Continue");
    assert!(matches!(st.app.dialog, Dialog::Which(_)), "no going on without a choice: {:?}", st.app.dialog);
    assert!(st.click("Windows on 1 TB Samsung drive"));
    st.wait("the chosen one", |s| matches!(s.other, OtherSystem::Named { .. })).unwrap();
    st.settle();
    assert!(st.click("Continue"));
    assert!(matches!(st.app.dialog, Dialog::Beside(..)), "{:?}", st.app.dialog);
}

#[test]
fn a_windows_that_is_not_recognised_is_offered_and_says_so() {
    use anathema_installer::model::OtherSystem;
    let mut st = stage("speed=900,room,oddwindows");
    to_disk_screen(&mut st);
    assert!(st.click("500 GB Samsung drive"));
    st.wait("the look for other systems", |s| matches!(s.other, OtherSystem::Several(_))).unwrap();
    st.settle();
    assert!(st.click("Install…"));
    assert!(st.click("Windows on 1 TB Samsung drive. Its files should be on the 2 TB WDC drive, but we can’t read them. Choose it only if you still use it."));
    st.wait("the chosen one", |s| matches!(s.other, OtherSystem::Named { .. })).unwrap();
}

#[test]
fn a_copy_of_the_chosen_drive_is_pointed_out() {
    use anathema_installer::screens::copy_note;
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    let all = st.app.snap.disks.clone();
    assert!(all.iter().all(|d| copy_note(&all, d).is_none()), "drives without an id are not copies of each other");
    st.app.backend.sh.set(|s| s.disks.iter_mut().take(2).for_each(|d| d.guid = "A".into()));
    st.settle();
    let all = st.app.snap.disks.clone();
    assert!(copy_note(&all, &all[0]).unwrap().contains("D1A7C4") && copy_note(&all, &all[1]).unwrap().contains("512345") && copy_note(&all, &all[2]).is_none());
}

/// "beta 1" alone does not say which build somebody has: the version is shown with it, in the corner and on the
/// last page (both are made from these words).
#[test]
fn the_version_is_shown_with_the_name_of_the_release() {
    let st = stage("speed=900");
    let v = st.app.backend.state(|s| s.versions.clone());
    let wanted = format!("beta 1, version {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(v.version_words(), wanted);
    assert!(v.plain_line().starts_with(&format!("Anathema {wanted}, macOS ")), "{}", v.plain_line());
    // a release named by its number would say it twice: "0.1.3, version 0.1.3"
    let v = Versions { release: v.installer.clone(), ..v };
    assert_eq!(v.version_words(), format!("version {}", v.installer));
}

/// "Shut down" after changing which system starts first must not say that nothing was changed.
#[test]
fn shutting_down_after_changing_what_starts_first_does_not_say_nothing_changed() {
    let mut st = stage("speed=900,other");
    st.wait("the network", |s| s.net.ready()).unwrap();
    st.app.backend.send(Cmd::Disks);
    st.wait("the disks", |s| s.disks_loaded).unwrap();
    assert_eq!(st.app.power_question(), "Nothing on this PC has been changed.");
    let d = st.app.backend.state(|s| s.disks[0].clone());
    st.app.backend.send(Cmd::BootMove(d, Some(Start::MacOs)));
    st.wait("the change", |s| matches!(s.boot_move, BootMove::Done(_))).unwrap();
    let said = st.app.power_question();
    assert!(said.starts_with("Your change to which system starts first is kept."), "{said}");
}

/// Two drives of one model: the list and the sentence before the installation say which is which.
#[test]
fn two_drives_of_one_model_are_told_apart_by_their_serial_numbers() {
    let mut st = stage("speed=900,other,twins");
    to_disk_screen(&mut st);
    for label in ["500 GB Samsung drive (serial ending 512345)", "500 GB Samsung drive (serial ending 777777)"] {
        assert!(st.widget(label).is_some(), "{label}");
    }
    assert!(st.click("500 GB Samsung drive (serial ending 512345)"));
    st.settle();
    st.wait("the look for other systems", |s| !matches!(s.other, OtherSystem::Looking)).unwrap();
    let named = st.app.backend.state(|s| match &s.other {
        OtherSystem::Named { name, .. } => name.clone(),
        o => panic!("{o:?}"),
    });
    assert_eq!(named, "Ubuntu on 500 GB Samsung drive (serial ending 777777)");
    // a drive that nothing could be mixed up with keeps its short name
    let all = st.app.backend.state(|s| s.disks.clone());
    let hdd = all.iter().find(|d| d.id == "sdb").unwrap();
    assert_eq!(drive_name(&all, hdd), hdd.friendly());
    // six characters that are the same on both are not enough
    let mut twins = vec![all[0].clone(), all[1].clone()];
    twins[0].serial = "AAAA1512345".into();
    twins[1].serial = "AAAA2512345".into();
    assert_eq!(serial_end(&twins, &twins[0]), "1512345");
}

/// The smallest screen: the two answers of the erase question, and of the one beside another system, are on it.
#[test]
fn at_640_by_480_the_answers_of_the_erase_question_are_on_the_screen() {
    for (scenario, label) in [("speed=900,newcpu", "Erase and install"), ("speed=900,room,newcpu", "Install next to it")] {
        let mut st = Stage::new(scenario, 640, 480).expect("scenario");
        st.app.backend.send(Cmd::NetAuto);
        st.settle();
        st.wait("the network", |s| s.net.ready()).unwrap();
        st.wait("the hardware check", |s| s.hw.done).unwrap();
        st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
        st.app.agreed_sha256 = st.app.backend.state(|s| match &s.licence {
            Licence::Ready { sha256, .. } => Some(sha256.clone()),
            _ => None,
        });
        st.app.go(Screen::Disk);
        st.app.backend.send(Cmd::Disks);
        st.wait("the disks", |s| s.disks_loaded).unwrap();
        let d = st.app.backend.state(|s| s.disks[0].clone());
        assert!(st.click("500 GB Samsung drive") || st.widget("500 GB Samsung drive").is_some());
        assert_eq!(st.app.chosen_disk().map(|c| c.id), Some(d.id));
        press_install(&mut st);
        st.settle();
        for answer in ["Cancel", label] {
            let w = st.widget(answer).unwrap_or_else(|| panic!("{scenario}: {answer} is not there"));
            assert!(w.x >= 0.0 && w.y >= 0.0 && w.x + w.w <= 640.0 && w.y + w.h <= 480.0, "{scenario}: {answer} at {},{} {}x{}", w.x, w.y, w.w, w.h);
        }
    }
}

/// The same for "Change which system starts first", the longest of the questions.
#[test]
fn at_640_by_480_change_which_system_starts_first_keeps_its_answers_on_the_screen() {
    let mut st = Stage::new("speed=900,other", 640, 480).expect("scenario");
    st.app.backend.send(Cmd::NetAuto);
    st.settle();
    st.app.go(Screen::Disk);
    st.app.backend.send(Cmd::Disks);
    st.wait("the disks", |s| s.disks_loaded).unwrap();
    let d = st.app.backend.state(|s| s.disks[0].clone());
    st.app.backend.send(Cmd::BootPlan(d.clone()));
    st.wait("the plan", |s| matches!(s.boot_move, BootMove::Plan(_))).unwrap();
    st.app.dialog = Dialog::PutFirst(Box::new(d));
    st.settle();
    for answer in ["Cancel", "Change"] {
        let w = st.widget(answer).unwrap_or_else(|| panic!("{answer} is not there"));
        assert!(w.y >= 0.0 && w.y + w.h <= 480.0, "{answer} at {} {}", w.y, w.h);
    }
}

/// The words of the notices on "Check this PC" and on the last page.
fn said_before_and_after(scenario: &str) -> (String, String) {
    let mut st = tall_stage(scenario);
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert!(st.click("Begin"));
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    st.settle();
    assert_eq!(st.app.screen, Screen::ThisPc);
    let words = |st: &Stage| st.app.last_widgets.iter().filter(|w| w.kind == "status").map(|w| w.label.clone()).collect::<Vec<_>>().join("\n");
    let before = words(&st);
    st.app.go(Screen::Done);
    st.settle();
    (before, words(&st))
}

/// Resize BAR: the loader shrinks the window now, but no real PC has shown that yet. The check page speaks of it only
/// where it is seen to be on, and the last page names it first to everyone.
#[test]
fn resize_bar_is_a_note_where_seen_on_and_the_first_thing_to_try_on_the_last_page() {
    for (scenario, on) in [("speed=900", false), ("speed=900,rebar", true)] {
        let (before, after) = said_before_and_after(scenario);
        assert_eq!(before.contains("Resize BAR is on."), on, "{scenario}: {before}");
        assert_eq!(before.contains("Resize BAR"), on, "{scenario}: {before}");
        if on {
            assert!(before.contains("first thing to try") && before.contains("Smart Access Memory"), "{before}");
        }
        for words in ["try this first: turn off Resize BAR", "Re-Size BAR", "Smart Access Memory", "Above 4G Decoding"] {
            assert!(after.contains(words), "{scenario}: {words}: {after}");
        }
        assert!(!after.contains("Turn it off first"), "{after}");
    }
}

/// Some PCs only started with one screen: said as a tip, before and after.
#[test]
fn more_than_one_screen_is_a_tip_before_and_after() {
    let (before, after) = said_before_and_after("speed=900");
    for page in [before, after] {
        assert!(page.contains("Tip: some PCs only start with one screen"), "{page}");
    }
}

/// A laptop is told before the installation that it may need a USB keyboard and mouse. A desktop is not.
#[test]
fn a_laptop_is_told_about_a_usb_keyboard_and_mouse() {
    for (scenario, laptop) in [("speed=900,laptop", true), ("speed=900", false)] {
        let (before, after) = said_before_and_after(scenario);
        for page in [before, after] {
            assert_eq!(page.contains("USB keyboard and mouse"), laptop, "{scenario}: {page}");
        }
    }
}

/// From the disk screen to the region page.
fn to_region_page(st: &mut Stage) {
    to_disk_screen(st);
    assert!(st.click("500 GB Samsung drive"));
    assert!(st.click("Install…"));
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase and install"));
    assert_eq!(st.app.screen, Screen::Region);
}

fn finish_login(st: &mut Stage) {
    assert!(st.click("Full name"));
    st.type_text("Ada Lovelace");
    assert!(st.click("Password"));
    st.type_text(PASSWORD);
    assert!(st.click("Repeat password"));
    st.type_text(PASSWORD);
    assert!(st.click("Install"));
}

#[test]
fn a_person_can_simply_go_on_and_the_guess_reaches_the_engine() {
    let mut st = stage("speed=900,zone=America/New_York");
    to_region_page(&mut st);
    for said in ["Time zone: New York, United States", "Region: United States", "Language: English"] {
        assert!(st.widget(said).is_some(), "{said}");
    }
    // Return is enough
    st.key(Key::Enter, 0.05);
    assert_eq!(st.app.screen, Screen::Account);
    finish_login(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    let log = log_text(&st);
    assert!(log.contains("--timezone America/New_York --region US --language en"), "{log}");
}

/// A U.S. keyboard is used all over the world: with nothing else to go by, no time zone is filled in.
#[test]
fn without_a_sure_source_the_time_zone_has_to_be_chosen_and_the_keyboard_starts_on_it() {
    let mut st = stage("speed=900");
    to_region_page(&mut st);
    st.settle();
    assert!(st.widget("Time zone: Not chosen yet").is_some());
    assert!(!st.widget("Next").unwrap().enabled);
    assert!(st.widget("Choose the time zone").unwrap().focused);
    // Return opens the list, a big city that has no zone of its own leads to its zone
    st.key(Key::Enter, 0.05);
    assert_eq!(st.app.screen, Screen::Region);
    st.settle();
    st.type_text("seattle");
    st.key(Key::Enter, 0.05);
    st.settle();
    assert!(st.widget("Time zone: Los Angeles, United States").is_some());
    assert!(st.widget("Next").unwrap().enabled);
    st.key(Key::Enter, 0.05);
    assert_eq!(st.app.screen, Screen::Account);
    finish_login(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    assert!(log_text(&st).contains("--timezone America/Los_Angeles --region US"), "{}", log_text(&st));
}

#[test]
fn the_zone_of_the_other_system_is_taken() {
    let mut st = stage("speed=900,zone=W. Europe Standard Time,rtc=60");
    to_region_page(&mut st);
    // (in summer the clock would be two hours ahead)
    let winter = anathema_installer::region::offset("Europe/Berlin", jiff::Timestamp::now()) == Some(60);
    assert_eq!(st.widget("Time zone: Berlin, Germany").is_some(), winter);
}

#[test]
fn the_zone_of_a_linux_system_with_its_clock_in_utc_is_taken() {
    let mut st = stage("speed=900,zone=Asia/Kolkata");
    to_region_page(&mut st);
    assert!(st.widget("Time zone: Kolkata, India").is_some());
    assert!(st.widget("Region: India").is_some());
    // the keyboard is still the U.S. one, so the language is English
    assert!(st.widget("Language: English").is_some());
}

#[test]
fn zone_region_and_language_are_searched_and_chosen_by_keyboard() {
    let mut st = stage("speed=900,zone=America/New_York");
    to_region_page(&mut st);
    for (link, typed, said) in [
        ("Change the time zone", "sydney", "Time zone: Sydney, Australia"),
        ("Change the region", "united king", "Region: United Kingdom"),
        ("Change the language", "deutsch", "Language: German (Deutsch)"),
    ] {
        assert!(st.click(link), "{link}");
        st.settle();
        st.type_text(typed);
        st.key(Key::Enter, 0.05);
        st.settle();
        assert_eq!(st.app.dialog, Dialog::None, "{link}");
        assert_eq!(st.app.screen, Screen::Region, "Return in the list does not leave the page");
        assert!(st.widget(said).is_some(), "{said}");
    }
    // a row is clicked too, and Escape changes nothing
    assert!(st.click("Change the time zone"));
    st.settle();
    st.type_text("tokyo");
    assert!(st.click("Tokyo, Japan"));
    assert!(st.widget("Time zone: Tokyo, Japan").is_some());
    assert!(st.click("Change the time zone"));
    st.settle();
    st.key(Key::Escape, 0.05);
    assert!(st.widget("Time zone: Tokyo, Japan").is_some());
    // the region that was chosen stays when the zone changes
    assert!(st.widget("Region: United Kingdom").is_some());
    assert!(st.click("Next"));
    assert!(st.click("Back"));
    assert_eq!(st.app.screen, Screen::Region);
    assert!(st.click("Next"));
    finish_login(&mut st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    assert!(log_text(&st).contains("--timezone Asia/Tokyo --region GB --language de"), "{}", log_text(&st));
}

#[test]
fn a_zone_chosen_by_hand_takes_the_region_with_it() {
    let mut st = stage("speed=900");
    to_region_page(&mut st);
    assert!(st.click("Choose the time zone"));
    st.settle();
    st.type_text("paris");
    st.key(Key::Enter, 0.05);
    st.settle();
    assert!(st.widget("Region: France").is_some());
}

#[test]
fn the_list_is_walked_with_the_arrow_keys() {
    let mut st = stage("speed=900");
    to_region_page(&mut st);
    assert!(st.click("Change the region"));
    st.settle();
    st.type_text("united");
    // "United Arab Emirates", then the one below it
    st.key(Key::ArrowDown, 0.05);
    st.key(Key::Enter, 0.05);
    st.settle();
    assert!(st.widget("Region: United Kingdom").is_some());
    // opened again with nothing typed, the arrows start at what is chosen
    assert!(st.click("Change the region"));
    st.settle();
    st.key(Key::ArrowDown, 0.05);
    st.key(Key::Enter, 0.05);
    st.settle();
    assert!(st.widget("Region: United States").is_some());
}

/// A PC without a mouse: the part of a page that is under "More below" is reached with the keyboard, by the arrows and
/// by Page Down, and back again.
#[test]
fn a_page_with_more_below_scrolls_with_the_keyboard() {
    for key in [Key::ArrowDown, Key::PageDown] {
        let mut st = Stage::new("speed=900,rebar,laptop", 640, 480).expect("scenario");
        st.app.backend.send(Cmd::NetAuto);
        st.settle();
        st.wait("the hardware check", |s| s.hw.done).unwrap();
        for screen in [Screen::ThisPc, Screen::Done] {
            st.app.go(screen);
            st.settle();
            assert_eq!(st.app.scroll_offset(), 0.0);
            assert!(st.app.more_below() > 48.0, "{screen:?} has more below at 640x480");
            for _ in 0..80 {
                st.key(key, 0.5);
            }
            st.settle();
            assert!(st.app.more_below() <= 2.0, "{screen:?} {key:?}: {} left", st.app.more_below());
            let back = if key == Key::ArrowDown { Key::ArrowUp } else { Key::PageUp };
            for _ in 0..80 {
                st.key(back, 0.5);
            }
            st.settle();
            assert!(st.app.scroll_offset() <= 2.0, "{screen:?} {back:?}: at {}", st.app.scroll_offset());
        }
    }
}

// ---- a drive that a power cut left (the installer's page must say what "Install…" would do) ------------------------

/// The "Choose a drive" page, tall enough to draw all of it, with the drive of this scenario chosen.
fn cut_page(scenario: &str, drive: &str) -> Stage {
    let mut st = tall_stage(scenario);
    to_disk_screen(&mut st);
    assert!(st.click(drive), "{drive}");
    st.wait("the look for other systems", |s| !matches!(s.other, OtherSystem::Looking)).unwrap();
    st
}

fn page(st: &Stage) -> String {
    st.painted.join("\n")
}

const START_ROW: &str = "Start over: remove the unfinished installation first, then install. Everything else stays. You are asked once more.";
const CUT: &str = "161 GB Western Digital drive";
const ERASE_WHOLE: &str = "Erase the whole drive and use all of it. Everything on it is deleted.";

/// Presses Return (or keypad Enter, the same key to the installer) twice with nothing in focus, then once more.
fn press_return(st: &mut Stage) {
    for _ in 0..3 {
        st.key(Key::Enter, 1.0);
        st.step_dt(vec![], 2.5);
        st.settle();
    }
}

fn nothing_erased(st: &Stage) {
    assert_eq!(st.sim.erased.load(Ordering::SeqCst), 0);
    assert_eq!(st.sim.unfinished_erased.load(Ordering::SeqCst), 0);
    assert!(!matches!(st.app.dialog, Dialog::Erase(_)), "{:?}", st.app.dialog);
    assert_eq!(st.app.screen, Screen::Disk);
}

#[test]
fn after_a_cut_beside_another_system_no_key_and_no_default_button_erases() {
    no_key_erases("speed=900,cut=full", CUT);
}

/// The same with two installations that stopped beside Debian: both are ours, "Start over" takes both off, and
/// nothing but the ticked choice erases Debian.
#[test]
fn after_two_cuts_beside_another_system_no_key_and_no_default_button_erases() {
    no_key_erases("speed=900,cut=twice", "500 GB Western Digital drive");
}

fn no_key_erases(scenario: &str, drive: &str) {
    let mut st = cut_page(scenario, drive);
    assert!(st.widget("Install…").is_none(), "erasing has not been chosen");
    assert_eq!(st.app.dialog, Dialog::None);
    // Return is "Start over…", which asks with Cancel in focus
    st.key(Key::Enter, 1.0);
    st.settle();
    assert!(matches!(st.app.dialog, Dialog::StartOver(_)), "{:?}", st.app.dialog);
    press_return(&mut st);
    nothing_erased(&st);
    // ticked: the button can be pressed, and Return still does not go there
    st.app.dialog = Dialog::None;
    st.settle();
    assert!(st.click(ERASE_WHOLE));
    st.settle();
    assert!(st.widget("Install…").unwrap().enabled);
    // taken back
    assert!(st.click(START_ROW));
    st.settle();
    assert!(st.widget("Install…").is_none());
    assert!(st.click(ERASE_WHOLE));
    st.settle();
    for key in [Key::Escape, Key::Space, Key::ArrowDown, Key::Enter] {
        st.key(key, 1.0);
        st.settle();
        assert!(!matches!(st.app.dialog, Dialog::Erase(_)), "{key:?}");
    }
    // "Look again" forgets the tick
    st.app.dialog = Dialog::None;
    st.app.go(Screen::Disk);
    st.settle();
    assert!(st.click("Look again"));
    st.settle();
    st.settle();
    assert!(st.widget("Install…").is_none());
}

#[test]
fn after_a_cut_with_free_space_left_return_keeps_everything_and_erasing_is_a_second_choice() {
    let mut st = cut_page("speed=900,cut=room", "500 GB Western Digital drive");
    assert!(st.widget("Install…").is_none(), "starting over is chosen");
    press_return(&mut st);
    nothing_erased(&st);
    st.app.dialog = Dialog::None;
    st.settle();
    assert!(st.click(ERASE_WHOLE));
    st.settle();
    assert!(st.widget("Install…").unwrap().enabled);
    st.app.dialog = Dialog::None;
    st.app.go(Screen::Disk);
    st.settle();
    press_return(&mut st);
    nothing_erased(&st);
}

/// The rule is for this kind of drive alone: everywhere else "Install…" is the default as before.
#[test]
fn on_every_other_kind_of_drive_install_stays_the_default() {
    for (scenario, drive) in [("speed=900", "500 GB Samsung drive"), ("speed=900,room", "500 GB Samsung drive"), ("speed=900,tight", "500 GB Samsung drive")] {
        let mut st = cut_page(scenario, drive);
        assert!(st.app.erase_is_a_trap().is_none(), "{scenario}");
        assert!(st.widget("Install…").unwrap().enabled, "{scenario}");
        st.app.dialog = Dialog::None;
        st.app.go(Screen::Disk);
        st.settle();
        st.key(Key::Enter, 1.0);
        st.settle();
        assert!(matches!(st.app.dialog, Dialog::Erase(_) | Dialog::Beside(..) | Dialog::Which(_)), "{scenario}: {:?}", st.app.dialog);
    }
}

#[test]
fn after_a_cut_the_page_says_that_install_erases_the_drive_and_names_what_is_there() {
    let mut st = cut_page("speed=900,cut=full", CUT);
    assert!(st.click(ERASE_WHOLE));
    st.settle();
    assert_eq!(st.app.chosen_place(), Place::Whole, "there is no free space: installing erases");
    let page = page(&st);
    for never in ["stays free", "/  free", "the free space", "next to what"] {
        assert!(!page.contains(never), "{never}: {page}");
    }
    assert!(page.contains("Installing now erases everything on this drive, Debian included."), "{page}");
    assert!(page.contains("To keep Debian, choose “Start over…” first. It removes only what Anathema added."), "{page}");
    assert!(st.widget(START_ROW).is_some(), "the way that keeps Debian");
}

#[test]
fn an_unfinished_installation_has_no_capital_in_the_middle_of_a_sentence() {
    let st = cut_page("speed=900,cut=full", CUT);
    let page = page(&st);
    assert!(page.contains("Debian and an unfinished Anathema installation"), "{page}");
    let st = cut_page("speed=900,unfinished", "2 TB Western Digital drive");
    assert!(page_has_line_ending(&st, "An unfinished Anathema installation"));
}

fn page_has_line_ending(st: &Stage, words: &str) -> bool {
    st.painted.iter().any(|l| l.ends_with(words))
}

#[test]
fn our_half_made_partitions_are_named_as_ours() {
    let st = cut_page("speed=900,cut=full", CUT);
    let page = page(&st);
    for name in ["Anathema start-up files, unfinished", "Anathema macOS, unfinished", "Anathema work space, unfinished", "OTHEROS (FAT32)", "Linux filesystem (ext2)"] {
        assert!(page.contains(name), "{name}: {page}");
    }
    assert!(!page.contains("Encrypted Linux"), "{page}");
}

/// The erase question is the last guard: the same list, in the same words, before and after this change.
#[test]
fn the_erase_question_after_a_cut_lists_what_it_listed_before() {
    let mut st = cut_page("speed=900,cut=full", CUT);
    assert!(st.click(ERASE_WHOLE));
    st.settle();
    assert!(st.click("Install…"));
    if matches!(st.app.dialog, Dialog::Which(_)) {
        assert!(st.click("Continue"));
    }
    st.settle();
    assert!(matches!(st.app.dialog, Dialog::Erase(_)), "{:?}", st.app.dialog);
    let page = page(&st);
    for line in ["Everything on it will be deleted for good:", "Debian, and everything stored in it.", "An unfinished Anathema installation, and everything stored in it.", "Linux filesystem, ", "Encrypted Linux, ", "This can’t be undone"] {
        assert!(page.contains(line), "{line}: {page}");
    }
    assert!(st.widget("Erase and install").is_some() && st.widget("Cancel").is_some());
}

#[test]
fn after_start_over_the_drive_is_not_left_on_erase() {
    let mut st = cut_page("speed=900,cut=full", CUT);
    assert!(st.click("Start over…"));
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Erase it"));
    st.wait("our partitions are gone", |s| matches!(s.start_over, StartOver::Done(_))).unwrap();
    assert!(st.click("Close"));
    st.settle();
    st.settle();
    assert!(matches!(st.app.chosen_place(), Place::Beside(_)), "Debian is kept: {:?}", st.app.chosen_place());
    assert!(!page(&st).contains("erases everything"), "{}", page(&st));
}

#[test]
fn a_cut_with_free_space_left_installs_beside_and_offers_start_over() {
    let mut st = cut_page("speed=900,cut=room", "500 GB Western Digital drive");
    assert!(st.widget("Install…").is_none(), "starting over is chosen");
    assert!(!page(&st).contains("erases everything"), "{}", page(&st));
    // the free space can still be chosen, and then the unfinished one stays
    let free = st.app.last_widgets.iter().find(|w| w.label.contains("of free space.")).expect("the free space").label.clone();
    assert!(st.click(&free));
    st.settle();
    assert!(matches!(st.app.chosen_place(), Place::Beside(_)));
    assert!(st.widget("Install…").unwrap().enabled);
    assert!(!page(&st).contains("erases everything"), "{}", page(&st));
    assert!(st.click(ERASE_WHOLE));
    st.settle();
    let said = page(&st);
    assert!(said.contains("Installing now erases everything on this drive, Debian included."), "{said}");
    assert!(!said.contains("stays free") && !said.contains("/  free"), "{said}");
}

#[test]
fn a_drive_with_only_our_unfinished_installation_says_that_it_is_erased() {
    let mut st = cut_page("speed=900,unfinished", "2 TB Western Digital drive");
    assert!(st.widget(START_ROW).is_some());
    assert!(st.click(ERASE_WHOLE));
    st.settle();
    let said = page(&st);
    assert!(said.contains("Installing now erases everything on this drive, the unfinished installation included."), "{said}");
    assert!(!said.contains("To keep") && !said.contains("stays free"), "{said}");
}

/// Two installations stopped beside each other are both ours: "Start over" removes both, Debian stays.
#[test]
fn two_unfinished_installations_are_started_over_together() {
    let st = cut_page("speed=900,cut=twice", "500 GB Western Digital drive");
    let said = page(&st);
    assert!(st.widget(START_ROW).is_some(), "{said}");
    assert!(st.widget("Start over…").is_some(), "{said}");
    assert!(said.contains("Anathema macOS, unfinished"), "{said}");
}

/// A PC that loses power in the middle of an installation has its log on the USB drive all the same.
#[test]
fn the_log_is_on_the_stick_while_the_installation_still_runs() {
    let mut st = stage("speed=4");
    to_disk_screen(&mut st);
    confirm_and_fill_account(&mut st);
    let t = std::time::Instant::now();
    while st.sim.running_logs.lock().unwrap().is_empty() {
        assert!(t.elapsed() < std::time::Duration::from_secs(20), "no copy while installing");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Running);
    assert!(st.app.backend.state(|s| s.install.log_copy.is_none()), "the page says nothing about a copy yet");
    assert!(st.sim.running_logs.lock().unwrap().iter().all(|l| !l.contains(PASSWORD)));
}

/// On the usual screen the drive is low on the page: the choice is brought into view, not left under "More below".
#[test]
fn the_warning_is_on_the_screen_at_1280_by_800() {
    let mut st = stage("speed=900,cut=full");
    to_disk_screen(&mut st);
    assert!(st.click(CUT));
    for _ in 0..6 {
        st.settle();
    }
    let button = st.widget(START_ROW).expect("on the screen");
    assert!(button.y + button.h < 800.0, "{} {}", button.y, button.h);
}

/// Whether some text on the screen contains `part`.
fn says(st: &Stage, part: &str) -> bool {
    st.app.last_widgets.iter().any(|w| w.label.contains(part))
}

/// No fixed list of what doesn't work: no window of limitations, and the warning points to "Check this PC".
#[test]
fn the_welcome_page_gives_advice_and_no_list_of_what_does_not_work() {
    let st = stage("speed=900");
    assert!(st.widget("Known limitations").is_none(), "the link is gone");
    assert!(says(&st, "Use a drive you can spare and back up first"));
    assert!(says(&st, "Only run software you trust, and keep private things off this system"));
    assert!(says(&st, "“Check this PC” says what was found for this PC"));
    for old in ["Wi-Fi and sound are limited", "Animations and games", "won’t start"] {
        assert!(!says(&st, old), "{old}");
    }
    assert!(says(&st, "which is erased, or 88 GB of free space beside another system"));
}

/// The erase question. The look for other systems leaves the drive being erased out, and the simulator's plain scenario
/// finds nothing although its drives list Windows and Ubuntu.
fn erase_question(st: &mut Stage) {
    to_disk_screen(st);
    assert!(st.click("500 GB Samsung drive"));
    press_install(st);
    assert!(matches!(st.app.dialog, Dialog::Erase(_)));
    st.settle();
}

#[test]
fn no_other_system_is_not_said_while_a_drive_names_one() {
    let mut st = stage("speed=900");
    erase_question(&mut st);
    assert!(says(&st, "Everything on it will be deleted for good") || st.widget("Erase and install").is_some());
    assert!(!says(&st, "No other system was found"), "Windows and Ubuntu are listed");
}

#[test]
fn no_other_system_is_said_when_no_drive_names_one() {
    let mut st = stage("speed=900");
    st.wait("the network", |s| s.net.ready()).unwrap();
    to_disk_screen(&mut st);
    st.app.backend.sh.set(|s| s.disks.iter_mut().for_each(|d| d.systems.clear()));
    assert!(st.click("500 GB Samsung drive"));
    press_install(&mut st);
    st.settle();
    assert!(says(&st, "No other system was found on this PC."));
}

/// After erasing, what was on that drive is gone: only the other drives count.
#[test]
fn after_erasing_only_the_other_drives_count_for_no_other_system() {
    let disk = |id: &str, systems: &[&str], refusal: Option<Refusal>| {
        let mut st = stage("speed=900");
        to_disk_screen(&mut st);
        let mut d = st.app.backend.state(|s| s.disks[0].clone());
        (d.id, d.systems, d.refusal, d.unrecognised) = (id.into(), systems.iter().map(|s| s.to_string()).collect(), refusal, false);
        d
    };
    let (target, other) = (disk("a", &["Windows"], None), disk("b", &[], None));
    assert!(lists_another_system(&[target.clone(), other.clone()], None, None), "before the erase Windows is there");
    assert!(!lists_another_system(&[target.clone(), other], Some("a"), None));
    assert!(lists_another_system(&[target.clone(), disk("b", &["Ubuntu"], None)], Some("a"), None));
    assert!(!lists_another_system(&[disk("u", &["Anathema installer"], Some(Refusal::BootMedium))], None, None));
    assert!(!lists_another_system(&[disk("a", &["macOS (Anathema)", UNFINISHED], None)], None, Some("a")), "our own");
    // a stick that starts something without a name: the menu does not ask for it, but it is not called nothing
    let stick = Disk { bus: Bus::Usb, loader: true, ..disk("s", &[], None) };
    assert!(lists_another_system(&[stick.clone()], None, None));
    assert!(!lists_another_system(&[Disk { loader: false, ..stick.clone() }], None, None), "a stick with files");
    assert!(!lists_another_system(&[Disk { refusal: Some(Refusal::BootMedium), ..stick }], None, None), "the installer's own");
}

/// The network with a user name is far down the list: the wheel is turned first, as a person would.
fn down(st: &mut Stage) {
    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -600.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
    st.step_dt(vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0)), wheel], 0.05);
    st.settle();
    st.settle();
}

fn pick_eduroam(st: &mut Stage) {
    down(st);
    assert!(st.click("eduroam"));
}

/// A network with a user name (802.1X): joined by clicking, with the ways it can fail said plainly.
#[test]
fn a_network_with_a_user_name_is_joined() {
    let mut st = stage("net=wifi,speed=900");
    st.wait("the scan", |s| !s.net.wifi.nets.is_empty()).unwrap();
    assert!(st.click("Begin"));
    pick_eduroam(&mut st);
    assert!(!st.widget("Join").unwrap().enabled);
    st.type_text("ada@example.edu");
    assert!(st.click("Password"));
    st.type_text("not the password");
    assert!(st.click("Join"));
    st.wait("the refusal", |s| s.net.wifi.error.is_some()).unwrap();
    let e = st.app.backend.state(|s| s.net.wifi.error.clone().unwrap());
    assert!(e.contains("did not accept the sign-in"), "{e}");
    // the password field has the keyboard again
    st.settle();
    for _ in 0..20 {
        st.key(Key::Backspace, 0.05);
    }
    st.type_text("correct horse");
    assert!(st.click("Join"));
    st.wait("the network", |s| s.net.ready()).unwrap();
    assert_eq!(st.app.backend.state(|s| s.net.wifi.connected.clone()), Some("eduroam".into()));
    let log = log_text(&st);
    assert!(!log.contains("correct horse") && !log.contains("not the password") && !log.contains("ada@"), "{log}");
}

#[test]
fn a_user_name_without_a_server_to_check_cannot_be_sent() {
    let mut st = stage("net=wifi,speed=900");
    st.wait("the scan", |s| !s.net.wifi.nets.is_empty()).unwrap();
    assert!(st.click("Begin"));
    pick_eduroam(&mut st);
    st.type_text("ada");
    assert!(st.click("Password"));
    st.type_text("correct horse");
    assert!(!st.widget("Join").unwrap().enabled, "nothing to check the server against");
    assert!(st.click("Server name"));
    st.type_text("radius.other.org");
    assert!(st.click("Join"));
    st.wait("the refusal", |s| s.net.wifi.error.is_some()).unwrap();
    let e = st.app.backend.state(|s| s.net.wifi.error.clone().unwrap());
    assert!(e.contains("does not belong to “radius.other.org”"), "{e}");
}

#[test]
fn a_private_authority_is_joined_with_its_certificate_file() {
    let mut st = stage("net=wifi,speed=900,privateca");
    st.wait("the scan", |s| !s.net.wifi.nets.is_empty()).unwrap();
    assert!(st.click("Begin"));
    pick_eduroam(&mut st);
    st.type_text("ada@example.edu");
    assert!(st.click("Password"));
    st.type_text("correct horse");
    assert!(st.click("Join"));
    st.wait("the refusal", |s| s.net.wifi.error.is_some()).unwrap();
    let e = st.app.backend.state(|s| s.net.wifi.error.clone().unwrap());
    assert!(e.contains("certificate file, use it below"), "{e}");
    down(&mut st);
    assert!(st.click("Use a certificate file from your school or workplace"));
    st.wait("the files", |s| s.net.wifi.cert_files.is_some()).unwrap();
    down(&mut st);
    assert!(st.click("broken.cer on the installer’s USB drive"));
    assert!(st.widget("Use the public authorities instead").is_none() && st.widget("Don’t use this file").is_none());
    down(&mut st);
    assert!(st.click("school-ca.pem on the installer’s USB drive"));
    assert!(st.widget("Don’t use this file").is_some());
    assert!(st.click("Join"));
    st.wait("the network", |s| s.net.ready()).unwrap();
}

/// A PC that puts the installer's USB drive ahead of its own starts the installer again after "Restart": the last page
/// asks for the drive to be taken out, and notices that it was.
#[test]
fn the_last_page_asks_for_the_installers_drive_and_sees_it_go() {
    let done = |scenario: &str| {
        let mut st = stage(scenario);
        to_disk_screen(&mut st);
        confirm_and_fill_account(&mut st);
        st.wait("the end", |s| s.install.phase == Phase::Done).unwrap();
        st.wait("the copy of the log", |s| s.install.log_copy.is_some()).unwrap();
        st.settle();
        st
    };
    let says = |st: &Stage, part: &str| st.app.last_widgets.iter().any(|w| w.label.contains(part));
    let mut st = done("speed=900");
    assert!(says(&st, "Take out the installer’s USB drive now."));
    st.sim.drive_out.store(true, Ordering::SeqCst);
    st.wait("the drive to be gone", |s| s.start_drive == StartDrive::Out).unwrap();
    st.settle();
    assert!(says(&st, "The installer’s USB drive is out. Choose Restart.") && !says(&st, "Take out the installer"));
    // never in the way: Restart is taken whether the drive is in or not
    st.step_dt(vec![], 2.5);
    st.settle();
    assert!(st.click("Restart"));
    let st = done("speed=900,netstart");
    assert!(!says(&st, "USB drive now") && !says(&st, "take out its USB drive"));
}

/// What was among the boot files at each write to the drive.
fn identity_files(st: &Stage) -> Vec<Option<String>> {
    st.sim.identity_files.lock().unwrap().clone()
}

#[test]
fn the_generated_serial_number_is_off_and_cancel_keeps_it_off() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    erase_and_fill_account(&mut st);
    assert!(!st.app.identity, "off by default");
    assert!(st.click(IDENTITY_TICK));
    assert_eq!(st.app.dialog, Dialog::Identity, "ticking opens the warning first");
    assert!(!st.app.identity);
    assert!(st.click("Cancel"));
    assert_eq!(st.app.dialog, Dialog::None);
    assert!(!st.app.identity, "Cancel leaves it unticked");
    // Escape is a Cancel too
    assert!(st.click(IDENTITY_TICK));
    st.key(Key::Escape, 0.1);
    assert_eq!(st.app.dialog, Dialog::None);
    assert!(!st.app.identity);
    assert!(st.click("Install"));
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done);
    assert_eq!(identity_files(&st), vec![None], "off writes nothing");
    assert!(!log_text(&st).contains("serial number was written"));
}

#[test]
fn a_confirmed_made_up_serial_number_is_written_to_the_boot_files() {
    let mut st = stage("speed=900");
    to_disk_screen(&mut st);
    erase_and_fill_account(&mut st);
    assert!(st.click(IDENTITY_TICK));
    // a hasty second click cannot confirm the warning
    assert!(!st.click(IDENTITY_CONFIRM) || !st.app.identity);
    st.step_dt(vec![], 2.5);
    assert!(st.click(IDENTITY_CONFIRM));
    assert!(st.app.identity);
    assert_eq!(st.app.dialog, Dialog::None);
    // unticking needs no warning, ticking again does
    assert!(st.click(IDENTITY_TICK));
    assert!(!st.app.identity && st.app.dialog == Dialog::None);
    assert!(st.click(IDENTITY_TICK));
    st.step_dt(vec![], 2.5);
    assert!(st.click(IDENTITY_CONFIRM));
    assert!(st.click("Install"));
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    assert_eq!(st.app.backend.state(|s| s.install.phase), Phase::Done);
    let files = identity_files(&st);
    assert_eq!(files.len(), 1);
    let id = anathema_xboot::macid::MacId::parse(files[0].as_deref().expect("the file")).expect("well formed");
    assert_eq!(id.model.id, "iMac20,1");
    let log = log_text(&st);
    assert!(log.contains("warning confirmed on the screen") && log.contains("serial number was written"), "{log}");
    // the values themselves stay out of the log
    let rom: String = id.rom.iter().map(|b| format!("{b:02x}")).collect();
    assert!(!log.contains(&id.serial) && !log.contains(&id.mlb) && !log.to_lowercase().contains(&rom));
}

#[test]
fn the_warning_names_the_account_the_terms_and_somebody_elses_mac() {
    let all = IDENTITY_WARNING.join(" ");
    for part in ["Apple’s services may refuse", "lock the account", "break Apple’s terms", "somebody’s real Mac"] {
        assert!(all.contains(part), "{part}");
    }
}

#[test]
fn every_installation_gets_its_own_identity() {
    let dir = std::env::temp_dir().join(format!("anx-identity-{}", std::process::id()));
    let (a, b) = (dir.join("a"), dir.join("b"));
    anathema_installer::backend::write_identity(&a).unwrap();
    anathema_installer::backend::write_identity(&b).unwrap();
    let read = |d: &std::path::Path| std::fs::read_to_string(d.join("esp/anathema/xmacid")).unwrap();
    let (ta, tb) = (read(&a), read(&b));
    let (ia, ib) = (anathema_xboot::macid::MacId::parse(&ta).unwrap(), anathema_xboot::macid::MacId::parse(&tb).unwrap());
    assert_ne!(ia.serial, ib.serial);
    assert_ne!(ia.mlb, ib.mlb);
    assert_ne!(ia.rom, ib.rom);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Windows, an installation of ours and free space: free space is the default, replacing is chosen by hand and asked
/// like erasing, Cancel first.
#[test]
fn replacing_our_installation_is_chosen_by_hand_and_says_what_goes() {
    let mut st = cut_page("speed=900,ours=one", "500 GB Samsung drive");
    assert!(matches!(st.app.chosen_place(), Place::Beside(ref r) if r.replaces.is_empty()), "{:?}", st.app.chosen_place());
    let said = page(&st);
    assert!(said.contains("Replace the macOS of"), "{said}");
    let dir = std::env::var("SHOTS").ok();
    if let Some(d) = &dir {
        st.save(d, "replace-list").unwrap();
    }
    assert!(st.click(&format!("Replace the macOS of {}: it and the files in it are deleted. Everything else on the drive stays.", human_size(120_000 * MIB))), "{said}");
    st.settle();
    assert!(matches!(st.app.chosen_place(), Place::Beside(ref r) if !r.replaces.is_empty()));
    assert!(st.click("Install…"));
    st.settle();
    let said = page(&st);
    assert!(said.contains("Replace this macOS?") && said.contains("Deleted for good:") && said.contains("Windows, with everything stored in it."), "{said}");
    assert!(st.widget("Delete and install").is_some(), "{said}");
    if let Some(d) = &dir {
        st.save(d, "replace-dialog").unwrap();
    }
    // Return answers "Cancel"
    st.key(Key::Enter, 1.0);
    st.settle();
    assert!(matches!(st.app.dialog, Dialog::None), "{:?}", st.app.dialog);
    assert_eq!(st.sim.beside.load(Ordering::SeqCst) + st.sim.erased.load(Ordering::SeqCst), 0);
}

/// With no free space the choice is between replacing our macOS and erasing: neither is made for the user.
#[test]
fn with_no_free_space_nothing_that_deletes_is_chosen_for_the_user() {
    let mut st = cut_page("speed=900,ours=full", "500 GB Samsung drive");
    assert!(!st.widget("Install…").unwrap().enabled, "{}", page(&st));
    if let Ok(d) = std::env::var("SHOTS") {
        st.save(&d, "replace-nothing-chosen").unwrap();
    }
}

/// After a cut, a drive with only our unfinished installation has an empty section big enough to install into. Taking
/// it would leave the unfinished start-up and work sections behind, so "Start over" is what is chosen.
#[test]
fn after_an_unfinished_installation_start_over_is_what_is_chosen() {
    for (scenario, drive) in [("speed=900,unfinished", "2 TB Western Digital drive"), ("speed=900,cut=room", "500 GB Western Digital drive")] {
        let mut st = cut_page(scenario, drive);
        let said = page(&st);
        assert!(said.contains("This is chosen because an installation on this drive never finished"), "{said}");
        assert!(st.widget("Install…").is_none(), "{said}");
        // it asks first, and nothing is erased by getting there
        assert!(st.click("Start over…"));
        st.settle();
        assert!(matches!(st.app.dialog, Dialog::StartOver(_)), "{:?}", st.app.dialog);
        assert_eq!(st.sim.unfinished_erased.load(Ordering::SeqCst), 0);
    }
}

/// No network card: the PC can still be checked and its chips read, shown and saved; nothing can be installed from there.
#[test]
fn without_a_network_the_chips_are_shown_and_a_report_is_saved() {
    let mut st = stage("net=none,weak,speed=900");
    assert!(st.click("Begin"));
    assert_eq!(st.app.screen, Screen::Network);
    st.wait("the chips", |s| s.net.phase == NetPhase::Offline && !s.inventory.pci.is_empty()).unwrap();
    assert!(!says(&st, "No wired network adapter was found"), "one is there");
    assert!(says(&st, "[10ec:8125]") && says(&st, "[0bda:8812]"), "the adapters are named on the page itself");
    assert!(st.click("Save a hardware report"));
    st.wait("the report", |s| matches!(s.report, ReportSave::Saved(_))).unwrap();
    assert!(says(&st, "Hardware report saved."));
    let report = st.sim.saved_reports.lock().unwrap().last().unwrap().clone();
    assert!(report.contains("10ec:8125") && report.contains("14c3:7922") && report.contains("0bda:8812"), "{report}");
    assert!(st.click("Check this PC"));
    assert_eq!(st.app.screen, Screen::ThisPc);
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    assert!(says(&st, "You are only looking"));
    st.click("Next");
    st.settle();
    assert_eq!(st.app.screen, Screen::ThisPc, "nothing to install with");
}

#[test]
fn a_report_that_cannot_be_written_is_said_plainly() {
    let mut st = stage("net=none,nostick,speed=900");
    assert!(st.click("Begin"));
    assert!(st.click("Save a hardware report"));
    st.wait("the answer", |s| matches!(s.report, ReportSave::Failed(_))).unwrap();
    assert!(says(&st, "The hardware report couldn’t be saved."));
    assert!(st.sim.saved_reports.lock().unwrap().is_empty());
}

// ---- Wi-Fi firmware from the USB drive (no connection) -----------------------------------------------------

/// What was painted, with the wrapped lines run together.
fn flat(st: &Stage) -> String {
    st.painted.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The core's command lines for `firmware`, as the fake core said them.
fn firmware_calls(st: &Stage) -> Vec<String> {
    log_text(st).lines().filter_map(|l| l.split_once("fake core: ").map(|(_, c)| c.to_string())).filter(|c| c.starts_with("firmware ")).collect()
}

/// No network, a copy of macOS on the drive: as far as the licence page. Returns the Network page's text.
fn offline_to_licence(scenario: &str) -> (Stage, String) {
    let mut st = stage(scenario);
    st.wait("the network attempt", |s| s.net.phase == NetPhase::Offline && !s.net.wifi.scanning).unwrap();
    assert!(st.click("Begin"));
    st.wait("the look at the drive", |s| s.stick_gaps.is_some()).unwrap();
    let network = flat(&st);
    assert!(st.click("Next"));
    st.wait("the hardware check", |s| s.hw.done).unwrap();
    assert!(st.click("Next"));
    st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
    st.settle();
    (st, network)
}

fn finish_offline(st: &mut Stage) {
    st.wait("the disks", |s| s.disks_loaded).unwrap();
    confirm_and_fill_account(st);
    st.wait("the end", |s| s.install.phase != Phase::Running).unwrap();
    let i = st.app.backend.state(|s| s.install.clone());
    assert_eq!(i.phase, Phase::Done, "{:?}", i.failure);
    st.settle();
}

const FROM_DRIVE: &str = "--from /run/sim/macos.firmware";

#[test]
fn offline_the_firmware_comes_from_the_usb_drive() {
    let (mut st, network) = offline_to_licence("net=none,media,firmware,speed=900");
    assert!(!network.contains("Connect now"), "the drive has it: {network}");
    // one quiet line, and the licences are there to read
    assert!(flat(&st).contains("firmware is installed too"), "{}", flat(&st));
    assert!(st.click("Their licenses"));
    assert!(flat(&st).contains("The made-up firmware licences"), "{}", flat(&st));
    assert!(st.click("Back"));
    assert_eq!(st.app.screen, Screen::Licence);
    assert!(st.click("Agree"));
    assert_eq!(st.app.screen, Screen::Disk, "nothing but Apple's licence is asked");
    finish_offline(&mut st);
    let calls = firmware_calls(&st);
    assert_eq!(calls.len(), 3, "the look, the licences, the installation: {calls:?}");
    assert!(calls.iter().all(|c| c.contains(FROM_DRIVE) && c.contains("--offline")), "{calls:?}");
    assert!(log_text(&st).contains("firmware: in place"));
    let done = flat(&st);
    assert!(!done.contains("isn’t set up in macOS") && !done.contains("help draw the desktop yet"), "{done}");
}

#[test]
fn offline_without_the_files_one_sentence_and_the_installation_goes_on() {
    let (mut st, network) = offline_to_licence("net=none,media,firmware,stick=none,speed=900");
    assert!(network.contains("Want Wi-Fi in macOS? Connect now."), "{network}");
    assert!(st.click("Agree"));
    assert_eq!(st.app.screen, Screen::Disk, "nothing to ask about");
    finish_offline(&mut st);
    let done = flat(&st);
    assert!(done.contains("Wi-Fi isn’t set up in macOS."), "{done}");
    assert!(done.contains("The NVIDIA graphics card doesn’t help draw the desktop yet"), "{done}");
    assert!(done.contains("open the Anathema app and choose Finish Setting Up"), "{done}");
    assert!(!done.contains("install macOS again"), "{done}");
}

#[test]
fn offline_a_damaged_file_leaves_only_its_card_out() {
    let (mut st, network) = offline_to_licence("net=none,media,firmware,stick=damaged,speed=900");
    assert!(network.contains("Want Bluetooth in macOS? Connect now."), "{network}");
    assert!(st.click("Agree"));
    assert_eq!(st.app.screen, Screen::Disk);
    finish_offline(&mut st);
    let done = flat(&st);
    assert!(done.contains("Bluetooth isn’t set up in macOS."), "{done}");
    assert!(!done.contains("Wi-Fi isn’t set up"), "{done}");
}

/// A drive without NVIDIA's files, as an image of our own may be.
#[test]
fn offline_a_missing_graphics_firmware_is_said_on_the_last_page() {
    let (mut st, network) = offline_to_licence("net=none,media,firmware,stick=nvidia,speed=900");
    assert!(!network.contains("Connect now"), "the desktop works without it: {network}");
    assert!(st.click("Agree"));
    finish_offline(&mut st);
    let done = flat(&st);
    assert!(done.contains("The NVIDIA graphics card doesn’t help draw the desktop yet") && !done.contains("isn’t set up in macOS"), "{done}");
}

/// With a connection the core takes what the drive has and downloads the rest. Nobody is asked about it.
#[test]
fn online_nothing_but_apples_licence_is_asked() {
    for (stick, from) in [("", true), (",stick=absent", false)] {
        let mut st = stage(&format!("media,firmware,speed=900{stick}"));
        st.wait("the network", |s| s.net.ready()).unwrap();
        assert!(st.click("Begin"));
        st.wait("the hardware check", |s| s.hw.done).unwrap();
        assert!(st.click("Next"));
        st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
        st.settle();
        assert_eq!(flat(&st).contains("firmware is installed too"), from);
        assert!(st.click("Agree"));
        assert_eq!(st.app.screen, Screen::Disk);
        finish_offline(&mut st);
        let calls = firmware_calls(&st);
        assert_eq!(calls.len(), 1, "nothing is downloaded before a drive is chosen: {calls:?}");
        assert!(calls[0].contains(FROM_DRIVE) == from && !calls[0].contains("--offline"), "{calls:?}");
        let done = flat(&st);
        assert!(!done.contains("isn’t set up in macOS") && !done.contains("help draw the desktop yet"), "{done}");
    }
}

/// The licence was read without a connection, then one came: what the drive lacks is downloaded, so nothing is missing.
#[test]
fn a_connection_that_comes_later_closes_the_gap() {
    let mut st = Stage::new("media,firmware,stick=none,speed=900", 1280, 800).expect("scenario");
    st.sim.no_link.store(true, Ordering::SeqCst);
    st.app.backend.send(Cmd::NetAuto);
    st.settle();
    st.wait("the network attempt", |s| s.net.phase == NetPhase::Offline).unwrap();
    st.app.backend.send(Cmd::LicenceFetch);
    st.wait("the licence", |s| matches!(s.licence, Licence::Ready { .. })).unwrap();
    assert!(st.app.backend.state(|s| s.gaps.wifi && s.gaps.graphics));
    st.sim.no_link.store(false, Ordering::SeqCst);
    st.app.backend.send(Cmd::NetAuto);
    st.wait("the gap to close", |s| s.gaps == Gaps::default()).unwrap();
}

/// The simulated PC's folder must be gone when its test is over, a failed one too: /tmp is memory on the test machines.
#[test]
fn a_failed_test_leaves_no_folder_of_the_simulated_pc() {
    use anathema_installer::platform::Platform;
    let (tx, rx) = std::sync::mpsc::channel();
    let test = std::thread::spawn(move || {
        let st = stage("");
        let d = st.sim.temp_dir();
        let locked = d.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("file"), b"x").unwrap();
        let mut mode = std::fs::metadata(&locked).unwrap().permissions();
        mode.set_readonly(true);
        std::fs::set_permissions(&locked, mode).unwrap();
        tx.send(d).unwrap();
        panic!("on purpose");
    });
    assert!(test.join().is_err());
    let d = rx.recv().unwrap();
    assert!(!d.exists(), "left behind: {}", d.display());
}

/// A driver that takes its time: the page says it is looking, not that there is no adapter, and lists the networks when
/// the adapter is there, also after it gave up waiting.
#[test]
fn a_wifi_adapter_that_starts_late_is_waited_for_and_still_found_afterwards() {
    for (patience, looking) in [(3600, true), (0, false)] {
        let mut st = stage(&format!("net=wifi,latewifi,patience={patience}"));
        st.wait("the network attempt", |s| s.net.phase == NetPhase::Offline && s.net.wifi.looking == looking).unwrap();
        assert!(st.app.backend.state(|s| s.net.wifi.iface.is_none()));
        st.sim.wifi_there.store(true, Ordering::SeqCst);
        st.wait("the Wi-Fi networks", |s| !s.net.wifi.nets.is_empty()).unwrap();
    }
}
