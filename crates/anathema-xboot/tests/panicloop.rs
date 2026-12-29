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
        let out = check(self, last.as_deref(), true, &mut log);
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
    assert_eq!(args, "-v keepsyms=1 debug=0x14e nvc_accel=2 kernel_stack_pages=8 nvc=0 anfb=0 anx_off=radeon,hsw");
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
        assert!(!check(&mut pc, Some(&text), true, &mut log).any());
    }
    assert!(pc.record().starts_with("panics=1\n"));
    // and a start without the driver stays one
    check(&mut pc, Some(&panic(2, "nvclean", 1)), true, &mut log);
    for _ in 0..3 {
        assert!(check(&mut pc, Some(&panic(3, "nvclean", 1)), true, &mut log).any());
    }
}

#[test]
fn updates_and_test_collections_have_their_own_way_back() {
    let mut pc = Pc::default();
    let mut log = String::new();
    for n in 0..9 {
        assert!(!check(&mut pc, Some(&panic(n, "nvclean", 1)), false, &mut log).any());
    }
    assert_eq!(pc.writes, 0);
    // a count from before the update is no part of a later loop
    check(&mut pc, Some(&panic(10, "nvclean", 1)), true, &mut log);
    check(&mut pc, Some(&panic(11, "nvclean", 1)), true, &mut log);
    check(&mut pc, None, false, &mut log);
    assert!(!check(&mut pc, Some(&panic(12, "nvclean", 1)), true, &mut log).any());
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
        check(&mut pc, Some(&panic(n, "msk", 1)), true, &mut log);
    }
    let out = check(&mut pc, Some(&panic(3, "msk", 1)), true, &mut log);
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

/// The names are the ones the drivers ask for, and no security or platform driver is among them.
#[test]
fn the_pinned_drivers_know_these_switches() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/m27/kext");
    let mut text = String::new();
    for dir in std::fs::read_dir(&root).expect("Run: git submodule update --init").flatten() {
        for sub in ["", "src", "src/kext"] {
            for f in std::fs::read_dir(dir.path().join(sub)).into_iter().flatten().flatten() {
                if f.path().extension().is_some_and(|e| e == "cpp") {
                    text += &std::fs::read_to_string(f.path()).unwrap_or_default();
                }
            }
        }
    }
    for (name, _, _) in DRIVERS {
        let asks = match OWN_SWITCH.iter().find(|o| o.0 == name) {
            Some((_, switch)) => format!("boot_arg(\"{}\"", switch.trim_end_matches('=')),
            None => format!("anxOff(\"{name}\")"),
        };
        assert!(text.contains(&asks) || text.contains(&asks.replace("boot_arg(", "boot_argn(")), "{name}: no driver asks {asks}");
        assert!(!["amfi", "sandbox", "platform", "acpiplatform", "vmd", "pvscsi", "raid", "driveguard"].contains(&name));
    }
}
