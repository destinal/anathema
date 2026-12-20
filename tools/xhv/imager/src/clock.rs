// SPDX-License-Identifier: MIT
//! `clock 1` in an inventory manifest: how fast the processor really runs as the firmware left it, and after asking
//! for the ratios the chip itself reports (Intel only). Linux must not have set anything before: the imager is built
//! with `cpufreq.off=1` for this. The only write is IA32_PERF_CTL's ratio field, never above the chip's own limits,
//! and the old value is put back. Voltage, turbo switches, power and heat limits stay untouched.

use std::fs;
use std::os::raw::{c_int, c_ulong};
use std::os::unix::fs::FileExt;
use std::time::Instant;

extern "C" {
    fn sched_setaffinity(pid: c_int, size: usize, mask: *const c_ulong) -> c_int;
}

const PERF_CTL: u64 = 0x199;

fn rd(cpu: usize, r: u64) -> Option<u64> {
    let mut b = [0u8; 8];
    fs::File::open(format!("/dev/cpu/{cpu}/msr")).ok()?.read_exact_at(&mut b, r).ok()?;
    Some(u64::from_le_bytes(b))
}

fn wr(cpu: usize, r: u64, v: u64) -> Result<(), String> {
    let f = fs::OpenOptions::new().write(true).open(format!("/dev/cpu/{cpu}/msr")).map_err(|e| e.to_string())?;
    f.write_all_at(&v.to_le_bytes(), r).map_err(|e| e.to_string())
}

fn pin(cpu: usize) {
    let mut m = [0 as c_ulong; 16];
    m[cpu / 64] = 1 << (cpu % 64);
    unsafe { sched_setaffinity(0, 128, m.as_ptr()) };
}

/// MHz by a chain of dependent multiplications (3 cycles each on Intel since Nehalem, checked against the cycle counter),
/// and by the subtract-and-branch loop that the macOS job uses, which shares its unit with the other hyperthread.
fn speed(chain: bool, secs: f64) -> f64 {
    let (t0, mut x, mut c) = (Instant::now(), 3u64, 0u64);
    loop {
        if chain {
            for _ in 0..100_000 {
                unsafe { std::arch::asm!(".rept 64", "imul {0}, {0}", ".endr", inout(reg) x) };
            }
            c += 100_000 * 64 * 3;
        } else {
            let n = 20_000_000u64;
            unsafe { std::arch::asm!("2:", "sub {0}, 1", "jnz 2b", inout(reg) n => _) };
            c += n;
        }
        let t = t0.elapsed().as_secs_f64();
        if t >= secs {
            std::hint::black_box(x);
            return c as f64 / t / 1e6;
        }
    }
}

/// Both loops on the given processors at once: MHz, the ratio in force meanwhile, and the clock by APERF/MPERF.
fn run(cpus: &[usize], base: f64) -> String {
    let mut o = String::new();
    for chain in [true, false] {
        let h: Vec<_> = cpus.iter().map(|&c| std::thread::spawn(move || {
            pin(c);
            let (a0, m0) = (rd(c, 0xE8), rd(c, 0xE7));
            let s = speed(chain, 3.0);
            let (a1, m1, st) = (rd(c, 0xE8), rd(c, 0xE7), rd(c, 0x198));
            let r = match (a0, m0, a1, m1) {
                (Some(a0), Some(m0), Some(a1), Some(m1)) if m1 > m0 => (a1.wrapping_sub(a0)) as f64 / (m1 - m0) as f64,
                _ => 0.0,
            };
            (s, r, st.unwrap_or(0))
        })).collect();
        let v: Vec<_> = h.into_iter().map(|h| h.join().unwrap_or((0.0, 0.0, 0))).collect();
        let j = |f: &dyn Fn(&(f64, f64, u64)) -> String| v.iter().map(f).collect::<Vec<_>>().join(" ");
        o += &format!("  {} MHz {}; aperf/mperf MHz {}; ratio {}; celsius below limit {}\n", if chain { "multiply" } else { "subtract" },
            j(&|x| format!("{:.0}", x.0)), j(&|x| format!("{:.0}", x.1 * base)), j(&|x| format!("{}", x.2 >> 8 & 0xff)),
            cpus.iter().map(|&c| rd(c, 0x19C).map_or("?".into(), |v| (v >> 16 & 0x7f).to_string())).collect::<Vec<_>>().join(" "));
    }
    o
}

fn regs(n: usize) -> String {
    let mut o = String::new();
    for (r, what) in [(0xCEu64, "platform info (bits 15:8 base ratio, 47:40 lowest)"), (0x194, "flex ratio / overclocking"), (0x1AD, "turbo ratio limits, 1 core first"),
        (0x1A0, "misc enable (16 SpeedStep, 38 turbo off, 3 and 1 thermal)"), (0x198, "ratio in force (15:8)"), (PERF_CTL, "ratio requested (15:8), 32 turbo off"),
        (0x1FC, "power control (0 PROCHOT both ways)"), (0x19C, "core heat status (0 hot, 2 PROCHOT, 4 critical, 10 power limit)"), (0x1B1, "package heat status"),
        (0x1A2, "heat limit (23:16)"), (0x606, "power unit"), (0x610, "package power limits"), (0x601, "current limit"), (0x690, "why the cores are held back"), (0x1B0, "energy bias")] {
        o += &format!("  {r:#05x} {:>18}  {what}\n", rd(0, r).map_or("unreadable".into(), |v| format!("{v:#x}")));
    }
    for (r, what) in [(0x198u64, "in force"), (PERF_CTL, "requested")] {
        o += &format!("  {what} per processor: {}\n", (0..n).map(|c| rd(c, r).map_or("?".into(), |v| format!("{:#x}", v))).collect::<Vec<_>>().join(" "));
    }
    o
}

pub fn report() -> String {
    let info = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let n = info.lines().filter(|l| l.starts_with("processor")).count();
    let mut o = format!("{}\nprocessors {n}; cpufreq driver: {}\n", info.lines().find(|l| l.starts_with("model name")).unwrap_or(""),
        fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_driver").unwrap_or("none (Linux sets no clock)\n".into()).trim());
    if !info.contains("GenuineIntel") {
        return o + "not an Intel processor: nothing read or changed\n";
    }
    let all: Vec<usize> = (0..n).collect();
    let base = rd(0, 0xCE).map_or(0.0, |v| (v >> 8 & 0xff) as f64 * 100.0);
    o += &format!("\nas the firmware left it, idle\n{}", regs(n));
    o += &format!("one processor busy\n{}all busy\n{}registers right after that\n{}", run(&[0], base), run(&all, base), regs(n));
    let (Some(info), old) = (rd(0, 0xCE), all.iter().map(|&c| rd(c, PERF_CTL)).collect::<Vec<_>>()) else { return o + "no platform info: nothing requested\n" };
    let (nominal, turbo) = (info >> 8 & 0xff, rd(0, 0x1AD).unwrap_or(0) & 0xff);
    for (name, ratio) in [("base ratio", nominal), ("one-core turbo ratio", turbo)] {
        if ratio < 8 || ratio > nominal.max(turbo) || old.iter().any(|v| v.is_none()) {
            o += &format!("\n{name} {ratio}: not requested\n");
            continue;
        }
        if rd(0, 0x19C).map_or(true, |v| (v >> 16 & 0x7f) < 12) {
            o += "\ntoo warm: stopped\n";
            break;
        }
        let e: Vec<String> = all.iter().filter_map(|&c| wr(c, PERF_CTL, old[c].unwrap() & !0xffff | ratio << 8).err()).collect();
        o += &format!("\nafter requesting the {name}, {ratio} {}\none processor busy\n{}all busy\n{}registers right after that\n{}",
            e.first().map_or(String::new(), |e| format!("(FAILED: {e})")), run(&[0], base), run(&all, base), regs(n));
    }
    for &c in &all {
        if let Some(v) = old[c] {
            let _ = wr(c, PERF_CTL, v);
        }
    }
    o + &format!("\nput back\n  requested per processor: {}\n", all.iter().map(|&c| rd(c, PERF_CTL).map_or("?".into(), |v| format!("{v:#x}"))).collect::<Vec<_>>().join(" "))
}
