//! Time stamp counters that differ between processors (src/tsc.rs), with threads as processors.
use anathema_xboot::tsc::{answer, offset_of, plan, refine, Cpu, Mailbox, Reading, Sync, LIMIT};
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering::SeqCst};
use std::time::Instant;

fn at(offset: i64) -> Reading {
    Reading { apic: 0, offset, unsure: 100, adjust: None }
}

const LEGION: i64 = 12_194_839_593;

#[test]
fn an_offset_is_the_other_counter_against_the_middle_of_the_exchange() {
    assert_eq!(offset_of(1000, 1100, 1200), (0, 100));
    assert_eq!(offset_of(1000, 1100 + LEGION as u64, 1200), (LEGION, 100));
    // behind the boot processor, and across zero
    assert_eq!(offset_of(5000, 100, 5200), (-5000, 100));
    assert_eq!(offset_of(u64::MAX - 9, 90, 190), (0, 100));
}

#[test]
fn counters_that_agree_are_left_alone() {
    assert_eq!(plan(&[at(0)]), [0]);
    assert_eq!(plan(&[at(0), at(75), at(-60), at(LIMIT)]), [0; 4]);
    // too far apart only if the measurement is taken at its word
    let vague = Reading { unsure: 50_000, ..at(40_000) };
    assert_eq!(plan(&[at(0), vague]), [0, 0]);
}

#[test]
fn the_boot_processor_of_the_legion_moves_forward_and_nobody_else() {
    let m = plan(&[at(0), at(LEGION), at(LEGION + 75), at(LEGION + 25)]);
    assert_eq!(m, [LEGION + 37, 0, 0, 0]);
}

#[test]
fn whoever_is_behind_moves_never_whoever_is_ahead() {
    assert_eq!(plan(&[at(0), at(0), at(-1_000_000)]), [0, 0, 1_000_000]);
    assert_eq!(plan(&[at(0), at(10), at(900_000)]), [900_000, 899_990, 0]);
    assert!(plan(&[at(0), at(i64::MIN + 5)]).iter().all(|d| *d == 0));
}

#[test]
fn a_moved_counter_is_corrected_down_to_the_measuring_error() {
    // a write that loses 720 ticks: the correction asks for them twice, once for the write to come
    let (moved, mut lost) = ([true, false, false], vec![vec![]; 3]);
    assert_eq!(refine(&[at(0), at(700), at(740)], &moved, &mut lost), [1440, 0, 0]);
    assert_eq!(lost[0], [720]);
    assert_eq!(refine(&[at(0), at(50), at(70)], &moved, &mut lost), [0, 0, 0]);
    // one that lost 5000 more, then the usual again: the odd one out doesn't count
    assert_eq!(refine(&[at(0), at(700), at(700)], &moved, &mut vec![vec![710, 720, 5720], vec![], vec![]]), [700 + 720, 0, 0]);
    let moved = [false, true, false];
    assert_eq!(refine(&[at(0), at(-900), at(20)], &moved, &mut vec![vec![]; 3]), [0, 1820, 0]);
}

struct Fake<'a> {
    base: Instant,
    offset: AtomicI64,
    shifts: &'a AtomicU32,
    id: u32,
    slow: i64, // what one write of the counter loses, and every third one twice that
}

impl Cpu for Fake<'_> {
    fn now(&self) -> u64 {
        (1i64 << 40).wrapping_add(self.base.elapsed().as_nanos() as i64).wrapping_add(self.offset.load(SeqCst)) as u64
    }
    fn shift(&self, d: i64) {
        let n = self.shifts.fetch_add(1, SeqCst) as i64;
        self.offset.fetch_add(d - self.slow * (1 + (n % 3 == 0) as i64), SeqCst);
    }
    fn adjust_msr(&self) -> Option<u64> {
        None
    }
    fn apic_id(&self) -> u32 {
        self.id
    }
}

/// Offsets of the processors after a run, the boot processor's first, with the number of writes and the log.
fn simulate(offsets: &[i64], slow: i64) -> (Vec<i64>, u32, String) {
    let (mb, shifts, base) = (Mailbox::new(), AtomicU32::new(0), Instant::now());
    let cpus: Vec<Fake> = offsets
        .iter()
        .enumerate()
        .map(|(i, o)| Fake { base, offset: AtomicI64::new(*o), shifts: &shifts, id: i as u32 * 2, slow })
        .collect();
    let note = std::thread::scope(|s| {
        for c in &cpus[1..] {
            s.spawn(|| answer(&mb, c));
        }
        let mut sync = Sync::new(&mb, &cpus[0], 20_000_000_000);
        assert_eq!(sync.gather(offsets.len() - 1), offsets.len() - 1);
        let note = sync.run(offsets.len() - 1);
        mb.release();
        note
    });
    assert!(mb.empty());
    (cpus.iter().map(|c| c.offset.load(SeqCst)).collect(), shifts.load(SeqCst), note)
}

#[test]
fn threads_with_the_legions_counters_end_up_together() {
    let (after, writes, note) = simulate(&[0, LEGION, LEGION + 25, LEGION + 75], 0);
    println!("{note}");
    assert!(writes >= 1 && note.contains("now together"), "{note}");
    assert_eq!(after[1..], [LEGION, LEGION + 25, LEGION + 75], "only the boot processor may move");
    assert!((after[0] - LEGION).abs() < LIMIT * 4, "{after:?}");
}

#[test]
fn a_slow_write_is_made_up_for() {
    // what KVM showed: each write loses 4,600 ticks, so corrections alone never got closer than that
    for offsets in [[0, LEGION, LEGION], [LEGION, 0, 0], [0, 0, LEGION]] {
        let (after, writes, note) = simulate(&offsets, 1_000_000);
        let spread = after.iter().max().unwrap() - after.iter().min().unwrap();
        assert!(spread < 100_000, "{after:?} after {writes} writes\n{note}");
        assert!(note.contains("now together"), "{note}");
    }
}

#[test]
fn a_counter_that_never_settles_ends_in_time_and_says_so() {
    let (mb, shifts, base) = (Mailbox::new(), AtomicU32::new(0), Instant::now());
    struct Wild<'a>(Fake<'a>);
    impl Cpu for Wild<'_> {
        fn now(&self) -> u64 {
            self.0.now()
        }
        fn shift(&self, d: i64) {
            let n = self.0.shifts.load(SeqCst) as i64;
            self.0.shift(d + (n * n * 7919 % 101) * 1_000_000);
        }
        fn adjust_msr(&self) -> Option<u64> {
            None
        }
        fn apic_id(&self) -> u32 {
            0
        }
    }
    let cpu = |o| Wild(Fake { base, offset: AtomicI64::new(o), shifts: &shifts, id: 0, slow: 0 });
    let (boot, other) = (cpu(LEGION), cpu(0));
    let note = std::thread::scope(|s| {
        s.spawn(|| answer(&mb, &other));
        let mut sync = Sync::new(&mb, &boot, 1_000_000_000);
        sync.gather(1);
        let note = sync.run(1);
        mb.release();
        note
    });
    assert!(note.contains("STILL DIFFERENT") || note.contains("now together"), "{note}");
    assert!(base.elapsed().as_secs() < 10);
}

#[test]
fn threads_that_agree_get_no_write() {
    let (after, writes, note) = simulate(&[0, 20, -30], 0);
    assert_eq!((after, writes), (vec![0, 20, -30], 0), "{note}");
    assert!(note.contains("left alone"), "{note}");
}

#[test]
fn a_processor_that_never_answers_ends_the_run_without_a_write() {
    let (mb, shifts, base) = (Mailbox::new(), AtomicU32::new(0), Instant::now());
    let boot = Fake { base, offset: AtomicI64::new(0), shifts: &shifts, id: 0, slow: 0 };
    let mut sync = Sync::new(&mb, &boot, 1_000_000);
    assert_eq!(sync.gather(3), 0);
    let note = sync.run(3);
    assert!(note.contains("stopped answering"), "{note}");
    assert_eq!(shifts.load(SeqCst), 0);
}

/// The hooks in place and their jumps, on two processors' worth of threads: what cannot run here is only the write.
#[cfg(target_arch = "x86_64")]
#[test]
fn the_kernel_hooks_call_and_resume_both_functions() {
    use anathema_xboot::tsc_kernel::build;
    // push rbp; mov rbp, rsp; push rbx; push rax ...
    let start = [0x55u8, 0x48, 0x89, 0xe5, 0x53, 0x50, 0x89, 0xfb, 0, 0, 0, 0, 0, 0, 0, 0];
    let (code, sites) = build(0x600_1000, [(0x40_e8f0, &start), (0x3e_5ac0, &start)], 1000).unwrap();
    let target = |from: u64, b: &[u8]| (from as i64 + 5 + i32::from_le_bytes(b[1..5].try_into().unwrap()) as i64) as u64;
    assert_eq!((sites[0][0], target(0x40_e8f0, &sites[0])), (0xe9, 0x600_1000));
    let new = target(0x3e_5ac0, &sites[1]) - 0x600_1000;
    assert!(new > 0 && (new as usize) < code.len());
    // both moved starts are the original five bytes and a jump back behind them
    let (a, b) = (code.len() - 20, code.len() - 10);
    for (at, back) in [(a, 0x40_e8f5), (b, 0x3e_5ac5)] {
        assert_eq!(code[at..at + 5], start[..5]);
        assert_eq!((code[at + 5], target(0x600_1000 + at as u64 + 5, &code[at + 5..])), (0xe9, back));
    }
    // the call and the last jump of the code go there
    for (op, to) in [(0xe8u8, a), (0xe9, b)] {
        let hit = (0..a - 5).any(|i| code[i] == op && target(0x600_1000 + i as u64, &code[i..]) == 0x600_1000 + to as u64);
        assert!(hit, "{op:x}");
    }
    assert!(build(0x600_1000, [(0x40_e8f0, &[0x0f; 16]), (0x3e_5ac0, &start)], 1000).is_none());
}
