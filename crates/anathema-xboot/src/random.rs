//! Random bytes for the kernel's random-seed (its generator starts from them) and for a machine UUID the board doesn't
//! give. Processors before Intel's 3rd generation have no RDRAND, and running it there stops the PC, so it is one source
//! of several: the processor, else the firmware, else the timing of the processor together with a seed kept in NVRAM.

use sha2::{Digest, Sha256};

/// What the bytes rest on, for the boot log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// RDRAND
    Processor,
    /// EFI_RNG_PROTOCOL, with the timing: nobody can say how good a firmware's numbers are
    Firmware,
    /// how long the same work takes, and the seed kept at an earlier start
    TimingAndSaved,
    /// timing alone: the first start, or NVRAM keeps nothing
    Timing,
}

pub struct Random<const N: usize> {
    pub bytes: [u8; N],
    pub source: Source,
    /// Without a real generator: the seed to keep for the next start, BEFORE `bytes` are used, so that no start begins
    /// with what an earlier one had.
    pub keep: Option<[u8; 32]>,
}

/// Does CPUID leaf 1 ECX name RDRAND?
pub fn has_rdrand(leaf1_ecx: u32) -> bool {
    leaf1_ecx & 1 << 30 != 0
}

/// Bytes of a generator that hangs say the same word over and over (RDRAND of Ryzen 3000 before its firmware update and
/// of older AMD processors after a sleep gives all ones and reports success), and some firmware says yes and writes
/// nothing: both count as no generator.
fn alive(b: &[u8; 64]) -> bool {
    b.chunks(8).any(|w| w != &b[..8])
}

const SAMPLES: usize = 8192;

/// `processor` and `firmware` give None when they aren't there or fail; `clock` is the time stamp counter; `machine` is
/// anything that differs between PCs and starts, it counts for nothing by itself.
pub fn gather<const N: usize>(
    processor: impl FnOnce() -> Option<[u8; 64]>,
    firmware: impl FnOnce() -> Option<[u8; 64]>,
    saved: impl FnOnce() -> Option<[u8; 32]>,
    mut clock: impl FnMut() -> u64,
    machine: &[u8],
) -> Random<N> {
    let mut pool = Sha256::new();
    pool.update(clock().to_le_bytes());
    pool.update((machine.len() as u64).to_le_bytes());
    pool.update(machine);
    let source = if let Some(b) = processor().filter(alive) {
        pool.update(b);
        Source::Processor
    } else {
        timing(&mut pool, &mut clock);
        if let Some(b) = firmware().filter(alive) {
            pool.update(b);
            Source::Firmware
        } else if let Some(s) = saved() {
            pool.update(s);
            Source::TimingAndSaved
        } else {
            Source::Timing
        }
    };
    let key: [u8; 32] = pool.finalize().into();
    // one key, separate outputs: what is kept says nothing about what is used, and the other way round
    let derive = |use_: u8, n: u64| -> [u8; 32] { Sha256::new().chain_update([use_]).chain_update(key).chain_update(n.to_le_bytes()).finalize().into() };
    let mut bytes = [0u8; N];
    for (n, part) in bytes.chunks_mut(32).enumerate() {
        part.copy_from_slice(&derive(1, n as u64)[..part.len()]);
    }
    let keep = matches!(source, Source::Timing | Source::TimingAndSaved).then(|| derive(2, 0));
    Random { bytes, source, keep }
}

/// The time of a short walk through memory varies with caches, refresh and the clocks of the bus. Each step depends on
/// the times before it.
fn timing(pool: &mut Sha256, clock: &mut impl FnMut() -> u64) {
    let mut memory = [0u8; 4096];
    let (mut last, mut at) = (clock(), 0usize);
    for _ in 0..SAMPLES {
        for _ in 0..32 {
            at = (at * 5 + memory[at] as usize + 67) % memory.len();
            memory[at] = core::hint::black_box(memory[at].wrapping_add(last as u8 | 1));
        }
        let now = clock();
        pool.update(now.wrapping_sub(last).to_le_bytes());
        last = now;
    }
    pool.update(memory);
}
