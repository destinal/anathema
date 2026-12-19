// SPDX-License-Identifier: MIT
//! `mode stress`: a thermal test of the lab PC. Never opens a disk. Steps: idle, CPU load on every thread (AVX2 FMA
//! mixed with integer hashing, the kind of work Cranelift and LZVN compression do), CPU plus memory traffic, then a
//! cool-down with no load. Every 2 s one sample (per-core and package temperature, thermal zones, CPU frequency,
//! throttle counters, fans, load) goes to the console (screen, serial, the lab's FTDI cable) and live to the lab
//! server (POST /live). The load stops at once when any core reaches its critical temperature minus the margin, or
//! when the thermal throttle counters climb fast; the cool-down is reported either way.

use std::fmt::Write as _;
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::net::post;
use crate::say;

pub struct Plan {
    pub idle: u64,
    pub cpu: u64,
    pub mem: u64,
    pub cool: u64,
    pub margin: i64,
    /// netlab only: run the load even with no core temperature to watch (QEMU has none)
    pub no_sensor_ok: bool,
}

const SAMPLE: Duration = Duration::from_secs(2);
/// stop when the core + package throttle counters rise by this much within the last 10 s
const THROTTLE_BURST: u64 = 10;

fn rd(p: &str) -> String {
    fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn num(p: &str) -> Option<i64> {
    rd(p).parse().ok()
}

fn dir(p: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort_by(|a, b| natural(a).cmp(&natural(b)));
    v
}

fn natural(s: &str) -> (String, u64) {
    let d: String = s.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect();
    (s[..s.len() - d.len()].to_string(), d.parse().unwrap_or(0))
}

#[derive(Clone, Default)]
struct Sample {
    t: f64,
    phase: &'static str,
    /// (label, °C) from coretemp: "Package id 0", "Core 0", ...
    cores: Vec<(String, f64)>,
    zones: Vec<(String, f64)>,
    other: Vec<(String, f64)>,
    fans: Vec<(String, i64)>,
    mhz: (u64, u64, u64),
    throttle: (u64, u64),
    load: String,
}

impl Sample {
    fn core_max(&self) -> Option<f64> {
        self.cores.iter().map(|c| c.1).fold(None, |m, v| Some(m.map_or(v, |m: f64| m.max(v))))
    }
    fn line(&self, limit: Option<f64>) -> String {
        let mut s = format!("stress t={:.0} {} ", self.t, self.phase);
        if self.cores.is_empty() {
            s.push_str("cores=- ");
        } else {
            let pkg = self.cores.iter().find(|c| c.0.starts_with("Package")).map(|c| format!("{:.0}", c.1)).unwrap_or("-".into());
            let per: Vec<String> = self.cores.iter().filter(|c| c.0.starts_with("Core")).map(|c| format!("{:.0}", c.1)).collect();
            let _ = write!(s, "pkg={} cores={} max={:.0} ", pkg, per.join("/"), self.core_max().unwrap_or(0.0));
        }
        if let Some(l) = limit {
            let _ = write!(s, "lim={l:.0} ");
        }
        for z in &self.zones {
            let _ = write!(s, "{}={:.0} ", z.0, z.1);
        }
        for o in &self.other {
            let _ = write!(s, "{}={:.0} ", o.0, o.1);
        }
        let _ = write!(s, "MHz={}/{}/{} thr={}/{} ", self.mhz.0, self.mhz.1, self.mhz.2, self.throttle.0, self.throttle.1);
        if self.fans.is_empty() {
            s.push_str("fan=- ");
        } else {
            for f in &self.fans {
                let _ = write!(s, "{}={}rpm ", f.0, f.1);
            }
        }
        let _ = write!(s, "load={}", self.load);
        s
    }
}

/// Critical temperatures and trip points, read once.
fn trips() -> (Option<f64>, String) {
    let mut crit: Option<f64> = None;
    let mut out = String::new();
    for h in dir("/sys/class/hwmon") {
        let p = format!("/sys/class/hwmon/{h}");
        let name = rd(&format!("{p}/name"));
        for f in dir(&p) {
            if let Some(n) = f.strip_prefix("temp").and_then(|x| x.strip_suffix("_crit")) {
                if let Some(c) = num(&format!("{p}/temp{n}_crit")) {
                    let label = rd(&format!("{p}/temp{n}_label"));
                    let c = c as f64 / 1000.0;
                    let _ = writeln!(out, "hwmon {name} {label}: crit {c:.0} C, max {}", num(&format!("{p}/temp{n}_max")).map_or("-".into(), |m| format!("{:.0} C", m as f64 / 1000.0)));
                    if name == "coretemp" {
                        crit = Some(crit.map_or(c, |x: f64| x.min(c)));
                    }
                }
            }
        }
    }
    for z in dir("/sys/class/thermal").into_iter().filter(|z| z.starts_with("thermal_zone")) {
        let p = format!("/sys/class/thermal/{z}");
        let _ = write!(out, "{z} {}:", rd(&format!("{p}/type")));
        for i in 0..16 {
            let Some(t) = num(&format!("{p}/trip_point_{i}_temp")) else { break };
            let _ = write!(out, " {} {:.0} C", rd(&format!("{p}/trip_point_{i}_type")), t as f64 / 1000.0);
        }
        out.push('\n');
    }
    (crit, out)
}

fn sample(t0: Instant, phase: &'static str) -> Sample {
    let mut s = Sample { t: t0.elapsed().as_secs_f64(), phase, ..Default::default() };
    for h in dir("/sys/class/hwmon") {
        let p = format!("/sys/class/hwmon/{h}");
        let name = rd(&format!("{p}/name"));
        for f in dir(&p) {
            if let Some(n) = f.strip_prefix("temp").and_then(|x| x.strip_suffix("_input")) {
                let Some(v) = num(&format!("{p}/{f}")) else { continue };
                let label = rd(&format!("{p}/temp{n}_label"));
                let v = v as f64 / 1000.0;
                if name == "coretemp" {
                    s.cores.push((label, v));
                } else if name != "acpitz" {
                    s.other.push((format!("{name}{}", if label.is_empty() { format!("-{n}") } else { format!("-{}", label.replace(' ', "_")) }), v));
                }
            } else if let Some(n) = f.strip_prefix("fan").and_then(|x| x.strip_suffix("_input")) {
                if let Some(v) = num(&format!("{p}/{f}")) {
                    s.fans.push((format!("{name}-fan{n}"), v));
                }
            }
        }
    }
    for z in dir("/sys/class/thermal").into_iter().filter(|z| z.starts_with("thermal_zone")) {
        if let Some(v) = num(&format!("/sys/class/thermal/{z}/temp")) {
            s.zones.push((format!("{}", rd(&format!("/sys/class/thermal/{z}/type")).replace(' ', "_")), v as f64 / 1000.0));
        }
    }
    let (mut lo, mut sum, mut hi, mut n) = (u64::MAX, 0u64, 0u64, 0u64);
    let (mut core_thr, mut pkg_thr) = (0u64, 0u64);
    let mut seen_core = std::collections::HashSet::new();
    for c in dir("/sys/devices/system/cpu").into_iter().filter(|c| c.starts_with("cpu") && c[3..].chars().all(|x| x.is_ascii_digit())) {
        let p = format!("/sys/devices/system/cpu/{c}");
        if let Some(k) = num(&format!("{p}/cpufreq/scaling_cur_freq")) {
            let m = k as u64 / 1000;
            lo = lo.min(m);
            hi = hi.max(m);
            sum += m;
            n += 1;
        }
        // HT siblings share their core's counter: count each core once
        let key = (rd(&format!("{p}/topology/physical_package_id")), rd(&format!("{p}/topology/core_id")));
        if seen_core.insert(key) {
            core_thr += num(&format!("{p}/thermal_throttle/core_throttle_count")).unwrap_or(0) as u64;
        }
        if c == "cpu0" {
            pkg_thr = num(&format!("{p}/thermal_throttle/package_throttle_count")).unwrap_or(0) as u64;
        }
    }
    if n == 0 {
        // no cpufreq driver: /proc/cpuinfo's "cpu MHz"
        for l in rd("/proc/cpuinfo").lines().filter(|l| l.starts_with("cpu MHz")) {
            if let Some(m) = l.split(':').nth(1).and_then(|v| v.trim().parse::<f64>().ok()) {
                let m = m as u64;
                lo = lo.min(m);
                hi = hi.max(m);
                sum += m;
                n += 1;
            }
        }
    }
    s.mhz = if n > 0 { (lo, sum / n, hi) } else { (0, 0, 0) };
    s.throttle = (core_thr, pkg_thr);
    s.load = rd("/proc/loadavg").split_whitespace().next().unwrap_or("-").to_string();
    s
}

// ------------------------------------------------------------------ load

#[target_feature(enable = "avx2,fma")]
unsafe fn fma_burst(iters: usize, seed: f32) -> f32 {
    use std::arch::x86_64::*;
    let m = _mm256_set1_ps(0.999_999);
    let c = _mm256_set1_ps(1e-7);
    let mut a = [_mm256_set1_ps(seed); 10];
    for _ in 0..iters {
        for x in a.iter_mut() {
            *x = _mm256_fmadd_ps(*x, m, c);
        }
    }
    let mut t = _mm256_setzero_ps();
    for x in a {
        t = _mm256_add_ps(t, x);
    }
    let mut o = [0f32; 8];
    _mm256_storeu_ps(o.as_mut_ptr(), t);
    o.iter().sum()
}

fn fma_portable(iters: usize, seed: f32) -> f32 {
    let mut a = [seed; 32];
    for _ in 0..iters {
        for x in a.iter_mut() {
            *x = x.mul_add(0.999_999, 1e-7);
        }
    }
    a.iter().sum()
}

/// Integer work with data-dependent branches over a small buffer, like a match finder.
fn hash_burst(buf: &mut [u8], rounds: usize) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for r in 0..rounds {
        for i in 0..buf.len() {
            h = (h ^ buf[i] as u64).wrapping_mul(0x100_0000_01b3);
            if h & 0x30 == 0 {
                buf[i] = (h >> 7) as u8 ^ r as u8;
            }
        }
    }
    h
}

/// 0 = none, 1 = CPU, 2 = CPU + memory, 3 = stop for good
fn worker(idx: usize, mode: Arc<AtomicU8>, sink: Arc<AtomicBool>) {
    let avx2 = std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma");
    let mut small = vec![idx as u8; 32 << 10];
    let mut big: Vec<u8> = Vec::new();
    let mut acc = 0u64;
    loop {
        match mode.load(SeqCst) {
            0 => std::thread::sleep(Duration::from_millis(50)),
            3 => break,
            m => {
                let f = if avx2 { unsafe { fma_burst(2_000_000, idx as f32) } } else { fma_portable(400_000, idx as f32) };
                acc ^= f.to_bits() as u64;
                acc ^= hash_burst(&mut small, 40);
                if m == 2 && idx % 2 == 1 {
                    if big.is_empty() {
                        big = vec![0x5a; 512 << 20];
                    }
                    let half = big.len() / 2;
                    let (a, b) = big.split_at_mut(half);
                    b.copy_from_slice(a);
                    a[idx] = a[idx].wrapping_add(1);
                    acc ^= b[acc as usize % half] as u64;
                } else if m != 2 && !big.is_empty() {
                    big = Vec::new();
                }
            }
        }
    }
    if acc == 0x1234_5678_9abc_def0 {
        sink.store(true, SeqCst); // keeps the work observable
    }
}

// ------------------------------------------------------------------ run

pub fn run(srv: &str, id: &str, plan: &Plan) -> Result<(), String> {
    let t0 = Instant::now();
    let (crit, trip_text) = trips();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let avx2 = std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma");
    let limit = crit.map(|c| c - plan.margin as f64);
    let first = sample(t0, "idle");
    let mut head = format!(
        "xhv-imager stress test\nid {id}\n{}threads {threads}, avx2+fma {}\nplan: idle {} s, cpu {} s, cpu+mem {} s, cool {} s; stop at critical - {} C = {}; stop if throttle counters rise by {} in 10 s\ntrip points:\n{}",
        crate::dmi(),
        if avx2 { "yes" } else { "no (portable loop)" },
        plan.idle, plan.cpu, plan.mem, plan.cool, plan.margin,
        limit.map_or("none (no coretemp critical value)".into(), |l| format!("{l:.0} C")),
        THROTTLE_BURST, trip_text
    );
    if first.cores.is_empty() {
        head.push_str("NO core temperatures (coretemp not bound)\n");
    }
    say!("{}", head);
    live(srv, id, &head);
    let unsafe_to_load = (first.cores.is_empty() || limit.is_none()) && !plan.no_sensor_ok;
    if unsafe_to_load {
        say!("stress: no core temperature or critical value to watch: refusing to load the CPU");
    }

    let mode = Arc::new(AtomicU8::new(0));
    let sink = Arc::new(AtomicBool::new(false));
    let hs: Vec<_> = (0..threads)
        .map(|i| {
            let (m, s) = (mode.clone(), sink.clone());
            std::thread::spawn(move || worker(i, m, s))
        })
        .collect();

    let mut all: Vec<Sample> = Vec::new();
    let mut stop_reason: Option<String> = if unsafe_to_load { Some("no temperature sensor to watch".into()) } else { None };
    let mut first_throttle: Option<f64> = None;
    let base_thr = first.throttle.0 + first.throttle.1;
    let phases: [(&'static str, u64, u8); 4] = [("idle", plan.idle, 0), ("cpu", plan.cpu, 1), ("cpu+mem", plan.mem, 2), ("cool", plan.cool, 0)];
    for (name, secs, load) in phases {
        if load != 0 && stop_reason.is_some() {
            continue;
        }
        let start = Instant::now();
        mode.store(load, SeqCst);
        let line = format!("stress: phase {name} for {secs} s at t={:.0}", t0.elapsed().as_secs_f64());
        say!("{}", line);
        live(srv, id, &line);
        while start.elapsed().as_secs() < secs {
            std::thread::sleep(SAMPLE);
            let s = sample(t0, name);
            let thr = s.throttle.0 + s.throttle.1;
            if first_throttle.is_none() && thr > base_thr {
                first_throttle = Some(s.t);
            }
            let line = s.line(limit);
            say!("{}", line);
            live(srv, id, &line);
            all.push(s);
            if load != 0 {
                let last = all.last().unwrap();
                let hot = match (last.core_max(), limit) {
                    (Some(t), Some(l)) if t >= l => Some(format!("core at {t:.0} C reached the limit {l:.0} C (critical - {})", plan.margin)),
                    _ => None,
                };
                let burst = all.len() >= 6 && {
                    let old = &all[all.len() - 6];
                    thr.saturating_sub(old.throttle.0 + old.throttle.1) >= THROTTLE_BURST
                };
                let why = hot.or(if burst { Some(format!("throttle counters rose by >= {THROTTLE_BURST} within 10 s")) } else { None });
                if let Some(w) = why {
                    mode.store(0, SeqCst);
                    let line = format!("stress: LOAD STOPPED at t={:.0} in {name}: {w}", t0.elapsed().as_secs_f64());
                    say!("{}", line);
                    live(srv, id, &line);
                    stop_reason = Some(format!("{w} (t={:.0} s, {name})", last.t));
                    break;
                }
            }
        }
    }
    mode.store(3, SeqCst);
    for h in hs {
        let _ = h.join();
    }
    let rep = summary(id, &head, &all, limit, crit, stop_reason.as_deref(), first_throttle, base_thr);
    say!("{}", rep);
    let _ = post(srv, &format!("/report?kind=stress&id={id}"), rep.as_bytes());
    Ok(())
}

fn live(srv: &str, id: &str, line: &str) {
    let _ = post(srv, &format!("/live?id={id}&kind=stress"), format!("{line}\n").as_bytes());
}

#[allow(clippy::too_many_arguments)]
fn summary(id: &str, head: &str, all: &[Sample], limit: Option<f64>, crit: Option<f64>, stop: Option<&str>, first_thr: Option<f64>, base_thr: u64) -> String {
    let mut r = format!("{head}\nresult\n");
    let peak = all.iter().filter_map(|s| s.core_max().map(|t| (t, s.t, s.phase))).fold(None, |m: Option<(f64, f64, &str)>, x| match m {
        Some(p) if p.0 >= x.0 => Some(p),
        _ => Some(x),
    });
    match peak {
        Some((t, at, ph)) => {
            let _ = writeln!(r, "peak core temperature {t:.0} C at t={at:.0} s ({ph})");
            if let Some(c) = crit {
                let _ = writeln!(r, "critical {c:.0} C: peak was {:.0} C below it{}", c - t, if t >= c - 1.0 { " -- AT THE CRITICAL TRIP" } else { "" });
            }
        }
        None => {
            let _ = writeln!(r, "no core temperatures were read");
        }
    }
    let _ = writeln!(r, "load stopped early: {}", stop.unwrap_or("no (all steps ran to the end)"));
    match first_thr {
        Some(t) => {
            let _ = writeln!(r, "throttling began at t={t:.0} s");
        }
        None => {
            let _ = writeln!(r, "no thermal throttling counted");
        }
    }
    if let Some(l) = all.last() {
        let _ = writeln!(r, "throttle counters at the end: core {} package {} (+{} over the run)", l.throttle.0, l.throttle.1, (l.throttle.0 + l.throttle.1).saturating_sub(base_thr));
    }
    if let Some(l) = limit {
        let _ = writeln!(r, "load limit was {l:.0} C");
    }
    let _ = writeln!(r, "\ntable (every 30 s; t s, phase, max core C, package C, MHz min/avg/max, throttle core/package, fans, load):");
    let mut next = 0.0;
    for s in all {
        if s.t >= next {
            let pkg = s.cores.iter().find(|c| c.0.starts_with("Package")).map(|c| format!("{:.0}", c.1)).unwrap_or("-".into());
            let fans: Vec<String> = s.fans.iter().map(|f| f.1.to_string()).collect();
            let _ = writeln!(r, "{:5.0} {:8} {:>4} {:>4} {:>4}/{:>4}/{:>4} {:>5}/{:<5} {:10} {}",
                s.t, s.phase, s.core_max().map_or("-".into(), |t| format!("{t:.0}")), pkg, s.mhz.0, s.mhz.1, s.mhz.2,
                s.throttle.0, s.throttle.1, if fans.is_empty() { "-".into() } else { fans.join(",") }, s.load);
            next = s.t + 29.0;
        }
    }
    let cool: Vec<&Sample> = all.iter().filter(|s| s.phase == "cool").collect();
    if let Some(c0) = cool.first() {
        let _ = write!(r, "\ncool-down (s after load stopped: max core C):");
        let mut nxt = 0.0;
        for s in &cool {
            let d = s.t - c0.t + 2.0;
            if d >= nxt {
                let _ = write!(r, " {:.0}:{}", d, s.core_max().map_or("-".into(), |t| format!("{t:.0}")));
                nxt = d + 15.0;
            }
        }
        r.push('\n');
    }
    let _ = writeln!(r, "id {id}");
    r
}
