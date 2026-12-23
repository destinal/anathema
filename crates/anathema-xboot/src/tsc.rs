//! Time stamp counters that differ between processors, and bringing them together before the kernel runs.
//!
//! xnu takes the counter of whichever processor it is on as the time. It compares each processor's counter with the
//! boot processor's when it starts it, but only prints "Unsynchronized TSC" and goes on. A Lenovo Legion Pro 7
//! 16AFR10H (AMD, 2025) leaves its firmware with the boot processor 12,194,839,593 ticks (about 5 s) behind all the
//! others; the first thread that changes processor then panics with "Non-monotonic time". INIT, which the kernel starts
//! the others with, leaves the counter alone (AMD APM volume 2, table 14-1; the same in Intel's SDM), so what the
//! loader sets here is what the kernel sees.
//!
//! Counters that agree are never written.

use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::*};

/// Counters this close are left alone. xnu reports a difference only from 0xfff ticks on (TSC_sync_margin,
/// osfmk/i386/mp.c), but it panicked in QEMU with one of 4,600 ticks: a thread needs less than a microsecond from one
/// processor to the next. Processors in step differ by far less than this, and the measuring error comes on top.
pub const LIMIT: i64 = 500;
/// The boot processor and this many others.
pub const MAX_OTHERS: usize = 511;
/// Exchanges per processor; the quickest one counts. More, up to MANY, while that one is still slower than SLOW: the
/// host of a VM may have stopped one of the two for a while.
const ROUNDS: u32 = 64;
const MANY: u32 = 4096;
const SLOW: i64 = 1000;
/// How often the moved counters are measured again and corrected.
const REFINE: u32 = 200;
/// All of that takes no longer than this many times `patience`.
const BUDGET: u64 = 5;

/// The processor this runs on. Host tests put a simulated counter behind it.
pub trait Cpu {
    fn now(&self) -> u64;
    /// Adds `delta` to this processor's counter.
    fn shift(&self, delta: i64);
    /// IA32_TSC_ADJUST, where the processor has it.
    fn adjust_msr(&self) -> Option<u64>;
    fn apic_id(&self) -> u32;
}

/// What the boot processor and the others share. Only the processor named in `request` answers.
pub struct Mailbox {
    arrived: AtomicU32,
    left: AtomicU32,
    quit: AtomicBool,
    request: AtomicU64, // a count above, whom it is for in the low 16 bits
    done: AtomicU64,
    delta: AtomicI64, // 0: read the counter, otherwise shift it by this
    counter: AtomicU64,
    msr: AtomicU64,
    has_msr: AtomicBool,
    apic: AtomicU32,
}

impl Mailbox {
    pub const fn new() -> Self {
        Self {
            arrived: AtomicU32::new(0),
            left: AtomicU32::new(0),
            quit: AtomicBool::new(false),
            request: AtomicU64::new(0),
            done: AtomicU64::new(0),
            delta: AtomicI64::new(0),
            counter: AtomicU64::new(0),
            msr: AtomicU64::new(0),
            has_msr: AtomicBool::new(false),
            apic: AtomicU32::new(0),
        }
    }

    /// Lets the other processors go. Whoever has not arrived yet leaves at once when it does.
    pub fn release(&self) {
        self.quit.store(true, SeqCst);
    }

    /// True once every processor that arrived is out again.
    pub fn empty(&self) -> bool {
        self.left.load(SeqCst) == self.arrived.load(SeqCst)
    }
}

/// Every processor but the boot processor runs this until `release`. No allocation, no firmware calls.
pub fn answer(mb: &Mailbox, cpu: &impl Cpu) {
    let me = mb.arrived.fetch_add(1, SeqCst) + 1;
    let mut last = 0;
    while !mb.quit.load(Acquire) {
        let r = mb.request.load(Acquire);
        if r == last || r & 0xffff != me as u64 {
            core::hint::spin_loop();
            continue;
        }
        last = r;
        match mb.delta.load(Relaxed) {
            0 => mb.counter.store(cpu.now(), Relaxed),
            d => cpu.shift(d),
        }
        if mb.apic.load(Relaxed) == u32::MAX {
            let msr = cpu.adjust_msr();
            mb.msr.store(msr.unwrap_or(0), Relaxed);
            mb.has_msr.store(msr.is_some(), Relaxed);
            mb.apic.store(cpu.apic_id(), Relaxed);
        }
        mb.done.store(r, Release);
    }
    mb.left.fetch_add(1, SeqCst);
}

/// One processor's counter against the boot processor's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub apic: u32,
    /// This counter minus the boot processor's.
    pub offset: i64,
    /// The offset may be wrong by this much: half the time of the quickest exchange.
    pub unsure: i64,
    pub adjust: Option<u64>,
}

/// One exchange: the boot processor's counter before and after, the other's in between.
pub fn offset_of(before: u64, other: u64, after: u64) -> (i64, i64) {
    let half = after.wrapping_sub(before) / 2;
    (other.wrapping_sub(before.wrapping_add(half)) as i64, half.min(i64::MAX as u64) as i64)
}

/// How far each counter has to move, 0 for none. Only a counter that is certainly more than LIMIT behind the furthest
/// one moves, and only forward: firmware timers that run on the counter must not see it go back.
pub fn plan(cpus: &[Reading]) -> Vec<i64> {
    let none = alloc::vec![0; cpus.len()];
    let Some(top) = cpus.iter().max_by_key(|c| c.offset) else { return none };
    // counters 2^62 apart (one of them "negative") are not something to add up; leave them
    if cpus.iter().any(|c| c.offset.unsigned_abs() > 1 << 62) {
        return none;
    }
    let behind = |c: &Reading| top.offset - c.offset > LIMIT + c.unsure.saturating_add(top.unsure);
    let good = || cpus.iter().filter(|c| !behind(c)).map(|c| c.offset);
    let (Some(low), Some(high)) = (good().min(), good().max()) else { return none };
    let aim = low + (high - low) / 2;
    cpus.iter().map(|c| if behind(c) { aim - c.offset } else { 0 }).collect()
}

/// Corrections for the counters that moved, against those that did not. Reading a counter and writing it back takes time
/// that is then missing, and the correction would lose the same again: `lost` keeps what each write of a processor lost,
/// and the middle one is added on. In a VM on a busy host it is thousands of ticks and varies, hence the middle and the
/// many tries. A difference within the measuring error is left.
pub fn refine(cpus: &[Reading], moved: &[bool], lost: &mut [Vec<i64>]) -> Vec<i64> {
    let still = || cpus.iter().zip(moved).filter(|(_, m)| !**m).map(|(c, _)| c.offset);
    let (Some(low), Some(high)) = (still().min(), still().max()) else { return alloc::vec![0; cpus.len()] };
    let aim = low + (high - low) / 2;
    // the boot processor is what the others are measured against, so its own error is theirs
    let sure = cpus.iter().zip(moved).filter(|(_, m)| !**m).map(|(c, _)| c.unsure).min().unwrap_or(0);
    cpus.iter()
        .zip(moved)
        .zip(lost)
        .map(|((c, m), lost)| {
            let missing = aim - c.offset;
            if !*m || missing.abs() <= c.unsure.max(sure) {
                return 0;
            }
            let middle = |l: &Vec<i64>| l.get(l.len().saturating_sub(1) / 2).copied().unwrap_or(0);
            let this = middle(lost) + missing;
            lost.insert(lost.partition_point(|l| *l < this), this);
            // 0 would mean "nothing to do", but a write that moves by 0 still loses its share
            match missing + middle(lost) {
                0 => 1,
                d => d,
            }
        })
        .collect()
}

/// The boot processor's side.
pub struct Sync<'a, C: Cpu> {
    pub mb: &'a Mailbox,
    pub cpu: &'a C,
    /// Ticks to wait for one answer before giving up.
    pub patience: u64,
    seq: u64,
}

impl<'a, C: Cpu> Sync<'a, C> {
    pub fn new(mb: &'a Mailbox, cpu: &'a C, patience: u64) -> Self {
        Self { mb, cpu, patience, seq: 0 }
    }

    /// Waits until `want` others are there or patience runs out; returns how many came.
    pub fn gather(&self, want: usize) -> usize {
        let t0 = self.cpu.now();
        loop {
            let n = self.mb.arrived.load(SeqCst) as usize;
            if n >= want || self.cpu.now().wrapping_sub(t0) > self.patience {
                return n.min(MAX_OTHERS);
            }
            core::hint::spin_loop();
        }
    }

    fn ask(&mut self, who: usize, delta: i64) -> Option<(u64, u64)> {
        self.seq += 1;
        let r = self.seq << 16 | who as u64;
        self.mb.delta.store(delta, Relaxed);
        let before = self.cpu.now();
        self.mb.request.store(r, Release);
        while self.mb.done.load(Acquire) != r {
            if self.cpu.now().wrapping_sub(before) > self.patience {
                return None;
            }
        }
        Some((before, self.cpu.now()))
    }

    fn measure(&mut self, who: usize) -> Option<Reading> {
        self.mb.apic.store(u32::MAX, Relaxed);
        self.ask(who, 0)?;
        let (apic, msr) = (self.mb.apic.load(Relaxed), self.mb.msr.load(Relaxed));
        let adjust = self.mb.has_msr.load(Relaxed).then_some(msr);
        let mut best = (0, i64::MAX);
        for n in 0..MANY {
            if n >= ROUNDS && best.1 <= SLOW {
                break;
            }
            let (before, after) = self.ask(who, 0)?;
            let got = offset_of(before, self.mb.counter.load(Relaxed), after);
            if got.1 < best.1 {
                best = got;
            }
        }
        Some(Reading { apic, offset: best.0, unsure: best.1, adjust })
    }

    fn measure_all(&mut self, others: usize) -> Option<Vec<Reading>> {
        let mut v = Vec::with_capacity(others + 1);
        v.push(Reading { apic: self.cpu.apic_id(), offset: 0, unsure: 0, adjust: self.cpu.adjust_msr() });
        for who in 1..=others {
            v.push(self.measure(who)?);
        }
        Some(v)
    }

    fn shift(&mut self, moves: &[i64]) -> Option<()> {
        for (who, &d) in moves.iter().enumerate() {
            match (who, d) {
                (_, 0) => {}
                (0, d) => self.cpu.shift(d),
                (who, d) => {
                    self.ask(who, d)?;
                }
            }
        }
        Some(())
    }

    /// Measures all counters and brings them together if they differ. Returns lines for boot.log.
    pub fn run(&mut self, others: usize) -> alloc::string::String {
        let mut note = alloc::string::String::new();
        let Some(first) = self.measure_all(others) else {
            return alloc::string::String::from("tsc: a processor stopped answering, counters not compared\n");
        };
        let mut moves = plan(&first);
        let moved: Vec<bool> = moves.iter().map(|d| *d != 0).collect();
        let _ = writeln!(note, "tsc: {}", summary(&first));
        if !moved.contains(&true) {
            note.push_str("tsc: they agree, left alone\n");
            return note;
        }
        for (c, d) in first.iter().zip(&moves) {
            let _ = write!(note, "tsc: apic id {:#x} is {:+} from the boot processor (+-{})", c.apic, c.offset, c.unsure);
            if let Some(a) = c.adjust {
                let _ = write!(note, ", TSC_ADJUST {:#x}", a);
            }
            let _ = if *d == 0 { writeln!(note) } else { writeln!(note, ", moved by {:+}", d) };
        }
        let mut lost = alloc::vec![Vec::new(); first.len()];
        let mut last = first;
        let mut used = 0;
        for _ in 0..REFINE {
            let shifted = self.shift(&moves);
            let t0 = self.cpu.now(); // after the shift, which may have moved this very counter
            let Some(now) = shifted.and_then(|_| self.measure_all(others)) else {
                note.push_str("tsc: a processor stopped answering while the counters were being set\n");
                return note;
            };
            last = now;
            moves = refine(&last, &moved, &mut lost);
            used += self.cpu.now().wrapping_sub(t0);
            if moves.iter().all(|d| *d == 0) || used > BUDGET * self.patience {
                break;
            }
        }
        let bad = plan(&last).iter().any(|d| *d != 0);
        let _ = writeln!(note, "tsc: {}: {}", if bad { "STILL DIFFERENT" } else { "now together" }, summary(&last));
        note
    }
}

fn summary(cpus: &[Reading]) -> alloc::string::String {
    let (low, high) = cpus.iter().fold((0, 0), |(l, h), c| (c.offset.min(l), c.offset.max(h)));
    let unsure = cpus.iter().map(|c| c.unsure).max().unwrap_or(0);
    let adjusted = cpus.iter().filter(|c| c.adjust.is_some_and(|a| a != 0)).count();
    let msr = if cpus.iter().all(|c| c.adjust.is_none()) {
        alloc::string::String::from("no TSC_ADJUST")
    } else {
        alloc::format!("TSC_ADJUST not 0 on {}", adjusted)
    };
    alloc::format!("{} processors, counters {:+} to {:+} ticks from the boot processor's (+-{}), {}", cpus.len(), low, high, unsure, msr)
}
