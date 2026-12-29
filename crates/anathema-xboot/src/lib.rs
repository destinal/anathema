#![cfg_attr(target_os = "uefi", no_std)]

extern crate alloc;

pub mod acpi;
pub mod added;
pub mod boot_data;
pub mod builtin;
pub mod clock;
#[cfg(target_arch = "x86_64")]
pub mod commpage;
pub mod dt;
pub mod early;
pub mod fwcfg;
pub mod fwvars;
pub mod hwdump;
pub mod irq;
pub mod macho;
pub mod macid;
pub mod panicloop;
pub mod patches;
pub mod platform_uuid;
pub mod pci64;
pub mod random;
pub mod rebar;
pub mod report;
pub mod s3;
pub mod screens;
pub mod ssealign;
pub mod stops;
pub mod tco;
pub mod trustlist;
pub mod tsc;
pub mod twin;
pub mod update;
pub mod usbmap;
pub mod xhci;
pub mod zerodiv;

/// A one-shot switch file (`\anathema\xpoweroff`): true only if it was there and is really gone after the delete,
/// so a file the loader cannot delete (read-only or broken FAT) never makes it act on every start. `exists` gives None
/// when it cannot tell.
pub fn consume_once<T>(fs: &mut T, exists: impl Fn(&mut T) -> Option<bool>, remove: impl FnOnce(&mut T)) -> bool {
    exists(fs) == Some(true) && {
        remove(fs);
        exists(fs) == Some(false)
    }
}

/// The features listed in `\anathema\xcpu.txt` (what the system's programs were recompiled to use) that a processor
/// with this CPUID leaf 1 ECX lacks. A name the loader does not know counts as missing.
pub fn missing_cpu_features(needed: &str, leaf1_ecx: u32) -> alloc::vec::Vec<&str> {
    needed
        .split_whitespace()
        .filter(|f| {
            let bit = match *f {
                "fma" => 12,
                "avx" => 28,
                _ => return true,
            };
            leaf1_ecx >> bit & 1 == 0
        })
        .collect()
}

/// 64 bits from the uneven times between 512 readings of `clock`, for a processor without rdrand. Weaker than a random
/// generator, far better than the clock alone: every reading goes through the whole word (splitmix64's steps).
pub fn jitter64(mut clock: impl FnMut() -> u64) -> u64 {
    let mut x = 0u64;
    for _ in 0..512 {
        x = (x ^ clock()).wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
    }
    x
}

#[cfg(test)]
mod cpu_tests {
    use super::{jitter64, missing_cpu_features};

    #[test]
    fn one_tick_of_jitter_changes_the_whole_word() {
        let run = |late: u64| {
            let mut n = 0;
            jitter64(|| { n += 1; n * 1000 + (n == late) as u64 })
        };
        let base = run(0);
        assert_eq!(base, run(0));
        for late in [1, 100, 512] {
            let differ = (base ^ run(late)).count_ones();
            assert!((12..=52).contains(&differ), "tick {late}: {differ} bits");
        }
    }

    #[test]
    fn fma_and_avx_against_cpuid() {
        let both = 1 << 12 | 1 << 28;
        assert!(missing_cpu_features("fma avx\n", both).is_empty());
        assert!(missing_cpu_features("", 0).is_empty());
        assert_eq!(missing_cpu_features("fma avx", 1 << 28), ["fma"]);
        assert_eq!(missing_cpu_features("fma avx", 0), ["fma", "avx"]);
        assert_eq!(missing_cpu_features("sha9", both), ["sha9"]);
    }
}
