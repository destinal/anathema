//! `check`: what this PC has, judged by data/compat.json (docs/hardware.md as data). Nothing here identifies the
//! machine's owner: no serial numbers, MAC addresses or user names are read.

use crate::ev;
use anyhow::{Context, Result};
use serde_json::{json, Value};

const COMPAT: &str = include_str!("../data/compat.json");

#[derive(Debug, Default)]
pub struct Pci {
    pub class: u32,
    pub vendor: u16,
    pub device: u16,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct Hardware {
    pub cpu_vendor: String,
    pub cpu_family: u32,
    pub cpu_model: u32,
    pub cpu_name: String,
    pub ram: u64,
    /// None = not known (not asked of this OS)
    pub uefi: Option<bool>,
    pub secure_boot: Option<bool>,
    pub pci: Vec<Pci>,
}

fn item(id: &str, name: &str, status: &str, detail: &str) {
    ev::emit(json!({"event": "check", "item": id, "name": name, "status": status, "detail": detail}));
}

/// The first rule of `kind` whose fields all match; unknown otherwise.
fn judge(rules: &Value, kind: &str, facts: &Value) -> (String, String) {
    for r in rules[kind].as_array().into_iter().flatten() {
        let matches = r["match"].as_object().is_some_and(|m| {
            m.iter().all(|(k, want)| match want.as_array() {
                Some(any) => any.contains(&facts[k]),
                None => &facts[k] == want,
            })
        });
        if matches {
            return (r["status"].as_str().unwrap_or("unknown").into(), r["detail"].as_str().unwrap_or_default().into());
        }
    }
    ("unknown".into(), "not tried yet".into())
}

pub fn run() -> Result<()> {
    let hw = probe()?;
    let rules: Value = serde_json::from_str(COMPAT).context("compat.json")?;
    let (s, d) = judge(&rules, "cpu", &json!({"vendor": hw.cpu_vendor, "family": hw.cpu_family, "model": hw.cpu_model}));
    item("cpu", &hw.cpu_name, &s, &d);
    let gib = hw.ram as f64 / (1u64 << 30) as f64;
    let (s, d) = if gib < 7.0 { ("partial", "less than 8 GB: macOS 27 will be slow") } else { ("supported", "") };
    item("ram", &format!("{gib:.1} GB"), if hw.ram == 0 { "unknown" } else { s }, d);
    match hw.uefi {
        Some(true) => item("firmware", "UEFI", "supported", ""),
        Some(false) => item("firmware", "legacy BIOS", "unsupported", "boot in UEFI mode and turn CSM off"),
        None => item("firmware", "firmware", "unknown", "must be UEFI"),
    }
    match hw.secure_boot {
        Some(false) => item("secure-boot", "Secure Boot off", "supported", ""),
        Some(true) => item("secure-boot", "Secure Boot on", "partial", "turn Secure Boot off in the firmware setup"),
        None => item("secure-boot", "Secure Boot", "unknown", "must be off"),
    }
    for p in &hw.pci {
        let kind = match p.class >> 8 {
            0x0101 | 0x0104 | 0x0106 | 0x0108 => "storage",
            0x0200 | 0x0280 => "network",
            0x0300 | 0x0302 | 0x0380 => "gpu",
            0x0403 => "audio",
            0x0C03 => "usb",
            _ => continue,
        };
        let facts = json!({"class": p.class >> 8, "progif": p.class & 0xFF, "vendor": p.vendor, "device": p.device});
        let (s, d) = judge(&rules, kind, &facts);
        let name = if p.name.is_empty() { format!("{:04x}:{:04x}", p.vendor, p.device) } else { format!("{} [{:04x}:{:04x}]", p.name, p.vendor, p.device) };
        item(kind, &name, &s, &d);
    }
    for t in rules["not_working"].as_array().into_iter().flatten() {
        ev::emit(json!({"event": "limitation", "text": t}));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn probe() -> Result<Hardware> {
    use std::fs;
    let mut hw = Hardware::default();
    let cpu = fs::read_to_string("/proc/cpuinfo").context("reading /proc/cpuinfo")?;
    let field = |k: &str| cpu.lines().find(|l| l.split(':').next().map(str::trim) == Some(k)).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
    hw.cpu_vendor = field("vendor_id");
    hw.cpu_family = field("cpu family").parse().unwrap_or(0);
    hw.cpu_model = field("model").parse().unwrap_or(0);
    hw.cpu_name = field("model name");
    let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    hw.ram = mem.lines().find_map(|l| l.strip_prefix("MemTotal:")).and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024;
    let uefi = std::path::Path::new("/sys/firmware/efi").exists();
    hw.uefi = Some(uefi);
    // the variable is 4 attribute bytes and one value byte
    hw.secure_boot = if uefi {
        fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c").ok().and_then(|v| v.get(4).map(|&b| b == 1))
    } else {
        Some(false)
    };
    for e in fs::read_dir("/sys/bus/pci/devices").into_iter().flatten().flatten() {
        let hex = |f: &str| fs::read_to_string(e.path().join(f)).ok().and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()).unwrap_or(0);
        hw.pci.push(Pci { class: hex("class"), vendor: hex("vendor") as u16, device: hex("device") as u16, name: String::new() });
    }
    hw.pci.sort_by_key(|p| (p.class, p.vendor, p.device));
    Ok(hw)
}

#[cfg(not(target_os = "linux"))]
fn probe() -> Result<Hardware> {
    anyhow::bail!("checking hardware is not supported on this system")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compat_judges_the_optiplex() {
        let rules: Value = serde_json::from_str(COMPAT).unwrap();
        let cpu = judge(&rules, "cpu", &json!({"vendor": "GenuineIntel", "family": 6, "model": 60}));
        assert_eq!(cpu.0, "supported");
        let nic = judge(&rules, "network", &json!({"class": 0x200, "vendor": 0x8086, "device": 0x153a}));
        assert_eq!(nic.0, "partial");
        let re = judge(&rules, "network", &json!({"class": 0x200, "vendor": 0x10ec, "device": 0x8168}));
        assert_eq!(re.0, "partial");
        let other = judge(&rules, "network", &json!({"class": 0x200, "vendor": 0x14e4, "device": 0x1682}));
        assert_eq!(other.0, "unsupported");
        let sata = judge(&rules, "storage", &json!({"class": 0x104, "vendor": 0x8086, "device": 0x2822}));
        assert_eq!(sata.0, "supported");
    }
}
