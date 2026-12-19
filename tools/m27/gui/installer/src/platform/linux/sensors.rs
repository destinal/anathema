//! Temperatures, fans and the processor's clock, from sysfs; and the one lever the installer has on heat besides
//! pausing its work: how fast the processor may run.

use crate::cooling::{Reading, Sensors};
use std::fs;
use std::path::Path;

fn rd(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn num(p: impl AsRef<Path>) -> Option<f64> {
    rd(p)?.parse().ok()
}

fn entries(dir: &str) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

pub fn read(test_file: Option<&Path>) -> Sensors {
    let mut s = Sensors::default();
    // hwmon carries the processor's own sensors (coretemp, k10temp), the board's, the drives' and, mirrored by the
    // kernel, the firmware's thermal zones (acpitz) with their critical points
    for h in entries("/sys/class/hwmon") {
        let chip = rd(h.join("name")).unwrap_or_default();
        for f in entries(&h.display().to_string()) {
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if let Some(n) = name.strip_prefix("temp").and_then(|r| r.strip_suffix("_input")) {
                let Some(milli) = num(&f) else { continue };
                let c = (milli / 1000.0) as f32;
                // a sensor that is not connected reads nonsense
                if !(1.0..150.0).contains(&c) {
                    continue;
                }
                let label = rd(h.join(format!("temp{n}_label"))).unwrap_or_default();
                // the point where something acts: the critical point if there is one, else the "emergency" one
                let limit = ["crit", "emergency"].iter().find_map(|k| num(h.join(format!("temp{n}_{k}")))).map(|m| (m / 1000.0) as f32).filter(|l| (40.0..150.0).contains(l))
                    // a processor's own sensor that names no limit: the usual ones, a little on the safe side
                    .or(match chip.as_str() {
                        "coretemp" => Some(100.0),
                        "k10temp" | "zenpower" => Some(95.0),
                        _ => None,
                    });
                s.temps.push(Reading { name: if label.is_empty() { format!("{chip} {n}") } else { format!("{chip} {label}") }, celsius: c, limit });
            } else if let Some(n) = name.strip_prefix("fan").and_then(|r| r.strip_suffix("_input")) {
                if let Some(rpm) = num(&f) {
                    let label = rd(h.join(format!("fan{n}_label"))).unwrap_or_else(|| format!("fan {n}"));
                    s.fans.push((format!("{chip} {label}"), rpm as u32));
                }
            }
        }
    }
    let (mut sum, mut count) = (0.0, 0u32);
    for c in entries("/sys/devices/system/cpu") {
        if let Some(khz) = num(c.join("cpufreq/scaling_cur_freq")) {
            sum += khz;
            count += 1;
        }
        // the package count is the same number on every core of a package: counted once, by the cores' own
        s.throttle_events += num(c.join("thermal_throttle/core_throttle_count")).unwrap_or(0.0) as u64;
    }
    s.throttle_events += num("/sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_count").unwrap_or(0.0) as u64;
    if count > 0 {
        s.mhz = Some((sum / count as f64 / 1000.0) as u32);
    }
    s.load = rd("/proc/loadavg").and_then(|l| l.split(' ').next().and_then(|x| x.parse().ok())).unwrap_or(0.0);
    // for tests of the cooling in a virtual machine, which has no sensors: "CELSIUS LIMIT" in a file, honoured only
    // when the image was started with anathema.test_temp
    if let Some(t) = test_file.and_then(rd) {
        let mut it = t.split_whitespace().filter_map(|x| x.parse::<f32>().ok());
        if let (Some(c), Some(l)) = (it.next(), it.next()) {
            s.temps.push(Reading { name: "test sensor".into(), celsius: c, limit: Some(l) });
        }
    }
    s
}

/// The firmware's thermal zones with their trip points, for the debug port.
pub fn zones() -> Vec<serde_json::Value> {
    entries("/sys/class/thermal").into_iter().filter(|z| z.file_name().is_some_and(|n| n.to_string_lossy().starts_with("thermal_zone"))).map(|z| {
        let trips: Vec<serde_json::Value> = (0..12).filter_map(|i| {
            let kind = rd(z.join(format!("trip_point_{i}_type")))?;
            Some(serde_json::json!({"type": kind, "celsius": num(z.join(format!("trip_point_{i}_temp"))).map(|m| m / 1000.0)}))
        }).collect();
        serde_json::json!({"type": rd(z.join("type")), "celsius": num(z.join("temp")).map(|m| m / 1000.0), "policy": rd(z.join("policy")), "trips": trips})
    }).collect()
}

/// Lets the processor use at most `percent` of its full speed. False when this PC gives no way to say so.
pub fn set_speed(percent: u8) -> bool {
    let percent = percent.clamp(10, 100);
    // Intel's own driver: one number for the whole machine
    if fs::write("/sys/devices/system/cpu/intel_pstate/max_perf_pct", percent.to_string()).is_ok() {
        return true;
    }
    let mut any = false;
    for p in entries("/sys/devices/system/cpu/cpufreq") {
        let (Some(min), Some(max)) = (num(p.join("cpuinfo_min_freq")), num(p.join("cpuinfo_max_freq"))) else { continue };
        let want = (max * percent as f64 / 100.0).max(min) as u64;
        any |= fs::write(p.join("scaling_max_freq"), want.to_string()).is_ok();
    }
    any
}
