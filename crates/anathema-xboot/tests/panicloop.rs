//! Starts of a PC with a driver that panics, one after the other. The boot partition is a map in memory.
use anathema_xboot::panicloop::*;
use anathema_xboot::update::Esp;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Pc {
    files: BTreeMap<String, Vec<u8>>,
    read_only: bool,
    writes: u32,
    starts: u32,
    /// how the last run ended
    panic: Option<String>,
}

impl Esp for Pc {
    fn read(&mut self, p: &str) -> Option<Vec<u8>> {
        self.files.get(p).cloned()
    }
    fn exists(&mut self, p: &str) -> Option<bool> {
        Some(self.files.contains_key(p))
    }
    fn write(&mut self, p: &str, d: &[u8]) -> bool {
        // firmware that says it wrote and didn't
        if !self.read_only {
            self.files.insert(p.into(), d.into());
            self.writes += 1;
        }
        true
    }
    fn remove(&mut self, _: &str) -> bool {
        unreachable!("nothing is ever deleted")
    }
    fn rename(&mut self, _: &str, _: &str) -> bool {
        unreachable!("nothing is ever renamed")
    }
}

const ARGS: &str = "-v keepsyms=1 debug=0x14e anfb=5 nvc_accel=2 kernel_stack_pages=8";

/// The kernel's text as 27.3 writes it, shortened. `n` makes it another panic.
fn panic(n: u32, kext: &str, seconds: u64) -> String {
    let list = if kext.is_empty() {
        String::new()
    } else {
        format!(
            "      Kernel Extensions in backtrace:\n         net.summyt.anathema.{kext}(0.2)[6114079C-AED7-333B-9393-EFECA7362068]@0xffffff8003430000->0xffffff800445ffff\n            dependency: com.apple.iokit.IOPCIFamily(2.9)[D645713C-774A-3322-8ACE-5BDEBD2BDA0F]@0xffffff8002030000->0xffffff8002097fff\n            dependency: net.summyt.anathema.sd(1.0)[D645713C-774A-3322-8ACE-5BDEBD2BDA0F]@0xffffff8002030000->0xffffff8002097fff\n"
        )
    };
    format!(
        "panic(cpu 1 caller 0xffffff800040087a): Kernel trap at 0xffffff8003a39920, type = 6=invalid opcode, registers:\nRSP: {n:#x}\n0xffffffb1b7310c90 : 0xffffff8003a39920 net.summyt.anathema.nvclean + 6330656\n{list}\nProcess name corresponding to current thread: kernel_task\n\nSystem uptime in nanoseconds: {}\nLast Sleep:\n  Uptime  : 0x1\n",
        seconds * 1_000_000_000 + 745986516
    )
}

impl Pc {
    /// One start. `run` says how it ends for these boot arguments.
    fn start(&mut self, run: impl Fn(&str, u32) -> Option<String>) -> (String, String) {
        let (mut log, last) = (String::new(), self.panic.take());
        let out = check(self, last.as_deref(), Start::Usual, &mut log);
        let args = out.with_args(ARGS);
        assert_eq!(out.any(), args != ARGS);
        self.starts += 1;
        self.panic = run(&args, self.starts);
        (args, log)
    }
    fn without(&mut self, n: usize, run: impl Fn(&str, u32) -> Option<String> + Copy) -> String {
        (0..n).map(|_| if self.start(run).0 == ARGS { '-' } else { 'X' }).collect()
    }
    fn record(&self) -> String {
        String::from_utf8(self.files[RECORD].clone()).unwrap()
    }
}

fn has(args: &str, a: &str) -> bool {
    args.split_whitespace().any(|t| t == a)
}

fn bad_nvidia(args: &str, n: u32) -> Option<String> {
    (!has(args, "nvc=0")).then(|| panic(n, "nvclean", 1))
}

#[test]
fn a_driver_that_always_panics_is_left_out() {
    let mut pc = Pc::default();
    // three panics, a start without it, then one try for each start that works
    assert_eq!(pc.without(10, bad_nvidia), "---X-X-X-X");
}

#[test]
fn only_the_named_driver_is_left_out() {
    let mut pc = Pc::default();
    assert_eq!(pc.without(3, bad_nvidia), "---");
    let (args, log) = pc.start(bad_nvidia);
    assert_eq!(args, "-v keepsyms=1 debug=0x14e anfb=5 nvc_accel=2 kernel_stack_pages=8 nvc=0");
    assert!(log.contains("3 of 3 starts in a row") && log.contains("THIS START IS WITHOUT nvclean."), "{log}");
}

#[test]
fn a_healthy_pc_gets_no_write() {
    let mut pc = Pc::default();
    assert_eq!(pc.without(5, |_, _| None), "-----");
    assert_eq!(pc.writes, 0);
    assert!(pc.files.is_empty());
}

#[test]
fn single_panics_change_nothing() {
    let mut pc = Pc::default();
    // two failed starts of three, for ever
    assert_eq!(pc.without(30, |_, n| (n % 3 != 0).then(|| panic(n, "nvclean", 1))), "-".repeat(30));
}

#[test]
fn late_panics_are_no_failed_starts() {
    let mut pc = Pc::default();
    assert_eq!(pc.without(12, |_, n| Some(panic(n, "nvclean", 600))), "-".repeat(12));
    assert_eq!(pc.writes, 0);
    let mut pc = Pc::default();
    assert_eq!(pc.without(4, |_, n| Some(panic(n, "nvclean", 598))), "---X");
}

/// The text can be cut off before the uptime: a panic that early in the text is still one.
#[test]
fn a_panic_text_that_was_cut_off_counts() {
    let mut pc = Pc::default();
    let cut = |n: u32| panic(n, "nvclean", 1).split("System uptime").next().unwrap().to_string();
    assert_eq!(pc.without(4, |_, n| Some(cut(n))), "---X");
}

/// What the kernel leaves in the same place without a panic, such as a stackshot, is no failed start.
#[test]
fn a_text_without_a_panic_does_not_count() {
    let mut pc = Pc::default();
    let other = |n: u32| panic(n, "nvclean", 1).replace("panic(cpu", "stackshot(cpu");
    assert_eq!(pc.without(12, |_, n| Some(other(n))), "-".repeat(12));
    assert_eq!(pc.writes, 0);
}

#[test]
fn a_repaired_driver_comes_back_for_good() {
    let mut pc = Pc::default();
    // the fault goes away after the 4th start
    let run = |a: &str, n: u32| if n < 5 { bad_nvidia(a, n) } else { None };
    assert_eq!(pc.without(6, run), "---X--");
    assert!(pc.record().starts_with("off\n"));
    // and a later single panic counts from one again
    assert_eq!(pc.without(4, |_, n| (n == 7).then(|| panic(n, "nvclean", 1))), "----");
}

#[test]
fn a_panic_that_names_nobody_leaves_the_graphics_out() {
    let mut pc = Pc::default();
    let run = |a: &str, n: u32| (!has(a, "anfb=0")).then(|| panic(n, "", 1));
    pc.without(3, run);
    let (args, _) = pc.start(run);
    assert_eq!(args, "-v keepsyms=1 debug=0x14e nvc_accel=2 kernel_stack_pages=8 nvc=0 anfb=0 anametal=0 anx_off=radeon,hsw,bdw");
}

#[test]
fn two_bad_drivers() {
    let mut pc = Pc::default();
    let run = |a: &str, n: u32| if !has(a, "nvc=0") { Some(panic(n, "nvclean", 1)) } else { (!a.contains("anx_off=msk")).then(|| panic(n, "msk", 2)) };
    // the 4th start shows the second one, the 5th is without both, and so is every second one after it
    assert_eq!(pc.without(9, run), "---XX-X-X");
}

#[test]
fn drivers_that_are_not_the_cause_are_not_kept_out() {
    let mut pc = Pc::default();
    let run = |_: &str, n: u32| Some(panic(n, "amfi", 1));
    assert_eq!(pc.without(3, run), "---");
    let (args, _) = pc.start(run);
    assert!(has(&args, "nvc=0") && !args.contains("amfi"));
    let (args, log) = pc.start(run);
    assert_eq!(args, ARGS);
    assert!(log.contains("not the cause"), "{log}");
}

#[test]
fn a_dependency_is_not_the_culprit() {
    let mut pc = Pc::default();
    pc.without(3, bad_nvidia);
    assert!(!pc.start(bad_nvidia).0.contains("sd"));
}

#[test]
fn the_same_panic_is_counted_once() {
    // reset again and again before the kernel runs: the text stays in RAM
    let mut pc = Pc::default();
    let text = panic(1, "nvclean", 1);
    let mut log = String::new();
    for _ in 0..8 {
        assert!(!check(&mut pc, Some(&text), Start::Usual, &mut log).any());
    }
    assert!(pc.record().starts_with("panics=1\n"));
    // and a start without the driver stays one
    check(&mut pc, Some(&panic(2, "nvclean", 1)), Start::Usual, &mut log);
    for _ in 0..3 {
        assert!(check(&mut pc, Some(&panic(3, "nvclean", 1)), Start::Usual, &mut log).any());
    }
}

#[test]
fn updates_and_test_collections_have_their_own_way_back() {
    let mut pc = Pc::default();
    let mut log = String::new();
    for n in 0..9 {
        assert!(!check(&mut pc, Some(&panic(n, "nvclean", 1)), Start::Counted, &mut log).any());
    }
    assert_eq!(pc.writes, 0);
    // a count from before the update is no part of a later loop
    check(&mut pc, Some(&panic(10, "nvclean", 1)), Start::Usual, &mut log);
    check(&mut pc, Some(&panic(11, "nvclean", 1)), Start::Usual, &mut log);
    check(&mut pc, None, Start::Counted, &mut log);
    assert!(!check(&mut pc, Some(&panic(12, "nvclean", 1)), Start::Usual, &mut log).any());
}

#[test]
fn a_record_that_cannot_be_written_or_read() {
    let mut pc = Pc { read_only: true, ..Pc::default() };
    assert_eq!(pc.without(8, bad_nvidia), "--------");
    for junk in [&b""[..], &b"panics=3\nout=nvclean\n"[..], &[0xffu8; 512][..], &[0u8; 512][..]] {
        let mut pc = Pc::default();
        pc.files.insert(RECORD.into(), junk.into());
        assert_eq!(pc.without(4, bad_nvidia), "---X");
        let mut pc = Pc::default();
        pc.files.insert(RECORD.into(), junk.into());
        assert_eq!(pc.without(4, |_, _| None), "----");
    }
}

/// Two panics are on record and the third can't be: leaving drivers out without a record could never be ended.
#[test]
fn nothing_is_left_out_when_the_record_stops_taking_writes() {
    let mut pc = Pc::default();
    assert_eq!(pc.without(3, bad_nvidia), "---");
    pc.read_only = true;
    let before = pc.record();
    let (args, log) = pc.start(bad_nvidia);
    assert_eq!((args.as_str(), pc.record()), (ARGS, before));
    assert!(!log.contains("THIS START IS WITHOUT"), "{log}");
}

#[test]
fn the_record_stays_in_its_sector() {
    let mut pc = Pc::default();
    let mut sizes = BTreeSet::new();
    for n in 0..12 {
        pc.start(|a, n| if a.contains("anx_off=") { None } else { Some(panic(n, "", 1)) });
        if n > 0 {
            sizes.insert(pc.files[RECORD].len());
        }
    }
    assert_eq!(sizes.into_iter().collect::<Vec<_>>(), [512]);
}

#[test]
fn drivers_left_out_by_hand_stay_out() {
    let mut pc = Pc::default();
    let mut log = String::new();
    for n in 0..2 {
        check(&mut pc, Some(&panic(n, "msk", 1)), Start::Usual, &mut log);
    }
    let out = check(&mut pc, Some(&panic(3, "msk", 1)), Start::Usual, &mut log);
    assert_eq!(out.with_args("-v anx_off=ix nvc=1"), "-v nvc=1 anx_off=msk,ix");
    // a command line that would be cut off says nothing right
    let long = "x".repeat(1015);
    assert_eq!(out.with_args(&long), long);
    assert!(out.on_screen().contains("Marvell Ethernet"));
}

/// Sound and Ethernet: whoever the panic names stays out alone, and the PC starts without a network driver too.
#[test]
fn sound_or_ethernet_that_always_panics_is_left_out_alone() {
    for (name, screen) in [
        ("hda", "sound"),
        ("re", "Realtek Ethernet"),
        ("rge", "Realtek 2.5 gigabit Ethernet"),
        ("em", "Intel gigabit Ethernet"),
        ("igc", "Intel 2.5 gigabit Ethernet"),
        ("gbe", "older Intel Ethernet"),
    ] {
        let run = |args: &str, n: u32| {
            let off = args.split(' ').filter_map(|a| a.strip_prefix("anx_off=")).any(|l| l.split(',').any(|x| x == name));
            (!off).then(|| panic(n, name, 9))
        };
        let mut pc = Pc::default();
        for _ in 0..3 {
            assert_eq!(pc.start(run).0, ARGS);
        }
        let (args, log) = pc.start(run);
        assert_eq!(args, format!("{ARGS} anx_off={name}"), "only {name}");
        assert!(log.contains(&format!("THIS START IS WITHOUT {name}.")), "{log}");
        assert!(DRIVERS.contains(&(name, screen, false)));
        assert!(pc.panic.is_none(), "{name}: this start gets through");
        // a restart tries it again, one more panic is enough then
        assert_eq!(pc.without(4, run), "-X-X", "{name}");
    }
}

/// Several of ours in one panic: those, and none of the others.
#[test]
fn several_are_left_out_only_when_the_panic_names_them() {
    let both = |n| panic(n, "re", 9).replace("      Kernel Extensions in backtrace:\n", "      Kernel Extensions in backtrace:\n         net.summyt.anathema.hda(1.2.18)[6114079C-AED7-333B-9393-EFECA7362068]@0xffffff8002430000->0xffffff800245ffff\n");
    let mut pc = Pc::default();
    for _ in 0..3 {
        pc.start(|_, n| Some(both(n)));
    }
    assert_eq!(pc.start(|_, _| None).0, format!("{ARGS} anx_off=hda,re"));
    // one after the other: the second joins the first only once a panic names it
    let mut pc = Pc::default();
    let run = |args: &str, n: u32| {
        let off: BTreeSet<&str> = args.split(' ').filter_map(|a| a.strip_prefix("anx_off=")).flat_map(|l| l.split(',')).collect();
        ["igc", "hda"].into_iter().find(|d| !off.contains(d)).map(|d| panic(n, d, 9))
    };
    let seen: Vec<String> = (0..5).map(|_| pc.start(run).0[ARGS.len()..].to_string()).collect();
    assert_eq!(seen, ["", "", "", " anx_off=igc", " anx_off=hda,igc"]);
    assert!(pc.panic.is_none());
}

/// The drivers read `anx_off=` into 128 bytes; a longer list would lose its last names.
#[test]
fn every_driver_at_once_fits() {
    let all: Vec<&str> = DRIVERS.iter().map(|d| d.0).filter(|d| !OWN_SWITCH.iter().any(|o| o.0 == *d)).collect();
    assert!(all.join(",").len() < 128, "{}", all.join(",").len());
    assert_eq!(DRIVERS.iter().map(|d| d.0).collect::<BTreeSet<_>>().len(), DRIVERS.len(), "a name twice");
}

/// Our kexts that a start keeps, and why. A kext that is neither here nor in `DRIVERS` fails the test below: a driver
/// nobody can leave out is one that no safe start gets rid of.
const KEPT: [(&str, &str); 20] = [
    ("AnathemaACPIPlatform", "the PC's tables, power off"),
    ("AnathemaAMDGPIO", "a laptop's touchpad"),
    ("AnathemaAMFI", "security"),
    ("AnathemaAXEN", "not shipped"),
    ("AnathemaCPPC", "speed of the processor"),
    ("AnathemaDriveGuard", "drives"),
    ("AnathemaI2CHID", "a laptop's touchpad"),
    ("AnathemaPS2", "keyboard"),
    ("AnathemaPVSCSI", "drives"),
    ("AnathemaPlatform", "the PC itself"),
    ("AnathemaRAID", "drives"),
    ("AnathemaSandbox", "security"),
    ("AnathemaUSBConsole", "a developer's tool"),
    ("AnathemaUSBMap", "keyboard and mouse"),
    // asks for anx_off=usbtrackpad already: into DRIVERS the day it ships
    ("AnathemaUSBTrackpad", "not shipped"),
    ("AnathemaVMD", "drives"),
    ("AnathemaWiFi", "AnxWiFi80211 ships instead of it"),
    // does nothing unless anametal= is set by hand; into DRIVERS, with a switch of its own, the day it ships
    ("AnathemaXe", "not shipped"),
    // they work for a screen's driver, and go with all of those by anametal=0
    ("AnathemaAccel", "anametal"),
    ("AnathemaMetalNub", "anametal"),
];

/// Every kext of ours can be left out by a switch that it asks for itself, or it stands in `KEPT`. No security or platform
/// driver can be left out.
#[test]
fn the_pinned_drivers_know_these_switches() {
    fn sources(dir: &std::path::Path, text: &mut String) {
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()) {
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if f.is_dir() && !["test", "tests", "tools", "probe"].contains(&name.as_str()) {
                sources(&f, text);
            } else if f.extension().is_some_and(|e| e == "cpp" || e == "h") {
                *text += &std::fs::read_to_string(&f).unwrap_or_default();
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/m27/kext");
    let mut left: BTreeSet<&str> = DRIVERS.iter().map(|d| d.0).collect();
    let mut kept: BTreeSet<&str> = KEPT.iter().map(|k| k.0).collect();
    for dir in std::fs::read_dir(&root).expect("Run: git submodule update --init").flatten().map(|d| d.path()) {
        let Some(info) = ["Info.plist", "src/kext/Info.plist"].iter().find_map(|i| std::fs::read_to_string(dir.join(i)).ok()) else { continue };
        let folder = dir.file_name().unwrap().to_str().unwrap().to_string();
        let mut text = String::new();
        // built from AnathemaHSW's sources: names.h has both names
        sources(&if folder == "AnathemaBDW" { root.join("AnathemaHSW") } else { dir.clone() }, &mut text);
        let asks = |arg: &str| text.contains(&format!("boot_arg(\"{arg}\"")) || text.contains(&format!("boot_argn(\"{arg}\""));
        if let Some((k, why)) = KEPT.iter().find(|k| k.0 == folder) {
            kept.remove(k);
            assert!(*why != "anametal" || asks(why), "{folder} doesn't ask {why}");
            continue;
        }
        let name = DRIVERS.iter().map(|d| d.0).find(|d| info.contains(&format!("<string>net.summyt.anathema.{d}</string>")));
        let name = name.unwrap_or_else(|| panic!("{folder} is neither in DRIVERS (panicloop.rs) nor in KEPT: no safe start can leave it out"));
        left.remove(name);
        let ok = match OWN_SWITCH.iter().find(|o| o.0 == name) {
            Some((_, switch)) => asks(switch.trim_end_matches('=')),
            None => text.contains(&format!("anxOff(\"{name}\")")),
        };
        assert!(ok, "{folder} is in DRIVERS as {name}, but doesn't ask whether it is left out");
        // without the HD 6000's engine its screen goes back to macOS's own driver as well
        assert!(folder != "AnathemaFB" || text.contains("anxOff(\"bdw\")"), "AnathemaFB doesn't ask about the HD 6000's engine");
        assert!(!["amfi", "sandbox", "platform", "acpi", "vmd", "pvscsi", "raid", "driveguard"].contains(&name));
    }
    assert!(left.is_empty() && kept.is_empty(), "no such kext: {left:?} {kept:?}");
}

/// Metal goes with the last graphics driver, whoever turned it on: on virtio-gpu it would stay on without AnathemaFB.
#[test]
fn without_graphics_drivers_metal_is_off_too() {
    const OFF: &str = "anfb=0 anametal=0 anx_off=";
    for (by_hand, stays) in [
        ("-v anametal=2 anaiop=1 anvgpu3d=1", "-v"),
        ("anametal=1 keepsyms=1", "keepsyms=1"),
        ("-v", "-v"),
        // virtio-gpu, its screen driver already off by hand
        ("-v anfb=0 anametal=1", "-v"),
        // others that only begin like them
        ("-v anametalx=1 xanaiop=1", "-v anametalx=1 xanaiop=1"),
    ] {
        let mut pc = Watched::new();
        pc.start(|_| End::Open);
        let out = check(&mut pc.0, None, Start::Usual, &mut String::new());
        let args = out.with_args(by_hand);
        assert!(args.starts_with(&format!("{stays} nvc=0 {OFF}")), "{by_hand}: {args}");
        for a in ["anametal=", "anfb="] {
            assert_eq!(args.split(' ').filter(|t| t.starts_with(a)).count(), 1, "{args}");
        }
        assert!(out.on_screen().contains(METAL_OFF) && pc.get().left_out().contains(&METAL_OFF));
        // with the drivers it is back as it was
        assert_eq!(LeaveOut::default().with_args(by_hand), by_hand);
    }
    // one driver less is no reason to take Metal from the others
    let mut pc = Pc::default();
    let mut out = LeaveOut::default();
    for n in 0..3 {
        out = check(&mut pc, Some(&panic(n, "nvclean", 1)), Start::Usual, &mut String::new());
    }
    assert_eq!(out.with_args("anametal=1"), "anametal=1 nvc=0");
    assert_eq!(Record::parse(pc.record().as_bytes()).unwrap().left_out(), ["NVIDIA graphics"]);
}

// ---- starts that hung or stayed black, with a system that closes good ones

#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Good,
    /// hung, stayed black, or the power went before anybody used it
    Open,
    Panic,
}

/// A PC whose running system closes starts. Each letter is one start: '-' with all drivers, 'X' without the added ones, 'p' without some.
struct Watched(Pc);

impl Watched {
    fn new() -> Watched {
        let mut pc = Pc::default();
        pc.files.insert(RECORD.into(), Record::default().closed().text().into());
        Watched(pc)
    }
    fn get(&self) -> Record {
        Record::parse(&self.0.files[RECORD]).unwrap()
    }
    fn close(&mut self) {
        let r = self.get().closed().text();
        self.0.files.insert(RECORD.into(), r.into());
    }
    fn begin(&mut self, start: Start) -> (char, String) {
        let (mut log, last) = (String::new(), self.0.panic.take());
        let args = check(&mut self.0, last.as_deref(), start, &mut log).with_args(ARGS);
        self.0.starts += 1;
        let kind = if args == ARGS { '-' } else if args.contains("hda,re,") { 'X' } else { 'p' };
        assert!(kind != 'X' || !["usb1", "usb2", "sd"].iter().any(|d| args.split([',', ' ', '=']).any(|a| a == *d)), "{args}");
        (kind, args)
    }
    fn start(&mut self, end: impl Fn(&str) -> End) -> char {
        let (kind, args) = self.begin(Start::Usual);
        match end(&args) {
            End::Good => self.close(),
            End::Open => {}
            End::Panic => self.0.panic = Some(panic(self.0.starts, "nvclean", 1)),
        }
        kind
    }
    fn starts(&mut self, n: usize, end: impl Fn(&str) -> End + Copy) -> String {
        (0..n).map(|_| self.start(end)).collect()
    }
}

fn hangs_with_hda(args: &str) -> End {
    if args.contains("hda") { End::Good } else { End::Open }
}

#[test]
fn a_driver_that_hangs_is_out_after_one_bad_start_and_for_good_after_two() {
    let mut pc = Watched::new();
    assert_eq!(pc.starts(9, hangs_with_hda), "-X-XXXXXX");
    // somebody turns them on, and it still hangs
    let on = pc.get().all_on().text();
    pc.0.files.insert(RECORD.into(), on.into());
    assert_eq!(pc.starts(5, hangs_with_hda), "-X-XX");
    // or it was repaired
    let on = pc.get().all_on().text();
    pc.0.files.insert(RECORD.into(), on.into());
    assert_eq!(pc.starts(5, |_| End::Good), "-----");
}

#[test]
fn one_bad_start_costs_one_start_without_the_drivers() {
    let mut pc = Watched::new();
    assert_eq!(pc.starts(3, |_| End::Good), "---");
    assert_eq!(pc.start(|_| End::Open), '-');
    assert_eq!(pc.starts(6, |_| End::Good), "X-----");
}

#[test]
fn a_hang_the_drivers_are_not_to_blame_for_ends_with_all_of_them() {
    let mut pc = Watched::new();
    assert_eq!(pc.starts(9, |_| End::Open), "-X-------");
    // once it starts again, a later hang is looked at afresh
    assert_eq!(pc.starts(2, |_| End::Good), "--");
    assert_eq!(pc.starts(5, hangs_with_hda), "-X-XX");
}

#[test]
fn a_panic_is_counted_as_a_panic_only() {
    let nvidia = |a: &str| if has(a, "nvc=0") { End::Good } else { End::Panic };
    // with the mark the second panic in a row that names it is the last one. An older system closes no start: as before
    assert_eq!((Watched::new().starts(8, nvidia), Pc::default().without(8, bad_nvidia)), ("--pppppp".into(), "---X-X-X".into()));
    // one panic, then good starts: nothing is ever left out
    let mut pc = Watched::new();
    pc.start(|_| End::Panic);
    assert_eq!(pc.starts(4, |_| End::Good), "----");
    // a hang, then a panic when they are tried again: that is the second bad start, and no count of panics goes on
    let mut pc = Watched::new();
    assert_eq!((pc.start(|_| End::Open), pc.start(|_| End::Good), pc.start(|_| End::Panic)), ('-', 'X', '-'));
    assert_eq!(pc.starts(3, |_| End::Good), "XXX");
    assert_eq!(pc.get().safe(), Safe::Stay);
    assert!(String::from_utf8(pc.0.files[RECORD].clone()).unwrap().starts_with("panics=0\n"));
}

#[test]
fn a_panic_text_still_in_memory_does_not_hide_a_hang() {
    let mut pc = Watched::new();
    let old = panic(1, "nvclean", 1);
    pc.0.panic = Some(old.clone());
    assert_eq!(pc.start(|_| End::Open), '-');
    pc.0.panic = Some(old);
    assert_eq!(pc.start(|_| End::Good), 'X');
}

/// It panics without the added drivers too: they are not the cause, and all of them come back at once.
#[test]
fn a_panic_in_the_start_without_them_clears_the_drivers() {
    let mut pc = Watched::new();
    assert_eq!((pc.start(|_| End::Open), pc.start(|_| End::Panic)), ('-', 'X'));
    assert_eq!(pc.start(|_| End::Open), '-');
    assert_eq!(pc.get().safe(), Safe::Spent);
    assert_eq!(pc.starts(3, |_| End::Open), "---");
}

/// The added drivers are out for good, and one that is still used panics: the count of three goes on for it.
#[test]
fn the_rule_for_panics_goes_on_while_the_drivers_stay_out() {
    let mut pc = Watched::new();
    pc.starts(4, hangs_with_hda);
    let usb = |args: &str| args.split([',', ' ', '=']).any(|a| a == "usb1");
    let mut without = Vec::new();
    for _ in 0..5 {
        let last = pc.0.panic.take();
        let args = check(&mut pc.0, last.as_deref(), Start::Usual, &mut String::new()).with_args(ARGS);
        assert!(args.contains("hda,re,"), "{args}");
        pc.0.starts += 1;
        without.push(usb(&args));
        if usb(&args) { pc.close() } else { pc.0.panic = Some(panic(pc.0.starts, "usb1", 1)) }
    }
    assert_eq!(without[..4], [false, false, false, true]);
}

/// Drivers somebody added sit out the one start only; later their own count decides.
#[test]
fn added_drivers_sit_out_one_start() {
    let mut pc = Watched::new();
    let mut out = || {
        let o = check(&mut pc.0, None, Start::Usual, &mut String::new());
        (o.any(), o.without_added())
    };
    // nobody closes any of them: usual, without, all again
    assert_eq!([out(), out(), out()], [(false, false), (true, true), (false, false)]);
    let mut pc = Watched::new();
    pc.starts(4, hangs_with_hda);
    let o = check(&mut pc.0, None, Start::Usual, &mut String::new());
    assert!(o.any() && !o.without_added());
}

/// Every order of ends, seven starts long: nothing alternates for ever, and nobody stays without drivers by one bad start.
#[test]
fn every_order_of_ends() {
    let ends = [End::Good, End::Open, End::Panic];
    let mut seen = 0;
    for n in 0..3usize.pow(7) {
        let order: Vec<End> = (0..7).map(|i| ends[n / 3usize.pow(i) % 3]).collect();
        let mut pc = Watched::new();
        let kinds: Vec<char> = order.iter().map(|e| pc.start(|_| *e)).collect();
        for i in 1..7 {
            if pc.0.files[RECORD].len() != 512 {
                panic!("{order:?}");
            }
            // a start without them all has a bad one right before it, or two with them
            if kinds[i] == 'X' && order[i - 1] == End::Good {
                let bad = (0..i).filter(|j| kinds[*j] != 'X' && order[*j] != End::Good).count();
                assert!(bad >= 2, "{order:?} {kinds:?}");
            }
            // one hang after a good start with all of them: the next one is without
            let fresh = i == 1 || (order[i - 2] == End::Good && kinds[i - 2] == '-' && kinds[i - 1] == '-' && !order[..i - 1].contains(&End::Panic) && order[..i - 1].iter().all(|e| *e == End::Good));
            if fresh && order[i - 1] == End::Open {
                assert_eq!(kinds[i], 'X', "{order:?} {kinds:?}");
            }
        }
        // whatever came before: good starts settle on one kind, after at most one more try
        let after = pc.starts(5, |_| End::Good);
        assert!(["-----", "X----", "p----", "XXXXX", "ppppp", "Xpppp"].contains(&after.as_str()) , "{order:?} {kinds:?} {after}");
        assert_eq!(after == "XXXXX", pc.get().safe() == Safe::Stay);
        // out for good is only what panicked in two starts of which nobody used one
        let panics = (0..7).filter(|i| kinds[*i] != 'X' && order[*i] == End::Panic).count();
        assert!(pc.get().stay_off().is_empty() || panics >= 2, "{order:?} {kinds:?}");
        assert_eq!(after.ends_with('p'), after != "XXXXX" && !pc.get().stay_off().is_empty());
        // and with a hang that has nothing to do with the drivers they settle too
        let mut pc2 = Watched::new();
        for e in &order {
            pc2.start(|_| *e);
        }
        let after = pc2.starts(8, |_| End::Open);
        assert!(after.ends_with("----") || after.ends_with("XXXX") || after.ends_with("pppp"), "{order:?} {after}");
        seen += 1;
    }
    assert_eq!(seen, 2187);
}

#[test]
fn an_older_system_never_closes_a_start_so_none_is_held_against_it() {
    let mut pc = Pc::default();
    assert_eq!(pc.without(9, |_, _| None), "---------");
    assert_eq!(pc.writes, 0);
    // the same record as the first version wrote it: no word about closing
    let old = "panics=0\nout=\nworked=\nseen=\npad=";
    let old = format!("{old}{}\nend\n", ".".repeat(507 - old.len()));
    pc.files.insert(RECORD.into(), old.into());
    assert_eq!(pc.without(4, |_, _| None), "----");
}

#[test]
fn updates_trials_and_test_starts_are_never_bad_ones() {
    for start in [Start::Counted, Start::Test] {
        let mut pc = Watched::new();
        for _ in 0..5 {
            assert_eq!(pc.begin(start).0, '-');
        }
        assert_eq!(pc.starts(3, |_| End::Good), "---", "{start:?}");
    }
    // what somebody has to turn on by hand stays out through an update, and a test start is as the developer wrote it
    let mut pc = Watched::new();
    pc.starts(5, hangs_with_hda);
    assert_eq!((pc.begin(Start::Counted).0, pc.begin(Start::Test).0, pc.begin(Start::Counted).0), ('X', '-', 'X'));
    assert_eq!(pc.start(hangs_with_hda), 'X');
}

/// The write is one sector, but nobody knows every controller: a half of it is a normal start with everything.
#[test]
fn half_a_write_is_a_normal_start() {
    let mut pc = Watched::new();
    let mut texts = vec![pc.0.files[RECORD].clone()];
    for _ in 0..5 {
        pc.start(hangs_with_hda);
        texts.push(pc.0.files[RECORD].clone());
        texts.push(pc.get().closed().text().into());
    }
    let mut torn = 0;
    for (old, new) in texts.iter().flat_map(|a| texts.iter().map(move |b| (a, b))) {
        for cut in 0..512 {
            let mixed: Vec<u8> = [&new[..cut], &old[cut..]].concat();
            // whole up to its sum: only the filling is mixed
            if mixed == *old || Record::parse(&mixed) == Record::parse(new) {
                continue;
            }
            // at most the start of one, which says nothing about closing
            assert!(Record::parse(&mixed).is_none_or(|r| r.safe() == Safe::No && r.is_open()), "{}", String::from_utf8_lossy(&mixed));
            let mut pc = Watched::new();
            pc.0.files.insert(RECORD.into(), mixed);
            assert_eq!(pc.begin(Start::Usual).0, '-');
            assert_eq!(pc.begin(Start::Usual).0, '-');
            torn += 1;
        }
    }
    assert!(torn > 1000, "{torn}");
}

#[test]
fn a_partition_that_takes_no_writes() {
    let mut pc = Watched::new();
    pc.0.read_only = true;
    assert_eq!(pc.starts(5, |_| End::Open), "-----");
    // turned off for good is not a count: it needs no write
    let mut pc = Watched::new();
    pc.starts(5, hangs_with_hda);
    pc.0.read_only = true;
    assert_eq!(pc.starts(3, |_| End::Open), "XXX");
}

#[test]
fn the_words_on_the_screen() {
    let mut pc = Watched::new();
    pc.start(hangs_with_hda);
    let mut say = || check(&mut pc.0, None, Start::Usual, &mut String::new()).on_screen();
    let once = say();
    assert!(once.contains("sound") && once.contains("Wi-Fi") && once.contains("The next restart uses them again"), "{once}");
    let mut pc = Watched::new();
    pc.starts(3, hangs_with_hda);
    let stay = check(&mut pc.0, None, Start::Usual, &mut String::new()).on_screen();
    assert!(stay.contains("anathema-driver use-all") && !stay.contains("http"), "{stay}");
}

/// A start of a PC whose driver `kext` panics as long as it is used. `used`: somebody was at the desktop before that.
fn panics_with(pc: &mut Watched, kext: &str, used: bool) -> bool {
    let (_, args) = pc.begin(Start::Usual);
    let out = args.split([',', ' ', '=']).any(|a| a == kext);
    if out || used {
        pc.close();
    }
    if !out {
        pc.0.panic = Some(panic(pc.0.starts, kext, 1));
    }
    out
}

fn turn_on(pc: &mut Watched) {
    let on = pc.get().all_on().text();
    pc.0.files.insert(RECORD.into(), on.into());
}

#[test]
fn the_second_panic_in_a_row_keeps_the_driver_out_until_somebody_turns_it_on() {
    let mut pc = Watched::new();
    assert_eq!([0; 6].map(|_| panics_with(&mut pc, "hda", false)), [false, false, true, true, true, true]);
    assert_eq!((pc.get().stay_off(), pc.get().more_than_off(), pc.get().safe()), (vec!["sound"], false, Safe::No));
    // turned on, it has two starts again, not one
    turn_on(&mut pc);
    assert!(pc.get().stay_off().is_empty());
    assert_eq!([0; 5].map(|_| panics_with(&mut pc, "hda", false)), [false, false, true, true, true]);
    // or it was repaired: one failed start after that is the first one
    turn_on(&mut pc);
    assert_eq!(pc.starts(3, |_| End::Good), "---");
    assert!(!panics_with(&mut pc, "hda", false));
    assert_eq!(pc.starts(3, |_| End::Good), "---");
}

#[test]
fn a_good_start_or_an_update_between_two_panics_begins_the_count_again() {
    let mut pc = Watched::new();
    for _ in 0..5 {
        assert!(!panics_with(&mut pc, "hda", false));
        assert_eq!(pc.start(|_| End::Good), '-');
    }
    for _ in 0..5 {
        assert!(!panics_with(&mut pc, "hda", false));
        assert_eq!(pc.begin(Start::Counted).0, '-');
    }
    // two drivers, one panic each
    assert!(!panics_with(&mut pc, "hda", false) && !panics_with(&mut pc, "rge", false));
    assert_eq!(pc.start(|_| End::Good), '-');
    assert!(pc.get().stay_off().is_empty());
}

/// Somebody was at the desktop, so these are no failed starts: the older rule alone, one start without it at a time.
#[test]
fn panics_after_somebody_used_the_start_keep_nothing_out() {
    let mut pc = Watched::new();
    assert_eq!([0; 6].map(|_| panics_with(&mut pc, "hda", true)), [false, false, false, true, false, true]);
    assert!(pc.get().stay_off().is_empty());
}

/// Nobody is named. That the graphics are the cause is shown by a start without them that was good.
#[test]
fn a_panic_that_names_nobody_needs_the_start_without_as_a_proof() {
    let mut pc = Watched::new();
    let mut start = || {
        let (_, args) = pc.begin(Start::Usual);
        if has(&args, "nvc=0") { pc.close() } else { pc.0.panic = Some(panic(pc.0.starts, "", 1)) }
        has(&args, "nvc=0")
    };
    assert_eq!([0; 9].map(|_| start()), [false, false, false, true, false, true, true, true, true]);
    assert!(pc.get().stay_off().contains(&METAL_OFF));
    // without them it panics too: nothing stays out
    let mut pc = Watched::new();
    for _ in 0..12 {
        let _ = pc.begin(Start::Usual);
        pc.0.panic = Some(panic(pc.0.starts, "", 1));
        assert!(pc.get().stay_off().is_empty());
    }
}

/// A keyboard, a mouse or a home folder may hang on these: they come back in every second start, as before.
#[test]
fn what_a_pc_may_need_never_stays_out() {
    for kext in ["usb1", "usb2", "sd"] {
        let mut pc = Watched::new();
        assert_eq!([0; 8].map(|_| panics_with(&mut pc, kext, false)), [false, false, false, true, false, true, false, true], "{kext}");
    }
    // not by a record somebody wrote either
    let text = Record::default().closed().text();
    let (what, _) = text.split_once("sum=").unwrap();
    let what = what.replace("off=\n", "off=usb1,hda\n");
    let sum = &anathema_xboot::added::hex(&anathema_xboot::trustlist::sha256(what.as_bytes()))[..16];
    let mut forged = format!("{what}sum={sum}\npad=");
    forged += &".".repeat(512 - 5 - forged.len());
    assert_eq!(Record::parse((forged + "\nend\n").as_bytes()).unwrap().stay_off(), ["sound"]);
}

#[test]
fn a_second_bad_driver_joins_the_first_and_a_hang_is_judged_apart() {
    let mut pc = Watched::new();
    let both = |pc: &mut Watched| {
        let (_, args) = pc.begin(Start::Usual);
        let on = |k: &str| !args.split([',', ' ', '=']).any(|a| a == k);
        match ["hda", "rge"].into_iter().find(|k| on(k)) {
            Some(k) => pc.0.panic = Some(panic(pc.0.starts, k, 1)),
            None => pc.close(),
        }
        (on("hda"), on("rge"))
    };
    let kinds = [0; 6].map(|_| both(&mut pc));
    assert_eq!(kinds, [(true, true), (true, true), (false, true), (false, true), (false, false), (false, false)]);
    // a hang: one start without all, then the others are back and these two are not
    assert_eq!(pc.start(|_| End::Open), 'p');
    assert_eq!(pc.start(|_| End::Good), 'X');
    assert!(pc.get().more_than_off());
    assert_eq!(pc.starts(3, |_| End::Good), "ppp");
    assert_eq!(pc.get().stay_off().len(), 2);
    // an update keeps them out as well, a test start is as the developer wrote it
    assert_eq!((pc.begin(Start::Counted).0, pc.begin(Start::Test).0, pc.begin(Start::Usual).0), ('p', '-', 'p'));
}

/// A partition that is full or takes no writes: nothing is counted. What stays out already needs no write.
#[test]
fn a_driver_stays_out_without_a_write_and_none_is_added() {
    let mut pc = Watched::new();
    pc.0.read_only = true;
    assert_eq!([0; 6].map(|_| panics_with(&mut pc, "hda", false)), [false; 6]);
    let mut pc = Watched::new();
    assert_eq!([0; 3].map(|_| panics_with(&mut pc, "hda", false)), [false, false, true]);
    pc.0.read_only = true;
    for _ in 0..3 {
        let out = check(&mut pc.0, None, Start::Usual, &mut String::new());
        assert!(out.any() && out.on_screen().contains("stay off: sound"));
    }
}

/// The power goes in the middle of the write that keeps the driver out: the old record, the new one, or a usual start.
#[test]
fn half_a_write_of_the_new_lines_is_a_normal_start() {
    let mut pc = Watched::new();
    panics_with(&mut pc, "hda", false);
    let old = pc.0.files[RECORD].clone();
    panics_with(&mut pc, "hda", false);
    let mid = pc.0.files[RECORD].clone();
    panics_with(&mut pc, "hda", false);
    let new = pc.0.files[RECORD].clone();
    for (a, b) in [(&old, &mid), (&mid, &new)] {
        for cut in 0..512 {
            let mixed = [&b[..cut], &a[cut..]].concat();
            let r = Record::parse(&mixed);
            assert!(r.is_none() || r == Record::parse(a) || r == Record::parse(b), "{cut}");
        }
    }
}

#[test]
fn the_screen_says_what_stays_off_and_how_to_turn_it_on() {
    let mut pc = Watched::new();
    panics_with(&mut pc, "hda", false);
    panics_with(&mut pc, "hda", false);
    let last = pc.0.panic.take();
    let mut log = String::new();
    let said = check(&mut pc.0, last.as_deref(), Start::Usual, &mut log).on_screen();
    assert!(said.contains("stopped more than once") && said.contains("stay off: sound.") && said.contains("anathema-driver use-all") && !said.contains("uses them again"), "{said}");
    assert!(log.contains("Out until somebody turns them on: hda") && !log.contains("uses everything again"), "{log}");
    // switched off by hand after that: this start is without all, and only the others come back by themselves
    let said = check(&mut pc.0, None, Start::Usual, &mut String::new()).on_screen();
    let (first, rest) = said.split_once("uses them again.").unwrap();
    assert!(first.contains("Wi-Fi") && !first.contains("sound,") && rest.contains("stay off: sound."), "{said}");
}
